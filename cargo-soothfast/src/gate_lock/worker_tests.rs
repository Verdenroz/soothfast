//! The lock files soothfast-bot's Worker writes, as its own tests pin them,
//! read back the way this CLI reads them.

use std::collections::BTreeSet;
use std::path::Path;

use serde_json::Value;
use soothfast_docs::lockfile;

use super::Record;
use crate::test::fixture::TempDir;

fn fixture() -> Value {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../bot/test/fixtures/lock-files.json");
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

#[test]
fn the_workers_gate_files_parse_as_the_accepts_they_hold() {
    let fixture = fixture();
    let entries = fixture["gate"].as_array().unwrap();
    assert!(!entries.is_empty());
    for entry in entries {
        let path = entry["path"].as_str().unwrap();
        let name = path.strip_prefix(&format!("{}/", super::DIR)).unwrap();
        assert!(super::is_record_name(name), "{name}");
        let record = Record::parse(name, entry["content"].as_str().unwrap()).unwrap();
        assert_eq!(record.item, entry["item"].as_str().unwrap());
        assert_eq!(record.base_fingerprint, entry["base_fingerprint"]);
        assert_eq!(record.head_fingerprint, entry["head_fingerprint"]);
        assert_eq!(record.metrics, super::numbers(&entry["metrics"]));
        assert_eq!(record.reference, super::numbers(&entry["reference"]));
        assert_eq!(serde_json::json!(record.supersedes), entry["supersedes"]);
        let why = &record.justifications[0];
        assert_eq!(why.text, entry["text"].as_str().unwrap());
        assert_eq!(why.accepted_unix, entry["accepted_unix"].as_u64().unwrap());
    }
}

#[test]
fn the_workers_docs_files_are_the_ones_the_docs_lock_writes_and_reads() {
    let fixture = fixture();
    let entries = fixture["docs"].as_array().unwrap();
    let root = TempDir::new("worker-docs");
    std::fs::create_dir_all(&*root).unwrap();
    let field = |entry: &Value, key: &str| entry[key].as_str().unwrap().to_string();
    let fresh: lockfile::Binds = entries
        .iter()
        .map(|e| (field(e, "item"), field(e, "fingerprint")))
        .collect();
    let bound: BTreeSet<&str> = fresh.keys().map(String::as_str).collect();
    lockfile::accept(&root, &fresh, &bound, false).unwrap();
    for entry in entries {
        let written = std::fs::read_to_string(root.join(field(entry, "path"))).unwrap();
        assert_eq!(written, field(entry, "content"));
    }
    let read = lockfile::read(&root).unwrap();
    assert_eq!(read.folder.len(), fresh.len());
    for (item, fingerprint) in &fresh {
        assert_eq!(read.folder[item].fingerprint, *fingerprint);
    }
}
