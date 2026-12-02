use std::path::Path;

use serde_json::{Value, json};

use super::*;
use crate::ci::checks::Check;
use crate::init::ecosystem::Ecosystem;
use crate::lanes::store::Pass;
use crate::plan::tests::{plan, project};
use crate::test::config::TestConfig;
use crate::test::fixture::{TempDir, TempRepo};
use crate::test::project::{Pins, TEST_ALL_LABEL};

const PASSED: &str = "0123456789abcdef0123456789abcdef01234567";

fn repo(tag: &str) -> TempRepo {
    let repo = TempRepo::new(tag);
    for f in [
        "core/src/lib.rs",
        "cli/src/lib.rs",
        "web/a.js",
        "docs/page.md",
        "docs/data.txt",
        "Cargo.lock",
    ] {
        repo.write(f, "1");
    }
    repo.git(&["add", "."]);
    repo
}

fn graph(root: &Path) -> Graph {
    let pkg = |name: &str, deps: &[&str]| {
        json!({
            "name": name,
            "manifest_path": format!("{}/{name}/Cargo.toml", root.display()),
            "dependencies": deps.iter().map(|d| json!({ "name": d })).collect::<Vec<_>>(),
        })
    };
    let meta = json!({ "packages": [pkg("core", &[]), pkg("cli", &["core"])] });
    Graph::from_metadata(&meta, root).unwrap()
}

fn lanes() -> Plan {
    plan(
        Some(&["core", "cli"]),
        vec![project(Ecosystem::Node, "web")],
    )
}

fn site() -> Site {
    Site {
        reads: vec![Reads::Under("book".into())],
        hook: false,
    }
}

fn units(p: &Plan, repo: &TempRepo, site: Option<&Site>) -> Units {
    let files = Files::read(&repo.root).unwrap();
    p.units(&inputs(&files, repo), site, &|_| Some(String::new()))
}

/// A stand-in for the base side of the changed files a lane reads: empty when
/// it reads none, else named by `base` and the files.
fn delta<'a>(
    inputs: &'a Inputs,
    changed: &'a [&'a str],
    base: &'a str,
) -> impl Fn(&Lane) -> Option<String> + 'a {
    move |lane| {
        let read: Vec<&str> = changed
            .iter()
            .copied()
            .filter(|f| inputs.reads(lane, f))
            .collect();
        Some(if read.is_empty() {
            String::new()
        } else {
            format!("{base}:{}", read.join(","))
        })
    }
}

fn inputs<'a>(files: &'a Files, repo: &TempRepo) -> Inputs<'a> {
    let test = TestConfig {
        ignore: vec!["docs/data.txt".into(), "docs/page.md".into()],
        ..TestConfig::default()
    };
    let setup = Setup {
        tool: "t1".into(),
        rust_stable: "1.90".into(),
        runner: "\"ubuntu-latest\"".into(),
        shards: 1,
        pins: Pins::default(),
    };
    Inputs::new(files.ids(), Some(graph(&repo.root)), test, vec![], setup).unwrap()
}

fn pass_all(p: &Plan, repo: &TempRepo, site: Option<&Site>) -> (TempDir, Store) {
    pass_all_with(p, repo, site, &|_| None)
}

/// [`pass_all`], each gate lane's pass holding the baseline `baseline` gives.
fn pass_all_with(
    p: &Plan,
    repo: &TempRepo,
    site: Option<&Site>,
    baseline: &dyn Fn(&str) -> Option<Value>,
) -> (TempDir, Store) {
    let tag = repo.root.file_name().unwrap().to_string_lossy().to_string();
    let dir = TempDir::new(&format!("{tag}-store"));
    std::fs::create_dir_all(&dir).unwrap();
    let store = Store::at(dir.to_path_buf());
    for u in units(p, repo, site).all {
        let pass = Pass {
            commit: PASSED.into(),
            run: "1".into(),
            baseline: baseline(&u.lane.id),
        };
        store.record(&u.lane.id, &u.key, &pass);
    }
    (dir, store)
}

fn pull(p: &mut Plan, repo: &TempRepo, store: &Store, site: Option<&Site>, changed: &[&str]) {
    pull_on(p, repo, store, site, changed, "b1");
}

fn pull_on(
    p: &mut Plan,
    repo: &TempRepo,
    store: &Store,
    site: Option<&Site>,
    changed: &[&str],
    base: &str,
) {
    p.changed = Some(changed.iter().map(|c| c.to_string()).collect());
    let files = Files::read(&repo.root).unwrap();
    let inputs = inputs(&files, repo);
    let claims = p
        .docs
        .then(|| coverage::read(&repo.root, files.ids()))
        .flatten();
    let delta = delta(&inputs, changed, base);
    p.decide(&inputs, site, Some(store), &delta, claims.as_deref());
}

