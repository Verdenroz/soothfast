//! The `[package.NAME]` and `[package.NAME.GROUP]` tables of `soothfast.toml`.
//!
//! A package table holds defaults for one workspace package. A group table
//! overrides them for the commands of that group. The set of package names
//! is whatever the file lists; nothing checks them against the workspace.

use std::collections::BTreeMap;

use soothfast_site::toml::{TomlValue, logical_lines, parse_value};

use crate::cpu::CpuMask;

/// The command groups a package's defaults can differ across.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Group {
    /// `gate`, `measure`, `baseline`, `prebuild`, `trend append`, `buildcost`.
    Gate,
    /// `docs *`, `coverage`, `report`, `mcp`.
    Docs,
    /// `spec *` and `sdk *`.
    Spec,
    /// `test`.
    Test,
}

impl std::fmt::Display for Group {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Group::Gate => "gate",
            Group::Docs => "docs",
            Group::Spec => "spec",
            Group::Test => "test",
        })
    }
}

impl Group {
    fn parse(name: &str) -> Option<Group> {
        match name {
            "gate" => Some(Group::Gate),
            "docs" => Some(Group::Docs),
            "spec" => Some(Group::Spec),
            "test" => Some(Group::Test),
            _ => None,
        }
    }

    /// Whether the group's commands have a flag for `key`.
    fn takes(self, key: &str) -> bool {
        match key {
            "features" => true,
            "cpu" => self == Group::Gate,
            "target" => self != Group::Test,
            "baseline" => matches!(self, Group::Gate | Group::Docs),
            "pull_requests" | "ignore" => self == Group::Gate,
            "paths" | "coverage" => self == Group::Docs,
            _ => key.starts_with("coverage_min.") && self == Group::Docs,
        }
    }
}

/// Which pull-request changes make the gate build and measure a package.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PullRequests {
    /// A change to the package or anything in its dependency closure.
    Closure,
    /// A change to the package's own files or to a build-wide file.
    Own,
}

/// Defaults for what a command's flags would set. `None` leaves the flag's
/// own default in force.
#[derive(Clone, Default, Debug, PartialEq, Eq)]
pub struct Settings {
    /// Cargo features, in the form `--features` takes.
    pub features: Option<String>,
    /// The bench target a command builds and runs, as `--bench` takes it. Only
    /// a group table sets it, and `test` has none.
    pub target: Option<String>,
    /// The CPU features callgrind hides, as `--cpu` takes them.
    pub cpu: Option<CpuMask>,
    /// The baseline a command compares against or saves to.
    pub baseline: Option<String>,
    /// Which pull-request changes gate the package. Only the `gate` group
    /// sets it, and only `plan` reads it, through [`PackageTable::pull_requests`].
    pub pull_requests: Option<PullRequests>,
    /// Paths that never change the package's bench binary, added to
    /// `[gate] ignore`. Only the `gate` group sets it.
    pub ignore: Option<Vec<String>>,
    /// The PATHS `docs` commands scan when none are given, in place of
    /// `[docs] paths`.
    pub paths: Option<Vec<String>>,
    /// The minimum percent `coverage docs` requires, as `--min` takes it.
    pub coverage: Option<u32>,
    /// The minimum percent of each other coverage dimension, by name.
    pub minimums: BTreeMap<String, u32>,
}

impl Settings {
    fn set_minimum(&mut self, dimension: String, n: u32) {
        if dimension == "documented" {
            self.coverage = Some(n);
        } else {
            self.minimums.insert(dimension, n);
        }
    }

    /// Whether any coverage dimension has a minimum.
    pub fn holds_minimum(&self) -> bool {
        self.coverage.is_some() || !self.minimums.is_empty()
    }

    /// The minimum percent `dimension` must reach, where one is set.
    pub fn minimum(&self, dimension: &str) -> Option<u32> {
        match dimension {
            "documented" => self.coverage,
            _ => self.minimums.get(dimension).copied(),
        }
    }

    /// The first key whose value differs from `other`'s, by the name its
    /// table gives it.
    pub fn differing_key(&self, other: &Settings) -> Option<&'static str> {
        let Settings {
            features,
            target,
            cpu,
            baseline,
            pull_requests,
            ignore,
            paths,
            coverage,
            minimums,
        } = self;
        let keys = [
            ("features", *features != other.features),
            ("target", *target != other.target),
            ("cpu", *cpu != other.cpu),
            ("baseline", *baseline != other.baseline),
            ("pull_requests", *pull_requests != other.pull_requests),
            ("ignore", *ignore != other.ignore),
            ("paths", *paths != other.paths),
            ("coverage", *coverage != other.coverage),
            ("coverage_min", *minimums != other.minimums),
        ];
        keys.into_iter()
            .find(|(_, differs)| *differs)
            .map(|(k, _)| k)
    }

    /// These settings, with `lower` supplying every key they leave unset.
    pub fn or(self, lower: Settings) -> Settings {
        Settings {
            features: self.features.or(lower.features),
            target: self.target.or(lower.target),
            cpu: self.cpu.or(lower.cpu),
            baseline: self.baseline.or(lower.baseline),
            pull_requests: self.pull_requests.or(lower.pull_requests),
            ignore: self.ignore.or(lower.ignore),
            paths: self.paths.or(lower.paths),
            coverage: self.coverage.or(lower.coverage),
            minimums: lower.minimums.into_iter().chain(self.minimums).collect(),
        }
    }
}

