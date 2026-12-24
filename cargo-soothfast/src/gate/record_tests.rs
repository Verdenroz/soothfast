//! `gate` with accept records.

use serde_json::json;

use super::compare::CompareCtx;
use super::test_support::{ctx, gate_failures_with, reference, run_with};
use crate::gate_lock::{self, Record};
use crate::invoke::{ItemMetrics, Run};
use crate::test::fixture::TempDir;

const ID: &str = "pkg::bt_base_to_htf_index";

fn record(value: f64) -> Record {
    Record {
        name: "a".into(),
        item: ID.into(),
        base_fingerprint: "fp".into(),
        metrics: [("callgrind_ir".to_string(), value)].into(),
        reference: [("callgrind_ir".to_string(), 1000.0)].into(),
        ..Record::default()
    }
}

fn base(ir: u64) -> serde_json::Value {
    reference(json!({ "fingerprint": "fp", "callgrind": { "ir": ir } }))
}

fn head(ir: u64) -> Run {
    run_with(ItemMetrics {
        fingerprint: "fp2".into(),
        ir: Some(ir),
        ..ItemMetrics::default()
    })
}

fn failures(reference_ir: u64, ir: u64, records: Vec<Record>, ratchet: bool) -> u32 {
    let ctx = CompareCtx {
        records,
        ratchet,
        ..ctx()
    };
    gate_failures_with(&base(reference_ir), &head(ir), ctx).0
}

#[test]
fn a_record_suppresses_the_fail_it_was_reviewed_for() {
    assert_eq!(failures(1000, 1500, vec![record(1500.0)], false), 0);
    assert_eq!(failures(1000, 1500, Vec::new(), false), 1);
}

#[test]
fn a_cheaper_base_is_no_longer_covered() {
    assert_eq!(failures(800, 1500, vec![record(1500.0)], false), 1);
}

#[test]
fn the_ratchet_keeps_the_accepted_value_as_its_ceiling() {
    assert_eq!(failures(800, 1500, vec![record(1500.0)], true), 0);
    assert_eq!(failures(800, 1700, vec![record(1500.0)], true), 1);
}

#[test]
fn an_unmatched_fingerprint_is_not_accepted() {
    let moved = Record {
        base_fingerprint: "other".into(),
        ..record(1500.0)
    };
    assert_eq!(failures(1000, 1500, vec![moved], false), 1);
}

#[test]
fn accepts_are_not_added_up() {
    let second = Record {
        name: "b".into(),
        ..record(1400.0)
    };
    let both = || vec![record(1500.0), second.clone()];
    assert_eq!(failures(1000, 1500, both(), false), 0);
    assert_eq!(failures(1000, 1900, both(), false), 1);
}

#[test]
fn a_record_that_does_not_apply_softens_no_walltime() {
    let walltime = |records| {
        let old = reference(json!({
            "fingerprint": "fp",
            "callgrind": { "ir": 1000 },
            "walltime": { "median_ns": 100.0 },
        }));
        let run = run_with(ItemMetrics {
            fingerprint: "fp2".into(),
            ir: Some(1300),
            median_ns: Some(130.0),
            ..ItemMetrics::default()
        });
        let ctx = CompareCtx { records, ..ctx() };
        gate_failures_with(&old, &run, ctx).0
    };
    assert_eq!(walltime(vec![record(1300.0)]), 0);
    let stale = Record {
        base_fingerprint: "other".into(),
        ..record(1300.0)
    };
    assert_eq!(walltime(vec![stale]), 2);
}

#[test]
fn an_unreadable_record_leaves_the_gate_accepting_nothing() {
    let root = TempDir::new("gate-bad-record");
    std::fs::create_dir_all(root.join(gate_lock::DIR)).unwrap();
    let path = root.join(gate_lock::DIR).join("a@0000000000000000.json");
    std::fs::write(path, "{").unwrap();
    let entry = gate_lock::Entry {
        base_fingerprint: "fp".into(),
        metrics: [("callgrind_ir".to_string(), 1500.0)].into(),
        ..gate_lock::Entry::default()
    };
    gate_lock::write(&root, &[(ID.to_string(), entry)].into()).unwrap();
    assert!(
        gate_lock::load(&root)
            .unwrap_err()
            .contains("@0000000000000000")
    );
    let accepts = gate_lock::load_or_warn(&root);
    assert!(accepts.entries.is_empty() && accepts.records.is_empty());
}
