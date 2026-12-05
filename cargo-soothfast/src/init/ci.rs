//! Where the reusable workflow runs and whether it runs the repo's tests:
//! `[runner]` and `[test] ci` in `soothfast.toml`, and the packages
//! `[docs] package` names for `docs check` (read by `config::docs`).

use soothfast_site::toml::{TomlValue, logical_lines, parse_value};

use super::ecosystem::table_name;

/// The job classes `[runner] heavy_jobs` selects from. `bench` is the bench
/// build and the gate shards, which measure and compare, so they move together.
pub const HEAVY_CLASSES: [&str; 5] = ["bench", "test", "check", "docs", "site"];

/// The events `[runner] heavy_events` selects from.
pub const HEAVY_EVENTS: [&str; 5] = [
    "pull_request",
    "push",
    "workflow_dispatch",
    "schedule",
    "merge_group",
];

/// The events that use the pool when `heavy_events` is unset.
const DEFAULT_HEAVY_EVENTS: [&str; 2] = ["pull_request", "push"];

/// Seconds a pool heartbeat stays fresh unless `heartbeat_ttl` says otherwise.
const DEFAULT_HEARTBEAT_TTL: u64 = 180;

/// The least a `heartbeat_ttl` may be, so a pool's usual beat interval fits.
const MIN_HEARTBEAT_TTL: u64 = 60;

/// Each field is set or left to its default.
#[derive(Default, Debug, PartialEq, Clone)]
pub struct Ci {
    pub labels: Option<Vec<String>>,
    pub heavy: Option<Vec<String>>,
    pub heavy_trusted: Option<Vec<String>>,
    pub heavy_jobs: Option<Vec<String>>,
    pub heavy_events: Option<Vec<String>>,
    pub heartbeat_ttl: Option<u64>,
    pub image: Option<String>,
    pub test: Option<bool>,
    pub docs: Option<Vec<String>>,
}

impl Ci {
    /// The `[runner]` table and the `ci` key of `[test]`; other tables and
    /// the rest of `[test]` belong to other readers.
    pub fn parse(text: &str) -> Result<Ci, String> {
        let mut ci = Ci::default();
        let mut table = "";
        for (lineno, line) in logical_lines(text) {
            if let Some(name) = table_name(&line) {
                table = match name {
                    "runner" => "runner",
                    "test" => "test",
                    _ => "",
                };
                continue;
            }
            let Some((key, value)) = line.split_once('=') else {
                if table.is_empty() {
                    continue;
                }
                return Err(format!("line {lineno}: expected `key = value`"));
            };
            let key = key.trim();
            match (table, key) {
                ("runner", "labels") => ci.labels = Some(label_list(lineno, "labels", value)?),
                ("runner", "heavy") => ci.heavy = Some(label_list(lineno, "heavy", value)?),
                ("runner", "heavy_trusted") => {
                    ci.heavy_trusted = Some(label_list(lineno, "heavy_trusted", value)?)
                }
                ("runner", "heavy_jobs") => {
                    let jobs = label_list(lineno, "heavy_jobs", value)?;
                    if let Some(bad) = jobs.iter().find(|j| !HEAVY_CLASSES.contains(&j.as_str())) {
                        return Err(format!(
                            "line {lineno}: unknown job class {bad:?} in `heavy_jobs` under [runner]; valid: {}",
                            HEAVY_CLASSES.join(", ")
                        ));
                    }
                    ci.heavy_jobs = Some(jobs);
                }
                ("runner", "heavy_events") => {
                    let events = label_list(lineno, "heavy_events", value)?;
                    if let Some(bad) = events.iter().find(|e| !HEAVY_EVENTS.contains(&e.as_str())) {
                        return Err(format!(
                            "line {lineno}: unknown event {bad:?} in `heavy_events` under [runner]; valid: {}",
                            HEAVY_EVENTS.join(", ")
                        ));
                    }
                    ci.heavy_events = Some(events);
                }
                ("runner", "heartbeat_ttl") => match parse_value(value.trim()) {
                    Ok(TomlValue::Int(secs)) if secs >= MIN_HEARTBEAT_TTL as i64 => {
                        ci.heartbeat_ttl = Some(secs as u64)
                    }
                    _ => {
                        return Err(format!(
                            "line {lineno}: `heartbeat_ttl` under [runner] is a whole number of seconds, at least {MIN_HEARTBEAT_TTL}"
                        ));
                    }
                },
                ("runner", "image") => match parse_value(value.trim()) {
                    Ok(TomlValue::Str(image)) if pinned(&image) => ci.image = Some(image),
                    _ => {
                        return Err(format!(
                            "line {lineno}: `image` under [runner] is a string pinned by digest (`name@sha256:` and 64 hex digits)"
                        ));
                    }
                },
                ("runner", k) => {
                    return Err(format!("line {lineno}: unknown `{k}` under [runner]"));
                }
                ("test", "ci") => match parse_value(value.trim()) {
                    Ok(TomlValue::Bool(test)) => ci.test = Some(test),
                    _ => return Err(format!("line {lineno}: `ci` under [test] is true or false")),
                },
                _ => {}
            }
        }
        ci.docs = crate::config::docs::parse(text)?.package;
        Ok(ci)
    }

