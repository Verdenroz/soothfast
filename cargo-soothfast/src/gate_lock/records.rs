//! The accept records: one add-only file per `gate accept` and bench.

use std::collections::BTreeMap;
use std::io;
use std::path::Path;

use serde_json::Value;

use super::{Justification, justifications, numbers};

/// Record folder, resolved relative to the workspace root.
pub const DIR: &str = "soothfast.lock.d/gate";

const VERSION: u64 = 1;

/// One accept of one bench.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Record {
    /// File name under [`DIR`].
    pub name: String,
    pub item: String,
    pub base_fingerprint: String,
    pub head_fingerprint: String,
    /// Accepted value by metric.
    pub metrics: BTreeMap<String, f64>,
    /// The reference value the accept was reviewed against, by metric.
    pub reference: BTreeMap<String, f64>,
    pub justifications: Vec<Justification>,
    /// The records of the same bench this one replaces.
    pub supersedes: Vec<String>,
}

impl Record {
    /// Parse the content of the record file `name`; an error names it.
    pub(super) fn parse(name: &str, text: &str) -> Result<Record, String> {
        let bad = |why: String| format!("{DIR}/{name}: {why}");
        let doc: Value = serde_json::from_str(text).map_err(|e| bad(e.to_string()))?;
        if doc["version"].as_u64().is_some_and(|v| v > VERSION) {
            return Err(bad(format!(
                "written by a newer cargo-soothfast than this one, which reads version {VERSION}"
            )));
        }
        let text_of = |key: &str| doc[key].as_str().unwrap_or("").to_string();
        let Some(item) = doc["item"].as_str() else {
            return Err(bad("no `item`".into()));
        };
        Ok(Record {
            name: name.into(),
            item: item.into(),
            base_fingerprint: text_of("base_fingerprint"),
            head_fingerprint: text_of("head_fingerprint"),
            metrics: numbers(&doc["metrics"]),
            reference: numbers(&doc["reference"]),
            justifications: justifications(&doc["justifications"]),
            supersedes: doc["supersedes"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|s| Some(s.as_str()?.to_string()))
                .collect(),
        })
    }
}

pub(super) fn is_record_name(name: &str) -> bool {
    name.strip_suffix(".json")
        .and_then(|stem| stem.rsplit_once('@'))
        .is_some_and(|(_, hash)| hash.len() == 16 && hash.bytes().all(|b| b.is_ascii_hexdigit()))
}

/// Every record under `root`, by file name; dotfiles are not records.
pub(super) fn read(root: &Path) -> Result<Vec<Record>, String> {
    let unreadable = |e: io::Error| format!("{DIR}: {e}");
    let listing = match std::fs::read_dir(root.join(DIR)) {
        Ok(listing) => listing,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(unreadable(e)),
    };
    let mut names = Vec::new();
    for entry in listing {
        let name = entry.map_err(unreadable)?.file_name();
        let name = name.to_string_lossy().into_owned();
        if !name.starts_with('.') {
            names.push(name);
        }
    }
    names.sort();
    names
        .iter()
        .map(|name| {
            if !is_record_name(name) {
                return Err(format!("{DIR}/{name}: not an accept record"));
            }
            let text = std::fs::read_to_string(root.join(DIR).join(name))
                .map_err(|e| format!("{DIR}/{name}: {e}"))?;
            Record::parse(name, &text)
        })
        .collect()
}

#[cfg(test)]
mod tests;
