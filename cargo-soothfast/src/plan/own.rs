//! The gate packages a pull request reaches only through a dependency. A
//! package set to `pull_requests = "own"` leaves the gate then: the bench
//! build and the measurement wait for the default-branch push.

use std::collections::BTreeSet;
use std::path::Path;

use crate::benchexe;
use crate::config::Config;
use crate::gate::unchanged::{
    build_wide, calling_workflow, ignored, unused_workflow, used_workflow, workflow_closure,
};
use crate::glob;
use crate::init::RustPlan;
use crate::invoke::CommonArgs;
use crate::lanes::graph::Graph;
use crate::store::{self, configures_build, is_scratch};
use crate::test::config::TestConfig;
use crate::test::project::Files;
use crate::test::select::{Package, Scope, reach};

use super::carry::coverage;

/// Removes from `rust.packages` each package set to `"own"` that the change
/// leaves alone, and returns them. A package stays when a markdown claim
/// reads one of its items, or when the claims cannot be read, since the
/// docs check needs a measurement to evaluate them.
pub(super) fn leave_out(
    root: &Path,
    config: &Config,
    rust: &mut RustPlan,
    docs: bool,
    touched: &BTreeSet<String>,
) -> Result<Vec<String>, String> {
    let own = config.own_on_pull_requests()?;
    if !rust.packages.iter().any(|p| own.contains(p)) {
        return Ok(Vec::new());
    }
    let Some(graph) = Graph::read(root) else {
        return Ok(Vec::new());
    };
    let test = config.test()?;
    let ci_inputs = config.ci_inputs()?;
    let workflows = calling_workflow().and_then(|caller| workflow_closure(root, &caller));
    let claims = if docs {
        match coverage::read(root, Files::read(root).map_err(|e| e.to_string())?.ids()) {
            Some(claims) => claims,
            None => return Ok(Vec::new()),
        }
    } else {
        Vec::new()
    };
    let mut left = Vec::new();
    let mut kept = Vec::new();
    for p in std::mem::take(&mut rust.packages) {
        let built = benchexe::stored_inputs(&CommonArgs {
            pkg: Some(p.clone()),
            ..CommonArgs::default()
        });
        let touched = unignored(
            touched,
            &config.gate_ignore(&p)?,
            &ci_inputs,
            &test,
            workflows.as_ref(),
            built.as_ref(),
        );
        let leaves = own.contains(&p)
            && !coverage::names_package(&p, &claims)
            && !own_files_changed(
                &p,
                graph.packages(),
                &test,
                &ci_inputs,
                workflows.as_ref(),
                built.as_ref(),
                &touched,
            );
        if leaves { &mut left } else { &mut kept }.push(p);
    }
    rust.packages = kept;
    Ok(left)
}

/// The touched files `[gate] ignore` does not skip. A file the HEAD build
/// read stays, as in the merge-base decision.
fn unignored(
    touched: &BTreeSet<String>,
    ignore: &[String],
    ci_inputs: &[String],
    test: &TestConfig,
    workflows: Option<&BTreeSet<String>>,
    built: Option<&store::Inputs>,
) -> BTreeSet<String> {
    let exempt = |file: &str| {
        declared(ci_inputs, file)
            || test.inputs.iter().any(|g| glob::matches(g, file))
            || used_workflow(file, workflows)
    };
    touched
        .iter()
        .filter(|file| !ignored(ignore, file, exempt(file)) || built.is_some_and(|b| b.reads(file)))
        .cloned()
        .collect()
}

fn declared(ci_inputs: &[String], file: &str) -> bool {
    ci_inputs.iter().any(|g| glob::matches(g, file))
}

