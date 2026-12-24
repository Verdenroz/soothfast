//! What `/soothfast accept` can accept from a run. Each lane appends the
//! entries `gate accept` or `docs accept` would write to a file beside its
//! result, one JSON object a line.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::OpenOptions;
use std::io::{self, Write};
use std::path::Path;

use serde_json::{Value, json};

use crate::gate_lock;

/// Names the file a lane appends its entries to.
pub const ENV: &str = "SOOTHFAST_ACCEPTABLE";

/// A bind to lock and the pages that hold it.
#[derive(Debug, Clone, PartialEq)]
pub struct DocsEntry {
    pub item: String,
    pub fingerprint: String,
    /// `page:line` of every marker that binds the item.
    pub at: BTreeSet<String>,
}

/// One thing an accept would write.
#[derive(Debug, Clone, PartialEq)]
pub enum Entry {
    /// An accept record, whose name and justifications are not proposed.
    Gate(gate_lock::Record),
    Docs(DocsEntry),
}

impl Entry {
    fn to_json(&self) -> Value {
        match self {
            Entry::Gate(r) => json!({ "gate": gate_json(r) }),
            Entry::Docs(d) => json!({ "docs": docs_json(d) }),
        }
    }
}

fn gate_json(r: &gate_lock::Record) -> Value {
    json!({
        "item": r.item,
        "base_fingerprint": r.base_fingerprint,
        "head_fingerprint": r.head_fingerprint,
        "metrics": r.metrics,
        "reference": r.reference,
        "supersedes": r.supersedes,
    })
}

fn docs_json(d: &DocsEntry) -> Value {
    json!({ "item": d.item, "fingerprint": d.fingerprint, "at": d.at })
}

/// Appends `entries` to the file [`ENV`] names, when it names one. Failing to
/// is only a warning, since the lane's verdict does not depend on the file.
pub fn record(entries: &[Entry]) {
    let Some(path) = std::env::var_os(ENV).filter(|_| !entries.is_empty()) else {
        return;
    };
    let path = Path::new(&path);
    if let Err(e) = append(path, entries) {
        eprintln!("soothfast: warning: {}: {e}", path.display());
    }
}

fn append(path: &Path, entries: &[Entry]) -> io::Result<()> {
    let text: String = entries
        .iter()
        .map(|e| format!("{}\n", e.to_json()))
        .collect();
    let mut file = OpenOptions::new().create(true).append(true).open(path)?;
    file.write_all(text.as_bytes())
}

/// The binds a docs check found unlocked or stale.
#[derive(Debug, Default)]
pub struct Unaccepted(BTreeMap<String, DocsEntry>);

impl Unaccepted {
    pub fn add(&mut self, item: &str, fingerprint: &str, file: &str, line: usize) {
        let entry = self.0.entry(item.to_string()).or_insert_with(|| DocsEntry {
            item: item.to_string(),
            fingerprint: fingerprint.to_string(),
            at: BTreeSet::new(),
        });
        entry.at.insert(format!("{file}:{line}"));
    }

    /// Records them when `lock` keeps one file a bind, the only layout an
    /// accept from a comment writes.
    pub fn record(self, lock: &soothfast_docs::lockfile::Lock) {
        // Only the folder layout's lockfile version differs from its entries'.
        if lock.version != lock.file_format() {
            record(&self.0.into_values().map(Entry::Docs).collect::<Vec<_>>());
        }
    }
}
