//! Where the reusable workflow runs and whether it runs the repo's tests:
//! `[runner]` and `[test] ci` in `soothfast.toml`, and the packages
//! `[docs] package` names for `docs check` (read by `config::docs`).

use soothfast_site::toml::{TomlValue, logical_lines, parse_value};

use super::ecosystem::table_name;

/// Each field is set or left to its default.
#[derive(Default, Debug, PartialEq, Clone)]
pub struct Ci {
    pub labels: Option<Vec<String>>,
    pub heavy: Option<Vec<String>>,
    pub heavy_trusted: Option<Vec<String>>,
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
                ("runner", "image") => match parse_value(value.trim()) {
                    Ok(TomlValue::Str(image)) if !image.is_empty() => ci.image = Some(image),
                    _ => {
                        return Err(format!(
                            "line {lineno}: `image` under [runner] is a non-empty string"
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
            || self.image.is_some()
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
        ];
        let mut text = String::from("[runner]\n");
        for (key, labels) in lists {
            if let Some(labels) = labels {
                text.push_str(&format!("{key} = {}\n", serde_json::json!(labels)));
            }
        }
        if let Some(image) = &self.image {
            text.push_str(&format!("image = {}\n", serde_json::json!(image)));
        }
        text
    }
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
            image: Some("ghcr.io/o/runner:1".into()),
            test: None,
            docs: None,
        };
        let text = format!("[gate]\nwalltime = \"hard\"\n\n{}", ci.runner_section());
        assert_eq!(Ci::parse(&text), Ok(ci));
        assert_eq!(Ci::parse("[gate]\nx = 1\n"), Ok(Ci::default()));
    }

    #[test]
    fn the_heavy_keys_are_read_and_leave_the_defaults() {
        let text = "[runner]\nheavy = [\"self-hosted\",\"x\"]\nimage = \"i:1\"\n";
        let ci = Ci::parse(text).unwrap();
        assert_eq!(ci.heavy, Some(vec!["self-hosted".into(), "x".into()]));
        assert_eq!(ci.heavy_trusted, None);
        assert_eq!(ci.image.as_deref(), Some("i:1"));
        assert!(!ci.is_default());
        assert_eq!(ci.runner_section(), text);
        assert_eq!(ci.runs_on_json(), "\"ubuntu-latest\"");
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
        assert!(Ci::parse("[runner]\nimage = [\"x\"]\n").is_err());
        assert!(Ci::parse("[runner]\nimage = \"\"\n").is_err());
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
