//! Accepting on two branches and merging them with plain git.

use std::collections::BTreeMap;

use serde_json::{Value, json};

use super::Reviewed;
use crate::gate::compare::{CompareCtx, FailedMetric, compare};
use crate::gate::test_support::ctx;
use crate::gate_lock;
use crate::invoke::{ItemMetrics, Run};
use crate::test::fixture::TempRepo;

const A: &str = "pkg::a";
const B: &str = "pkg::b";

fn run(items: &[(&str, u64)]) -> Run {
    let mut run = Run::default();
    for (id, ir) in items {
        let metrics = ItemMetrics {
            fingerprint: "head".into(),
            ir: Some(*ir),
            ..ItemMetrics::default()
        };
        run.items.insert(id.to_string(), metrics);
    }
    run
}

fn reference(items: &[(&str, u64)]) -> Value {
    let items: serde_json::Map<String, Value> = items
        .iter()
        .map(|(id, ir)| {
            let item = json!({ "fingerprint": "base", "callgrind": { "ir": ir } });
            (id.to_string(), item)
        })
        .collect();
    json!({ "version": 1, "items": items })
}

/// The failures of `head` against every `base` item costing 1000.
fn failures(repo: &TempRepo, base: &[(&str, u64)], head: &[(&str, u64)]) -> u32 {
    let accepts = gate_lock::load(&repo.root).unwrap();
    let ctx = CompareCtx {
        accepted: accepts.entries,
        records: accepts.records,
        ..ctx()
    };
    let (mut ids, mut failed, mut near) = (Vec::new(), Vec::new(), Vec::new());
    compare(
        &reference(base),
        &run(head),
        "",
        &ctx,
        &mut ids,
        &mut failed,
        &mut near,
    )
}

/// What `gate accept` writes for `id` measured at `ir` against 1000.
fn accept(repo: &TempRepo, id: &str, ir: u64) {
    let records = gate_lock::load(&repo.root).unwrap().records;
    let metric = FailedMetric {
        id: id.into(),
        metric: "callgrind_ir".into(),
        old_value: 1000.0,
        new_value: ir as f64,
    };
    let by_id = BTreeMap::from([(id, vec![&metric])]);
    let reviewed = Reviewed {
        reference: &reference(&[(id, 1000)]),
        current: &run(&[(id, ir)]),
        justification: "reviewed",
    };
    reviewed.write(&repo.root, &records, &by_id).unwrap();
}

fn commit_all(repo: &TempRepo) {
    repo.git(&["add", "-A"]);
    repo.commit();
}

fn merge(repo: &TempRepo, branch: &str) {
    repo.git(&[
        "-c",
        "user.name=t",
        "-c",
        "user.email=t@t",
        "merge",
        "-q",
        "--no-edit",
        branch,
    ]);
}

/// A repository on branch `one`, with `two` at the same commit.
fn forked(name: &str, seed: impl FnOnce(&TempRepo)) -> TempRepo {
    let repo = TempRepo::new(name);
    repo.write("README.md", "one\n");
    seed(&repo);
    commit_all(&repo);
    repo.git(&["checkout", "-q", "-b", "one"]);
    repo.git(&["branch", "two"]);
    repo
}

/// Commit `one` and `two` on their branches, then merge `two` into `one`.
fn on_both(repo: &TempRepo, one: impl FnOnce(&TempRepo), two: impl FnOnce(&TempRepo)) {
    one(repo);
    commit_all(repo);
    repo.git(&["checkout", "-q", "two"]);
    two(repo);
    commit_all(repo);
    repo.git(&["checkout", "-q", "one"]);
    merge(repo, "two");
}

fn records(repo: &TempRepo) -> Vec<gate_lock::Record> {
    gate_lock::load(&repo.root).unwrap().records
}

fn lock_file(repo: &TempRepo) {
    let entry = gate_lock::Entry {
        base_fingerprint: "base".into(),
        metrics: [("callgrind_ir".to_string(), 1200.0)].into(),
        ..gate_lock::Entry::default()
    };
    gate_lock::write(&repo.root, &[("pkg::old".to_string(), entry)].into()).unwrap();
}

#[test]
fn two_branches_accepting_different_benches_merge() {
    let repo = forked("accept-different", lock_file);
    on_both(&repo, |r| accept(r, A, 1500), |r| accept(r, B, 1500));
    let both = [(A, 1000), (B, 1000)];
    assert_eq!(failures(&repo, &both, &[(A, 1500), (B, 1500)]), 0);
}

#[test]
fn the_first_accept_ever_on_two_branches_merges() {
    let repo = forked("accept-first", |_| {});
    on_both(&repo, |r| accept(r, A, 1500), |r| accept(r, B, 1500));
    assert_eq!(records(&repo).len(), 2);
    assert!(!repo.root.join(gate_lock::LOCKFILE).exists());
}

#[test]
fn two_branches_accepting_one_bench_get_the_higher_ceiling_not_the_sum() {
    let repo = forked("accept-same", |_| {});
    on_both(&repo, |r| accept(r, A, 1500), |r| accept(r, A, 1400));
    assert_eq!(records(&repo).len(), 2);
    let base = [(A, 1000)];
    assert_eq!(failures(&repo, &base, &[(A, 1500)]), 0);
    assert_eq!(failures(&repo, &base, &[(A, 1900)]), 1);
}

#[test]
fn a_second_accept_at_a_lower_value_lowers_the_ceiling() {
    let repo = forked("accept-again", |_| {});
    accept(&repo, A, 1500);
    let first = records(&repo).remove(0);
    accept(&repo, A, 1200);
    let second = records(&repo)
        .into_iter()
        .find(|r| r.name != first.name)
        .unwrap();
    assert_eq!(second.supersedes, vec![first.name]);
    assert_eq!(second.reference["callgrind_ir"], 1000.0);
    assert_eq!(second.head_fingerprint, "head");
    assert_eq!(failures(&repo, &[(A, 1000)], &[(A, 1500)]), 1);
    assert_eq!(failures(&repo, &[(A, 1000)], &[(A, 1200)]), 0);
}

#[test]
fn an_accept_leaves_the_lock_file_and_earlier_records_alone() {
    let repo = forked("accept-add-only", |r| {
        lock_file(r);
        accept(r, A, 1500);
    });
    accept(&repo, A, 1600);
    accept(&repo, "pkg::old", 1700);
    let changed = repo.git(&["status", "--porcelain", "--untracked-files=all"]);
    assert_eq!(changed.lines().count(), 2, "{changed}");
    assert!(changed.lines().all(|l| l.starts_with("??")), "{changed}");
}