/// One package's table and its group overrides.
#[derive(Default, Debug, PartialEq, Eq)]
pub struct PackageTable {
    pub base: Settings,
    pub groups: BTreeMap<Group, Settings>,
}

impl PackageTable {
    /// The group's overrides over the package's own defaults. The pull-request
    /// scope and the ignore list are not flag defaults, so commands never see
    /// them.
    pub fn settings(&self, group: Group) -> Settings {
        Settings {
            pull_requests: None,
            ignore: None,
            ..self
                .groups
                .get(&group)
                .cloned()
                .unwrap_or_default()
                .or(self.base.clone())
        }
    }

    /// The package's own `[package.NAME.gate] ignore` entries.
    pub fn gate_ignore(&self) -> &[String] {
        self.groups
            .get(&Group::Gate)
            .and_then(|gate| gate.ignore.as_deref())
            .unwrap_or_default()
    }

    /// Which pull-request changes gate the package.
    pub fn pull_requests(&self) -> PullRequests {
        self.groups
            .get(&Group::Gate)
            .and_then(|gate| gate.pull_requests)
            .unwrap_or(PullRequests::Closure)
    }
}

/// Where a line sits: the package and group of the table it is under.
struct Open {
    name: String,
    group: Option<Group>,
    header: String,
}

/// Parse the package tables of a `soothfast.toml`, keyed by package name.
pub fn parse(text: &str) -> Result<BTreeMap<String, PackageTable>, String> {
    let mut packages: BTreeMap<String, PackageTable> = BTreeMap::new();
    let mut open: Option<Open> = None;
    let mut documented: BTreeMap<String, (usize, u32)> = BTreeMap::new();

    for (lineno, line) in logical_lines(text) {
        let line = line.as_str();
        if let Some(inner) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            open = open_table(&mut packages, inner.trim())
                .map_err(|e| format!("line {lineno}: {e}"))?;
            continue;
        }
        let Some(open) = &open else { continue };

        let Some((key, value)) = line.split_once('=') else {
            return Err(format!("line {lineno}: expected `key = value`"));
        };
        let value = parse_value(value.trim()).map_err(|e| format!("line {lineno}: {e}"))?;
        if let (Some(Group::Gate), "ignore", TomlValue::StrArray(list)) =
            (open.group, key.trim(), &value)
        {
            super::gate::check_ignore(list).map_err(|e| format!("line {lineno}: {e}"))?;
        }
        if let Some((dimension, n)) = super::docs::coverage_min(key.trim(), &value)
            && dimension == "documented"
        {
            let mut seen = documented.get(&open.header).copied();
            super::docs::claim_documented(&mut seen, lineno, n)?;
            documented.extend(seen.map(|s| (open.header.clone(), s)));
        }
        let table = packages.entry(open.name.clone()).or_default();
        let settings = match open.group {
            Some(group) => table.groups.entry(group).or_default(),
            None => &mut table.base,
        };
        set(settings, open.group, key.trim(), value).map_err(|_| {
            format!(
                "line {lineno}: unknown or mistyped `{}` under [{}]",
                key.trim(),
                open.header
            )
        })?;
    }
    Ok(packages)
}

fn open_table(
    packages: &mut BTreeMap<String, PackageTable>,
    header: &str,
) -> Result<Option<Open>, String> {
    let Some(rest) = header.strip_prefix("package.") else {
        return Ok(None);
    };
    let bad = || {
        format!(
            "unknown table [{header}]; expected [package.NAME] or [package.NAME.gate|docs|spec|test]"
        )
    };
    let (name, group) = match rest.strip_prefix('"') {
        Some(quoted) => {
            let (name, after) = quoted.split_once('"').ok_or_else(bad)?;
            (name, after.strip_prefix('.'))
        }
        None => match rest.split_once('.') {
            Some((name, group)) => (name, Some(group)),
            None => (rest, None),
        },
    };
    if name.is_empty() || name.contains('"') {
        return Err(bad());
    }
    let group = group.map(|g| Group::parse(g).ok_or_else(bad)).transpose()?;
    let table = packages.entry(name.to_string()).or_default();
    let seen = match group {
        Some(g) => table.groups.contains_key(&g),
        None => table.base != Settings::default(),
    };
    if seen {
        return Err(format!("[{header}] appears twice"));
    }
    if let Some(g) = group {
        table.groups.insert(g, Settings::default());
    }
    Ok(Some(Open {
        name: name.to_string(),
        group,
        header: header.to_string(),
    }))
}