/// Whether a touched file is one of `package`'s own, or one that shapes every
/// build: the package's files, its `[test.packages]` claims, `[ci]` inputs,
/// and the build-wide files and workflows a gate run reads. When `built`
/// says what the package's bench build read, a package file counts only if
/// that lists it or it configures the build.
fn own_files_changed(
    package: &str,
    pkgs: &[Package],
    test: &TestConfig,
    ci_inputs: &[String],
    workflows: Option<&BTreeSet<String>>,
    built: Option<&store::Inputs>,
    touched: &BTreeSet<String>,
) -> bool {
    let read =
        |file: &str| built.is_none_or(|b| configures_build(Path::new(file)) || b.reads(file));
    touched
        .iter()
        .filter(|file| !is_scratch(Path::new(file)))
        .any(|file| {
            build_wide(file)
                || declared(ci_inputs, file)
                || (file.starts_with(".github/") && !unused_workflow(file, workflows))
                || (matches!(reach(pkgs, test, file), Scope::Package(p) if p == package)
                    && read(file))
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn pkg(name: &str, dir: &str, deps: &[&str]) -> Package {
        Package {
            name: name.into(),
            dir: dir.into(),
            manifest_dir: PathBuf::from(dir),
            deps: deps.iter().map(|d| d.to_string()).collect(),
            dev_only: Vec::new(),
        }
    }

    fn changed_by(
        touched: &[&str],
        test: &TestConfig,
        workflows: &[&str],
        built: Option<&store::Inputs>,
    ) -> bool {
        let pkgs = [pkg("server", "server", &["lib"]), pkg("lib", "lib", &[])];
        let touched = touched.iter().map(|f| f.to_string()).collect();
        let workflows = workflows.iter().map(|f| f.to_string()).collect();
        own_files_changed(
            "server",
            &pkgs,
            test,
            &[],
            Some(&workflows),
            built,
            &touched,
        )
    }

    fn changed(touched: &[&str], test: &TestConfig, workflows: &[&str]) -> bool {
        changed_by(touched, test, workflows, None)
    }

    fn plain(touched: &[&str]) -> bool {
        changed(touched, &TestConfig::default(), &[])
    }

    #[test]
    fn a_dependency_file_is_not_an_own_file() {
        assert!(!plain(&["lib/src/lib.rs"]));
    }

    #[test]
    fn a_file_of_the_package_is_an_own_file() {
        assert!(plain(&["server/src/main.rs"]));
        assert!(plain(&["lib/src/lib.rs", "server/benches/b.rs"]));
    }

    #[test]
    fn a_build_wide_file_is_an_own_file() {
        for file in [
            "Cargo.lock",
            "Cargo.toml",
            "soothfast.toml",
            ".cargo/config.toml",
        ] {
            assert!(plain(&["lib/src/lib.rs", file]), "{file}");
        }
    }

    #[test]
    fn only_the_calling_workflows_count() {
        let test = TestConfig::default();
        let used = [".github/workflows/ci.yml"];
        assert!(changed(&[".github/workflows/ci.yml"], &test, &used));
        assert!(changed(&[".github/actions/setup/action.yml"], &test, &used));
        assert!(!changed(&[".github/workflows/labeler.yml"], &test, &used));
    }

    #[test]
    fn an_ignored_file_is_an_own_file_only_when_the_package_claims_it() {
        let mut test = TestConfig::default();
        test.ignore.push("server/data/**".into());
        assert!(!changed(&["server/data/a.json"], &test, &[]));
        test.packages.insert(
            "server".into(),
            crate::test::config::AllowList {
                header: "test.packages.server".into(),
                files: vec!["data/**".into()],
            },
        );
        assert!(changed(&["server/data/a.json"], &test, &[]));
    }

    #[test]
    fn a_test_input_is_not_an_own_file() {
        let test = TestConfig {
            inputs: vec!["fixtures/**".into()],
            ..TestConfig::default()
        };
        assert!(!changed(&["fixtures/a.json"], &test, &[]));
    }

    #[test]
    fn a_package_file_no_build_read_is_not_an_own_file() {
        let test = TestConfig::default();
        let built = store::testing::inputs(&["server/src/main.rs", "lib/src/lib.rs"]);
        let by = |file: &str| changed_by(&[file], &test, &[], Some(&built));
        assert!(!by("server/probes.toml"));
        assert!(by("server/src/main.rs"));
        assert!(by("server/Cargo.toml"));
        assert!(changed(&["server/probes.toml"], &test, &[]));
    }

    fn workspace(
        tag: &str,
        own: bool,
        gate: &str,
        server_gate: &str,
    ) -> (crate::test::fixture::TempRepo, Config) {
        let repo = crate::test::fixture::TempRepo::new(tag);
        repo.write(
            "Cargo.toml",
            "[workspace]\nmembers = [\"server\", \"lib\"]\nresolver = \"3\"\n",
        );
        repo.write(
            "server/Cargo.toml",
            "[package]\nname = \"server\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[dependencies]\nlib = { path = \"../lib\" }\n",
        );
        repo.write(
            "lib/Cargo.toml",
            "[package]\nname = \"lib\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
        );
        repo.write("server/src/lib.rs", "");
        repo.write("lib/src/lib.rs", "");
        repo.write(
            "README.md",
            "<!-- soothfast:claim server::run.perfcnt.instructions < 9 -->\n",
        );
        let mode = if own { "own" } else { "closure" };
        repo.write(
            "soothfast.toml",
            &format!("{gate}\n[package.server.gate]\npull_requests = \"{mode}\"\n{server_gate}"),
        );
        let config = Config::load(&repo.root).unwrap();
        (repo, config)
    }

    fn left_out(tag: &str, own: bool, docs: bool, touched: &[&str]) -> (Vec<String>, Vec<String>) {
        left_out_with(tag, own, ("", ""), docs, touched)
    }

    fn left_out_with(
        tag: &str,
        own: bool,
        (gate, server_gate): (&str, &str),
        docs: bool,
        touched: &[&str],
    ) -> (Vec<String>, Vec<String>) {
        let (repo, config) = workspace(tag, own, gate, server_gate);
        let mut rust = RustPlan {
            packages: vec!["lib".into(), "server".into()],
            docs_packages: Vec::new(),
        };
        let touched = touched.iter().map(|f| f.to_string()).collect();
        let left = leave_out(&repo.root, &config, &mut rust, docs, &touched).unwrap();
        (left, rust.packages)
    }

    #[test]
    fn a_dependency_only_change_leaves_the_package_out() {
        let (left, kept) = left_out("plan-own-dep", true, false, &["lib/src/lib.rs"]);
        assert_eq!((left, kept), (vec!["server".into()], vec!["lib".into()]));
    }

    #[test]
    fn a_change_to_the_package_keeps_it() {
        let (left, kept) = left_out(
            "plan-own-pkg",
            true,
            false,
            &["lib/src/lib.rs", "server/src/lib.rs"],
        );
        assert!(left.is_empty());
        assert_eq!(kept, ["lib", "server"]);
    }

    #[test]
    fn a_build_wide_change_keeps_it() {
        assert!(
            left_out("plan-own-wide", true, false, &["Cargo.lock"])
                .0
                .is_empty()
        );
    }

    #[test]
    fn the_default_closure_setting_keeps_it() {
        assert!(
            left_out("plan-own-closure", false, false, &["lib/src/lib.rs"])
                .0
                .is_empty()
        );
    }

    #[test]
    fn a_claim_on_the_package_keeps_it() {
        assert!(
            left_out("plan-own-claim", true, true, &["lib/src/lib.rs"])
                .0
                .is_empty()
        );
        assert_eq!(
            left_out("plan-own-claim-off", true, false, &["lib/src/lib.rs"]).0,
            ["server"]
        );
    }

    fn ignoring(tag: &str, ignore: (&str, &str), touched: &[&str]) -> bool {
        left_out_with(
            &format!("plan-own-ignore-{tag}"),
            true,
            ignore,
            false,
            touched,
        )
        .0
        .contains(&"server".to_string())
    }

    #[test]
    fn an_ignored_own_file_does_not_keep_the_package() {
        let global = ("[gate]\nignore = [\"server/data/**\"]\n", "");
        assert!(!ignoring("t1", ("", ""), &["server/data/a.json"]));
        assert!(ignoring("t2", global, &["server/data/a.json"]));
        assert!(!ignoring(
            "t3",
            global,
            &["server/data/a.json", "server/src/lib.rs"]
        ));
    }

    #[test]
    fn a_package_ignore_list_applies_only_to_that_package() {
        let own = ("", "ignore = [\"server/data/**\"]\n");
        let other = ("\n[package.lib.gate]\nignore = [\"server/data/**\"]\n", "");
        assert!(ignoring("t4", own, &["server/data/a.json"]));
        assert!(!ignoring("t5", other, &["server/data/a.json"]));
    }

    #[test]
    fn an_ignore_entry_cannot_hide_a_build_wide_file() {
        let global = ("[gate]\nignore = [\"Cargo.*\"]\n", "");
        assert!(!ignoring("t6", global, &["Cargo.lock"]));
    }

    #[test]
    fn a_file_the_build_read_is_not_skipped_by_ignore() {
        let touched: BTreeSet<String> = ["server/a.rs", "server/b.rs"].map(String::from).into();
        let ignore = vec!["server/**".to_string()];
        let built = store::testing::inputs(&["server/a.rs"]);
        let kept = unignored(
            &touched,
            &ignore,
            &[],
            &TestConfig::default(),
            None,
            Some(&built),
        );
        assert_eq!(kept.into_iter().collect::<Vec<_>>(), ["server/a.rs"]);
        assert!(unignored(&touched, &ignore, &[], &TestConfig::default(), None, None).is_empty());
    }

    #[test]
    fn a_declared_input_is_not_skipped_by_ignore() {
        let touched: BTreeSet<String> = ["server/a.rs"].map(String::from).into();
        let kept = unignored(
            &touched,
            &["server/**".into()],
            &["server/a.*".into()],
            &TestConfig::default(),
            None,
            None,
        );
        assert_eq!(kept, touched);
    }

    #[test]
    fn a_test_input_is_not_skipped_by_ignore() {
        let touched: BTreeSet<String> = ["server/a.rs"].map(String::from).into();
        let test = TestConfig {
            inputs: vec!["server/a.*".into()],
            ..TestConfig::default()
        };
        let kept = unignored(&touched, &["server/**".into()], &[], &test, None, None);
        assert_eq!(kept, touched);
    }

    #[test]
    fn a_used_workflow_is_not_skipped_by_ignore() {
        let touched: BTreeSet<String> = [".github/workflows/ci.yml", ".github/workflows/x.yml"]
            .map(String::from)
            .into();
        let used: BTreeSet<String> = [".github/workflows/ci.yml".to_string()].into();
        let kept = unignored(
            &touched,
            &[".github/**".into()],
            &[],
            &TestConfig::default(),
            Some(&used),
            None,
        );
        assert_eq!(
            kept.into_iter().collect::<Vec<_>>(),
            [".github/workflows/ci.yml"]
        );
    }
}
