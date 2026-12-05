//! The `[gate]` section of `soothfast.toml`.
//!
//! `soothfast.toml` is shared with the site and spec engines, so this parser
//! skips every table it doesn't own.

use soothfast_site::toml::{TomlValue, logical_lines, parse_value};

use crate::cpu::CpuMask;

/// Repo-level gate settings. CLI flags override these.
#[derive(Default, Debug, PartialEq)]
pub struct GateConfig {
    pub codegen_units: Option<String>,
    /// Cargo features every `gate`, `measure` and `spec gen` build carries.
    pub features: Option<String>,
    /// The CPU features callgrind hides beyond AVX-512.
    pub cpu: Option<CpuMask>,
    /// `walltime = "advisory"`: a walltime overrun prints as SOFT and never
    /// fails the gate. Deterministic counters gate as usual.
    pub walltime_advisory: bool,
    /// Seconds one item's wall-time measurement may take, 0 for no limit.
    pub walltime_budget: Option<String>,
    /// Paths that can never change a bench binary, for the merge-base build
    /// decision and `pull_requests = "own"`.
    pub ignore: Vec<String>,
}

/// Parse the `[gate]` section of a `soothfast.toml`.
pub fn parse(text: &str) -> Result<GateConfig, String> {
    let mut cfg = GateConfig::default();
    let mut in_gate = false;

    for (lineno, line) in logical_lines(text) {
        let line = line.as_str();
        if let Some(inner) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            in_gate = inner.trim() == "gate";
            continue;
        }
        if !in_gate {
            continue;
        }

        let Some((key, value)) = line.split_once('=') else {
            return Err(format!("line {lineno}: expected `key = value`"));
        };
        let value = parse_value(value.trim()).map_err(|e| format!("line {lineno}: {e}"))?;
        set(&mut cfg, key.trim(), value).map_err(|e| format!("line {lineno}: {e}"))?;
    }
    Ok(cfg)
}

fn set(cfg: &mut GateConfig, key: &str, value: TomlValue) -> Result<(), String> {
    match (key, value) {
        ("codegen-units", TomlValue::Int(n)) => cfg.codegen_units = Some(n.to_string()),
        ("codegen-units", TomlValue::Str(s)) => cfg.codegen_units = Some(s),
        ("features", TomlValue::Str(s)) => cfg.features = Some(s),
        ("cpu", value) => cfg.cpu = Some(cpu_mask(value)?),
        ("walltime", TomlValue::Str(s)) if s == "hard" || s == "advisory" => {
            cfg.walltime_advisory = s == "advisory"
        }
        ("walltime", _) => return Err("`walltime` under [gate] is \"hard\" or \"advisory\"".into()),
        ("walltime-budget", TomlValue::Int(n)) if n >= 0 => {
            cfg.walltime_budget = Some(n.to_string())
        }
        ("walltime-budget", _) => {
            return Err("`walltime-budget` under [gate] is a number of seconds, 0 for none".into());
        }
        ("ignore", TomlValue::StrArray(v)) => {
            check_ignore(&v)?;
            cfg.ignore = v
        }
        (k, _) => return Err(format!("unknown or mistyped `{k}` under [gate]")),
    }
    Ok(())
}

/// Each `ignore` entry is a workspace-relative path glob that names specific paths.
pub(super) fn check_ignore(list: &[String]) -> Result<(), String> {
    for entry in list {
        if entry.is_empty() || entry.starts_with('/') || entry.contains('\\') {
            return Err(format!(
                "`ignore` entry \"{entry}\" is not a path glob relative to the workspace root"
            ));
        }
        if entry.chars().all(|c| c == '*' || c == '/') {
            return Err(format!(
                "`ignore` entry \"{entry}\" matches every file; the list must name specific paths"
            ));
        }
    }
    Ok(())
}

