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
pub(crate) fn bench_inputs_unchanged(common: &CommonArgs, refname: &str) -> bool {
    let root = invoke::project_root();
    changed_since(&root, Some(refname))
        .ok()
        .flatten()
        .is_some_and(|touched| bench_inputs_untouched(common, &touched))
}

/// Whether none of the `touched` files can change the bench binary of the
/// package under gate. Unknown counts as no.
pub(crate) fn bench_inputs_untouched(common: &CommonArgs, touched: &BTreeSet<String>) -> bool {
    let read = || -> Option<bool> {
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
        Some(leaves_binary_alone(
            &inputs,
            &lane,
            &pkgs,
            &test,
            calling_workflow()
                .and_then(|caller| workflow_closure(&root, &caller))
                .as_ref(),
            touched,
        ))
    };
    read().unwrap_or(false)
}

/// Whether no touched file can change the binary `lane` builds. `[test] ignore`
/// hides files a build may embed, so only unused workflows, scratch and other
/// packages' files pass. `workflows` holds what the calling workflow runs.
fn leaves_binary_alone(
    inputs: &Inputs,
    lane: &Lane,
    pkgs: &[Package],
    test: &TestConfig,
    workflows: Option<&BTreeSet<String>>,
    touched: &BTreeSet<String>,
) -> bool {
    touched.iter().all(|file| {
        !build_wide(file)
            && !inputs.reads(lane, file)
            && (unused_workflow(file, workflows)
                || is_scratch(Path::new(file))
                || matches!(reach(pkgs, test, file), Scope::Package(_)))
    })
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
        let repo = TempRepo::new(tag);
        for f in [
            "app/src/lib.rs",
            "app/benches/gate.rs",
            "lib/src/lib.rs",
            "other/src/lib.rs",
            "Cargo.lock",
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
            workflow_closure(&repo.root, CALLER).as_ref(),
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
