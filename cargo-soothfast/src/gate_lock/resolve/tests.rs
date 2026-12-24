use super::*;
use crate::gate_lock::{Entries, Entry, Justification};

const ID: &str = "pkg::bench";

fn record(name: &str, value: f64, supersedes: &[&str]) -> Record {
    Record {
        name: name.into(),
        item: ID.into(),
        base_fingerprint: "base".into(),
        metrics: [("ir".to_string(), value)].into(),
        reference: [("ir".to_string(), 100.0)].into(),
        justifications: vec![Justification {
            text: name.into(),
            accepted_unix: 1,
        }],
        supersedes: supersedes.iter().map(|s| s.to_string()).collect(),
        ..Record::default()
    }
}

fn entries(value: f64) -> Entries {
    let entry = Entry {
        base_fingerprint: "base".into(),
        metrics: [("ir".to_string(), value), ("allocs".to_string(), 4.0)].into(),
        ..Entry::default()
    };
    [(ID.to_string(), entry)].into()
}

fn ask(metric: &'static str) -> Ask<'static> {
    Ask {
        id: ID,
        metric,
        base_fingerprint: "base",
        reference: Some(100.0),
        limit_pct: 5.0,
    }
}

fn accepts(entries: &Entries, records: &[Record]) -> Accepts {
    Accepts {
        entries: entries.clone(),
        records: records.to_vec(),
    }
}

fn value(entries: &Entries, records: &[Record], ask: &Ask) -> Option<f64> {
    accepts(entries, records).ceiling(ask).map(|c| c.value)
}

#[test]
fn the_ceiling_is_one_sided_around_the_accepted_value() {
    let entries = entries(200.0);
    let accepts = accepts(&entries, &[]);
    let ceiling = accepts.ceiling(&ask("ir")).unwrap();
    assert!(ceiling.allows(210.0, 5.0));
    assert!(ceiling.allows(1.0, 5.0));
    assert!(!ceiling.allows(211.0, 5.0));
    assert_eq!(ceiling.file, LOCKFILE);
}

#[test]
fn another_base_or_metric_is_not_covered() {
    let entries = entries(200.0);
    let moved = Ask {
        base_fingerprint: "other",
        ..ask("ir")
    };
    assert_eq!(value(&entries, &[], &moved), None);
    assert_eq!(value(&entries, &[record("a", 120.0, &[])], &moved), None);
    assert_eq!(value(&entries, &[], &ask("wakes")), None);
    assert!(accepts(&entries, &[]).holds(ID, "ir"));
    assert!(!accepts(&entries, &[]).holds(ID, "wakes"));
}

#[test]
fn a_record_wins_over_the_lock_file_for_the_metrics_it_holds() {
    let entries = entries(200.0);
    let records = [record("a", 120.0, &[])];
    assert_eq!(value(&entries, &records, &ask("ir")), Some(120.0));
    assert_eq!(value(&entries, &records, &ask("allocs")), Some(4.0));
}

#[test]
fn a_later_lower_accept_lowers_the_ceiling() {
    let records = [record("a", 200.0, &[]), record("b", 120.0, &["a"])];
    let accepts = accepts(&Entries::new(), &records);
    let ceiling = accepts.ceiling(&ask("ir")).unwrap();
    assert_eq!(ceiling.value, 120.0);
    assert_eq!(ceiling.file, format!("{DIR}/b"));
    assert_eq!(ceiling.justification, Some("b"));
}

#[test]
fn superseding_one_metric_leaves_the_others_accepted() {
    let mut first = record("a", 200.0, &[]);
    first.metrics.insert("allocs".into(), 4.0);
    let records = [first, record("b", 120.0, &["a"])];
    let empty = Entries::new();
    assert_eq!(value(&empty, &records, &ask("ir")), Some(120.0));
    assert_eq!(value(&empty, &records, &ask("allocs")), Some(4.0));
}

#[test]
fn the_highest_of_two_live_records_applies_alone() {
    let records = [record("a", 130.0, &[]), record("b", 120.0, &[])];
    assert_eq!(value(&Entries::new(), &records, &ask("ir")), Some(130.0));
}

#[test]
fn a_cheaper_reference_is_not_covered_unless_the_check_is_skipped() {
    let records = [record("a", 120.0, &[])];
    let empty = Entries::new();
    let at = |reference| Ask {
        reference,
        ..ask("ir")
    };
    assert_eq!(value(&empty, &records, &at(Some(95.0))), Some(120.0));
    assert_eq!(value(&empty, &records, &at(Some(94.0))), None);
    assert_eq!(value(&empty, &records, &at(None)), Some(120.0));
}

#[test]
fn walltime_is_not_held_to_the_reviewed_reference() {
    let mut walltime = record("a", 0.0, &[]);
    walltime.metrics = [("walltime_median_ns".to_string(), 120.0)].into();
    walltime.reference = [("walltime_median_ns".to_string(), 100.0)].into();
    let records = [walltime];
    let faster_machine = Ask {
        reference: Some(40.0),
        ..ask("walltime_median_ns")
    };
    assert_eq!(
        value(&Entries::new(), &records, &faster_machine),
        Some(120.0)
    );
}
