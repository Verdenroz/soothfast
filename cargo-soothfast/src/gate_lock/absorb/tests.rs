use super::*;
use crate::gate_lock::{Entry, add};
use crate::invoke::ItemMetrics;
use crate::test::fixture::TempDir;

const ID: &str = "pkg::bench";

fn record(root: &Path, head: &str, value: f64, supersedes: &[&Record]) -> Record {
    let record = Record {
        item: ID.into(),
        head_fingerprint: head.into(),
        metrics: [("ir".to_string(), value)].into(),
        supersedes: supersedes.iter().map(|r| r.name.clone()).collect(),
        ..Record::default()
    };
    add(root, record).unwrap()
}

fn measured(fingerprint: &str) -> Run {
    let mut run = Run::default();
    let metrics = ItemMetrics {
        fingerprint: fingerprint.into(),
        ..ItemMetrics::default()
    };
    run.items.insert(ID.into(), metrics);
    run
}

fn left(root: &Path) -> Vec<Record> {
    records::read(root).unwrap()
}

#[test]
fn an_absorbed_record_takes_what_it_superseded_with_it() {
    let root = TempDir::new("absorb-chain");
    let first = record(&root, "one", 300.0, &[]);
    let second = record(&root, "two", 200.0, &[&first]);
    record(&root, "three", 100.0, &[&second]);
    let open = record(&root, "open", 50.0, &[]);
    absorb(&root, &measured("three"));
    assert_eq!(left(&root), vec![open]);
}

#[test]
fn a_record_of_other_code_stays() {
    let root = TempDir::new("absorb-other");
    let first = record(&root, "one", 300.0, &[]);
    absorb(&root, &measured("two"));
    assert_eq!(left(&root), vec![first]);
}

#[test]
fn the_lock_file_loses_absorbed_entries_and_those_a_record_hid() {
    let root = TempDir::new("absorb-entries");
    std::fs::create_dir_all(&*root).unwrap();
    let entry = |head: &str| Entry {
        head_fingerprint: head.into(),
        metrics: [("ir".to_string(), 900.0)].into(),
        ..Entry::default()
    };
    let entries: Entries = [
        (ID.to_string(), entry("older")),
        ("pkg::open".to_string(), entry("open")),
    ]
    .into();
    write(&root, &entries).unwrap();
    record(&root, "now", 100.0, &[]);
    absorb(&root, &measured("now"));
    assert_eq!(left(&root), Vec::new());
    let kept: Vec<String> = read(&root).unwrap().into_keys().collect();
    assert_eq!(kept, ["pkg::open"]);
}

#[test]
fn a_record_stays_when_the_entry_it_hides_cannot_be_dropped() {
    use std::os::unix::fs::PermissionsExt;

    let root = TempDir::new("absorb-read-only");
    std::fs::create_dir_all(&*root).unwrap();
    let entry = Entry {
        metrics: [("ir".to_string(), 900.0)].into(),
        ..Entry::default()
    };
    write(&root, &[(ID.to_string(), entry)].into()).unwrap();
    let kept = record(&root, "now", 100.0, &[]);
    let lock = root.join(LOCKFILE);
    std::fs::set_permissions(&lock, std::fs::Permissions::from_mode(0o444)).unwrap();
    absorb(&root, &measured("now"));
    assert_eq!(left(&root), vec![kept]);
}
