//! Dropping the accepts a saved baseline has absorbed.

use std::collections::BTreeSet;
use std::path::Path;

use super::file::{prune_absorbed, read};
use super::{DIR, Entries, LOCKFILE, Record, records, write};
use crate::invoke::Run;

/// Drop what `run`, just saved as a baseline, has absorbed, one line each.
/// Best effort: a save never fails because of an accept.
pub fn absorb(root: &Path, run: &Run) {
    // An unreadable lock file cannot be cleared of what a deletion would revive.
    let Ok(entries) = read(root) else {
        return;
    };
    let records = records::read(root).unwrap_or_default();
    let dropped = absorbed(&records, run);
    let stuck = drop_entries(root, run, &entries, &dropped);
    for record in dropped.into_iter().filter(|r| !stuck.contains(&r.item)) {
        if std::fs::remove_file(root.join(DIR).join(&record.name)).is_ok() {
            println!(
                "{DIR}/{}: {} absorbed into the new baseline, record removed",
                record.name, record.item
            );
        }
    }
}

/// The records whose head is the code `run` measured, with every record they
/// supersede, so that no deletion brings an older ceiling back.
fn absorbed<'a>(records: &'a [Record], run: &Run) -> Vec<&'a Record> {
    let measured = |r: &Record| {
        run.items
            .get(&r.item)
            .is_some_and(|m| m.fingerprint == r.head_fingerprint)
    };
    let mut names: BTreeSet<&str> = BTreeSet::new();
    let mut queue: Vec<&Record> = records.iter().filter(|r| measured(r)).collect();
    while let Some(record) = queue.pop() {
        if names.insert(&record.name) {
            queue.extend(records.iter().filter(|older| {
                older.item == record.item && record.supersedes.contains(&older.name)
            }));
        }
    }
    records
        .iter()
        .filter(|r| names.contains(r.name.as_str()))
        .collect()
}

/// Drop the [`LOCKFILE`] entries `run` absorbed, and those that a dropped
/// record would hand a metric back to. Returns the benches whose records must
/// stay because such an entry could not be dropped.
fn drop_entries(
    root: &Path,
    run: &Run,
    entries: &Entries,
    dropped: &[&Record],
) -> BTreeSet<String> {
    let (mut pruned, mut removed) = prune_absorbed(entries, run);
    let hidden: BTreeSet<String> = dropped
        .iter()
        .filter(|record| {
            entries
                .get(&record.item)
                .is_some_and(|e| record.metrics.keys().any(|m| e.metrics.contains_key(m)))
        })
        .map(|record| record.item.clone())
        .collect();
    for item in &hidden {
        if pruned.remove(item).is_some() {
            removed.push(item.clone());
        }
    }
    if removed.is_empty() {
        return BTreeSet::new();
    }
    if write(root, &pruned).is_err() {
        return hidden;
    }
    for id in removed {
        println!("{LOCKFILE}: {id} absorbed into the new baseline, entry removed");
    }
    BTreeSet::new()
}

#[cfg(test)]
mod tests;
