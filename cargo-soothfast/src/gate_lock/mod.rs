//! Committed, reviewed overrides for one-time regressions from bug fixes.
//! `gate accept` records a bench's failing metrics at their new value, and
//! `gate` treats that value as the ceiling for as long as the reference is
//! the one the accept was reviewed against. Accepts live one per file under
//! [`DIR`], so two branches never edit the same one, and in [`LOCKFILE`].
//! They sit outside the gitignored `.soothfast/` so that each one reaches a
//! pull request diff.

mod absorb;
mod file;
mod migrate;
mod records;
mod removals;
mod resolve;
#[cfg(test)]
mod worker_tests;

use std::collections::BTreeMap;
use std::path::Path;

use serde_json::{Value, json};

pub use self::absorb::absorb;
pub use self::file::{LOCKFILE, write};
pub use self::migrate::migrate;
pub use self::records::{DIR, Record, add, is_record_name};
pub use self::removals::removals;
pub use self::resolve::{Ask, Ceiling};

/// One reviewed reason an entry's metrics were accepted or re-accepted.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Justification {
    pub text: String,
    pub accepted_unix: u64,
}

/// An accepted bench: the fingerprints the accept was reviewed against, the
/// metrics it covers, and every justification a re-accept has appended.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Entry {
    pub base_fingerprint: String,
    pub head_fingerprint: String,
    pub metrics: BTreeMap<String, f64>,
    pub justifications: Vec<Justification>,
}

/// Accepted benches, keyed by `full_id`.
pub type Entries = BTreeMap<String, Entry>;

/// Everything accepted in a workspace.
#[derive(Debug, Clone, Default)]
pub struct Accepts {
    pub entries: Entries,
    pub records: Vec<Record>,
}

/// Read both forms of accept under `root`; an error names the file.
pub fn load(root: &Path) -> Result<Accepts, String> {
    Ok(Accepts {
        entries: file::read(root).map_err(|e| format!("{LOCKFILE}: {e}"))?,
        records: records::read(root)?,
    })
}

/// Whether `path`, from the workspace root, holds accepts.
pub fn is_accept_path(path: &str) -> bool {
    path == LOCKFILE
        || path
            .strip_prefix(DIR)
            .is_some_and(|rest| rest.starts_with('/'))
}

/// [`load`] for a gate run, which fails closed: with anything unreadable it
/// warns and accepts nothing.
pub fn load_or_warn(root: &Path) -> Accepts {
    load(root).unwrap_or_else(|e| {
        println!("WARN: {e}; nothing is treated as accepted");
        Accepts::default()
    })
}

fn git(root: &Path, args: &[&str]) -> Result<String, String> {
    crate::invoke::git_in(root, args).map_err(|e| e.to_string())
}

/// `path`, from `root`, as `rev` holds it.
fn show(root: &Path, rev: &str, path: &str) -> Result<String, String> {
    git(root, &["show", &format!("{rev}:./{path}")])
}

fn numbers(v: &Value) -> BTreeMap<String, f64> {
    v.as_object()
        .into_iter()
        .flatten()
        .filter_map(|(k, v)| Some((k.clone(), v.as_f64()?)))
        .collect()
}

fn justifications(v: &Value) -> Vec<Justification> {
    v.as_array()
        .into_iter()
        .flatten()
        .filter_map(|j| {
            Some(Justification {
                text: j["text"].as_str()?.to_string(),
                accepted_unix: j["accepted_unix"].as_u64().unwrap_or(0),
            })
        })
        .collect()
}

fn justifications_json(all: &[Justification]) -> Value {
    all.iter()
        .map(|j| json!({ "text": j.text, "accepted_unix": j.accepted_unix }))
        .collect()
}
