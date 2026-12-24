//! `soothfast.lock` and `soothfast.lock.d/docs/`: committed fingerprints for
//! every bound item. A bind is stale when the item's current fingerprint
//! differs from the locked one; `docs accept` re-locks after the prose has been
//! re-verified by a human.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use serde_json::{Value, json};

mod folder;

pub use folder::{Entry, FOLDER, file_name};

/// Lockfile name, resolved relative to the workspace root.
pub const LOCKFILE: &str = "soothfast.lock";

/// item path → fingerprint (hex).
pub type Binds = BTreeMap<String, String>;

/// Current lockfile format. Bumped whenever the fingerprint input changes, so
/// a lock written by an older release reports as needing one re-accept rather
/// than as prose that drifted.
pub const VERSION: u64 = 2;

/// `version` of a [`LOCKFILE`] whose repository locks binds in [`FOLDER`]. It
/// names the layout; its own entries are still in fingerprint format 2.
pub const FOLDER_VERSION: u64 = 3;

/// The one bind of a [`LOCKFILE`] with no entries left. A release that only
/// reads the file asks for an upgrade when a lock it cannot read has binds. No
/// target holds whitespace, so this is never an item path.
const MARKER: &str = "moved to soothfast.lock.d/docs/";

/// Accepted binds from the lockfile and the folder.
#[derive(Debug, Default)]
pub struct Lock {
    /// `version` of the lockfile. One that does not exist yet reports [`VERSION`].
    pub version: u64,
    /// The lockfile's own entries: item path → fingerprint (hex).
    pub file: Binds,
    /// The folder's entries, which win over the lockfile's.
    pub folder: BTreeMap<String, Entry>,
}

impl Lock {
    /// Fingerprint format of the lockfile's entries.
    pub fn file_format(&self) -> u64 {
        if self.version == FOLDER_VERSION {
            VERSION
        } else {
            self.version
        }
    }

    /// Every locked bind: item path → fingerprint (hex), whatever its format.
    pub fn binds(&self) -> Binds {
        let mut binds = self.file.clone();
        let folder = self.folder.iter();
        binds.extend(folder.map(|(item, e)| (item.clone(), e.fingerprint.clone())));
        binds
    }
}

/// Read `root`'s lockfile and folder. Nothing on disk is an empty lock at the
/// current format, not an error (a fresh repo has accepted nothing yet). A file
/// without a `version` key predates the field and reads as v1.
pub fn read(root: &Path) -> Result<Lock, String> {
    let (version, file) = read_file(root)?;
    Ok(Lock {
        version,
        file,
        folder: folder::read(root)?,
    })
}

fn read_file(root: &Path) -> Result<(u64, Binds), String> {
    let path = root.join(LOCKFILE);
    if !path.exists() {
        return Ok((VERSION, Binds::new()));
    }
    let text = std::fs::read_to_string(&path).map_err(|e| e.to_string())?;
    let doc: Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    let mut binds = Binds::new();
    if let Some(map) = doc["binds"].as_object() {
        for (k, v) in map {
            if let Some(fp) = v.as_str().filter(|_| k != MARKER) {
                binds.insert(k.clone(), fp.to_string());
            }
        }
    }
    Ok((doc["version"].as_u64().unwrap_or(1), binds))
}

/// Persist `binds` to `root`'s lockfile as stable, pretty-printed JSON.
pub fn write(root: &Path, binds: &Binds) -> Result<(), String> {
    let doc = json!({ "version": VERSION, "binds": binds });
    let text = serde_json::to_string_pretty(&doc).map_err(|e| e.to_string())?;
    std::fs::write(root.join(LOCKFILE), text + "\n").map_err(|e| e.to_string())
}

/// Overlay freshly accepted binds on `existing`, keeping every other entry.
pub fn merge(existing: &Binds, fresh: &Binds) -> Binds {
    let mut merged = existing.clone();
    merged.extend(fresh.iter().map(|(k, v)| (k.clone(), v.clone())));
    merged
}

/// Locked binds that no marker in `bound` names. Only meaningful when
/// `bound` holds the targets of every configured docs page.
pub fn orphans(locked: &Binds, bound: &BTreeSet<&str>) -> Vec<String> {
    locked
        .keys()
        .filter(|target| !bound.contains(target.as_str()))
        .cloned()
        .collect()
}