    /// These settings, with `base` filling what they leave unset.
    pub fn over(self, base: Ci) -> Ci {
        Ci {
            labels: self.labels.or(base.labels),
            heavy: self.heavy.or(base.heavy),
            heavy_trusted: self.heavy_trusted.or(base.heavy_trusted),
            heavy_jobs: self.heavy_jobs.or(base.heavy_jobs),
            heavy_events: self.heavy_events.or(base.heavy_events),
            heartbeat_ttl: self.heartbeat_ttl.or(base.heartbeat_ttl),
            image: self.image.or(base.image),
            test: self.test.or(base.test),
            docs: self.docs.or(base.docs),
        }
    }

    /// Whether the settings leave the workflow at its defaults.
    pub fn is_default(&self) -> bool {
        !self.has_runner() && self.runs_test()
    }

    /// Whether any `[runner]` key is set.
    pub fn has_runner(&self) -> bool {
        self.labels.is_some()
            || self.heavy.is_some()
            || self.heavy_trusted.is_some()
            || self.heavy_jobs.is_some()
            || self.heavy_events.is_some()
            || self.heartbeat_ttl.is_some()
            || self.image.is_some()
    }

    /// Whether `event` may use the pool.
    pub fn heavy_event(&self, event: &str) -> bool {
        match &self.heavy_events {
            Some(events) => events.iter().any(|e| e == event),
            None => DEFAULT_HEAVY_EVENTS.contains(&event),
        }
    }

    /// Seconds a pool heartbeat stays fresh.
    pub fn heartbeat_ttl(&self) -> u64 {
        self.heartbeat_ttl.unwrap_or(DEFAULT_HEARTBEAT_TTL)
    }

    pub fn runs_test(&self) -> bool {
        self.test.unwrap_or(true)
    }

    /// The labels as a JSON string or array, for `fromJSON` in a `runs-on`.
    pub fn runs_on_json(&self) -> String {
        let labels = self
            .labels
            .clone()
            .unwrap_or_else(|| vec!["ubuntu-latest".into()]);
        match labels.as_slice() {
            [one] => serde_json::json!(one).to_string(),
            many => serde_json::json!(many).to_string(),
        }
    }

    /// The `package` key of `[docs]`.
    pub fn docs_line(packages: &[String]) -> String {
        format!("package = {}", serde_json::json!(packages))
    }

