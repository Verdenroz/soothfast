//! Moving the entries of `soothfast-gate.lock` into records.

use std::path::Path;

use super::{Entry, LOCKFILE, Record, add, load};

/// Each entry's bench and the record it moved to, `None` where records held it
/// already.
type Moves = Vec<(String, Option<String>)>;

/// Write a record per [`LOCKFILE`] entry and delete the file; `None` when there
/// is no file. A record is built from its entry alone, so that two branches
/// migrating the same file write the same bytes. It supersedes nothing, since
/// it holds only metrics no other record does.
pub fn migrate(root: &Path) -> Result<Option<Moves>, String> {
    let lock = root.join(LOCKFILE);
    if !lock.exists() {
        return Ok(None);
    }
    let accepts = load(root)?;
    let mut moves = Moves::new();
    for (id, entry) in &accepts.entries {
        let written = unrecorded(id, entry, &accepts.records)
            .map(|record| add(root, record))
            .transpose()?;
        moves.push((id.clone(), written.map(|record| record.name)));
    }
    std::fs::remove_file(lock).map_err(|e| format!("{LOCKFILE}: {e}"))?;
    Ok(Some(moves))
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
