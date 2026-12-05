//! Whether a pull request leaves a package's bench binary alone.

use std::collections::BTreeSet;
use std::path::Path;

use crate::benchexe;
use crate::config::Config;
use crate::glob;
use crate::invoke::{self, CommonArgs};
use crate::lanes::graph::Graph;
use crate::lanes::inputs::{Inputs, LOCK_FILE, Lane, Setup};
use crate::store::{self, configures_build, is_scratch};
use crate::test::config::TestConfig;
use crate::test::project::{Files, Pins, changed_since};
use crate::test::select::{Package, Scope, reach};

/// Whether `refname` leaves the bench binary of the package under gate
/// alone, so the merge-base would build the same one. Unknown counts as no.
/// Says which file forced a merge-base build when one does.
pub(crate) fn bench_inputs_unchanged(common: &CommonArgs, refname: &str) -> bool {
    let root = invoke::project_root();
    let verdict = match changed_since(&root, Some(refname)).ok().flatten() {
        Some(touched) => bench_inputs_untouched(common, &touched),
        None => Err("the changed files are unknown".into()),
    };
    if let Err(why) = &verdict {
        println!("bench inputs: merge-base build needed, {why}");
    }
    verdict.is_ok()
}

/// Whether none of the `touched` files can change the bench binary of the
/// package under gate, else the first one that can. Unknown counts as no.
pub(crate) fn bench_inputs_untouched(
    common: &CommonArgs,
    touched: &BTreeSet<String>,
) -> Result<(), String> {
    let read = || -> Option<Result<(), String>> {
        let package = common.pkg.as_deref()?;
        let root = invoke::project_root();
        let files = Files::read(&root).ok()?;
        let config = Config::load(&root).ok()?;
        let test = config.test().ok()?;
        let graph = Graph::read(&root)?;
        let pkgs = graph.packages().to_vec();
        // The fingerprint salt is not read here, only the lane's file reads.
        let setup = Setup {
            tool: "-".into(),
            rust_stable: "-".into(),
            runner: String::new(),
            shards: 1,
            pins: Pins::default(),
        };
        let inputs = Inputs::new(
            files.ids(),
            Some(graph),
            test.clone(),
            config.ci_inputs().ok()?,
            setup,
        )?;
        let lane = inputs.rust("rust:gate", package)?;
        let built = benchexe::stored_inputs(common);
        let basis = if built.is_some() {
            "listed or configuring per the HEAD build's dep-info"
        } else {
            "read by the lane, no dep-info of the HEAD build"
        };
        let workflows = calling_workflow().and_then(|caller| workflow_closure(&root, &caller));
        let ignore = config.gate_ignore(package).ok()?;
        let forcing = Reading {
            inputs: &inputs,
            lane: &lane,
            pkgs: &pkgs,
            test: &test,
            workflows: workflows.as_ref(),
            built: built.as_ref(),
            ignore: &ignore,
        }
        .forcing(touched);
        forcing.report();
        Some(
            forcing
                .file
                .map_or(Ok(()), |file| Err(format!("{file} is {basis}"))),
        )
    };
    read().unwrap_or_else(|| Err("the project cannot be read".into()))
}

/// What the gate knows about the build of the package under gate. `built` is
/// what the build of HEAD's binary read: a file it does not list cannot
/// change the binary unless it configures the build. Without it, `[test]
/// ignore` hides files a build may embed, so only unused workflows, scratch
/// and other packages' files pass. `workflows` holds what the calling
/// workflow runs. `ignore` is the adopter's list of paths that never reach
/// the binary.
struct Reading<'a> {
    inputs: &'a Inputs<'a>,
    lane: &'a Lane,
    pkgs: &'a [Package],
    test: &'a TestConfig,
    workflows: Option<&'a BTreeSet<String>>,
    built: Option<&'a store::Inputs>,
    ignore: &'a [String],
}

