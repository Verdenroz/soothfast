//! Whether a pull request leaves a package's bench binary alone.

use std::collections::BTreeSet;
use std::path::Path;

use crate::lanes::inputs::{Inputs, Lane};
use crate::test::config::TestConfig;
use crate::test::select::Package;

/// Whether no touched file can change the binary `lane` builds. A file the
/// lane does not read counts only when it is a workflow, scratch output, or
/// belongs to a package outside the lane: `[test] ignore` also hides files a
/// build may embed, so an ignored file is not known to be harmless.
fn leaves_binary_alone(
    _inputs: &Inputs,
    _lane: &Lane,
    _pkgs: &[Package],
    _test: &TestConfig,
    _touched: &BTreeSet<String>,
) -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lanes::graph::Graph;
    use crate::lanes::inputs::Setup;
    use crate::test::fixture::TempRepo;
    use crate::test::project::{Files, Pins};
    use serde_json::json;
    use std::collections::BTreeMap;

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
        leaves_binary_alone(&inputs, &lane, pkgs.packages(), &ignoring(), &touched)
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
}