/// The pass a pull request head stores for its lanes under its own deltas.
fn pass_head(repo: &TempRepo, store: &Store, changed: &[&str], base: &str) {
    let files = Files::read(&repo.root).unwrap();
    let inputs = inputs(&files, repo);
    let units = lanes().units(&inputs, None, &delta(&inputs, changed, base));
    for u in units.all {
        let pass = Pass {
            commit: "feedface".into(),
            run: "2".into(),
            baseline: None,
        };
        store.record(&u.lane.id, &u.key, &pass);
    }
}

fn carried(p: &Plan) -> Vec<&str> {
    p.carried.iter().map(|c| c.lane.as_str()).collect()
}

#[test]
fn an_untouched_lane_with_a_stored_pass_leaves_the_outputs() {
    let repo = repo("carry-packages");
    let mut p = lanes();
    let (_dir, store) = pass_all(&p, &repo, None);
    repo.write("cli/src/lib.rs", "2");
    pull(&mut p, &repo, &store, None, &["cli/src/lib.rs"]);
    assert_eq!(carried(&p), ["rust:core", "import:node"]);
    let out = p.outputs();
    assert!(
        out.contains("projects=false\nrust=true\ntest=true\npackages=cli\n"),
        "{out}"
    );
    assert_eq!(p.matrix(false), json!({ "include": [] }));
}

#[test]
fn a_lane_that_read_a_changed_file_runs_even_with_a_matching_pass() {
    let repo = repo("carry-reverted");
    let mut p = lanes();
    let (_dir, store) = pass_all(&p, &repo, None);
    pull(&mut p, &repo, &store, None, &["core/src/lib.rs"]);
    assert_eq!(carried(&p), ["import:node"]);
    assert!(p.outputs().contains("packages=core cli\n"));
}

#[test]
fn a_lane_with_no_stored_pass_runs() {
    let repo = repo("carry-no-pass");
    let mut p = lanes();
    let dir = TempDir::new("plan-carry-empty");
    std::fs::create_dir_all(&dir).unwrap();
    pull(&mut p, &repo, &Store::at(dir.to_path_buf()), None, &[]);
    assert!(p.carried.is_empty());
    assert!(
        p.outputs()
            .contains("projects=true\nrust=true\ntest=true\npackages=core cli\n")
    );
}

#[test]
fn a_changed_project_file_keeps_the_matrix() {
    let repo = repo("carry-matrix");
    let mut p = lanes();
    let (_dir, store) = pass_all(&p, &repo, None);
    repo.write("web/a.js", "2");
    pull(&mut p, &repo, &store, None, &["web/a.js"]);
    assert!(carried(&p).is_empty());
    assert!(p.outputs().contains("projects=true\n"));
}