/// The touched files that can change the binary, and the ones `ignore` acted
/// on.
#[derive(Default)]
struct Forcing {
    file: Option<String>,
    skipped: Vec<String>,
    overridden: Vec<String>,
    kept: Vec<(String, &'static str)>,
}

impl Reading<'_> {
    fn forcing(&self, touched: &BTreeSet<String>) -> Forcing {
        let mut forcing = Forcing::default();
        for file in touched {
            let forces = self.forces(file);
            let forced = if !ignored(self.ignore, file, self.keeps(file).is_some()) {
                if let Some(reason) = self.keeps(file).filter(|_| self.matches(file)) {
                    forcing.kept.push((file.clone(), reason));
                }
                forces
            } else if self.built.is_some_and(|built| built.reads(file)) {
                forcing.overridden.push(file.clone());
                forces
            } else {
                if forces {
                    forcing.skipped.push(file.clone());
                }
                false
            };
            if forced && forcing.file.is_none() {
                forcing.file = Some(file.clone());
            }
        }
        forcing
    }

    fn matches(&self, file: &str) -> bool {
        self.ignore.iter().any(|g| glob::matches(g, file))
    }

    /// Why `file` stays a build input whatever `ignore` says.
    fn keeps(&self, file: &str) -> Option<&'static str> {
        if build_wide(file) {
            Some("a build-wide file")
        } else if configures_build(Path::new(file)) {
            Some("a file that configures the build")
        } else if self.inputs.declared(file) {
            Some("a [ci] input")
        } else if self.test.inputs.iter().any(|g| glob::matches(g, file)) {
            Some("a [test] input")
        } else if used_workflow(file, self.workflows) {
            Some("a workflow this run uses")
        } else {
            None
        }
    }

    fn forces(&self, file: &str) -> bool {
        !match self.built {
            Some(built) => {
                !build_wide(file)
                    && !self.inputs.declared(file)
                    && (!file.starts_with(".github/") || unused_workflow(file, self.workflows))
                    && (is_scratch(Path::new(file))
                        || !(configures_build(Path::new(file)) || built.reads(file)))
            }
            None => {
                !build_wide(file)
                    && !self.inputs.reads(self.lane, file)
                    && (unused_workflow(file, self.workflows)
                        || is_scratch(Path::new(file))
                        || matches!(reach(self.pkgs, self.test, file), Scope::Package(_)))
            }
        }
    }
}

impl Forcing {
    fn report(&self) {
        for (file, reason) in self.kept.iter().take(3) {
            println!("bench inputs: [gate] ignore does not apply to {file}, {reason}");
        }
        if self.kept.len() > 3 {
            println!(
                "bench inputs: [gate] ignore does not apply to {} more files",
                self.kept.len() - 3
            );
        }
        for file in &self.overridden {
            println!("bench inputs: [gate] ignore entry for {file} overridden, the build read it");
        }
        if !self.skipped.is_empty() {
            let shown = self.skipped.iter().take(3).map(|f| f.as_str());
            println!(
                "bench inputs: [gate] ignore skipped {} files: {}{}",
                self.skipped.len(),
                shown.collect::<Vec<_>>().join(", "),
                if self.skipped.len() > 3 { ", ..." } else { "" }
            );
        }
    }
}

/// Whether `file` is a workflow, composite action or other `.github/` file the
/// calling run uses.
pub(crate) fn used_workflow(file: &str, workflows: Option<&BTreeSet<String>>) -> bool {
    file.starts_with(".github/") && !unused_workflow(file, workflows)
}

/// Whether the `[gate] ignore` list covers `file`. Build-wide files, files
/// that configure the build and `exempt` ones (declared inputs, used
/// workflows) are never ignored.
pub(crate) fn ignored(ignore: &[String], file: &str, exempt: bool) -> bool {
    ignore.iter().any(|g| glob::matches(g, file))
        && !build_wide(file)
        && !configures_build(Path::new(file))
        && !exempt
}

