//! Folds the lanes' files into one proposal. They are a pull request's own
//! output, so an entry the accept contract does not allow is left out.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use serde_json::Value;

use super::{DocsEntry, Proposal};
use crate::gate_lock;

const ITEM_CHARS: usize = 500;
const METRIC_CHARS: usize = 40;
const FINGERPRINT_CHARS: usize = 16;
const SUPERSEDES: usize = 100;
const SLUG_CHARS: usize = 120;
const FILE_LIMIT: u64 = 4 << 20;

/// By item; `None` marks one two lanes disagree about.
type Gate = BTreeMap<String, Option<gate_lock::Record>>;
type Docs = BTreeMap<String, Option<DocsEntry>>;

/// Every `*.accept` entry under `dir`, sorted by item.
pub fn read(dir: &Path) -> Proposal {
    let (mut gate, mut docs) = (Gate::new(), Docs::new());
    for file in files(dir) {
        let small = fs::metadata(&file).is_ok_and(|m| m.len() <= FILE_LIMIT);
        let text = small.then(|| fs::read_to_string(&file).ok()).flatten();
        for line in text.unwrap_or_default().lines() {
            let Ok(entry) = serde_json::from_str::<Value>(line) else {
                continue;
            };
            if let Some(found) = gate_entry(&entry["gate"]) {
                merge_gate(&mut gate, found);
            }
            if let Some(found) = docs_entry(&entry["docs"]) {
                merge_docs(&mut docs, found);
            }
        }
    }
    Proposal {
        gate: gate.into_values().flatten().collect(),
        docs: docs.into_values().flatten().collect(),
    }
}

/// The `*.accept` files under `dir`, by path; symlinks are not followed.
fn files(dir: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut pending = vec![dir.to_path_buf()];
    while let Some(d) = pending.pop() {
        for entry in fs::read_dir(&d).into_iter().flatten().flatten() {
            let path = entry.path();
            match entry.file_type() {
                Ok(kind) if kind.is_dir() => pending.push(path),
                Ok(kind) if kind.is_file() && path.extension().is_some_and(|e| e == "accept") => {
                    found.push(path);
                }
                _ => {}
            }
        }
    }
    found.sort();
    found
}

fn merge_gate(gate: &mut Gate, found: gate_lock::Record) {
    let seen = gate
        .entry(found.item.clone())
        .or_insert_with(|| Some(found.clone()));
    if seen.as_ref().is_some_and(|s| *s != found) {
        *seen = None;
    }
}

fn merge_docs(docs: &mut Docs, found: DocsEntry) {
    let seen = docs
        .entry(found.item.clone())
        .or_insert_with(|| Some(found.clone()));
    match seen {
        Some(s) if s.fingerprint == found.fingerprint => s.at.extend(found.at),
        _ => *seen = None,
    }
}

/// Whether the accept contract allows `item`, which a comment names verbatim.
fn is_item(item: &str) -> bool {
    let edge = |c: char| c.is_whitespace() || c == '\u{feff}';
    !item.is_empty()
        && item.chars().count() <= ITEM_CHARS
        && !item.starts_with(edge)
        && !item.ends_with(edge)
        && !item
            .chars()
            .any(|c| c.is_control() || matches!(c, '`' | '\u{2028}' | '\u{2029}'))
        && !ends_the_section(item)
}

/// The comment's section ends at the first such marker, wherever it sits.
fn ends_the_section(text: &str) -> bool {
    text.contains("soothfast-accept -->")
}

fn hex(text: &str, lengths: std::ops::RangeInclusive<usize>) -> bool {
    lengths.contains(&text.len()) && text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn gate_entry(v: &Value) -> Option<gate_lock::Record> {
    let fingerprint = |key: &str| {
        let found = v[key].as_str()?;
        hex(found, 0..=FINGERPRINT_CHARS).then(|| found.to_string())
    };
    let metrics = numbers(&v["metrics"])?;
    let reference = numbers(&v["reference"])?;
    if metrics.is_empty() || !metrics.keys().eq(reference.keys()) {
        return None;
    }
    let supersedes = v["supersedes"].as_array()?;
    if supersedes.len() > SUPERSEDES {
        return None;
    }
    Some(gate_lock::Record {
        item: v["item"].as_str().filter(|i| is_item(i))?.to_string(),
        base_fingerprint: fingerprint("base_fingerprint")?,
        head_fingerprint: fingerprint("head_fingerprint")?,
        metrics,
        reference,
        supersedes: supersedes
            .iter()
            .map(|name| name.as_str().filter(|n| is_record(n)).map(String::from))
            .collect::<Option<_>>()?,
        ..gate_lock::Record::default()
    })
}

fn numbers(v: &Value) -> Option<BTreeMap<String, f64>> {
    let metric = |name: &str| {
        (1..=METRIC_CHARS).contains(&name.len())
            && name
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
    };
    v.as_object()?
        .iter()
        .map(|(name, n)| {
            let n = n.as_f64().filter(|n| *n >= 0.0)?;
            metric(name).then(|| (name.clone(), n))
        })
        .collect()
}

fn is_record(name: &str) -> bool {
    let slug = |c: u8| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'_' | b'-');
    gate_lock::is_record_name(name)
        && name
            .split_once('@')
            .is_some_and(|(s, _)| s.len() <= SLUG_CHARS && s.bytes().all(slug))
}

fn docs_entry(v: &Value) -> Option<DocsEntry> {
    let at: BTreeSet<String> = v["at"]
        .as_array()?
        .iter()
        .filter_map(Value::as_str)
        .filter(|at| !at.chars().any(|c| c.is_control() || c == '`') && !ends_the_section(at))
        .map(String::from)
        .collect();
    Some(DocsEntry {
        item: v["item"].as_str().filter(|i| is_item(i))?.to_string(),
        fingerprint: v["fingerprint"]
            .as_str()
            .filter(|f| hex(f, FINGERPRINT_CHARS..=FINGERPRINT_CHARS))?
            .to_string(),
        at,
    })
}

#[cfg(test)]
mod tests;