/// The entries of `lock` a fresh accept may merge over.
///
/// Fingerprints from an older format are not comparable to what this build
/// derives, so they are dropped rather than carried under a stamp claiming
/// they are current; their pages read as unlocked until their own
/// `docs accept` runs, which is what lets a repo migrate one accept at a
/// time.
///
/// A lock from a *newer* format is equally incomparable but is not this
/// build's to discard, so it is refused instead. The asymmetry is the point:
/// an older entry is worthless, a newer one is someone else's valid work.
/// Accepting is deliberately stricter than checking here: a check against a
/// newer lock only misreports, while an accept would overwrite it.
pub fn comparable(lock: Lock) -> Result<Binds, String> {
    if lock.file_format() > VERSION {
        return Err(format!(
            "{LOCKFILE} is format v{}, this build writes v{VERSION}: upgrade cargo-soothfast rather than overwriting a newer lock",
            lock.version
        ));
    }
    if lock.file_format() == VERSION {
        Ok(lock.file)
    } else {
        Ok(Binds::new())
    }
}

#[cfg(test)]
fn scratch(tag: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("soothfast-lock-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[cfg(test)]
mod tests {
    use super::*;

    fn binds(pairs: &[(&str, &str)]) -> Binds {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    #[test]
    fn partial_scope_merge_preserves_out_of_scope_entries() {
        let existing = binds(&[("a::x", "1111"), ("b::y", "2222")]);
        let fresh = binds(&[("a::x", "9999")]);
        let merged = merge(&existing, &fresh);
        assert_eq!(merged.get("a::x").map(String::as_str), Some("9999"));
        assert_eq!(merged.get("b::y").map(String::as_str), Some("2222"));
        assert_eq!(merged.len(), 2);
    }

    #[test]
    fn entries_from_an_older_format_are_not_merged_over() {
        let lock = Lock {
            version: VERSION - 1,
            file: binds(&[("a::x", "1111")]),
            ..Lock::default()
        };
        assert!(comparable(lock).unwrap().is_empty());
    }

    #[test]
    fn entries_from_this_format_survive_a_partial_accept() {
        let lock = Lock {
            version: VERSION,
            file: binds(&[("a::x", "1111")]),
            ..Lock::default()
        };
        assert_eq!(comparable(lock).unwrap().len(), 1);
    }

    #[test]
    fn a_newer_lock_is_refused_rather_than_overwritten() {
        let lock = Lock {
            version: FOLDER_VERSION + 1,
            file: binds(&[("a::x", "1111")]),
            ..Lock::default()
        };
        assert!(comparable(lock).is_err());
    }

    fn put(root: &Path, item: &str, content: &str) {
        std::fs::create_dir_all(root.join(FOLDER)).unwrap();
        std::fs::write(root.join(FOLDER).join(file_name(item)), content).unwrap();
    }

    #[test]
    fn the_folder_wins_over_the_lockfile_per_item() {
        let root = scratch("folder-wins");
        write(&root, &binds(&[("a::x", "1111"), ("b::y", "2222")])).unwrap();
        put(&root, "a::x", "2 9999\n");
        put(&root, "c::z", "2 3333\n");
        let merged = read(&root).unwrap().binds();
        assert_eq!(
            merged,
            binds(&[("a::x", "9999"), ("b::y", "2222"), ("c::z", "3333")])
        );
    }

    #[test]
    fn the_marker_is_not_a_bind_and_version_3_keeps_the_format() {
        let root = scratch("marker");
        let text = format!(r#"{{"version":3,"binds":{{"{MARKER}":"x"}}}}"#);
        std::fs::write(root.join(LOCKFILE), text).unwrap();
        let lock = read(&root).unwrap();
        assert!(lock.binds().is_empty());
        assert_eq!(lock.file_format(), VERSION);
    }

    #[test]
    fn orphans_are_the_locked_binds_no_marker_names() {
        let locked = binds(&[("a::x", "1111"), ("gone::z", "2222"), ("old::w", "3333")]);
        let bound = BTreeSet::from(["a::x", "unlocked::q"]);
        assert_eq!(orphans(&locked, &bound), ["gone::z", "old::w"]);
    }

    #[test]
    fn a_fully_bound_lock_has_no_orphans() {
        let locked = binds(&[("a::x", "1111")]);
        assert!(orphans(&locked, &BTreeSet::from(["a::x"])).is_empty());
    }
}
