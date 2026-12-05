//! The root `soothfast.toml`, read once and resolved per section.
//!
//! The file is shared with the site and spec engines, so each section parser
//! skips every table it doesn't own.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

pub mod changelog;
pub mod ci;
pub mod docs;
pub mod gate;
pub mod package;

pub use package::{Group, Settings};

/// The bench target a package's gate builds unless its `gate` table names another.
pub const DEFAULT_TARGET: &str = "soothfast";

use crate::init::bot::Landing;
use crate::invoke::{self, CommonArgs};
use crate::test::config as test;

/// What a command read from `soothfast.toml` beyond the flags it filled.
#[derive(Default)]
pub struct Applied {
    pub gate: gate::GateConfig,
    pub settings: Settings,
}

/// Fill the flags `common` leaves unset from the defaults of its `-p`
/// package in `group`, and return what was read. Without a workspace there is
/// no file and nothing to fill.
pub fn apply(common: &mut CommonArgs, group: Group) -> Result<Applied, String> {
    let pkgs: Vec<String> = common.pkg.iter().cloned().collect();
    apply_to(common, group, &pkgs)
}

/// [`apply`] for a command that works on `pkgs` together.
pub fn apply_to(common: &mut CommonArgs, group: Group, pkgs: &[String]) -> Result<Applied, String> {
    let Ok(root) = invoke::workspace_root() else {
        common.settle_cpu()?;
        return Ok(Applied::default());
    };
    Config::load(&root)?.fill(common, group, pkgs)
}

/// [`apply_to`] for `pkgs` that may differ in `features` and `target`: the
/// flags take the value they share, and each package's own settings come back.
pub fn apply_shared(
    common: &mut CommonArgs,
    group: Group,
    pkgs: &[String],
) -> Result<Vec<(String, Settings)>, String> {
    let Ok(root) = invoke::workspace_root() else {
        common.settle_cpu()?;
        return Ok(Vec::new());
    };
    let config = Config::load(&root)?;
    let (shared, each) = config.resolve_shared(pkgs, group)?;
    config.fill_from(common, group, shared)?;
    Ok(each)
}

/// The defaults of `pkgs` in `group` from the project's `soothfast.toml`, for
/// a command that has no [`CommonArgs`] to fill.
pub fn defaults(pkgs: &[String], group: Group) -> Result<Settings, String> {
    Config::load(&invoke::project_root())?.resolve(pkgs, group)
}

/// [`defaults`] for a command that settles `features` per package, as
/// [`Config::resolve_shared`] does.
pub fn defaults_shared(pkgs: &[String], group: Group) -> Result<Settings, String> {
    Ok(Config::load(&invoke::project_root())?
        .resolve_shared(pkgs, group)?
        .0)
}

/// [`defaults`] of `pkgs` for the `coverage` commands.
pub fn coverage_defaults(pkgs: &[String]) -> Result<Settings, String> {
    Config::load(&invoke::project_root())?.resolve_coverage(pkgs)
}

/// What a measurement of `pkgs` hides beyond AVX-512, as a stamp records it:
/// the gate's mask for them, or the repo-wide one when they resolve
/// differently, and nothing where the harness has no mask to apply.
pub fn gate_cpu(pkgs: &[String]) -> Result<String, String> {
    let settings = defaults(pkgs, Group::Gate).or_else(|_| defaults(&[], Group::Gate))?;
    Ok(settings
        .cpu
        .filter(|_| crate::cpu::SUPPORTED)
        .map(|mask| mask.identity())
        .unwrap_or_default())
}

/// A root `soothfast.toml`'s text. Sections parse on demand, so a malformed
/// table only fails the commands that read it.
pub struct Config {
    path: PathBuf,
    text: String,
}

impl Config {
    /// Read `soothfast.toml` from a directory. An absent file reads as empty,
    /// so every section is its default.
    pub fn load(dir: &Path) -> Result<Self, String> {
        let path = dir.join("soothfast.toml");
        let text = match std::fs::read_to_string(&path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
            Err(e) => return Err(format!("cannot read {}: {e}", path.display())),
            Ok(text) => text,
        };
        Ok(Self { path, text })
    }

