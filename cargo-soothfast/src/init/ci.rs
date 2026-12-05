//! Where the reusable workflow runs and whether it runs the repo's tests:
//! `[runner]` and `[test] ci` in `soothfast.toml`, and the packages
//! `[docs] package` names for `docs check` (read by `config::docs`).

use std::collections::{BTreeMap, BTreeSet};

use soothfast_site::toml::{TomlValue, logical_lines, parse_value};

use super::ecosystem::table_name;

/// The job classes `[runner.jobs]` places. `bench` is the bench build and the
/// gate shards, which measure and compare, so they move together.
pub const CLASSES: [&str; 5] = ["bench", "test", "check", "docs", "site"];

/// The events `events` selects from.
pub const EVENTS: [&str; 4] = ["pull_request", "push", "workflow_dispatch", "merge_group"];

/// The events that use a pool when `events` is unset.
const DEFAULT_EVENTS: [&str; 2] = ["pull_request", "push"];

/// Seconds a pool heartbeat stays fresh unless `heartbeat_ttl` says otherwise.
const DEFAULT_HEARTBEAT_TTL: u64 = 180;

/// The least a `heartbeat_ttl` may be, so a pool's usual beat interval fits.
const MIN_HEARTBEAT_TTL: u64 = 60;

/// The most a `heartbeat_ttl` may be, so a dead pool cannot hold jobs for long.
const MAX_HEARTBEAT_TTL: u64 = 3600;

/// One `[runner.pools.NAME]` table. Unset `image`, `events` and
/// `heartbeat_ttl` take the `[runner]` values.
#[derive(Default, Debug, PartialEq, Clone)]
pub struct Pool {
    pub labels: Vec<String>,
    pub trusted: Option<Vec<String>>,
    pub image: Option<String>,
    pub events: Option<Vec<String>>,
    pub heartbeat_ttl: Option<u64>,
}

/// Each field is set or left to its default.
#[derive(Default, Debug, PartialEq, Clone)]
pub struct Ci {
    pub labels: Option<Vec<String>>,
    pub image: Option<String>,
    pub events: Option<Vec<String>>,
    pub heartbeat_ttl: Option<u64>,
    pub pools: BTreeMap<String, Pool>,
    /// Class name to pool name.
    pub jobs: BTreeMap<String, String>,
    pub test: Option<bool>,
    pub docs: Option<Vec<String>>,
}

/// The table a line belongs to.
enum Table {
    Other,
    Runner,
    Pool(String),
    Jobs,
    Test,
}