/// `cpu` is `"default"`, `"portable"`, or a list of feature names.
pub(super) fn cpu_mask(value: TomlValue) -> Result<CpuMask, String> {
    match value {
        TomlValue::Str(s) if s == "default" || s == "portable" => CpuMask::parse(&s),
        TomlValue::StrArray(names) => CpuMask::hide(names),
        _ => Err("`cpu` is \"default\", \"portable\" or a list of feature names".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_codegen_units() {
        let cfg = parse("[gate]\ncodegen-units = 4\n").unwrap();
        assert_eq!(cfg.codegen_units.as_deref(), Some("4"));
    }

    #[test]
    fn reads_inherit() {
        let cfg = parse("[gate]\ncodegen-units = \"inherit\"\n").unwrap();
        assert_eq!(cfg.codegen_units.as_deref(), Some("inherit"));
    }

    #[test]
    fn reads_features() {
        let cfg = parse("[gate]\nfeatures = \"bench-gate\"\n").unwrap();
        assert_eq!(cfg.features.as_deref(), Some("bench-gate"));
    }

    #[test]
    fn a_non_string_features_is_an_error() {
        assert!(parse("[gate]\nfeatures = 3\n").is_err());
    }

    #[test]
    fn skips_tables_it_does_not_own() {
        let text = "[site]\nname = \"x\"\n\n[gate]\ncodegen-units = 2\n\n[[sdk]]\nspec = \"y\"\n";
        assert_eq!(parse(text).unwrap().codegen_units.as_deref(), Some("2"));
    }

    #[test]
    fn absent_section_is_default() {
        assert_eq!(
            parse("[site]\nname = \"x\"\n").unwrap(),
            GateConfig::default()
        );
    }

    #[test]
    fn reads_walltime_mode() {
        let advisory = |text| parse(text).unwrap().walltime_advisory;
        assert!(advisory("[gate]\nwalltime = \"advisory\"\n"));
        assert!(!advisory("[gate]\nwalltime = \"hard\"\n"));
        assert!(!GateConfig::default().walltime_advisory);
    }

    #[test]
    fn an_unknown_walltime_mode_is_an_error() {
        assert!(parse("[gate]\nwalltime = \"soft\"\n").is_err());
        assert!(parse("[gate]\nwalltime = true\n").is_err());
    }

    #[test]
    fn reads_the_walltime_budget() {
        let budget = |v: &str| parse(&format!("[gate]\nwalltime-budget = {v}\n"));
        assert_eq!(budget("60").unwrap().walltime_budget.as_deref(), Some("60"));
        assert_eq!(budget("0").unwrap().walltime_budget.as_deref(), Some("0"));
        assert!(budget("-1").is_err());
        assert!(budget("\"30\"").is_err());
        assert_eq!(GateConfig::default().walltime_budget, None);
    }

    #[test]
    fn reads_the_three_forms_of_cpu() {
        let cpu = |v: &str| parse(&format!("[gate]\ncpu = {v}\n")).unwrap().cpu;
        assert_eq!(cpu("\"default\""), Some(CpuMask::Default));
        assert_eq!(cpu("\"portable\""), Some(CpuMask::Portable));
        assert_eq!(
            cpu("[\"AVX2\", \"ERMS\"]"),
            Some(CpuMask::Hide(vec!["AVX2".into(), "ERMS".into()]))
        );
        assert_eq!(cpu("[]"), Some(CpuMask::Default));
        assert_eq!(GateConfig::default().cpu, None);
    }

    #[test]
    fn an_invalid_cpu_is_an_error() {
        for bad in ["3", "\"fast\"", "[\"AVX2;\"]", "[\"AVX512F\"]", "[3]"] {
            assert!(parse(&format!("[gate]\ncpu = {bad}\n")).is_err(), "{bad}");
        }
    }

    #[test]
    fn reads_ignore() {
        let cfg = parse("[gate]\nignore = [\"v1/**\", \"Makefile\"]\n").unwrap();
        assert_eq!(cfg.ignore, ["v1/**", "Makefile"]);
        assert!(GateConfig::default().ignore.is_empty());
    }

    #[test]
    fn a_malformed_ignore_is_an_error() {
        for bad in ["\"v1/**\"", "[\"\"]", "[\"/abs\"]", "[\"a\\\\b\"]", "[3]"] {
            assert!(
                parse(&format!("[gate]\nignore = {bad}\n")).is_err(),
                "{bad}"
            );
        }
    }

    #[test]
    fn an_ignore_entry_matching_everything_is_an_error() {
        for bad in ["**", "*", "**/*"] {
            let e = parse(&format!("[gate]\nignore = [\"v1/**\", \"{bad}\"]\n")).unwrap_err();
            assert!(e.contains("specific paths"), "{bad}: {e}");
        }
    }

    #[test]
    fn unknown_key_is_an_error() {
        assert!(parse("[gate]\nnope = 1\n").is_err());
    }
}