    /// Fill the flags `common` leaves unset from the defaults of `pkgs` in
    /// `group`. `target` fills `--bench`, the bench target the command builds.
    pub fn fill(
        &self,
        common: &mut CommonArgs,
        group: Group,
        pkgs: &[String],
    ) -> Result<Applied, String> {
        let settings = self.resolve(pkgs, group)?;
        self.fill_from(common, group, settings)
    }

    fn fill_from(
        &self,
        common: &mut CommonArgs,
        group: Group,
        settings: Settings,
    ) -> Result<Applied, String> {
        let gate = self.gate()?;
        if common.codegen_units.is_none() {
            common.codegen_units = gate.codegen_units.clone();
        }
        if common.walltime_budget.is_none() {
            common.walltime_budget = gate.walltime_budget.clone();
        }
        if common.features.is_none() {
            common.features = settings.features.clone();
        }
        if common.target.is_none() {
            common.target = settings.target.clone();
        }
        if group == Group::Gate && common.cpu.is_none() {
            common.cpu = settings.cpu.as_ref().map(ToString::to_string);
        }
        common.settle_cpu()?;
        Ok(Applied { gate, settings })
    }

    /// The `[gate]` section.
    pub fn gate(&self) -> Result<gate::GateConfig, String> {
        gate::parse(&self.text).map_err(|e| self.located(e))
    }

    /// The `[docs]` section.
    pub fn docs(&self) -> Result<docs::DocsConfig, String> {
        docs::parse(&self.text).map_err(|e| self.located(e))
    }

    /// The `[changelog]` and `[changelog.icons]` tables.
    pub fn changelog(&self) -> Result<changelog::ChangelogConfig, String> {
        changelog::parse(&self.text).map_err(|e| self.located(e))
    }

    /// What `[bot]` says about the bot's own landing pull requests.
    pub fn landing(&self) -> Result<Landing, String> {
        Landing::parse(&self.text).map_err(|e| self.located(e))
    }

    /// The bench target `pkg`'s gate builds: its `[package.NAME.gate] target`,
    /// else `soothfast`.
    pub fn bench_target(&self, pkg: &str) -> Result<String, String> {
        let settings = self.resolve(&[pkg.to_string()], Group::Gate)?;
        Ok(settings.target.unwrap_or_else(|| DEFAULT_TARGET.into()))
    }

    /// The names of the `[package.NAME]` tables, in name order.
    pub fn package_names(&self) -> Result<Vec<String>, String> {
        let tables = package::parse(&self.text).map_err(|e| self.located(e))?;
        Ok(tables.into_keys().collect())
    }

    /// The `[test]` section and its `[test.packages.NAME]` tables.
    pub fn test(&self) -> Result<test::TestConfig, String> {
        test::parse(&self.text).map_err(|e| self.located(e))
    }

    /// The `[ci] capture_paths` docs `ci capture` checks for a lone docs
    /// package.
    pub fn capture_paths(&self) -> Result<Vec<String>, String> {
        Ok(ci::parse(&self.text)
            .map_err(|e| self.located(e))?
            .capture_paths)
    }

    /// The `[ci] inputs` globs every lane's fingerprint also covers.
    pub fn ci_inputs(&self) -> Result<Vec<String>, String> {
        Ok(ci::parse(&self.text).map_err(|e| self.located(e))?.inputs)
    }

    /// The `[ci] site_run` shell `ci site` runs before it builds the site.
    pub fn site_run(&self) -> Result<Option<String>, String> {
        Ok(ci::parse(&self.text).map_err(|e| self.located(e))?.site_run)
    }

    /// The `[ci] group` kinds whose checks share a job.
    pub fn group(&self) -> Result<Vec<String>, String> {
        Ok(ci::parse(&self.text).map_err(|e| self.located(e))?.group)
    }

    /// Whether `[ci] pages = true` asks for the built site to be deployed.
    pub fn pages(&self) -> Result<bool, String> {
        Ok(ci::parse(&self.text).map_err(|e| self.located(e))?.pages)
    }

    /// The `[ci] trend_url` the trend series is fetched from.
    pub fn trend_url(&self) -> Result<Option<String>, String> {
        Ok(ci::parse(&self.text)
            .map_err(|e| self.located(e))?
            .trend_url)
    }

