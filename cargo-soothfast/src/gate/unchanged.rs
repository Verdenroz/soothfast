//! Whether a pull request leaves a package's bench binary alone.

use std::collections::BTreeSet;
use std::path::Path;

use crate::config::Config;
use crate::invoke::{self, CommonArgs};
use crate::lanes::graph::Graph;
use crate::lanes::inputs::{Inputs, LOCK_FILE, Lane, Setup};
use crate::store::is_scratch;
use crate::test::config::TestConfig;
use crate::test::project::{Files, Pins, changed_since};
use crate::test::select::{Package, Scope, reach};

/// Whether `refname` leaves the bench binary of the package under gate
/// alone, so the merge-base would build the same one. Unknown counts as no.
pub(super) fn bench_inputs_unchanged(common: &CommonArgs, refname: &str) -> bool {
    let read = || -> Option<bool> {
        let package = common.pkg.as_deref()?;
        let root = invoke::project_root();
        let touched = changed_since(&root, Some(refname)).ok()??;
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
            test,
            config.ci_inputs().ok()?,
            setup,
        )?;
        let lane = inputs.rust("rust:gate", package)?;
        Some(leaves_binary_alone(
            &inputs,
            &lane,
            &pkgs,
            &config.test().ok()?,
            calling_workflow().as_deref(),
            &touched,
        ))
    };
    read().unwrap_or(false)
}

/// Whether no touched file can change the binary `lane` builds. `[test] ignore`
/// hides files a build may embed, so only workflows, scratch and other packages' files pass.
fn leaves_binary_alone(
    inputs: &Inputs,
    lane: &Lane,
    pkgs: &[Package],
    test: &TestConfig,
    caller: Option<&str>,
    touched: &BTreeSet<String>,
) -> bool {
    touched.iter().all(|file| {
        !build_wide(file)
            && !inputs.reads(lane, file)
            && ((file.starts_with(".github/") && caller.is_some_and(|c| c != file))
                || is_scratch(Path::new(file))
                || matches!(reach(pkgs, test, file), Scope::Package(_)))
    })
}

/// Files that shape every build: the lock, the workspace manifest and
/// profiles, the toolchain and cargo config, and the gate's own settings.
fn build_wide(file: &str) -> bool {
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
fn calling_workflow() -> Option<String> {
    workflow_path(&std::env::var("GITHUB_WORKFLOW_REF").ok()?)
}

fn workflow_path(reference: &str) -> Option<String> {
    let (path, _) = reference.split_once('@')?;
    Some(path[path.find(".github/")?..].to_string())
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
        let repo = TempRepo::new(tag);
        for f in [
            "app/src/lib.rs",
            "lib/src/lib.rs",
            "other/src/lib.rs",
            "Cargo.lock",
        ] {
            repo.write(f, "1");
        }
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
            ignoring(),
            Vec::new(),
            setup,
        )
        .unwrap();
        let lane = inputs.rust("rust:app", "app").unwrap();
        let touched = touched.iter().map(|f| f.to_string()).collect();
        leaves_binary_alone(
            &inputs,
            &lane,
            pkgs.packages(),
            &ignoring(),
            Some(CALLER),
            &touched,
        )
    }

    fn ignoring() -> TestConfig {
        TestConfig {
            ignore: vec![".github/**".into(), "*.md".into()],
            ..TestConfig::default()
        }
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
    fn the_calling_workflow_does_not() {
        assert!(!alone("gate-unchanged-caller", &[CALLER]));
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
        assert_eq!(workflow_path("elsewhere"), None);
    }
}