impl Ci {
    /// The `[runner]` tables and the `ci` key of `[test]`; other tables and
    /// the rest of `[test]` belong to other readers.
    pub fn parse(text: &str) -> Result<Ci, String> {
        let mut ci = Ci::default();
        let mut table = Table::Other;
        let mut path = String::new();
        let mut tables = BTreeSet::new();
        let mut keys = BTreeSet::new();
        for (lineno, line) in logical_lines(text) {
            if let Some(name) = table_name(&line) {
                let array = name.starts_with('[');
                let bare = name.trim_start_matches('[').trim_end_matches(']');
                table = match bare {
                    "runner" | "runner.jobs" | "test" if array => Table::Other,
                    "runner" if !array => Table::Runner,
                    "runner.jobs" if !array => Table::Jobs,
                    "test" => Table::Test,
                    _ => match bare.strip_prefix("runner.pools.") {
                        Some(pool) if !array && is_pool_name(pool) => Table::Pool(pool.to_string()),
                        Some(pool) if !array => {
                            return Err(format!(
                                "line {lineno}: pool name {pool:?} is lowercase letters, digits and `-`"
                            ));
                        }
                        _ => Table::Other,
                    },
                };
                if bare == "runner" || bare.starts_with("runner.") {
                    if matches!(table, Table::Other) {
                        return Err(format!(
                            "line {lineno}: unknown table [{bare}]; valid: [runner], [runner.pools.NAME], [runner.jobs]"
                        ));
                    }
                    if !tables.insert(bare.to_string()) {
                        return Err(format!("line {lineno}: [{bare}] appears twice"));
                    }
                    if let Table::Pool(pool) = &table {
                        ci.pools.entry(pool.clone()).or_default();
                    }
                }
                path = bare.to_string();
                continue;
            }
            let Some((key, value)) = line.split_once('=') else {
                if matches!(table, Table::Other) {
                    continue;
                }
                return Err(format!("line {lineno}: expected `key = value`"));
            };
            let (key, value) = (key.trim(), value.trim());
            if !matches!(table, Table::Other | Table::Test)
                && !keys.insert((path.clone(), key.to_string()))
            {
                return Err(format!(
                    "line {lineno}: duplicate key `{key}` under [{path}]"
                ));
            }
            match &table {
                Table::Runner => match key {
                    "labels" => ci.labels = Some(label_list(lineno, "runner", key, value)?),
                    "image" => ci.image = Some(image_value(lineno, "runner", value)?),
                    "events" => ci.events = Some(events_value(lineno, "runner", value)?),
                    "heartbeat_ttl" => ci.heartbeat_ttl = Some(ttl_value(lineno, "runner", value)?),
                    k if ["pools", "jobs"]
                        .iter()
                        .any(|t| k == *t || k.starts_with(&format!("{t}."))) =>
                    {
                        return Err(format!(
                            "line {lineno}: `{key}` under [runner] is a table; write pools as [runner.pools.NAME] and jobs as [runner.jobs]"
                        ));
                    }
                    k => return Err(unknown_key(lineno, k, "runner")),
                },
                Table::Pool(name) => {
                    let at = format!("runner.pools.{name}");
                    let pool = ci.pools.entry(name.clone()).or_default();
                    match key {
                        "labels" => pool.labels = label_list(lineno, &at, key, value)?,
                        "trusted" => pool.trusted = Some(label_list(lineno, &at, key, value)?),
                        "image" => pool.image = Some(image_value(lineno, &at, value)?),
                        "events" => pool.events = Some(events_value(lineno, &at, value)?),
                        "heartbeat_ttl" => {
                            pool.heartbeat_ttl = Some(ttl_value(lineno, &at, value)?)
                        }
                        k => return Err(unknown_key(lineno, k, &at)),
                    }
                }
                Table::Jobs => {
                    if key.starts_with(['"', '\'']) {
                        return Err(format!(
                            "line {lineno}: write the class name unquoted under [runner.jobs]; valid: {}",
                            CLASSES.join(", ")
                        ));
                    }
                    if !CLASSES.contains(&key) {
                        return Err(format!(
                            "line {lineno}: unknown job class {key:?} under [runner.jobs]; valid: {}",
                            CLASSES.join(", ")
                        ));
                    }
                    match parse_value(value) {
                        Ok(TomlValue::Str(pool)) => ci.jobs.insert(key.to_string(), pool),
                        _ => {
                            return Err(format!(
                                "line {lineno}: `{key}` under [runner.jobs] is a pool name"
                            ));
                        }
                    };
                }
                Table::Test => {
                    if key == "ci" {
                        match parse_value(value) {
                            Ok(TomlValue::Bool(test)) => ci.test = Some(test),
                            _ => {
                                return Err(format!(
                                    "line {lineno}: `ci` under [test] is true or false"
                                ));
                            }
                        }
                    }
                }
                Table::Other => {}
            }
        }
        ci.check_pools()?;
        ci.docs = crate::config::docs::parse(text)?.package;
        Ok(ci)
    }

    /// Every pool has labels and a class, and every class names a pool.
    fn check_pools(&self) -> Result<(), String> {
        let defined = || {
            if self.pools.is_empty() {
                "none".to_string()
            } else {
                self.pools.keys().cloned().collect::<Vec<_>>().join(", ")
            }
        };
        if let Some((name, _)) = self.pools.iter().find(|(_, pool)| pool.labels.is_empty()) {
            return Err(format!("pool {name:?} has no `labels`"));
        }
        for (class, pool) in &self.jobs {
            if !self.pools.contains_key(pool) {
                return Err(format!(
                    "class {class:?} names the undefined pool {pool:?}; defined: {}",
                    defined()
                ));
            }
        }
        if let Some(name) = self
            .pools
            .keys()
            .find(|name| !self.jobs.values().any(|used| used == *name))
        {
            return Err(format!(
                "pool {name:?} is used by no class under [runner.jobs]; classes: {}",
                CLASSES.join(", ")
            ));
        }
        Ok(())
    }

    /// These settings, with `base` filling what they leave unset.
    pub fn over(self, base: Ci) -> Ci {
        Ci {
            labels: self.labels.or(base.labels),
            image: self.image.or(base.image),
            events: self.events.or(base.events),
            heartbeat_ttl: self.heartbeat_ttl.or(base.heartbeat_ttl),
            pools: if self.pools.is_empty() {
                base.pools
            } else {
                self.pools
            },
            jobs: if self.jobs.is_empty() {
                base.jobs
            } else {
                self.jobs
            },
            test: self.test.or(base.test),
            docs: self.docs.or(base.docs),
        }
    }