    /// Whether `[ci] enforce` names `kind`, so its findings fail the run.
    pub fn enforces(&self, kind: &str) -> Result<bool, String> {
        let enforce = ci::parse(&self.text).map_err(|e| self.located(e))?.enforce;
        Ok(enforce.iter().any(|k| k == kind))
    }

    /// The `[ci]` table's `skip` list: the CI job kinds not to run.
    /// `[test] ci = false` adds `"test"` when the list doesn't name it.
    #[allow(dead_code, reason = "read by the CI job planner")]
    pub fn ci(&self) -> Result<Vec<String>, String> {
        let mut skip = ci::parse(&self.text).map_err(|e| self.located(e))?.skip;
        let test_off = self.test()?.ci == Some(false);
        if test_off && !skip.iter().any(|k| k == "test") {
            skip.push("test".into());
        }
        Ok(skip)
    }

    /// What the flags of `group`'s commands default to for `pkgs`: the
    /// package's group table, then its own table, then the repo-wide section.
    /// Packages the file doesn't list resolve to the repo-wide defaults. A
    /// set of packages that resolve differently has no single default.
    pub fn resolve(&self, pkgs: &[String], group: Group) -> Result<Settings, String> {
        let each = self.resolve_each(pkgs, group)?;
        let Some((first_name, first)) = each.first() else {
            return self.repo_wide(group);
        };
        if let Some((other, _)) = each.iter().find(|(_, s)| s != first) {
            return Err(self.located(format!(
                "packages {first_name} and {other} resolve different {group} defaults; run it once per package"
            )));
        }
        Ok(first.clone())
    }

    /// The packages whose `[package.NAME.gate] pull_requests` is `"own"`.
    pub fn own_on_pull_requests(&self) -> Result<BTreeSet<String>, String> {
        let tables = package::parse(&self.text).map_err(|e| self.located(e))?;
        Ok(tables
            .into_iter()
            .filter(|(_, t)| t.pull_requests() == package::PullRequests::Own)
            .map(|(name, _)| name)
            .collect())
    }

    /// The paths that never change `pkg`'s bench binary: `[gate] ignore` and
    /// the package's own `[package.NAME.gate] ignore`.
    pub fn gate_ignore(&self, pkg: &str) -> Result<Vec<String>, String> {
        let tables = package::parse(&self.text).map_err(|e| self.located(e))?;
        let own = tables
            .get(pkg)
            .map(package::PackageTable::gate_ignore)
            .unwrap_or_default();
        Ok(self
            .gate()?
            .ignore
            .into_iter()
            .chain(own.iter().cloned())
            .collect())
    }

    /// What each of `pkgs` resolves to in `group`, in the order given.
    pub fn resolve_each(
        &self,
        pkgs: &[String],
        group: Group,
    ) -> Result<Vec<(String, Settings)>, String> {
        let tables = package::parse(&self.text).map_err(|e| self.located(e))?;
        let repo_wide = self.repo_wide(group)?;
        Ok(pkgs
            .iter()
            .map(|p| {
                let own = tables.get(p).map(|t| t.settings(group)).unwrap_or_default();
                (p.clone(), own.or(repo_wide.clone()))
            })
            .collect())
    }

    /// [`Self::resolve`] for a command that settles `features` per package
    /// (see [`Self::resolve_each`]) and reads no coverage minimum: the
    /// packages must agree on every other key. `features` and `target` are
    /// the shared value, or none when they differ (only single-package
    /// `docs routes` reads `target`). The per-package settings come back
    /// beside it.
    pub fn resolve_shared(
        &self,
        pkgs: &[String],
        group: Group,
    ) -> Result<(Settings, Vec<(String, Settings)>), String> {
        let each = self.resolve_each(pkgs, group)?;
        let Some((first_name, first)) = each.first() else {
            return Ok((self.repo_wide(group)?, each));
        };
        let rest = |s: &Settings| Settings {
            features: None,
            target: None,
            coverage: None,
            minimums: Default::default(),
            ..s.clone()
        };
        for (other, settings) in &each {
            if let Some(key) = rest(first).differing_key(&rest(settings)) {
                return Err(self.located(format!(
                    "packages {first_name} and {other} resolve different {group} {key}; run it once per package"
                )));
            }
        }
        let features = each.iter().all(|(_, s)| s.features == first.features);
        let target = each.iter().all(|(_, s)| s.target == first.target);
        let shared = Settings {
            features: first.features.clone().filter(|_| features),
            target: first.target.clone().filter(|_| target),
            ..rest(first)
        };
        Ok((shared, each))
    }