fn checked(kinds: &[(&'static str, Option<&str>)]) -> Plan {
    let mut p = lanes();
    p.checks = kinds
        .iter()
        .map(|(kind, package)| Check {
            kind,
            package: package.map(String::from),
            rustdoc: true,
        })
        .collect();
    p
}

#[test]
fn a_carried_check_leaves_the_matrix_but_is_still_expected() {
    let repo = repo("carry-checks");
    let mut p = checked(&[("spec", Some("core")), ("spec", Some("cli"))]);
    let (_dir, store) = pass_all(&p, &repo, None);
    repo.write("cli/src/lib.rs", "2");
    pull(&mut p, &repo, &store, None, &["cli/src/lib.rs"]);
    assert!(p.carries("check:spec-core") && !p.carries("check:spec-cli"));
    let out = p.outputs();
    assert!(
        out.contains("checks_any=true\nchecks_docs={\"include\":[]}\nchecks_docs_any=false\nchecks_expect=spec-core spec-cli\n"),
        "{out}"
    );
    assert_eq!(
        p.matrix_checks().map(Check::name).collect::<Vec<_>>(),
        ["spec-cli"]
    );
    repo.write("cli/src/lib.rs", "1");
    pull(&mut p, &repo, &store, None, &["docs/data.txt"]);
    let out = p.outputs();
    assert!(
        out.contains(
            "checks={\"include\":[]}\nchecks_any=false\nchecks_docs={\"include\":[]}\nchecks_docs_any=false\nchecks_expect=spec-core spec-cli\n"
        ),
        "{out}"
    );
}

#[test]
fn a_carried_lane_leaves_a_settled_pass_naming_its_commit() {
    let repo = repo("carry-settled");
    let mut p = checked(&[("spec", Some("core"))]);
    let (_dir, store) = pass_all(&p, &repo, None);
    pull(&mut p, &repo, &store, None, &["docs/data.txt"]);
    let out = TempDir::new("plan-carry-settled");
    p.write_settled(&out).unwrap();
    let read = |name: &str| -> Value {
        serde_json::from_str(&std::fs::read_to_string(out.join(name)).unwrap()).unwrap()
    };
    let spec = read("carried-spec-core.json");
    assert_eq!(spec["verdict"], "pass");
    assert_eq!(spec["kind"], "check");
    assert_eq!(spec["carried"], PASSED);
    assert_eq!(read("carried-core.json")["kind"], "rust");
    assert_eq!(read("carried-node.json")["kind"], "import");
}

#[test]
fn a_skipped_package_leaves_a_record_that_measured_nothing() {
    let mut p = plan(Some(&["lib"]), vec![]);
    p.skipped = vec!["server".into()];
    assert!(p.outputs().contains("packages=lib\n"));
    let out = TempDir::new("plan-carry-skipped");
    p.write_settled(&out).unwrap();
    let rec: Value =
        serde_json::from_str(&std::fs::read_to_string(out.join("skipped-server.json")).unwrap())
            .unwrap();
    assert_eq!(rec["verdict"], "nothing-to-compare");
    assert_eq!(rec["kind"], "rust");
    assert!(rec["tail"].as_str().unwrap().starts_with("skipped: "));
}

fn documented(checks: &[(&'static str, Option<&str>)]) -> Plan {
    let mut p = checked(checks);
    p.docs = true;
    p.docs_binds_rust = true;
    p
}

/// A stored baseline of `lane` that measures `core::a` or `cli::x`, or the
/// import lane's `node::t`, on `perfcnt.instructions`, and leaves `core::u`,
/// `away::u` or `cli::u` unmeasured.
fn measured(lane: &str) -> Option<Value> {
    let (package, id) = match lane {
        "rust:core" => ("core", "core::a"),
        "rust:cli" => ("cli", "cli::x"),
        "import:node" => {
            return Some(
                json!({"items": {"node::t": {"imported": "node", "walltime": {"p99_ns": 5}}}}),
            );
        }
        _ => return None,
    };
    Some(json!({
        "owners": {package: [id]},
        "items": {id: {"perfcnt": {"instructions": 5}}},
        "unmeasured": [{
            "package": package,
            "reason": "no-measurement",
            "detail": "d",
            "items": if package == "core" { json!(["core::u", "away::u"]) } else { json!(["cli::u"]) },
        }],
    }))
}

fn claim(expr: &str) -> String {
    format!("<!-- soothfast:claim {expr} -->\n")
}

#[test]
fn the_gates_and_the_docs_carry_when_nothing_they_read_changed() {
    let repo = repo("carry-coupled");
    let mut p = documented(&[]);
    let (_dir, store) = pass_all(&p, &repo, None);
    pull(&mut p, &repo, &store, None, &["docs/data.txt"]);
    assert_eq!(
        carried(&p),
        ["rust:core", "rust:cli", "import:node", "docs"]
    );
    let out = p.outputs();
    assert!(out.contains("packages=\ndocs=false\n"), "{out}");
    assert!(out.contains("docs_binds_rust=false\n"), "{out}");
}

#[test]
fn a_markdown_change_carries_the_gates_that_hold_a_baseline() {
    let repo = repo("carry-gate-alone");
    let p = documented(&[]);
    let (_dir, store) = pass_all_with(&p, &repo, None, &measured);
    repo.write("docs/page.md", &claim("core::a.perfcnt.instructions < 10"));
    let mut p = documented(&[]);
    pull(&mut p, &repo, &store, None, &["docs/page.md"]);
    assert_eq!(carried(&p), ["rust:core", "rust:cli", "import:node"]);
    let out = p.outputs();
    assert!(out.contains("packages=\ndocs=true\n"), "{out}");
    let slice = p.carried.iter().find(|c| c.lane == "rust:core").unwrap();
    assert!(slice.baseline.is_some());
}

#[test]
fn a_gate_whose_pass_holds_no_baseline_runs_while_the_docs_job_does() {
    let repo = repo("carry-no-baseline");
    let mut p = documented(&[]);
    let (_dir, store) = pass_all_with(&p, &repo, None, &|lane| {
        (lane != "rust:cli").then(|| measured(lane)).flatten()
    });
    repo.write("docs/page.md", "2");
    pull(&mut p, &repo, &store, None, &["docs/page.md"]);
    assert_eq!(carried(&p), ["rust:core", "import:node"]);
    assert!(p.outputs().contains("packages=cli\ndocs=true\n"));

    let mut p = documented(&[]);
    let (_dir, store) = pass_all(&p, &repo, None);
    repo.write("docs/page.md", "3");
    pull(&mut p, &repo, &store, None, &["docs/page.md"]);
    assert!(p.carried.is_empty());
    assert!(p.outputs().contains("packages=core cli\ndocs=true\n"));
}

#[test]
fn a_gate_runs_when_a_claim_reads_a_metric_its_baseline_lacks() {
    let repo = repo("carry-claim-coverage");
    let p = documented(&[]);
    let (_dir, store) = pass_all_with(&p, &repo, None, &measured);
    for (expr, core_carries) in [
        ("core::a.perfcnt.instructions < 10", true),
        ("core::a.walltime.p99 < 10", false),
        ("core::a.perfcnt.cycles < 10", false),
        (
            "core::a.perfcnt.instructions - core::a.walltime.p99 < 10",
            false,
        ),
        ("other::z.perfcnt.instructions < 10", true),
        ("core::b.perfcnt.instructions < 10", false),
        ("core::u.perfcnt.instructions < 10", false),
        ("away::u.perfcnt.instructions < 10", false),
    ] {
        repo.write("docs/page.md", &claim(expr));
        let mut p = documented(&[]);
        pull(&mut p, &repo, &store, None, &["docs/page.md"]);
        assert_eq!(p.carries("rust:core"), core_carries, "{expr}");
        assert!(p.carries("rust:cli"), "{expr}");
    }
}

#[test]
fn a_gate_tied_by_a_claim_to_a_gate_that_runs_runs_too() {
    let repo = repo("carry-claim-tied");
    let p = documented(&[]);
    let (_dir, store) = pass_all_with(&p, &repo, None, &|lane| {
        (lane != "rust:cli").then(|| measured(lane)).flatten()
    });
    for (expr, core_carries) in [
        (
            "core::a.perfcnt.instructions - cli::x.perfcnt.instructions < 10",
            false,
        ),
        (
            "core::a.perfcnt.instructions - core::a.perfcnt.instructions < 10",
            true,
        ),
        (
            "core::a.perfcnt.instructions - buildcost::x.perfcnt.instructions < 10",
            true,
        ),
        (
            "core::a.perfcnt.instructions - util::x.perfcnt.instructions < 10",
            false,
        ),
        (
            "core::a.perfcnt.instructions - node::gone.walltime.p99_ns < 10",
            true,
        ),
    ] {
        repo.write("docs/page.md", &claim(expr));
        let mut p = documented(&[]);
        pull(&mut p, &repo, &store, None, &["docs/page.md"]);
        assert_eq!(p.carries("rust:core"), core_carries, "{expr}");
        assert!(p.carries("import:node"), "{expr}");
        assert!(!p.carries("rust:cli"), "{expr}");
    }
}

#[test]
fn a_gate_sharing_an_item_runs_while_the_docs_job_does() {
    let repo = repo("carry-shared-item");
    let p = documented(&[]);
    let (_dir, store) = pass_all_with(&p, &repo, None, &|lane| {
        let mut b = measured(lane)?;
        if lane.starts_with("rust:") {
            b["listers"] = json!({"core::s": ["cli", "core"]});
        }
        if lane == "rust:core" {
            b["items"]["core::s"] = json!({"perfcnt": {"instructions": 1}});
        }
        Some(b)
    });
    let mut p = documented(&[]);
    pull(&mut p, &repo, &store, None, &["docs/data.txt"]);
    assert!(p.carries("rust:core") && p.carries("docs"));
    repo.write("docs/page.md", "2");
    let mut p = documented(&[]);
    pull(&mut p, &repo, &store, None, &["docs/page.md"]);
    assert!(!p.carries("rust:core") && !p.carries("rust:cli"));
    assert!(p.carries("import:node"));
}

#[test]
fn two_slices_holding_one_item_both_run() {
    let repo = repo("carry-overlap");
    let p = documented(&[]);
    let (_dir, store) = pass_all_with(&p, &repo, None, &|lane| {
        let mut b = measured(lane)?;
        if lane.starts_with("rust:") {
            b["items"]["core::s"] = json!({"perfcnt": {"instructions": 1}});
        }
        Some(b)
    });
    repo.write(
        "docs/page.md",
        &claim("core::a.perfcnt.instructions - core::s.perfcnt.instructions < 10"),
    );
    let mut p = documented(&[]);
    pull(&mut p, &repo, &store, None, &["docs/page.md"]);
    assert!(!p.carries("rust:core") && !p.carries("rust:cli"));
    assert!(p.carries("import:node"));
}

#[test]
fn a_carried_slice_does_not_hold_an_item_a_running_gate_registers() {
    let repo = repo("carry-registered-fresh");
    let p = documented(&[]);
    let (_dir, store) = pass_all_with(&p, &repo, None, &|lane| {
        let mut b = measured(lane)?;
        if lane == "rust:core" {
            b["owners"]["core"] = json!(["core::a", "cli::s"]);
            b["items"]["cli::s"] = json!({"perfcnt": {"instructions": 1}});
        }
        Some(b)
    });
    repo.write("cli/src/lib.rs", "2");
    repo.write(
        "docs/page.md",
        &claim("core::a.perfcnt.instructions - cli::s.perfcnt.instructions < 10"),
    );
    let mut p = documented(&[]);
    pull(
        &mut p,
        &repo,
        &store,
        None,
        &["cli/src/lib.rs", "docs/page.md"],
    );
    assert!(!p.carries("rust:core") && !p.carries("rust:cli"));
    assert!(p.carries("import:node"));
}

#[test]
fn carried_gates_a_claim_ties_must_come_from_one_stored_run() {
    let repo = repo("carry-claim-runs");
    let p = documented(&[]);
    let (_dir, store) = pass_all_with(&p, &repo, None, &measured);
    repo.write(
        "docs/page.md",
        &claim("core::a.perfcnt.instructions - cli::x.perfcnt.instructions < 10"),
    );
    let mut p = documented(&[]);
    pull(&mut p, &repo, &store, None, &["docs/page.md"]);
    assert!(p.carries("rust:core") && p.carries("rust:cli"));
    let all = units(&p, &repo, None).all;
    let cli = all.iter().find(|u| u.lane.id == "rust:cli").unwrap();
    let other_run = Pass {
        commit: PASSED.into(),
        run: "2".into(),
        baseline: measured("rust:cli"),
    };
    store.record("rust:cli", &cli.key, &other_run);
    let mut p = documented(&[]);
    pull(&mut p, &repo, &store, None, &["docs/page.md"]);
    assert!(!p.carries("rust:core") && !p.carries("rust:cli"));
    assert!(p.carries("import:node"));
}

#[test]
fn a_gate_with_a_walltime_claim_runs_while_the_docs_job_does() {
    let repo = repo("carry-walltime");
    let baselines = |lane: &str| {
        let mut b = measured(lane)?;
        if lane == "rust:core" {
            b["items"]["core::a"]["walltime"] = json!({"p99_ns": 5});
        }
        Some(b)
    };
    let p = documented(&[]);
    let (_dir, store) = pass_all_with(&p, &repo, None, &baselines);
    for (expr, core, node) in [
        ("core::a.walltime.p99_ns < 10", false, true),
        ("node::t.walltime.p99_ns < 10", true, false),
        ("core::a.perfcnt.instructions < 10", true, true),
    ] {
        repo.write("docs/page.md", &claim(expr));
        let mut p = documented(&[]);
        pull(&mut p, &repo, &store, None, &["docs/page.md"]);
        assert_eq!(p.carries("rust:core"), core, "{expr}");
        assert_eq!(p.carries("import:node"), node, "{expr}");
    }
}

#[test]
fn an_unreadable_claim_set_keeps_every_gate_running() {
    let repo = repo("carry-claims-unread");
    let p = documented(&[]);
    let (_dir, store) = pass_all_with(&p, &repo, None, &measured);
    repo.write("docs/page.md", "```rust\nunclosed\n");
    let mut p = documented(&[]);
    pull(&mut p, &repo, &store, None, &["docs/page.md"]);
    assert!(p.carried.is_empty());
}

#[test]
fn the_carried_slices_are_written_with_the_package_they_stand_for() {
    let repo = repo("carry-write-baselines");
    let p = documented(&[]);
    let (_dir, store) = pass_all_with(&p, &repo, None, &measured);
    repo.write("docs/page.md", "2");
    let mut p = documented(&[]);
    pull(&mut p, &repo, &store, None, &["docs/page.md"]);
    let out = TempDir::new("carry-write-baselines-out");
    p.write_baselines(&out).unwrap();
    let read = |f: &str| -> Value {
        serde_json::from_str(&std::fs::read_to_string(out.join(f)).unwrap()).unwrap()
    };
    assert_eq!(read("rust-core.json")["carried"], json!(["core"]));
    assert_eq!(read("import-node.json")["carried"], json!([]));
    assert!(read("import-node.json")["items"].get("node::t").is_some());
    let listed = std::fs::read_to_string(out.join("carried.txt")).unwrap();
    assert_eq!(listed, "rust:core\nrust:cli\nimport:node\n");
}

#[test]
fn a_plan_that_carries_nothing_still_writes_its_carried_list() {
    let out = TempDir::new("carry-write-none");
    lanes().write_baselines(&out).unwrap();
    assert_eq!(
        std::fs::read_to_string(out.join("carried.txt")).unwrap(),
        ""
    );
    assert_eq!(std::fs::read_dir(&*out).unwrap().count(), 1);
}

#[test]
fn a_gate_that_cannot_carry_runs_while_the_others_carry_on_their_own() {
    let repo = repo("carry-coupled-gate");
    let mut p = documented(&[]);
    let (_dir, store) = pass_all_with(&p, &repo, None, &measured);
    repo.write("cli/src/lib.rs", "2");
    pull(&mut p, &repo, &store, None, &["cli/src/lib.rs"]);
    assert_eq!(carried(&p), ["rust:core", "import:node"]);
    assert!(p.outputs().contains("packages=cli\ndocs=true\n"));
}

#[test]
fn the_site_in_the_docs_job_is_carried_with_it() {
    let repo = repo("carry-site");
    let mut p = documented(&[("site", None)]);
    let (_dir, store) = pass_all(&p, &repo, Some(&site()));
    pull(&mut p, &repo, &store, Some(&site()), &["docs/data.txt"]);
    assert!(p.carries("docs"));
    let out = p.outputs();
    assert!(out.ends_with("checks={\"include\":[]}\nchecks_any=false\nchecks_docs={\"include\":[]}\nchecks_docs_any=false\nchecks_expect=site\nsite_in_docs=false\nsite_job=false\nsite_deploy=false\ntrend_url=\n"), "{out}");
    let shown: Vec<_> = p.carried.iter().flat_map(|c| &c.shown).collect();
    assert!(shown.contains(&&("site".to_string(), "check")));
    assert!(shown.contains(&&("claims".to_string(), "docs")));

    let mut p = documented(&[("site", None)]);
    repo.write("book/intro.md", "x");
    repo.git(&["add", "."]);
    pull(&mut p, &repo, &store, Some(&site()), &["book/intro.md"]);
    assert!(p.carried.is_empty());
}

#[test]
fn a_site_with_a_hook_never_carries_but_gates_with_baselines_do() {
    let repo = repo("carry-site-hook");
    let hook = Site {
        hook: true,
        ..site()
    };
    let mut p = documented(&[("site", None)]);
    let (_dir, store) = pass_all(&p, &repo, Some(&hook));
    pull(&mut p, &repo, &store, Some(&hook), &["docs/data.txt"]);
    assert!(p.carried.is_empty());
    assert!(p.outputs().contains("docs=true\n"));

    let mut p = documented(&[("site", None)]);
    let (_dir, store) = pass_all_with(&p, &repo, Some(&hook), &measured);
    pull(&mut p, &repo, &store, Some(&hook), &["docs/data.txt"]);
    assert_eq!(carried(&p), ["rust:core", "rust:cli", "import:node"]);
    assert!(p.outputs().contains("packages=\ndocs=true\n"));
}

#[test]
fn a_site_with_its_own_job_carries_alone() {
    let repo = repo("carry-site-alone");
    let mut p = checked(&[("site", None)]);
    let (_dir, store) = pass_all(&p, &repo, Some(&site()));
    pull(&mut p, &repo, &store, Some(&site()), &["docs/data.txt"]);
    assert!(p.carries("check:site"));
}

#[test]
fn the_escape_hatch_a_landing_a_push_and_an_unknown_diff_run_every_lane() {
    let repo = repo("carry-off");
    let mut p = lanes();
    let (_dir, store) = pass_all(&p, &repo, None);
    p.labels = vec![TEST_ALL_LABEL.into()];
    pull(&mut p, &repo, &store, None, &["docs/data.txt"]);
    assert!(p.carried.is_empty());

    let mut p = lanes();
    p.landing = true;
    pull(&mut p, &repo, &store, None, &["docs/data.txt"]);
    assert!(p.carried.is_empty());

    let mut p = lanes();
    let files = Files::read(&repo.root).unwrap();
    p.decide(
        &inputs(&files, &repo),
        None,
        Some(&store),
        &|_| Some(String::new()),
        None,
    );
    assert!(p.carried.is_empty());
    assert_eq!(p.recorded.len(), 3);
}

#[test]
fn a_lane_without_a_fingerprint_is_neither_carried_nor_recorded() {
    let repo = repo("carry-blind");
    let mut p = lanes();
    let (_dir, store) = pass_all(&p, &repo, None);
    p.rust = Some(crate::init::RustPlan {
        packages: vec!["core".into(), "ghost".into()],
        docs_packages: Vec::new(),
    });
    pull(&mut p, &repo, &store, None, &["docs/data.txt"]);
    assert_eq!(carried(&p), ["rust:core", "import:node"]);
    assert!(p.outputs().contains("packages=ghost\n"));
    assert_eq!(p.recorded.len(), 2);
}

#[test]
fn lanes_json_names_each_lane_and_the_results_a_run_must_leave() {
    let repo = repo("carry-json");
    let mut p = checked(&[("spec", Some("core"))]);
    p.shards = 2;
    let files = Files::read(&repo.root).unwrap();
    p.decide(
        &inputs(&files, &repo),
        None,
        None,
        &|_| Some(String::new()),
        None,
    );
    let out = TempDir::new("plan-carry-json");
    p.write_lanes(&out).unwrap();
    let doc: Value =
        serde_json::from_str(&std::fs::read_to_string(out.join("lanes.json")).unwrap()).unwrap();
    let lane = |id: &str| {
        doc.as_array()
            .unwrap()
            .iter()
            .find(|l| l["lane"] == id)
            .unwrap()
    };
    assert_eq!(
        lane("rust:core")["records"],
        json!(["core#1/2", "core#2/2"])
    );
    assert_eq!(lane("rust:core")["kind"], "rust");
    assert_eq!(lane("import:node")["records"], json!(["node"]));
    assert_eq!(lane("check:spec-core")["kind"], "check");
    assert_eq!(lane("rust:core")["key"].as_str().unwrap().len(), 16);
    p.first_shard_only = true;
    assert_eq!(p.gate_records("core"), ["core#1/2"]);
}

#[test]
fn the_lane_flags_are_parsed() {
    let argv = |l: &[&str]| l.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    let flags = [
        "--soothfast-rev",
        "abc",
        "--rust-stable",
        "1.90",
        "--lanes",
        "out",
        "--baselines",
        "carried",
    ];
    let a = crate::plan::parse_args(&argv(&flags)).unwrap();
    assert_eq!((a.rev.as_str(), a.rust_stable.as_str()), ("abc", "1.90"));
    assert_eq!(a.lanes.as_deref(), Some(Path::new("out")));
    assert_eq!(a.baselines.as_deref(), Some(Path::new("carried")));
    let none = crate::plan::parse_args(&argv(&[])).unwrap();
    assert!(none.rev.is_empty() && none.lanes.is_none());
}

#[test]
fn a_checked_out_action_among_the_changes_does_not_stop_a_carry() {
    let repo = repo("carry-scratch");
    let mut p = lanes();
    let (_dir, store) = pass_all(&p, &repo, None);
    repo.write(".soothfast-action/action.yml", "x");
    pull(
        &mut p,
        &repo,
        &store,
        None,
        &[".soothfast-action/action.yml"],
    );
    assert_eq!(carried(&p), ["rust:core", "rust:cli", "import:node"]);
}

fn empty_store(tag: &str) -> (TempDir, Store) {
    let dir = TempDir::new(tag);
    std::fs::create_dir_all(&dir).unwrap();
    let store = Store::at(dir.to_path_buf());
    (dir, store)
}

#[test]
fn a_touched_lane_carries_from_a_pull_request_pass_with_the_same_delta_only() {
    let repo = repo("carry-previous-head");
    let (_dir, store) = pass_all(&lanes(), &repo, None);
    repo.write("cli/src/lib.rs", "2");
    let changed = ["cli/src/lib.rs"];
    let mut p = lanes();
    pull(&mut p, &repo, &store, None, &changed);
    assert_eq!(carried(&p), ["rust:core", "import:node"]);

    pass_head(&repo, &store, &changed, "b1");
    let mut p = lanes();
    pull(&mut p, &repo, &store, None, &changed);
    assert_eq!(carried(&p), ["rust:core", "rust:cli", "import:node"]);
    assert_eq!(p.carried[1].commit, "feedface");
}

#[test]
fn a_base_that_moved_under_a_touched_input_runs_the_lane() {
    let repo = repo("carry-moved-base");
    let (_dir, store) = empty_store("carry-moved-base-store");
    repo.write("cli/src/lib.rs", "2");
    let changed = ["cli/src/lib.rs"];
    pass_head(&repo, &store, &changed, "b1");
    let mut p = lanes();
    pull_on(&mut p, &repo, &store, None, &changed, "b2");
    assert!(!p.carries("rust:cli"));
    pull_on(&mut p, &repo, &store, None, &changed, "b1");
    assert!(p.carries("rust:cli"));
}

#[test]
fn a_pull_request_pass_does_not_carry_to_a_head_that_changed_the_lane_again() {
    let repo = repo("carry-new-head");
    let (_dir, store) = empty_store("carry-new-head-store");
    repo.write("cli/src/lib.rs", "2");
    let changed = ["cli/src/lib.rs"];
    pass_head(&repo, &store, &changed, "b1");
    repo.write("cli/src/lib.rs", "3");
    let mut p = lanes();
    pull(&mut p, &repo, &store, None, &changed);
    assert!(!p.carries("rust:cli"));
}

#[test]
fn the_recorded_key_of_a_touched_lane_differs_from_the_default_branch_one() {
    let repo = repo("carry-recorded-key");
    let (_dir, store) = pass_all(&lanes(), &repo, None);
    repo.write("cli/src/lib.rs", "2");
    let mut p = lanes();
    pull(&mut p, &repo, &store, None, &["cli/src/lib.rs"]);
    let key = |p: &Plan, lane: &str| {
        p.recorded
            .iter()
            .find(|r| r.lane == lane)
            .unwrap()
            .key
            .clone()
    };
    let mut q = lanes();
    let files = Files::read(&repo.root).unwrap();
    q.decide(
        &inputs(&files, &repo),
        None,
        None,
        &|_| Some(String::new()),
        None,
    );
    assert_ne!(key(&p, "rust:cli"), key(&q, "rust:cli"));
    assert_eq!(key(&p, "rust:core"), key(&q, "rust:core"));
}

/// A lock where `core` reads `serde` and only `cli` reads `clap`.
fn lock_text(serde: &str, clap: &str) -> String {
    let crates = "registry+https://github.com/rust-lang/crates.io-index";
    format!(
        "version = 4\n\n[[package]]\nname = \"clap\"\nversion = \"{clap}\"\nsource = \"{crates}\"\n\n\
         [[package]]\nname = \"cli\"\nversion = \"0.1.0\"\ndependencies = [\n \"clap\",\n \"core\",\n]\n\n\
         [[package]]\nname = \"core\"\nversion = \"0.1.0\"\ndependencies = [\n \"serde\",\n]\n\n\
         [[package]]\nname = \"serde\"\nversion = \"{serde}\"\nsource = \"{crates}\"\n"
    )
}

#[test]
fn a_lock_change_moves_only_the_deltas_of_the_lanes_it_reaches() {
    let repo = repo("carry-lock-delta");
    repo.write("Cargo.lock", &lock_text("1.0.0", "4.0.0"));
    repo.git(&["add", "."]);
    repo.commit();
    let merge_base = repo.git(&["rev-parse", "HEAD"]);
    let deltas = |text: &str| {
        repo.write("Cargo.lock", text);
        let files = Files::read(&repo.root).unwrap();
        let inputs = inputs(&files, &repo).with_lock(Lock::parse(text).ok());
        let cell = OnceCell::new();
        let base = Base {
            root: &repo.root,
            merge_base: Some(&merge_base),
            lock: &cell,
        };
        ["rust:core", "rust:cli"].map(|id| {
            let package = id.strip_prefix("rust:").unwrap();
            lane_delta(
                &inputs,
                &inputs.rust(id, package).unwrap(),
                &["Cargo.lock"],
                &base,
            )
        })
    };
    let [core, cli] = deltas(&lock_text("1.0.0", "4.1.0"));
    assert_eq!(core, Some(String::new()));
    assert!(cli.is_some_and(|d| !d.is_empty()));
    let [core, _] = deltas(&lock_text("1.0.1", "4.0.0"));
    assert!(core.is_some_and(|d| !d.is_empty()));
    let [core, cli] = deltas("not a lock");
    assert!(core.is_some_and(|d| !d.is_empty()) && cli.is_some_and(|d| !d.is_empty()));
}

#[test]
fn a_base_lock_that_does_not_parse_falls_back_to_the_whole_file() {
    let repo = repo("carry-lock-delta-bad-base");
    repo.write("Cargo.lock", "not a lock");
    repo.git(&["add", "."]);
    repo.commit();
    let merge_base = repo.git(&["rev-parse", "HEAD"]);
    let text = lock_text("1.0.0", "4.0.0");
    repo.write("Cargo.lock", &text);
    let files = Files::read(&repo.root).unwrap();
    let inputs = inputs(&files, &repo).with_lock(Lock::parse(&text).ok());
    let cell = OnceCell::new();
    let base = Base {
        root: &repo.root,
        merge_base: Some(&merge_base),
        lock: &cell,
    };
    let core = inputs.rust("rust:core", "core").unwrap();
    let delta = lane_delta(&inputs, &core, &["Cargo.lock"], &base);
    let whole = base_delta(&repo.root, &merge_base, &["Cargo.lock"]);
    assert!(whole.as_ref().is_some_and(|d| !d.is_empty()));
    assert_eq!(delta, whole);
}