    /// Whether the settings leave the workflow at its defaults: only labels
    /// and pools change what it says.
    pub fn is_default(&self) -> bool {
        self.labels.is_none() && self.pools.is_empty() && self.runs_test()
    }

    /// Whether any `[runner]` setting is made.
    pub fn has_runner(&self) -> bool {
        self.labels.is_some()
            || self.image.is_some()
            || self.events.is_some()
            || self.heartbeat_ttl.is_some()
            || !self.pools.is_empty()
            || !self.jobs.is_empty()
    }

    /// The pool `class` runs on, none for the `labels` runners.
    pub fn pool_for(&self, class: &str) -> Option<&Pool> {
        self.pools.get(self.jobs.get(class)?)
    }

    /// The container `pool` falls back to on the `labels` runners.
    pub fn pool_image<'a>(&'a self, pool: &'a Pool) -> Option<&'a str> {
        pool.image
            .as_ref()
            .or(self.image.as_ref())
            .map(String::as_str)
    }

    /// Whether `event` may use `pool`.
    pub fn pool_event(&self, pool: &Pool, event: &str) -> bool {
        match pool.events.as_ref().or(self.events.as_ref()) {
            Some(events) => events.iter().any(|e| e == event),
            None => DEFAULT_EVENTS.contains(&event),
        }
    }

    /// Seconds a heartbeat of `pool` stays fresh.
    pub fn pool_ttl(&self, pool: &Pool) -> u64 {
        pool.heartbeat_ttl
            .or(self.heartbeat_ttl)
            .unwrap_or(DEFAULT_HEARTBEAT_TTL)
    }

