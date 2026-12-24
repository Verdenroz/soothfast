use super::*;
use crate::gate_lock::{Entries, Justification};
use crate::test::fixture::TempRepo;

fn entry(metrics: &[(&str, f64)]) -> Entry {
    let justification = |text: &str| Justification {
        text: text.into(),
        accepted_unix: 7,
    };
    Entry {
        base_fingerprint: "base".into(),
        head_fingerprint: "head".into(),
        metrics: metrics.iter().map(|(k, v)| (k.to_string(), *v)).collect(),
        justifications: vec![justification("first"), justification("again")],
    }
}

fn seeded(name: &str) -> TempRepo {
    let repo = TempRepo::new(name);
    let entries: Entries = [
        (
            "pkg::a".to_string(),
            entry(&[("ir", 10.0), ("allocs", 2.0)]),
        ),
        ("pkg::b".to_string(), entry(&[("ir", 20.0)])),
    ]
    .into();
    gate_lock::write(&repo.root, &entries).unwrap();
    repo
}

fn commit_all(repo: &TempRepo) {
    repo.git(&["add", "-A"]);
    repo.commit();
}

fn records(repo: &TempRepo) -> Vec<Record> {
    gate_lock::load(&repo.root).unwrap().records
}

#[test]
fn entries_move_to_records_and_the_lock_file_goes() {
    let repo = seeded("migrate-moves");
    migrate(&repo.root).unwrap();
    assert!(!repo.root.join(gate_lock::LOCKFILE).exists());
    let moved = records(&repo);
    let a = moved.iter().find(|r| r.item == "pkg::a").unwrap();
    assert_eq!(a.metrics, entry(&[("ir", 10.0), ("allocs", 2.0)]).metrics);
    assert_eq!(a.justifications, entry(&[]).justifications);
    assert!(a.reference.is_empty() && a.supersedes.is_empty());
    assert_eq!(moved.len(), 2);
    migrate(&repo.root).unwrap();
    assert_eq!(records(&repo), moved);
}

#[test]
fn a_metric_a_record_holds_is_left_out() {
    let repo = seeded("migrate-held");
    let held = |item: &str| Record {
        item: item.into(),
        metrics: [("ir".to_string(), 5.0)].into(),
        ..Record::default()
    };
    gate_lock::add(&repo.root, held("pkg::a")).unwrap();
    gate_lock::add(&repo.root, held("pkg::b")).unwrap();
    migrate(&repo.root).unwrap();
    let all = records(&repo);
    let added: Vec<&Record> = all
        .iter()
        .filter(|r| !r.justifications.is_empty())
        .collect();
    assert_eq!(added.len(), 1);
    assert_eq!(added[0].metrics, entry(&[("allocs", 2.0)]).metrics);
}

#[test]
fn an_unreadable_record_stops_the_migration() {
    let repo = seeded("migrate-bad");
    repo.write(&format!("{}/a@0000000000000000.json", gate_lock::DIR), "{");
    assert!(
        migrate(&repo.root)
            .unwrap_err()
            .contains("a@0000000000000000")
    );
    assert!(repo.root.join(gate_lock::LOCKFILE).exists());
}

#[test]
fn two_branches_migrating_the_same_file_merge() {
    let repo = seeded("migrate-merge");
    commit_all(&repo);
    repo.git(&["checkout", "-q", "-b", "one"]);
    repo.git(&["branch", "two"]);
    migrate(&repo.root).unwrap();
    commit_all(&repo);
    let one = records(&repo);
    repo.git(&["checkout", "-q", "two"]);
    migrate(&repo.root).unwrap();
    repo.write("README.md", "two\n");
    commit_all(&repo);
    repo.git(&["checkout", "-q", "one"]);
    repo.git(&[
        "-c",
        "user.name=t",
        "-c",
        "user.email=t@t",
        "merge",
        "-q",
        "--no-edit",
        "two",
    ]);
    assert_eq!(records(&repo), one);
    assert!(!repo.root.join(gate_lock::LOCKFILE).exists());
}