fn set(
    settings: &mut Settings,
    group: Option<Group>,
    key: &str,
    value: TomlValue,
) -> Result<(), ()> {
    if group.is_some_and(|g| !g.takes(key)) {
        return Err(());
    }
    if let Some((dimension, n)) = super::docs::coverage_min(key, &value).filter(|_| group.is_some())
    {
        settings.set_minimum(dimension, n);
        return Ok(());
    }
    match (key, value) {
        ("features", TomlValue::Str(s)) => settings.features = Some(s),
        ("target", TomlValue::Str(s)) if group.is_some() => settings.target = Some(s),
        ("cpu", value) => settings.cpu = Some(super::gate::cpu_mask(value).map_err(|_| ())?),
        ("baseline", TomlValue::Str(s)) => settings.baseline = Some(s),
        ("pull_requests", TomlValue::Str(s)) if group.is_some() => {
            settings.pull_requests = Some(match s.as_str() {
                "closure" => PullRequests::Closure,
                "own" => PullRequests::Own,
                _ => return Err(()),
            })
        }
        ("ignore", TomlValue::StrArray(v)) if group.is_some() => settings.ignore = Some(v),
        ("paths", TomlValue::StrArray(v)) => settings.paths = Some(v),
        _ => return Err(()),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_a_package_and_its_groups() {
        let text = "[package.core]\nfeatures = \"a\"\nbaseline = \"main\"\n\n[package.core.gate]\nfeatures = \"bench\"\n\n[package.core.docs]\npaths = [\"book/**\"]\n";
        let core = &parse(text).unwrap()["core"];
        assert_eq!(core.base.features.as_deref(), Some("a"));
        assert_eq!(core.groups[&Group::Gate].features.as_deref(), Some("bench"));
        assert_eq!(
            core.groups[&Group::Docs].paths,
            Some(vec!["book/**".into()])
        );
    }

    #[test]
    fn a_group_overrides_the_package_key_by_key() {
        let text = "[package.core]\nfeatures = \"a\"\nbaseline = \"b\"\n\n[package.core.gate]\nfeatures = \"bench\"\ntarget = \"t\"\n";
        let core = &parse(text).unwrap()["core"];
        let gate = core.settings(Group::Gate);
        assert_eq!(gate.features.as_deref(), Some("bench"));
        assert_eq!(gate.baseline.as_deref(), Some("b"));
        assert_eq!(gate.target.as_deref(), Some("t"));
        assert_eq!(core.settings(Group::Docs).target, None);
        assert_eq!(core.settings(Group::Docs).features.as_deref(), Some("a"));
    }

    #[test]
    fn any_package_name_is_accepted_quoted_or_bare() {
        let text =
            "[package.my-crate]\nfeatures = \"a\"\n\n[package.\"b.c\".test]\nfeatures = \"b\"\n";
        let packages = parse(text).unwrap();
        assert!(packages.contains_key("my-crate") && packages.contains_key("b.c"));
    }

    #[test]
    fn other_tables_are_skipped() {
        let text = "[gate]\nfeatures = \"x\"\n\n[docs]\npackage = \"a\"\n\n[test.packages.a]\nfiles = [\"x\"]\n\n[[spec]]\npath = \"y\"\n";
        assert!(parse(text).unwrap().is_empty());
    }

    #[test]
    fn a_mistyped_key_names_its_line_and_table() {
        let e = parse("[package.a]\nfeatures = 3\n").unwrap_err();
        assert_eq!(
            e,
            "line 2: unknown or mistyped `features` under [package.a]"
        );
    }

    #[test]
    fn a_key_the_group_has_no_flag_for_is_an_error() {
        assert!(parse("[package.a.spec]\nbaseline = \"b\"\n").is_err());
        assert!(parse("[package.a.gate]\npaths = [\"x\"]\n").is_err());
        assert!(parse("[package.a.test]\nbaseline = \"b\"\n").is_err());
    }

    #[test]
    fn target_belongs_to_a_group_table() {
        let e = parse("[package.a]\ntarget = \"t\"\n").unwrap_err();
        assert_eq!(e, "line 2: unknown or mistyped `target` under [package.a]");
    }

    #[test]
    fn the_test_group_has_no_target() {
        assert!(parse("[package.a.test]\ntarget = \"t\"\n").is_err());
        assert!(parse("[package.a.test]\nfeatures = \"f\"\n").is_ok());
    }

    #[test]
    fn coverage_is_a_percent_of_the_docs_group_only() {
        let docs = parse("[package.a.docs]\ncoverage = 85\n").unwrap();
        assert_eq!(docs["a"].groups[&Group::Docs].coverage, Some(85));
        assert!(parse("[package.a.gate]\ncoverage = 85\n").is_err());
        assert!(parse("[package.a]\ncoverage = 85\n").is_err());
        assert!(parse("[package.a.docs]\ncoverage = 101\n").is_err());
        assert!(parse("[package.a.docs]\ncoverage = \"85\"\n").is_err());
    }

    #[test]
    fn a_dimension_minimum_belongs_to_the_docs_group() {
        let tables = parse(
            "[package.a.docs]\ncoverage_min.documented = 80\ncoverage_min.measured_declared = 50\n",
        )
        .unwrap();
        let docs = tables["a"].settings(Group::Docs);
        assert_eq!(docs.minimum("documented"), Some(80));
        assert_eq!(docs.minimum("measured_declared"), Some(50));
        assert_eq!(docs.minimum("documented_strict"), None);
        assert!(parse("[package.a.gate]\ncoverage_min.documented = 80\n").is_err());
        assert!(parse("[package.a]\ncoverage_min.documented = 80\n").is_err());
        assert!(parse("[package.a.docs]\ncoverage_min.docs = 80\n").is_err());
    }

    #[test]
    fn coverage_and_the_documented_minimum_may_not_disagree() {
        let e =
            parse("[package.a.docs]\ncoverage = 90\ncoverage_min.documented = 80\n").unwrap_err();
        assert_eq!(
            e,
            "line 3: documented minimum 80 conflicts with 90 on line 2"
        );
        assert!(parse("[package.a.docs]\ncoverage = 90\ncoverage_min.documented = 90\n").is_ok());
    }

    #[test]
    fn cpu_is_a_package_key_and_a_gate_group_key() {
        let tables =
            parse("[package.a]\ncpu = \"portable\"\n\n[package.a.gate]\ncpu = [\"ERMS\"]\n")
                .unwrap();
        let gate = tables["a"].settings(Group::Gate);
        assert_eq!(gate.cpu, Some(CpuMask::Hide(vec!["ERMS".into()])));
        assert_eq!(
            tables["a"].settings(Group::Docs).cpu,
            Some(CpuMask::Portable)
        );
        assert!(parse("[package.a.docs]\ncpu = \"portable\"\n").is_err());
        assert!(parse("[package.a]\ncpu = \"nonsense words\"\n").is_err());
    }

    #[test]
    fn pull_requests_is_a_gate_group_key_commands_do_not_see() {
        let tables = parse("[package.a.gate]\npull_requests = \"own\"\n").unwrap();
        assert_eq!(tables["a"].pull_requests(), PullRequests::Own);
        assert_eq!(tables["a"].settings(Group::Gate), Settings::default());
        assert_eq!(
            parse("[package.b.gate]\nfeatures = \"x\"\n").unwrap()["b"].pull_requests(),
            PullRequests::Closure
        );
        assert!(parse("[package.a]\npull_requests = \"own\"\n").is_err());
        assert!(parse("[package.a.docs]\npull_requests = \"own\"\n").is_err());
        assert!(parse("[package.a.gate]\npull_requests = \"some\"\n").is_err());
    }

    #[test]
    fn ignore_is_a_gate_group_key_commands_do_not_see() {
        let tables = parse("[package.a.gate]\nignore = [\"v1/**\"]\n").unwrap();
        assert_eq!(tables["a"].gate_ignore(), ["v1/**"]);
        assert_eq!(tables["a"].settings(Group::Gate), Settings::default());
        assert!(
            parse("[package.b.gate]\nfeatures = \"x\"\n").unwrap()["b"]
                .gate_ignore()
                .is_empty()
        );
        assert!(parse("[package.a]\nignore = [\"x\"]\n").is_err());
        assert!(parse("[package.a.docs]\nignore = [\"x\"]\n").is_err());
        assert!(parse("[package.a.gate]\nignore = \"x\"\n").is_err());
    }

    #[test]
    fn a_bad_package_ignore_entry_is_an_error() {
        let e = parse("[package.a.gate]\nignore = [\"**\"]\n").unwrap_err();
        assert!(e.contains("specific paths"), "{e}");
        assert!(parse("[package.a.gate]\nignore = [\"\"]\n").is_err());
    }

    #[test]
    fn an_unknown_group_is_an_error() {
        let e = parse("[package.a.lint]\n").unwrap_err();
        assert!(e.contains("expected [package.NAME]"), "{e}");
    }

    #[test]
    fn a_table_written_twice_is_an_error() {
        assert!(parse("[package.a.gate]\n[package.a.gate]\n").is_err());
        assert!(parse("[package.a]\nfeatures = \"x\"\n[package.a]\n").is_err());
    }
}