    /// The ttl of a class on no pool.
    pub fn default_ttl(&self) -> u64 {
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

    /// The `[runner]` tables.
    pub fn runner_section(&self) -> String {
        let mut keys = String::new();
        if let Some(labels) = &self.labels {
            keys.push_str(&format!("labels = {}\n", serde_json::json!(labels)));
        }
        keys.push_str(&defaults(&self.events, self.heartbeat_ttl, &self.image));
        let mut tables = Vec::new();
        if !keys.is_empty() {
            tables.push(format!("[runner]\n{keys}"));
        }
        for (name, pool) in &self.pools {
            let mut text = format!(
                "[runner.pools.{name}]\nlabels = {}\n",
                serde_json::json!(pool.labels)
            );
            if let Some(trusted) = &pool.trusted {
                text.push_str(&format!("trusted = {}\n", serde_json::json!(trusted)));
            }
            text.push_str(&defaults(&pool.events, pool.heartbeat_ttl, &pool.image));
            tables.push(text);
        }
        if !self.jobs.is_empty() {
            let jobs: String = self
                .jobs
                .iter()
                .map(|(class, pool)| format!("{class} = {}\n", serde_json::json!(pool)))
                .collect();
            tables.push(format!("[runner.jobs]\n{jobs}"));
        }
        tables.join("\n")
    }
}

/// The `events`, `heartbeat_ttl` and `image` lines a table sets.
fn defaults(events: &Option<Vec<String>>, ttl: Option<u64>, image: &Option<String>) -> String {
    let mut text = String::new();
    if let Some(events) = events {
        text.push_str(&format!("events = {}\n", serde_json::json!(events)));
    }
    if let Some(ttl) = ttl {
        text.push_str(&format!("heartbeat_ttl = {ttl}\n"));
    }
    if let Some(image) = image {
        text.push_str(&format!("image = {}\n", serde_json::json!(image)));
    }
    text
}

fn unknown_key(lineno: usize, key: &str, at: &str) -> String {
    let form = if key.contains(['.', '"', '\'']) {
        "; write a plain key, not a dotted or quoted one"
    } else {
        ""
    };
    format!("line {lineno}: unknown `{key}` under [{at}]{form}")
}

fn is_pool_name(name: &str) -> bool {
    !name.is_empty()
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

fn pinned(image: &str) -> bool {
    image.split_once("@sha256:").is_some_and(|(name, hex)| {
        !name.is_empty()
            && !name.contains(char::is_whitespace)
            && hex.len() == 64
            && hex.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
    })
}

fn label_list(lineno: usize, at: &str, key: &str, value: &str) -> Result<Vec<String>, String> {
    match parse_value(value) {
        Ok(TomlValue::StrArray(labels)) if !labels.is_empty() => Ok(labels),
        _ => Err(format!(
            "line {lineno}: `{key}` under [{at}] is a non-empty list of strings"
        )),
    }
}

fn image_value(lineno: usize, at: &str, value: &str) -> Result<String, String> {
    match parse_value(value) {
        Ok(TomlValue::Str(image)) if pinned(&image) => Ok(image),
        _ => Err(format!(
            "line {lineno}: `image` under [{at}] is a string pinned by digest (`name@sha256:` and 64 hex digits)"
        )),
    }
}

fn events_value(lineno: usize, at: &str, value: &str) -> Result<Vec<String>, String> {
    let events = label_list(lineno, at, "events", value)?;
    match events.iter().find(|e| !EVENTS.contains(&e.as_str())) {
        Some(bad) => Err(format!(
            "line {lineno}: unknown event {bad:?} in `events` under [{at}]; valid: {}",
            EVENTS.join(", ")
        )),
        None => Ok(events),
    }
}

fn ttl_value(lineno: usize, at: &str, value: &str) -> Result<u64, String> {
    match parse_value(value) {
        Ok(TomlValue::Int(secs))
            if (MIN_HEARTBEAT_TTL..=MAX_HEARTBEAT_TTL).contains(&(secs as u64)) && secs > 0 =>
        {
            Ok(secs as u64)
        }
        _ => Err(format!(
            "line {lineno}: `heartbeat_ttl` under [{at}] is a whole number of seconds, from {MIN_HEARTBEAT_TTL} to {MAX_HEARTBEAT_TTL}"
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

    fn digest(c: char) -> String {
        format!("ghcr.io/o/runner@sha256:{}", c.to_string().repeat(64))
    }

    fn big_and_small() -> String {
        format!(
            "[runner]\nlabels = [\"a\",\"b\"]\nevents = [\"push\"]\nheartbeat_ttl = 90\nimage = \"{}\"\n\n\
             [runner.pools.big]\nlabels = [\"self-hosted\",\"big\"]\ntrusted = [\"self-hosted\",\"big-trusted\"]\n\n\
             [runner.pools.small]\nlabels = [\"self-hosted\",\"small\"]\nevents = [\"workflow_dispatch\"]\nheartbeat_ttl = 120\nimage = \"{}\"\n\n\
             [runner.jobs]\nbench = \"big\"\ndocs = \"small\"\ntest = \"big\"\n",
            digest('a'),
            digest('b')
        )
    }

    #[test]
    fn the_runner_tables_round_trip_and_other_tables_are_skipped() {
        let text = big_and_small();
        let ci = Ci::parse(&text).unwrap();
        assert_eq!(ci.runner_section(), text);
        let wrapped = format!("[gate]\nwalltime = \"hard\"\n\n{text}\n[test]\nci = false\n");
        assert_eq!(Ci::parse(&wrapped).unwrap().pools, ci.pools);
        assert_eq!(Ci::parse("[gate]\nx = 1\n"), Ok(Ci::default()));
    }

    #[test]
    fn one_pool_serves_the_classes_that_name_it() {
        let text =
            "[runner.pools.big]\nlabels = [\"self-hosted\"]\n\n[runner.jobs]\nbench = \"big\"\n";
        let ci = Ci::parse(text).unwrap();
        assert_eq!(ci.pool_for("bench").unwrap().labels, ["self-hosted"]);
        assert!(ci.pool_for("test").is_none());
        assert!(!ci.is_default());
        assert_eq!(ci.runner_section(), text);
        assert_eq!(ci.runs_on_json(), "\"ubuntu-latest\"");
    }

    #[test]
    fn a_pool_overrides_the_runner_defaults() {
        let ci = Ci::parse(&big_and_small()).unwrap();
        let (big, small) = (ci.pool_for("bench").unwrap(), ci.pool_for("docs").unwrap());
        assert_eq!(ci.pool_image(big), Some(digest('a').as_str()));
        assert_eq!(ci.pool_image(small), Some(digest('b').as_str()));
        assert!(ci.pool_event(big, "push") && !ci.pool_event(big, "pull_request"));
        assert!(ci.pool_event(small, "workflow_dispatch") && !ci.pool_event(small, "push"));
        assert_eq!((ci.pool_ttl(big), ci.pool_ttl(small)), (90, 120));
    }

    #[test]
    fn the_defaults_use_a_pool_for_pull_requests_and_pushes_for_three_minutes() {
        let ci =
            Ci::parse("[runner.pools.p]\nlabels = [\"x\"]\n[runner.jobs]\ntest = \"p\"\n").unwrap();
        let pool = ci.pool_for("test").unwrap();
        assert!(ci.pool_event(pool, "pull_request") && ci.pool_event(pool, "push"));
        assert!(!ci.pool_event(pool, "workflow_dispatch") && !ci.pool_event(pool, "merge_group"));
        assert_eq!(ci.pool_ttl(pool), 180);
        assert_eq!(ci.pool_image(pool), None);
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

    fn pool_error(text: &str) -> String {
        Ci::parse(text).unwrap_err()
    }

    #[test]
    fn a_bad_table_is_an_error() {
        assert!(Ci::parse("[runner]\nlabels = []\n").is_err());
        assert!(Ci::parse("[runner]\nlabels = \"x\"\n").is_err());
        assert!(Ci::parse("[runner]\nnope = 1\n").is_err());
        assert!(Ci::parse("[runner]\nheavy = [\"x\"]\n").is_err());
        assert!(Ci::parse("[runner]\nevents = []\n").is_err());
        let event = pool_error("[runner]\nevents = [\"pull_request\", \"tag\"]\n");
        assert!(event.contains("\"tag\"") && event.contains("workflow_dispatch"));
        for ttl in ["59", "\"90\"", "1.5", "-1"] {
            assert!(
                Ci::parse(&format!("[runner]\nheartbeat_ttl = {ttl}\n")).is_err(),
                "{ttl}"
            );
        }
        assert!(Ci::parse("[runner]\nimage = [\"x\"]\n").is_err());
        assert!(Ci::parse("[runner]\nimage = \"\"\n").is_err());
        assert!(Ci::parse("[runner]\nimage = \"ghcr.io/o/r:1\"\n").is_err());
        let short = format!("[runner]\nimage = \"r@sha256:{}\"\n", "a".repeat(63));
        assert!(pool_error(&short).contains("pinned by digest"));
        let nonhex = format!("[runner]\nimage = \"r@sha256:{}\"\n", "g".repeat(64));
        assert!(Ci::parse(&nonhex).is_err());
        assert!(Ci::parse("[test]\nci = \"no\"\n").is_err());
    }

    #[test]
    fn the_pool_tables_reject_what_cannot_work() {
        let pool = "[runner.pools.p]\nlabels = [\"x\"]\n";
        let jobs = "[runner.jobs]\ntest = \"p\"\n";
        let unused = pool_error(pool);
        assert!(unused.contains("used by no class") && unused.contains("bench, test"));
        let undefined = pool_error("[runner.jobs]\ntest = \"q\"\n");
        assert!(undefined.contains("undefined pool \"q\"") && undefined.contains("defined: none"));
        let other = pool_error(&format!("{pool}[runner.jobs]\ntest = \"q\"\n"));
        assert!(other.contains("defined: p"), "{other}");
        let class = pool_error(&format!("{pool}[runner.jobs]\nbuild = \"p\"\n"));
        assert!(class.contains("\"build\"") && class.contains("bench, test, check, docs, site"));
        assert!(pool_error(&format!("[runner.pools.p]\n{jobs}")).contains("no `labels`"));
        let name = pool_error("[runner.pools.Big_1]\nlabels = [\"x\"]\n");
        assert!(name.contains("Big_1") && name.contains("lowercase"));
        assert!(Ci::parse(&format!("{pool}image = \"nope\"\n{jobs}")).is_err());
        assert!(Ci::parse(&format!("{pool}events = [\"tag\"]\n{jobs}")).is_err());
        assert!(Ci::parse(&format!("{pool}heartbeat_ttl = 5\n{jobs}")).is_err());
        assert!(Ci::parse(&format!("{pool}nope = 1\n{jobs}")).is_err());
        assert!(Ci::parse(&format!("{pool}{jobs}")).is_ok());
    }

    #[test]
    fn flags_override_the_table() {
        let flags = Ci {
            test: Some(false),
            ..Ci::default()
        };
        let table = Ci::parse(&big_and_small()).unwrap();
        let merged = flags.over(table.clone());
        assert_eq!(merged.test, Some(false));
        assert_eq!(merged.labels, table.labels);
        assert_eq!(merged.pools, table.pools);
        assert_eq!(merged.jobs, table.jobs);
    }

    #[test]
    fn unknown_or_malformed_runner_tables_are_errors_naming_the_valid_ones() {
        for table in [
            "[runner.other]",
            "[runner.pools]",
            "[[runner.pools.p]]",
            "[[runner]]",
            "[[runner.jobs]]",
        ] {
            let err = pool_error(&format!("{table}\nlabels = [\"x\"]\n"));
            assert!(
                err.contains("[runner.pools.NAME]") && err.contains("[runner.jobs]"),
                "{table}: {err}"
            );
        }
    }

    #[test]
    fn repeated_tables_and_keys_are_errors() {
        let pool = "[runner.pools.p]\nlabels = [\"x\"]\n";
        let jobs = "[runner.jobs]\ntest = \"p\"\n";
        assert!(pool_error(&format!("{pool}{pool}{jobs}")).contains("twice"));
        assert!(pool_error(&format!("{pool}{jobs}{jobs}")).contains("twice"));
        assert!(
            pool_error("[runner]\nlabels = [\"a\"]\n[runner]\nimage = \"x\"\n").contains("twice")
        );
        let key = pool_error("[runner]\nlabels = [\"a\"]\nlabels = [\"b\"]\n");
        assert!(key.contains("duplicate") && key.contains("labels"), "{key}");
        let dup = format!("{pool}labels = [\"y\"]\n{jobs}");
        assert!(pool_error(&dup).contains("duplicate"));
        let job = pool_error(&format!(
            "{pool}[runner.jobs]\ntest = \"p\"\ntest = \"p\"\n"
        ));
        assert!(job.contains("duplicate"));
    }

    #[test]
    fn an_image_is_one_reference_with_a_lowercase_sha256_digest() {
        let ok = format!(
            "[runner]\nimage = \"ghcr.io/o/r@sha256:{}\"\n",
            "a1".repeat(32)
        );
        assert!(Ci::parse(&ok).is_ok());
        for image in [
            format!("ghcr.io/o/r @sha256:{}", "a".repeat(64)),
            format!(" r@sha256:{}", "a".repeat(64)),
            format!("r@sha256:{}", "A".repeat(64)),
            format!("r@sha256:{}x", "a".repeat(64)),
            format!("r@sha256:{} --privileged", "a".repeat(64)),
            format!("r@sha256:{}", "a".repeat(65)),
        ] {
            let text = format!("[runner]\nimage = \"{image}\"\n");
            assert!(Ci::parse(&text).is_err(), "{image:?}");
        }
    }

    #[test]
    fn the_heartbeat_ttl_has_an_upper_bound() {
        assert!(Ci::parse("[runner]\nheartbeat_ttl = 3600\n").is_ok());
        let err = pool_error("[runner]\nheartbeat_ttl = 3601\n");
        assert!(err.contains("3600"), "{err}");
    }

    #[test]
    fn schedule_is_not_an_event_a_pool_serves() {
        let err = pool_error("[runner]\nevents = [\"schedule\"]\n");
        assert!(
            err.contains("\"schedule\"") && err.contains("workflow_dispatch"),
            "{err}"
        );
    }

    #[test]
    fn valid_toml_forms_the_reader_lacks_say_which_form_to_use() {
        let dotted = pool_error("[runner]\npools.big.labels = [\"x\"]\n");
        assert!(dotted.contains("[runner.pools.NAME]"), "{dotted}");
        let inline = pool_error("[runner]\npools = { big = { labels = [\"x\"] } }\n");
        assert!(inline.contains("[runner.pools.NAME]"), "{inline}");
        let jobs = pool_error("[runner]\njobs = { bench = \"big\" }\n");
        assert!(jobs.contains("[runner.jobs]"), "{jobs}");
        let quoted = pool_error("[runner.jobs]\n\"bench\" = \"big\"\n");
        assert!(quoted.contains("unquoted"), "{quoted}");
        let in_pool = pool_error("[runner.pools.p]\nlabels.x = [\"x\"]\n");
        assert!(in_pool.contains("plain key"), "{in_pool}");
    }

    #[test]
    fn a_runner_key_alone_keeps_the_default_workflow() {
        for text in [
            "heartbeat_ttl = 90",
            "image = \"r@sha256:",
            "events = [\"push\"]",
        ] {
            let text = if text.starts_with("image") {
                format!("[runner]\n{text}{}\"\n", "a".repeat(64))
            } else {
                format!("[runner]\n{text}\n")
            };
            assert!(Ci::parse(&text).unwrap().is_default(), "{text}");
        }
        assert!(
            !Ci::parse("[runner]\nlabels = [\"x\"]\n")
                .unwrap()
                .is_default()
        );
        assert!(!Ci::parse(&big_and_small()).unwrap().is_default());
    }
}