/// Whether `file` is a workflow the calling run does not use. `workflows`
/// holds what the calling workflow runs, none when that is unknown.
pub(crate) fn unused_workflow(file: &str, workflows: Option<&BTreeSet<String>>) -> bool {
    file.starts_with(".github/")
        && !file.starts_with(".github/actions/")
        && workflows.is_some_and(|w| !w.contains(file))
}

/// Files that shape every build: the lock, the workspace manifest and
/// profiles, the toolchain and cargo config, and the gate's own settings.
pub(crate) fn build_wide(file: &str) -> bool {
    file == LOCK_FILE
        || [
            "Cargo.toml",
            "soothfast.toml",
            "rust-toolchain",
            "rust-toolchain.toml",
        ]
        .contains(&file)
        || file.starts_with(".cargo/")
}

/// The workflow file that called this run, as `GITHUB_WORKFLOW_REF` names it.
/// It sets the gate's inputs, features and soothfast version.
pub(crate) fn calling_workflow() -> Option<String> {
    workflow_path(&std::env::var("GITHUB_WORKFLOW_REF").ok()?)
}

/// The calling workflow and every local workflow it uses, transitively.
pub(crate) fn workflow_closure(root: &Path, caller: &str) -> Option<BTreeSet<String>> {
    let mut seen = BTreeSet::new();
    let mut queue = vec![caller.to_string()];
    while let Some(path) = queue.pop() {
        if !seen.insert(path.clone()) {
            continue;
        }
        let text = std::fs::read_to_string(root.join(&path)).ok()?;
        queue.extend(
            local_uses(&text)
                .into_iter()
                .filter(|used| used.ends_with(".yml") || used.ends_with(".yaml")),
        );
    }
    Some(seen)
}

/// The repository paths a workflow's `uses: ./...` lines name.
fn local_uses(text: &str) -> Vec<String> {
    text.lines()
        .filter_map(|line| {
            let line = line.trim_start().trim_start_matches("- ").trim_start();
            let value = line.strip_prefix("uses:")?.split('#').next()?;
            let path = value.trim().trim_matches(['\'', '"']).strip_prefix("./")?;
            Some(path.split('@').next()?.trim_end_matches('/').to_string())
        })
        .collect()
}

