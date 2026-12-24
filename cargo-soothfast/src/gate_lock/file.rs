//! `soothfast-gate.lock`, the single-file form of the accepted entries.

use std::path::Path;

use serde_json::{Value, json};

use super::{Entries, Entry, justifications, justifications_json, numbers};
use crate::invoke::Run;

/// Lockfile name, resolved relative to the workspace root.
pub const LOCKFILE: &str = "soothfast-gate.lock";

/// Read accepted entries from `root`'s lockfile; a missing file is an empty
/// map, not an error (a fresh repo has accepted nothing yet).
pub fn read(root: &Path) -> Result<Entries, String> {
    let path = root.join(LOCKFILE);
    if !path.exists() {
        return Ok(Entries::new());
    }
    parse(&std::fs::read_to_string(&path).map_err(|e| e.to_string())?)
}

/// The entries committed at `rev` beside `root`; none when `rev` has no
/// lockfile.
pub fn at(root: &Path, rev: &str) -> Result<Entries, String> {
    let spec = format!("{rev}:./{LOCKFILE}");
    let listed = crate::invoke::git_in(root, &["ls-tree", "--name-only", rev, "--", LOCKFILE])
        .map_err(|e| e.to_string())?;
    if listed.trim().is_empty() {
        return Ok(Entries::new());
    }
    parse(&crate::invoke::git_in(root, &["show", &spec]).map_err(|e| e.to_string())?)
}

/// Whether `head` only drops entries of `base`, keeping every other one
/// exactly as it was: the one change to the lock a bot may land, since an
/// accept added or changed stays a human decision.
pub fn only_removes(base: &Entries, head: &Entries) -> bool {
    head.len() < base.len() && head.iter().all(|(id, entry)| base.get(id) == Some(entry))
}

fn parse(text: &str) -> Result<Entries, String> {
    let doc: Value = serde_json::from_str(text).map_err(|e| e.to_string())?;
    let mut entries = Entries::new();
    let Some(map) = doc["entries"].as_object() else {
        return Ok(entries);
    };
    for (id, v) in map {
        entries.insert(
            id.clone(),
            Entry {
                base_fingerprint: v["base_fingerprint"].as_str().unwrap_or("").to_string(),
                head_fingerprint: v["head_fingerprint"].as_str().unwrap_or("").to_string(),
                metrics: numbers(&v["metrics"]),
                justifications: justifications(&v["justifications"]),
            },
        );
    }
    Ok(entries)
}

/// Persist `entries` to `root`'s lockfile as stable, pretty-printed JSON.
pub fn write(root: &Path, entries: &Entries) -> Result<(), String> {
    let mut map = serde_json::Map::new();
    for (id, e) in entries {
        map.insert(
            id.clone(),
            json!({
                "base_fingerprint": e.base_fingerprint,
                "head_fingerprint": e.head_fingerprint,
                "metrics": e.metrics,
                "justifications": justifications_json(&e.justifications),
            }),
        );
    }
    let doc = json!({ "version": 1, "entries": map });
    let text = serde_json::to_string_pretty(&doc).map_err(|e| e.to_string())?;
    std::fs::write(root.join(LOCKFILE), text + "\n").map_err(|e| e.to_string())
}

/// Drop entries whose `head_fingerprint` matches the id's fingerprint in a
/// freshly-saved baseline `run` — the bench's workload hasn't changed since
/// the accept, and the baseline now carries the accepted cost as the norm,
/// so the override is no longer needed. Returns the pruned map and the
/// dropped ids, for the caller to log.
pub fn prune_absorbed(entries: &Entries, run: &Run) -> (Entries, Vec<String>) {
    let mut pruned = entries.clone();
    let mut removed = Vec::new();
    for (id, entry) in entries {
        if run
            .items
            .get(id)
            .is_some_and(|m| m.fingerprint == entry.head_fingerprint)
        {
            pruned.remove(id);
            removed.push(id.clone());
        }
    }
    (pruned, removed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gate_lock::Justification;

    #[test]
    fn only_a_pure_removal_counts() {
        let base: Entries = [("a", entry("b1", "h1", &[])), ("b", entry("b2", "h2", &[]))]
            .into_iter()
            .map(|(k, v)| (k.to_string(), v))
            .collect();
        let mut head = base.clone();
        head.remove("a");
        assert!(only_removes(&base, &head));
        assert!(!only_removes(&base, &base));
        let mut changed = head.clone();
        changed.get_mut("b").unwrap().head_fingerprint = "other".into();
        assert!(!only_removes(&base, &changed));
        let mut added = head.clone();
        added.insert("c".into(), entry("b3", "h3", &[]));
        added.remove("b");
        assert!(!only_removes(&base, &added));
    }
    use crate::invoke::ItemMetrics;

    fn entry(base_fp: &str, head_fp: &str, metrics: &[(&str, f64)]) -> Entry {
        Entry {
            base_fingerprint: base_fp.into(),
            head_fingerprint: head_fp.into(),
            metrics: metrics.iter().map(|(k, v)| (k.to_string(), *v)).collect(),
            justifications: vec![Justification {
                text: "test".into(),
                accepted_unix: 1,
            }],
        }
    }

    #[test]
    fn read_write_round_trips() {
        let dir = std::env::temp_dir().join(format!(
            "soothfast-gate-lock-test-{}-{}",
            std::process::id(),
            line!()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let mut entries = Entries::new();
        entries.insert(
            "pkg::bench".into(),
            entry("base-fp", "head-fp", &[("instructions", 100.0)]),
        );
        write(&dir, &entries).unwrap();
        let read_back = read(&dir).unwrap();
        assert_eq!(read_back, entries);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn missing_lockfile_is_empty() {
        let dir = std::env::temp_dir().join(format!(
            "soothfast-gate-lock-missing-{}-{}",
            std::process::id(),
            line!()
        ));
        assert_eq!(read(&dir).unwrap(), Entries::new());
    }

    #[test]
    fn prune_drops_entries_absorbed_by_a_new_baseline() {
        let mut entries = Entries::new();
        entries.insert(
            "pkg::absorbed".into(),
            entry("base-fp", "new-head-fp", &[("instructions", 100.0)]),
        );
        entries.insert(
            "pkg::still-open".into(),
            entry("base-fp", "other-head-fp", &[("instructions", 50.0)]),
        );
        let mut run = Run::default();
        run.items.insert(
            "pkg::absorbed".into(),
            ItemMetrics {
                fingerprint: "new-head-fp".into(),
                ..Default::default()
            },
        );
        let (pruned, removed) = prune_absorbed(&entries, &run);
        assert_eq!(removed, vec!["pkg::absorbed".to_string()]);
        assert!(!pruned.contains_key("pkg::absorbed"));
        assert!(pruned.contains_key("pkg::still-open"));
    }
}