    /// [`Self::resolve`] in the `docs` group, except that `features` falls
    /// back to what the gate resolves for `pkgs`: coverage counts what the
    /// gate compiles.
    pub fn resolve_coverage(&self, pkgs: &[String]) -> Result<Settings, String> {
        let settings = self.resolve(pkgs, Group::Docs)?;
        let features = match settings.features {
            Some(features) => Some(features),
            None => self.resolve(pkgs, Group::Gate)?.features,
        };
        Ok(Settings {
            features,
            ..settings
        })
    }

    fn repo_wide(&self, group: Group) -> Result<Settings, String> {
        Ok(match group {
            Group::Gate | Group::Spec => {
                let gate = self.gate()?;
                Settings {
                    features: gate.features,
                    cpu: gate.cpu,
                    ..Settings::default()
                }
            }
            Group::Docs => {
                let docs = self.docs()?;
                Settings {
                    paths: Some(docs.paths).filter(|p| !p.is_empty()),
                    coverage: docs.coverage,
                    minimums: docs.minimums,
                    ..Settings::default()
                }
            }
            Group::Test => Settings::default(),
        })
    }

    fn located(&self, e: String) -> String {
        format!("{}: {e}", self.path.display())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cpu::CpuMask;

    fn config(text: &str) -> Config {
        Config {
            path: PathBuf::from("soothfast.toml"),
            text: text.into(),
        }
    }

    #[test]
    fn an_absent_file_is_every_default() {
        let dir = crate::test::fixture::TempDir::new("config-absent");
        let cfg = Config::load(&dir).unwrap();
        assert_eq!(cfg.gate().unwrap(), gate::GateConfig::default());
        assert_eq!(cfg.docs().unwrap(), docs::DocsConfig::default());
        assert_eq!(cfg.test().unwrap(), test::TestConfig::default());
    }

    #[test]
    fn a_package_adds_its_ignore_entries_to_the_global_list() {
        let cfg =
            config("[gate]\nignore = [\"v1/**\"]\n\n[package.a.gate]\nignore = [\"docs/**\"]\n");
        assert_eq!(cfg.gate_ignore("a").unwrap(), ["v1/**", "docs/**"]);
        assert_eq!(cfg.gate_ignore("b").unwrap(), ["v1/**"]);
        assert!(config("").gate_ignore("a").unwrap().is_empty());
    }

    #[test]
    fn sections_parse_from_one_text() {
        let cfg = config("[gate]\nfeatures = \"a\"\n\n[docs]\npaths = [\"x\"]\n");
        assert_eq!(cfg.gate().unwrap().features.as_deref(), Some("a"));
        assert_eq!(cfg.docs().unwrap().paths, ["x"]);
    }

    #[test]
    fn a_malformed_section_only_fails_its_reader() {
        let cfg = config("[gate]\nfeatures = 3\n\n[docs]\npaths = [\"x\"]\n");
        assert!(cfg.docs().is_ok());
        let e = cfg.gate().unwrap_err();
        assert!(e.starts_with("soothfast.toml: line 2"), "{e}");
    }

    fn pkgs(names: &[&str]) -> Vec<String> {
        names.iter().map(|n| n.to_string()).collect()
    }

    #[test]
    fn ci_skip_alone_and_with_the_test_switch() {
        assert!(config("").ci().unwrap().is_empty());
        assert_eq!(config("[ci]\nskip = [\"sdk\"]\n").ci().unwrap(), ["sdk"]);
        assert_eq!(config("[test]\nci = false\n").ci().unwrap(), ["test"]);
        let both = config("[test]\nci = false\n\n[ci]\nskip = [\"test\", \"sdk\"]\n");
        assert_eq!(both.ci().unwrap(), ["test", "sdk"]);
        assert!(config("[test]\nci = true\n").ci().unwrap().is_empty());
    }

    const TEXT: &str = "[gate]\nfeatures = \"repo\"\n\n[package.core]\nfeatures = \"all\"\n\n[package.core.gate]\nfeatures = \"bench\"\ntarget = \"t\"\n\n[package.core.docs]\nbaseline = \"main\"\n\n[package.other]\nfeatures = \"x\"\n";

    #[test]
    fn enforce_names_a_kind_and_skips_nothing() {
        assert_eq!(config("").enforces("spec"), Ok(false));
        let cfg = config("[ci]\nenforce = [\"spec\"]\n");
        assert_eq!(cfg.enforces("spec"), Ok(true));
        assert!(cfg.ci().unwrap().is_empty(), "enforce skips nothing");
    }

    #[test]
    fn precedence_is_group_then_package_then_repo_wide() {
        let cfg = config(TEXT);
        let gate = cfg.resolve(&pkgs(&["core"]), Group::Gate).unwrap();
        assert_eq!(gate.features.as_deref(), Some("bench"));
        assert_eq!(gate.target.as_deref(), Some("t"));
        let docs = cfg.resolve(&pkgs(&["core"]), Group::Docs).unwrap();
        assert_eq!(docs.features.as_deref(), Some("all"));
        assert_eq!(docs.baseline.as_deref(), Some("main"));
        let spec = cfg.resolve(&pkgs(&["unlisted"]), Group::Spec).unwrap();
        assert_eq!(spec.features.as_deref(), Some("repo"));
    }

    #[test]
    fn coverage_falls_back_to_the_gate_features_after_the_package_ones() {
        let cfg = config("[gate]\nfeatures = \"repo\"\n\n[package.core]\nfeatures = \"all\"\n");
        let features = |p: &[&str]| cfg.resolve_coverage(&pkgs(p)).unwrap().features;
        assert_eq!(features(&["core"]).as_deref(), Some("all"));
        assert_eq!(features(&["unlisted"]).as_deref(), Some("repo"));
        assert_eq!(features(&[]).as_deref(), Some("repo"));
        let per_package =
            config("[gate]\nfeatures = \"repo\"\n\n[package.core.gate]\nfeatures = \"bench\"\n");
        let core = per_package.resolve_coverage(&pkgs(&["core"])).unwrap();
        assert_eq!(core.features.as_deref(), Some("bench"));
        let docs = cfg.resolve(&pkgs(&["unlisted"]), Group::Docs).unwrap();
        assert_eq!(docs.features, None);
    }

    #[test]
    fn cpu_resolves_group_then_package_then_repo_wide() {
        let text = "[gate]\ncpu = \"portable\"\n\n[package.a]\ncpu = [\"AVX2\"]\n\n[package.b]\ncpu = [\"AVX2\"]\n\n[package.b.gate]\ncpu = \"default\"\n";
        let cfg = config(text);
        let cpu = |p: &str| cfg.resolve(&pkgs(&[p]), Group::Gate).unwrap().cpu;
        assert_eq!(cpu("unlisted"), Some(CpuMask::Portable));
        assert_eq!(cpu("a"), Some(CpuMask::Hide(vec!["AVX2".into()])));
        assert_eq!(cpu("b"), Some(CpuMask::Default));
    }

    #[test]
    fn a_flag_beats_every_configured_cpu() {
        let cfg = config("[gate]\ncpu = \"portable\"\n");
        let mut flagged = CommonArgs {
            cpu: Some("AVX2".into()),
            ..CommonArgs::default()
        };
        cfg.fill(&mut flagged, Group::Gate, &[]).unwrap();
        assert_eq!(flagged.cpu.as_deref(), Some("AVX2"));
        let mut bare = CommonArgs::default();
        cfg.fill(&mut bare, Group::Gate, &[]).unwrap();
        assert_eq!(bare.cpu.as_deref(), Some("portable"));
    }

    #[test]
    fn repo_wide_docs_paths_are_the_paths_default() {
        let cfg = config("[docs]\npaths = [\"book\"]\n");
        let docs = cfg.resolve(&[], Group::Docs).unwrap();
        assert_eq!(docs.paths, Some(vec!["book".into()]));
    }

    #[test]
    fn an_empty_docs_paths_leaves_the_scope_to_the_command() {
        let docs = config("[docs]\npaths = []\n")
            .resolve(&[], Group::Docs)
            .unwrap();
        assert_eq!(docs.paths, None);
    }

    #[test]
    fn coverage_resolves_group_then_repo_wide_for_docs_only() {
        let text = "[docs]\ncoverage = 70\n\n[package.core.docs]\ncoverage = 90\n";
        let cfg = config(text);
        let docs = |p: &[&str]| cfg.resolve(&pkgs(p), Group::Docs).unwrap().coverage;
        assert_eq!(docs(&["core"]), Some(90));
        assert_eq!(docs(&["other"]), Some(70));
        assert_eq!(docs(&[]), Some(70));
        assert_eq!(
            cfg.resolve(&pkgs(&["core"]), Group::Gate).unwrap().coverage,
            None
        );
        assert_eq!(config("").resolve(&[], Group::Docs).unwrap().coverage, None);
    }

    #[test]
    fn dimension_minimums_merge_key_by_key_over_the_repo_wide_ones() {
        let text = "[docs]\ncoverage = 70\ncoverage_min.measured_declared = 10\ncoverage_min.documented_strict = 20\n\n[package.core.docs]\ncoverage_min.documented = 90\ncoverage_min.documented_strict = 30\n";
        let cfg = config(text);
        let core = cfg.resolve(&pkgs(&["core"]), Group::Docs).unwrap();
        let other = cfg.resolve(&pkgs(&["other"]), Group::Docs).unwrap();
        let got = |s: &Settings| {
            ["documented", "documented_strict", "measured_declared"].map(|d| s.minimum(d))
        };
        assert_eq!(got(&core), [Some(90), Some(30), Some(10)]);
        assert_eq!(got(&other), [Some(70), Some(20), Some(10)]);
    }

    #[test]
    fn packages_that_resolve_differently_have_no_default() {
        let e = config(TEXT)
            .resolve(&pkgs(&["core", "other"]), Group::Docs)
            .unwrap_err();
        assert!(e.contains("core and other") && e.contains("docs"), "{e}");
        let same = config(TEXT).resolve(&pkgs(&["core", "core"]), Group::Docs);
        assert!(same.is_ok());
    }

    #[test]
    fn packages_with_differing_docs_tables_each_resolve_their_own() {
        let text =
            "[package.full.docs]\nfeatures = \"full\"\n\n[package.small]\nfeatures = \"x\"\n";
        let cfg = config(text);
        let each = cfg
            .resolve_each(&pkgs(&["full", "small", "bare"]), Group::Docs)
            .unwrap();
        let features: Vec<_> = each.iter().map(|(_, s)| s.features.as_deref()).collect();
        assert_eq!(features, [Some("full"), Some("x"), None]);
        let (shared, _) = cfg
            .resolve_shared(&pkgs(&["full", "small"]), Group::Docs)
            .unwrap();
        assert_eq!(shared.features, None);
    }

    #[test]
    fn shared_resolution_lets_targets_differ_and_shares_an_agreed_one() {
        let text =
            "[package.a.docs]\ntarget = \"a-routes\"\n\n[package.b.docs]\ntarget = \"b-routes\"\n";
        let (shared, _) = config(text)
            .resolve_shared(&pkgs(&["a", "b"]), Group::Docs)
            .unwrap();
        assert_eq!(shared.target, None);
        let (one, _) = config(text)
            .resolve_shared(&pkgs(&["a"]), Group::Docs)
            .unwrap();
        assert_eq!(one.target.as_deref(), Some("a-routes"));
    }

    #[test]
    fn shared_resolution_lets_coverage_minimums_differ_but_not_paths() {
        let text = "[package.a.docs]\ncoverage = 80\ncoverage_min.measured = 5\n\n[package.b.docs]\ncoverage = 90\n";
        let cfg = config(text);
        assert!(cfg.resolve_shared(&pkgs(&["a", "b"]), Group::Docs).is_ok());
        let paths = "[package.a.docs]\npaths = [\"x\"]\n";
        let e = config(paths)
            .resolve_shared(&pkgs(&["a", "b"]), Group::Docs)
            .unwrap_err();
        assert!(e.contains("paths"), "{e}");
    }

    #[test]
    fn shared_resolution_still_refuses_keys_that_cannot_differ() {
        let text = "[package.a.docs]\nbaseline = \"x\"\nfeatures = \"f\"\n\n[package.b.docs]\nfeatures = \"g\"\n";
        let e = config(text)
            .resolve_shared(&pkgs(&["a", "b"]), Group::Docs)
            .unwrap_err();
        assert!(e.contains("a and b") && e.contains("baseline"), "{e}");
        let (agree, _) =
            config("[package.a.docs]\nfeatures = \"f\"\n\n[package.b.docs]\nfeatures = \"f\"\n")
                .resolve_shared(&pkgs(&["a", "b"]), Group::Docs)
                .unwrap();
        assert_eq!(agree.features.as_deref(), Some("f"));
    }

    #[test]
    fn a_package_bench_target_defaults_to_soothfast() {
        let cfg = config("[package.api.gate]\ntarget = \"api-bench\"\n");
        assert_eq!(cfg.bench_target("api").unwrap(), "api-bench");
        assert_eq!(cfg.bench_target("core").unwrap(), "soothfast");
    }

    #[test]
    fn package_names_are_the_tables_in_name_order() {
        let cfg = config("[package.b.gate]\nfeatures = \"x\"\n\n[package.a]\nfeatures = \"y\"\n");
        assert_eq!(cfg.package_names().unwrap(), ["a", "b"]);
        assert!(
            config("[gate]\nfeatures = \"x\"\n")
                .package_names()
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn no_package_and_no_file_resolves_to_nothing() {
        let cfg = config("");
        let settings = cfg.resolve(&[], Group::Gate).unwrap();
        assert_eq!(settings, Settings::default());
    }

    const FLAGLESS: &str = "[package.core]\nfeatures = \"all\"\nbaseline = \"main\"\n\n[package.core.gate]\nfeatures = \"bench\"\ntarget = \"perf\"\n\n[package.core.spec]\ntarget = \"routes\"\n";

    fn core() -> CommonArgs {
        CommonArgs {
            pkg: Some("core".into()),
            ..CommonArgs::default()
        }
    }

    #[test]
    fn the_gate_group_fills_features_and_the_bench_target() {
        let mut common = core();
        let applied = config(FLAGLESS)
            .fill(&mut common, Group::Gate, &pkgs(&["core"]))
            .unwrap();
        assert_eq!(common.features.as_deref(), Some("bench"));
        assert_eq!(common.target.as_deref(), Some("perf"));
        assert_eq!(applied.settings.baseline.as_deref(), Some("main"));
    }

    #[test]
    fn a_flag_beats_every_table() {
        let mut common = CommonArgs {
            features: Some("cli".into()),
            target: Some("mine".into()),
            ..core()
        };
        config(FLAGLESS)
            .fill(&mut common, Group::Gate, &pkgs(&["core"]))
            .unwrap();
        assert_eq!(common.features.as_deref(), Some("cli"));
        assert_eq!(common.target.as_deref(), Some("mine"));
    }

    #[test]
    fn the_spec_group_fills_the_bench_target() {
        let mut common = core();
        let applied = config(FLAGLESS)
            .fill(&mut common, Group::Spec, &pkgs(&["core"]))
            .unwrap();
        assert_eq!(common.features.as_deref(), Some("all"));
        assert_eq!(common.target.as_deref(), Some("routes"));
        assert_eq!(applied.settings.target.as_deref(), Some("routes"));
    }

    #[test]
    fn the_docs_group_fills_features_and_leaves_an_unset_target() {
        let mut common = core();
        config(FLAGLESS)
            .fill(&mut common, Group::Docs, &pkgs(&["core"]))
            .unwrap();
        assert_eq!(common.features.as_deref(), Some("all"));
        assert_eq!(common.target, None);
    }
}