    /// The `[runner]` table.
    pub fn runner_section(&self) -> String {
        let lists = [
            ("labels", &self.labels),
            ("heavy", &self.heavy),
            ("heavy_trusted", &self.heavy_trusted),
            ("heavy_jobs", &self.heavy_jobs),
            ("heavy_events", &self.heavy_events),
        ];
        let mut text = String::from("[runner]\n");
        for (key, labels) in lists {
            if let Some(labels) = labels {
                text.push_str(&format!("{key} = {}\n", serde_json::json!(labels)));
            }
        }
        if let Some(ttl) = self.heartbeat_ttl {
            text.push_str(&format!("heartbeat_ttl = {ttl}\n"));
        }
        if let Some(image) = &self.image {
            text.push_str(&format!("image = {}\n", serde_json::json!(image)));
        }
        text
    }
}

fn pinned(image: &str) -> bool {
    image.split_once("@sha256:").is_some_and(|(name, hex)| {
        !name.is_empty() && hex.len() == 64 && hex.bytes().all(|b| b.is_ascii_hexdigit())
    })
}

fn label_list(lineno: usize, key: &str, value: &str) -> Result<Vec<String>, String> {
    match parse_value(value.trim()) {
        Ok(TomlValue::StrArray(labels)) if !labels.is_empty() => Ok(labels),
        _ => Err(format!(
            "line {lineno}: `{key}` under [runner] is a non-empty list of strings"
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_labels_become_a_json_runs_on() {
        let one = Ci::parse("[runner]\nlabels = [\"self-hosted\"]\n").unwrap();
        assert_eq!(one.runs_on_json(), "\"self-hosted\"");
        let many = Ci::parse("[runner]\nlabels = [\"self-hosted\", \"linux\"]\n").unwrap();
        assert_eq!(many.runs_on_json(), "[\"self-hosted\",\"linux\"]");
        assert_eq!(Ci::default().runs_on_json(), "\"ubuntu-latest\"");
    }

    #[test]
    fn tests_run_unless_the_test_table_turns_ci_off() {
        assert!(Ci::default().runs_test());
        let off = "[test]\nignore = [\"docs/**\"]\nci = false\n";
        assert!(!Ci::parse(off).unwrap().runs_test());
        assert!(
            Ci::parse("[test]\nignore = [\"docs/**\"]\n")
                .unwrap()
                .is_default()
        );
    }

    #[test]
    fn the_runner_section_round_trips_and_other_tables_are_skipped() {
        let ci = Ci {
            labels: Some(vec!["a".into(), "b".into()]),
            heavy: Some(vec!["self-hosted".into(), "big".into()]),
            heavy_trusted: Some(vec!["self-hosted".into(), "trusted".into()]),
            heavy_jobs: Some(vec!["bench".into(), "site".into()]),
            heavy_events: Some(vec!["push".into()]),
            heartbeat_ttl: Some(90),
            image: Some(format!("ghcr.io/o/runner@sha256:{}", "a".repeat(64))),
            test: None,
            docs: None,
        };
        let text = format!("[gate]\nwalltime = \"hard\"\n\n{}", ci.runner_section());
        assert_eq!(Ci::parse(&text), Ok(ci));
        assert_eq!(Ci::parse("[gate]\nx = 1\n"), Ok(Ci::default()));
    }

    #[test]
    fn the_heavy_keys_are_read_and_leave_the_defaults() {
        let image = format!("i@sha256:{}", "0".repeat(64));
        let text = format!(
            "[runner]\nheavy = [\"self-hosted\",\"x\"]\nheavy_jobs = [\"test\"]\nheavy_events = [\"schedule\"]\nheartbeat_ttl = 90\nimage = \"{image}\"\n"
        );
        let ci = Ci::parse(&text).unwrap();
        assert_eq!(ci.heavy, Some(vec!["self-hosted".into(), "x".into()]));
        assert_eq!(ci.heavy_trusted, None);
        assert_eq!(ci.heavy_jobs, Some(vec!["test".into()]));
        assert_eq!(ci.heartbeat_ttl(), 90);
        assert_eq!(ci.image.as_deref(), Some(image.as_str()));
        assert!(!ci.is_default());
        assert_eq!(ci.runner_section(), text);
        assert_eq!(ci.runs_on_json(), "\"ubuntu-latest\"");
    }

    #[test]
    fn the_defaults_use_the_pool_for_pull_requests_and_pushes_for_three_minutes() {
        let ci = Ci::default();
        assert!(ci.heavy_event("pull_request") && ci.heavy_event("push"));
        assert!(!ci.heavy_event("workflow_dispatch") && !ci.heavy_event("merge_group"));
        assert_eq!(ci.heartbeat_ttl(), 180);
        let only =
            Ci::parse("[runner]\nheavy_events = [\"schedule\"]\nheartbeat_ttl = 60\n").unwrap();
        assert!(only.heavy_event("schedule") && !only.heavy_event("push"));
        assert_eq!(only.heartbeat_ttl(), 60);
    }

    #[test]
    fn the_docs_package_is_a_name_or_a_list() {
        let one = Ci::parse("[docs]\npackage = \"a\"\n").unwrap();
        assert_eq!(one.docs, Some(vec!["a".into()]));
        let many = Ci::parse("[docs]\npackage = [\"a\", \"b\"]\n").unwrap();
        assert_eq!(many.docs, Some(vec!["a".into(), "b".into()]));
        assert!(Ci::parse("[docs]\npackage = []\n").is_err());
        assert!(Ci::default().is_default() && one.is_default());
    }

    #[test]
    fn a_bad_table_is_an_error() {
        assert!(Ci::parse("[runner]\nlabels = []\n").is_err());
        assert!(Ci::parse("[runner]\nlabels = \"x\"\n").is_err());
        assert!(Ci::parse("[runner]\nnope = 1\n").is_err());
        assert!(Ci::parse("[runner]\nheavy = []\n").is_err());
        assert!(Ci::parse("[runner]\nheavy_trusted = \"x\"\n").is_err());
        assert!(Ci::parse("[runner]\nheavy_jobs = []\n").is_err());
        let unknown = Ci::parse("[runner]\nheavy_jobs = [\"bench\", \"nope\"]\n").unwrap_err();
        assert!(unknown.contains("\"nope\"") && unknown.contains("bench, test, check, docs, site"));
        assert!(Ci::parse("[runner]\nheavy_events = []\n").is_err());
        let event =
            Ci::parse("[runner]\nheavy_events = [\"pull_request\", \"tag\"]\n").unwrap_err();
        assert!(event.contains("\"tag\"") && event.contains("workflow_dispatch"));
        for ttl in ["59", "\"90\"", "1.5", "-1"] {
            let text = format!("[runner]\nheartbeat_ttl = {ttl}\n");
            assert!(Ci::parse(&text).is_err(), "{ttl}");
        }
        assert!(Ci::parse("[runner]\nimage = [\"x\"]\n").is_err());
        assert!(Ci::parse("[runner]\nimage = \"\"\n").is_err());
        assert!(Ci::parse("[runner]\nimage = \"ghcr.io/o/r:1\"\n").is_err());
        let short = format!("[runner]\nimage = \"r@sha256:{}\"\n", "a".repeat(63));
        assert!(Ci::parse(&short).unwrap_err().contains("pinned by digest"));
        let nonhex = format!("[runner]\nimage = \"r@sha256:{}\"\n", "g".repeat(64));
        assert!(Ci::parse(&nonhex).is_err());
        assert!(Ci::parse("[test]\nci = \"no\"\n").is_err());
    }

    #[test]
    fn flags_override_the_table() {
        let flags = Ci {
            test: Some(false),
            ..Ci::default()
        };
        let table = Ci {
            labels: Some(vec!["x".into()]),
            heavy: Some(vec!["h".into()]),
            test: Some(true),
            ..Ci::default()
        };
        let merged = flags.over(table);
        assert_eq!(merged.test, Some(false));
        assert_eq!(merged.labels, Some(vec!["x".into()]));
        assert_eq!(merged.heavy, Some(vec!["h".into()]));
    }
}