fn workflow_path(reference: &str) -> Option<String> {
    let (path, _) = reference.split_once('@')?;
    Some(path.splitn(3, '/').nth(2)?.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test::fixture::TempRepo;
    use serde_json::json;
    use std::collections::BTreeMap;

    const CALLER: &str = ".github/workflows/soothfast.yml";

    fn graph(root: &Path) -> Graph {
        let pkg = |name: &str, deps: &[&str]| {
            json!({
                "name": name,
                "manifest_path": format!("{}/{name}/Cargo.toml", root.display()),
                "dependencies": deps.iter().map(|d| json!({ "name": d })).collect::<Vec<_>>(),
            })
        };
        let meta =
            json!({ "packages": [pkg("app", &["lib"]), pkg("lib", &[]), pkg("other", &[])] });
        Graph::from_metadata(&meta, root).unwrap()
    }

    fn alone(tag: &str, touched: &[&str]) -> bool {
        check(tag, touched, ignoring(), None)
    }

    fn built(files: &[&str]) -> store::Inputs {
        store::testing::inputs(files)
    }

    fn check(tag: &str, touched: &[&str], test: TestConfig, built: Option<&store::Inputs>) -> bool {
        verdict(tag, touched, test, &[], built).file.is_none()
    }

    fn verdict(
        tag: &str,
        touched: &[&str],
        test: TestConfig,
        ignore: &[&str],
        built: Option<&store::Inputs>,
    ) -> Forcing {
        let repo = TempRepo::new(tag);
        for f in [
            "app/src/lib.rs",
            "app/benches/gate.rs",
            "app/probes.toml",
            "app/data/x.json",
            "app/assets/a.sql",
            "README.md",
            "lib/src/lib.rs",
            "other/src/lib.rs",
            "Cargo.lock",
            ".github/workflows/ci.yml",
            ".github/workflows/labeler.yml",
            ".github/workflows/build.yml",
            ".github/actions/setup/action.yml",
            ".github/dependabot.yml",
        ] {
            repo.write(f, "1");
        }
        repo.write(
            CALLER,
            "jobs:\n  gate:\n    uses: ./.github/workflows/build.yml\n",
        );
        let files: BTreeMap<String, String> = Files::read(&repo.root).unwrap().ids().clone();
        let pkgs = graph(&repo.root);
        let setup = Setup {
            tool: "t".into(),
            rust_stable: "1".into(),
            runner: "\"r\"".into(),
            shards: 1,
            pins: Pins::default(),
        };
        let inputs = Inputs::new(
            &files,
            Some(graph(&repo.root)),
            test.clone(),
            Vec::new(),
            setup,
        )
        .unwrap();
        let lane = inputs.rust("rust:app", "app").unwrap();
        let touched = touched.iter().map(|f| f.to_string()).collect();
        let ignore: Vec<String> = ignore.iter().map(|g| g.to_string()).collect();
        Reading {
            inputs: &inputs,
            lane: &lane,
            pkgs: pkgs.packages(),
            test: &test,
            workflows: workflow_closure(&repo.root, CALLER).as_ref(),
            built,
            ignore: &ignore,
        }
        .forcing(&touched)
    }

    #[test]
    fn the_first_file_that_forces_a_build_is_named() {
        let repo = TempRepo::new("gate-unchanged-forcing");
        repo.write("app/src/lib.rs", "1");
        let files = Files::read(&repo.root).unwrap().ids().clone();
        let setup = Setup {
            tool: "t".into(),
            rust_stable: "1".into(),
            runner: "\"r\"".into(),
            shards: 1,
            pins: Pins::default(),
        };
        let pkgs = graph(&repo.root);
        let inputs = Inputs::new(
            &files,
            Some(graph(&repo.root)),
            ignoring(),
            Vec::new(),
            setup,
        )
        .unwrap();
        let lane = inputs.rust("rust:app", "app").unwrap();
        let touched: BTreeSet<String> = ["README.md", "app/src/lib.rs", "z/last.rs"]
            .map(String::from)
            .into();
        let known = built(&["app/src/lib.rs", "z/last.rs"]);
        let forcing = Reading {
            inputs: &inputs,
            lane: &lane,
            pkgs: pkgs.packages(),
            test: &ignoring(),
            workflows: None,
            built: Some(&known),
            ignore: &[],
        }
        .forcing(&touched)
        .file;
        assert_eq!(forcing.as_deref(), Some("app/src/lib.rs"));
    }

    fn ignoring() -> TestConfig {
        TestConfig {
            ignore: vec![".github/**".into(), "*.md".into()],
            ..TestConfig::default()
        }
    }

    const LISTED: [&str; 4] = [
        "app/src/lib.rs",
        "app/benches/gate.rs",
        "lib/src/lib.rs",
        "app/assets",
    ];

    fn by_dep_info(tag: &str, touched: &[&str], listed: &[&str]) -> bool {
        let built = built(&[&LISTED[..], listed].concat());
        check(tag, touched, ignoring(), Some(&built))
    }

    #[test]
    fn a_package_file_no_build_read_leaves_the_binary_alone() {
        assert!(!alone("gate-unchanged-probes-blind", &["app/probes.toml"]));
        assert!(by_dep_info(
            "gate-unchanged-probes",
            &["app/probes.toml"],
            &[]
        ));
    }

    #[test]
    fn a_readme_leaves_the_binary_alone_once_the_build_is_known() {
        assert!(!alone("gate-unchanged-readme-blind", &["README.md"]));
        assert!(by_dep_info("gate-unchanged-readme", &["README.md"], &[]));
    }

    #[test]
    fn a_test_input_workflow_leaves_the_binary_alone() {
        let test = TestConfig {
            inputs: vec![".github/workflows/ci.yml".into()],
            ..ignoring()
        };
        let ci = [".github/workflows/ci.yml"];
        assert!(check("gate-unchanged-test-input", &ci, test.clone(), None));
        let known = built(&LISTED);
        assert!(check(
            "gate-unchanged-test-input-known",
            &ci,
            test,
            Some(&known)
        ));
    }

    #[test]
    fn an_embedded_data_file_still_counts() {
        assert!(!by_dep_info(
            "gate-unchanged-include",
            &["app/data/x.json"],
            &["app/data/x.json"]
        ));
    }

    #[test]
    fn a_file_under_a_build_script_watched_directory_still_counts() {
        assert!(!by_dep_info(
            "gate-unchanged-rerun",
            &["app/assets/a.sql"],
            &[]
        ));
    }

    #[test]
    fn a_listed_file_that_was_deleted_still_counts() {
        assert!(!by_dep_info(
            "gate-unchanged-listed-gone",
            &["app/src/gone.rs"],
            &["app/src/gone.rs"]
        ));
    }

    #[test]
    fn a_file_that_configures_the_build_counts_though_no_dep_info_lists_it() {
        for (n, file) in ["app/Cargo.toml", "app/build.rs", "app/.cargo/config.toml"]
            .into_iter()
            .enumerate()
        {
            assert!(
                !by_dep_info(&format!("gate-unchanged-config-{n}"), &[file], &[]),
                "{file}"
            );
        }
    }

    #[test]
    fn a_used_workflow_counts_though_no_dep_info_lists_it() {
        assert!(!by_dep_info("gate-unchanged-caller-known", &[CALLER], &[]));
    }

    #[test]
    fn a_workflow_only_diff_leaves_the_binary_alone() {
        assert!(alone(
            "gate-unchanged-workflow",
            &[".github/workflows/labeler.yml"]
        ));
    }

    #[test]
    fn a_file_of_a_package_outside_the_lane_leaves_it_alone() {
        assert!(alone("gate-unchanged-package", &["other/src/lib.rs"]));
    }

    #[test]
    fn a_file_the_lane_reads_does_not() {
        assert!(!alone("gate-unchanged-read-a", &["lib/src/lib.rs"]));
        assert!(!alone(
            "gate-unchanged-read-b",
            &[".github/workflows/x.yml", "app/src/lib.rs"]
        ));
    }

    #[test]
    fn an_ignored_file_outside_the_workflows_is_not_known_to_be_harmless() {
        assert!(!alone("gate-unchanged-ignored", &["README.md"]));
    }

    #[test]
    fn a_lock_change_does_not() {
        assert!(!alone("gate-unchanged-lock", &["Cargo.lock"]));
    }

    #[test]
    fn the_calling_workflow_and_what_it_uses_do_not() {
        assert!(!alone("gate-unchanged-caller", &[CALLER]));
        assert!(!alone(
            "gate-unchanged-reusable",
            &[".github/workflows/build.yml"]
        ));
    }

    #[test]
    fn a_composite_action_does_not() {
        assert!(!alone(
            "gate-unchanged-action",
            &[".github/actions/setup/action.yml"]
        ));
    }

    #[test]
    fn a_non_workflow_file_under_github_does() {
        assert!(alone(
            "gate-unchanged-dependabot",
            &[".github/dependabot.yml"]
        ));
    }

    #[test]
    fn a_bench_of_the_gated_package_does_not() {
        assert!(!alone("gate-unchanged-bench", &["app/benches/gate.rs"]));
    }

    #[test]
    fn a_deleted_file_of_a_lane_package_does_not() {
        assert!(!alone("gate-unchanged-deleted", &["lib/build.rs"]));
    }

    fn ignoring_paths(tag: &str, touched: &[&str], ignore: &[&str], listed: &[&str]) -> Forcing {
        let known = built(&[&LISTED[..], listed].concat());
        verdict(tag, touched, ignoring(), ignore, Some(&known))
    }

    fn blind(tag: &str, touched: &[&str], ignore: &[&str]) -> Forcing {
        verdict(tag, touched, ignoring(), ignore, None)
    }

    #[test]
    fn an_empty_ignore_list_changes_nothing() {
        let got = blind("gate-ignore-none", &["README.md"], &[]);
        assert_eq!(got.file.as_deref(), Some("README.md"));
        assert!(got.skipped.is_empty() && got.overridden.is_empty());
    }

    #[test]
    fn an_ignored_file_does_not_force_without_dep_info() {
        let got = blind("gate-ignore-blind", &["README.md"], &["README.md"]);
        assert_eq!(got.file, None);
        assert_eq!(got.skipped, ["README.md"]);
    }

    #[test]
    fn an_ignored_file_the_build_did_not_read_does_not_force() {
        let got = ignoring_paths(
            "gate-ignore-unread",
            &["app/probes.toml"],
            &["app/probes.toml"],
            &[],
        );
        assert_eq!(got.file, None);
        assert!(got.overridden.is_empty());
    }

    #[test]
    fn an_ignored_file_the_build_read_still_forces() {
        let got = ignoring_paths(
            "gate-ignore-read",
            &["app/data/x.json"],
            &["app/data/*"],
            &["app/data/x.json"],
        );
        assert_eq!(got.file.as_deref(), Some("app/data/x.json"));
        assert_eq!(got.overridden, ["app/data/x.json"]);
        assert!(got.skipped.is_empty());
    }

    #[test]
    fn an_ignore_entry_cannot_hide_a_build_wide_or_configuring_file() {
        for (n, file) in [
            "Cargo.lock",
            "soothfast.toml",
            ".cargo/config.toml",
            "app/build.rs",
        ]
        .into_iter()
        .enumerate()
        {
            let got = blind(
                &format!("gate-ignore-wide-{n}"),
                &[file],
                &["**/*.*", "Cargo.*", ".cargo/**", "app/**"],
            );
            assert_eq!(got.file.as_deref(), Some(file), "{file}");
        }
    }

    #[test]
    fn an_ignore_entry_cannot_hide_a_declared_input() {
        let test = TestConfig {
            inputs: vec!["app/data/*".into()],
            ..ignoring()
        };
        let repo = TempRepo::new("gate-ignore-declared");
        repo.write("app/data/x.json", "1");
        let files = Files::read(&repo.root).unwrap().ids().clone();
        let setup = Setup {
            tool: "t".into(),
            rust_stable: "1".into(),
            runner: "\"r\"".into(),
            shards: 1,
            pins: Pins::default(),
        };
        let inputs = Inputs::new(
            &files,
            Some(graph(&repo.root)),
            test,
            vec!["app/data/*".into()],
            setup,
        )
        .unwrap();
        assert!(inputs.declared("app/data/x.json"));
        assert!(!ignored(&["app/data/*".into()], "app/data/x.json", true));
    }

    #[test]
    fn an_ignore_entry_cannot_hide_a_used_workflow_or_action() {
        for (n, file) in [
            CALLER,
            ".github/workflows/build.yml",
            ".github/actions/setup/action.yml",
        ]
        .into_iter()
        .enumerate()
        {
            let got = blind(&format!("gate-ignore-used-{n}"), &[file], &[".github/**"]);
            assert_eq!(got.file.as_deref(), Some(file), "{file}");
        }
        let got = blind(
            "gate-ignore-unused",
            &[".github/workflows/labeler.yml"],
            &[".github/**"],
        );
        assert_eq!(got.file, None);
    }

    #[test]
    fn an_ignore_entry_cannot_hide_a_test_input() {
        let test = TestConfig {
            inputs: vec!["app/data/*".into()],
            ..ignoring()
        };
        let got = verdict(
            "gate-ignore-test-input",
            &["app/data/x.json"],
            test,
            &["app/data/*"],
            None,
        );
        assert_eq!(got.file.as_deref(), Some("app/data/x.json"));
        assert!(got.skipped.is_empty());
    }

    #[test]
    fn an_ignore_entry_that_an_exception_keeps_says_why() {
        let test = TestConfig {
            inputs: vec!["app/data/*".into()],
            ..ignoring()
        };
        let why = |tag: &str, file: &str, ignore: &str| {
            let got = verdict(tag, &[file], test.clone(), &[ignore], None);
            assert!(got.skipped.is_empty(), "{file}");
            got.kept
        };
        assert_eq!(
            why("gate-kept-wide", "Cargo.lock", "Cargo.*"),
            [("Cargo.lock".to_string(), "a build-wide file")]
        );
        assert_eq!(
            why("gate-kept-build", "app/build.rs", "app/*"),
            [(
                "app/build.rs".to_string(),
                "a file that configures the build"
            )]
        );
        assert_eq!(
            why("gate-kept-test", "app/data/x.json", "app/data/*"),
            [("app/data/x.json".to_string(), "a [test] input")]
        );
        assert_eq!(
            why("gate-kept-workflow", CALLER, ".github/**"),
            [(CALLER.to_string(), "a workflow this run uses")]
        );
        assert!(why("gate-kept-unmatched", "Cargo.lock", "v1/**").is_empty());
    }

    #[test]
    fn a_ci_input_that_an_entry_matches_is_kept_with_its_reason() {
        let repo = TempRepo::new("gate-kept-ci");
        repo.write("app/data/x.json", "1");
        let files = Files::read(&repo.root).unwrap().ids().clone();
        let setup = Setup {
            tool: "t".into(),
            rust_stable: "1".into(),
            runner: "\"r\"".into(),
            shards: 1,
            pins: Pins::default(),
        };
        let inputs = Inputs::new(
            &files,
            Some(graph(&repo.root)),
            ignoring(),
            vec!["app/data/*".into()],
            setup,
        )
        .unwrap();
        let lane = inputs.rust("rust:app", "app").unwrap();
        let ignore = ["app/data/*".to_string()];
        let got = Reading {
            inputs: &inputs,
            lane: &lane,
            pkgs: graph(&repo.root).packages(),
            test: &ignoring(),
            workflows: None,
            built: None,
            ignore: &ignore,
        }
        .forcing(&["app/data/x.json".to_string()].into());
        assert_eq!(got.kept, [("app/data/x.json".to_string(), "a [ci] input")]);
    }

    #[test]
    fn local_uses_lists_the_repository_paths_a_workflow_calls() {
        let text = "jobs:\n  a:\n    uses: ./.github/workflows/build.yml\n  b:\n    steps:\n      - uses: 'actions/checkout@v4'\n      - uses: ./.github/actions/setup # local\n      - uses: \"./.github/actions/other@main\"\n";
        assert_eq!(
            local_uses(text),
            [
                ".github/workflows/build.yml",
                ".github/actions/setup",
                ".github/actions/other"
            ]
        );
    }

    #[test]
    fn the_files_that_shape_every_build_do_not() {
        for (n, file) in [
            "soothfast.toml",
            "Cargo.toml",
            "rust-toolchain.toml",
            ".cargo/config.toml",
        ]
        .into_iter()
        .enumerate()
        {
            assert!(
                !alone(&format!("gate-unchanged-wide-{n}"), &[file]),
                "{file}"
            );
        }
    }

    #[test]
    fn the_workflow_ref_names_the_file_in_the_repository() {
        let reference = "o/r/.github/workflows/soothfast.yml@refs/pull/1/merge";
        assert_eq!(workflow_path(reference).as_deref(), Some(CALLER));
        let dotgithub = "o/.github/.github/workflows/soothfast.yml@refs/heads/x";
        assert_eq!(workflow_path(dotgithub).as_deref(), Some(CALLER));
        assert_eq!(workflow_path("elsewhere"), None);
    }
}
