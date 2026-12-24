use super::*;
use crate::gate_lock::{Entry, add, write};
use crate::test::fixture::TempRepo;

fn record(repo: &TempRepo, item: &str, supersedes: &[&Record]) -> Record {
    let record = Record {
        item: item.into(),
        supersedes: supersedes.iter().map(|r| r.name.clone()).collect(),
        ..Record::default()
    };
    add(&repo.root, record).unwrap()
}

fn delete(repo: &TempRepo, record: &Record) {
    std::fs::remove_file(repo.root.join(DIR).join(&record.name)).unwrap();
}

fn path(record: &Record) -> String {
    format!("{DIR}/{}", record.name)
}

fn commit_all(repo: &TempRepo) {
    repo.git(&["add", "-A"]);
    repo.commit();
}

/// A commit holding a record that supersedes another, and an unrelated one.
fn seeded(name: &str) -> (TempRepo, Record, Record, Record) {
    let repo = TempRepo::new(name);
    let old = record(&repo, "pkg::a", &[]);
    let new = record(&repo, "pkg::a", &[&old]);
    let other = record(&repo, "pkg::b", &[]);
    commit_all(&repo);
    (repo, old, new, other)
}

/// The verdict on the work tree, and on it once committed.
fn verdicts(repo: &TempRepo) -> (Option<Vec<String>>, Option<Vec<String>>) {
    let uncommitted = removals(&repo.root, "HEAD", None).unwrap();
    commit_all(repo);
    let landed = removals(&repo.root, "HEAD^", Some("HEAD")).unwrap();
    (uncommitted, landed)
}

fn both(paths: Option<Vec<String>>) -> (Option<Vec<String>>, Option<Vec<String>>) {
    (paths.clone(), paths)
}

#[test]
fn removed_records_are_named_by_path() {
    let (repo, _, _, other) = seeded("removals-pure");
    delete(&repo, &other);
    assert_eq!(verdicts(&repo), both(Some(vec![path(&other)])));
}

#[test]
fn no_change_names_nothing() {
    let (repo, ..) = seeded("removals-none");
    repo.write("README.md", "two\n");
    assert_eq!(verdicts(&repo), both(Some(Vec::new())));
}

#[test]
fn an_added_record_is_refused() {
    let (repo, _, _, other) = seeded("removals-added");
    delete(&repo, &other);
    record(&repo, "pkg::c", &[]);
    assert_eq!(verdicts(&repo), both(None));
}

#[test]
fn a_changed_record_is_refused() {
    let (repo, _, _, other) = seeded("removals-changed");
    repo.write(&path(&other), "{\"item\": \"pkg::b\"}\n");
    assert_eq!(verdicts(&repo), both(None));
}

#[test]
fn a_removal_that_revives_a_superseded_record_is_refused() {
    let (repo, _, new, _) = seeded("removals-revive");
    delete(&repo, &new);
    assert_eq!(verdicts(&repo), both(None));
}

#[test]
fn removing_a_record_with_all_it_superseded_is_a_removal() {
    let (repo, old, new, _) = seeded("removals-both");
    delete(&repo, &old);
    delete(&repo, &new);
    let mut paths = vec![path(&old), path(&new)];
    paths.sort();
    assert_eq!(verdicts(&repo), both(Some(paths)));
}

#[test]
fn a_shrunken_lock_file_is_named_and_a_deleted_one_too() {
    let repo = TempRepo::new("removals-lock-file");
    let entry = || Entry {
        base_fingerprint: "b".into(),
        ..Entry::default()
    };
    let two = [("a".to_string(), entry()), ("b".to_string(), entry())];
    write(&repo.root, &two.into()).unwrap();
    commit_all(&repo);
    write(&repo.root, &[("a".to_string(), entry())].into()).unwrap();
    assert_eq!(verdicts(&repo), both(Some(vec![LOCKFILE.to_string()])));
    std::fs::remove_file(repo.root.join(LOCKFILE)).unwrap();
    assert_eq!(verdicts(&repo), both(Some(vec![LOCKFILE.to_string()])));
}

#[test]
fn a_bot_removal_merges_with_an_accept_on_another_branch() {
    let (repo, _, _, other) = seeded("removals-merge");
    repo.git(&["checkout", "-q", "-b", "bot"]);
    repo.git(&["branch", "human"]);
    delete(&repo, &other);
    commit_all(&repo);
    repo.git(&["checkout", "-q", "human"]);
    let added = record(&repo, "pkg::c", &[]);
    commit_all(&repo);
    repo.git(&[
        "-c",
        "user.name=t",
        "-c",
        "user.email=t@t",
        "merge",
        "-q",
        "--no-edit",
        "bot",
    ]);
    assert!(repo.root.join(path(&added)).exists());
    assert!(!repo.root.join(path(&other)).exists());
}

#[test]
fn a_removal_that_hands_a_metric_back_to_the_lock_file_is_refused() {
    let repo = TempRepo::new("removals-old-entry");
    let entry = Entry {
        metrics: [("ir".to_string(), 900.0)].into(),
        ..Entry::default()
    };
    write(&repo.root, &[("pkg::a".to_string(), entry)].into()).unwrap();
    let holding = |value: f64| Record {
        item: "pkg::a".into(),
        metrics: [("ir".to_string(), value)].into(),
        ..Record::default()
    };
    let first = add(&repo.root, holding(100.0)).unwrap();
    let second = add(&repo.root, holding(200.0)).unwrap();
    commit_all(&repo);
    delete(&repo, &first);
    assert_eq!(verdicts(&repo), both(Some(vec![path(&first)])));
    delete(&repo, &second);
    assert_eq!(verdicts(&repo), both(None));
}
