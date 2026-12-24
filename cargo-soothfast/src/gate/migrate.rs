//! `gate migrate`: moves the entries of `soothfast-gate.lock` into records.

use std::path::Path;

use super::outcome::err;
use crate::gate_lock::{self, Entry, Record};
use crate::invoke;

pub(super) fn migrate_cmd(args: &[String]) -> i32 {
    if let Some(arg) = args.first() {
        return err(&format!("unknown gate migrate arg {arg:?}"));
    }
    let migrated = invoke::workspace_root()
        .map_err(|e| format!("failed to resolve workspace root: {e}"))
        .and_then(|root| migrate(&root));
    match migrated {
        Ok(()) => 0,
        Err(e) => err(&e),
    }
}

/// One record per entry, built from the entry alone so that two branches
/// migrating the same file write the same bytes. Nothing is superseded: the
/// records hold only metrics no other record does.
fn migrate(root: &Path) -> Result<(), String> {
    let lock = root.join(gate_lock::LOCKFILE);
    if !lock.exists() {
        println!("gate migrate: no {}, nothing to move", gate_lock::LOCKFILE);
        return Ok(());
    }
    let accepts = gate_lock::load(root)?;
    for (id, entry) in &accepts.entries {
        match unrecorded(id, entry, &accepts.records) {
            Some(record) => {
                let written = gate_lock::add(root, record)?;
                println!("gate migrate: {id} moved to {}", written.name);
            }
            None => println!("gate migrate: {id} is already held by records"),
        }
    }
    std::fs::remove_file(lock).map_err(|e| format!("{}: {e}", gate_lock::LOCKFILE))?;
    println!("gate migrate: deleted {}", gate_lock::LOCKFILE);
    Ok(())
}

/// The part of `entry` that no record of `id` holds.
fn unrecorded(id: &str, entry: &Entry, records: &[Record]) -> Option<Record> {
    let mut metrics = entry.metrics.clone();
    metrics.retain(|metric, _| {
        !records
            .iter()
            .any(|r| r.item == id && r.metrics.contains_key(metric))
    });
    (!metrics.is_empty()).then(|| Record {
        item: id.into(),
        base_fingerprint: entry.base_fingerprint.clone(),
        head_fingerprint: entry.head_fingerprint.clone(),
        metrics,
        justifications: entry.justifications.clone(),
        ..Record::default()
    })
}

#[cfg(test)]
mod tests;
