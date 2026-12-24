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
const FOLDER_VERSION: u64 = 3;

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

    /// The format and fingerprint `item` is locked at.
    pub fn get(&self, item: &str) -> Option<(u64, &str)> {
        match self.folder.get(item) {
            Some(e) => Some((e.format, &e.fingerprint)),
            None => (self.file.get(item)).map(|fp| (self.file_format(), fp.as_str())),
        }
    }

    /// The binds an accept keeps: every folder entry, and the lockfile's when
    /// this build can compare them.
    pub fn current_binds(&self) -> Binds {
        let mut binds = self.current_file();
        let folder = self.folder.iter();
        binds.extend(folder.map(|(item, e)| (item.clone(), e.fingerprint.clone())));
        binds
    }

    fn current_file(&self) -> Binds {
        if self.file_format() == VERSION {
            self.file.clone()
        } else {
            Binds::new()
        }
    }

    /// Refuse a lock that holds a newer fingerprint format. An older entry is
    /// worthless and can be replaced, a newer one is someone else's valid work.
    fn refuse_newer(&self) -> Result<(), String> {
        let newer = |at: String, format: u64| {
            format!(
                "{at} is format v{format}, this build writes v{VERSION}: upgrade cargo-soothfast rather than overwriting a newer lock"
            )
        };
        if self.file_format() > VERSION {
            return Err(newer(LOCKFILE.to_string(), self.version));
        }
        match self.folder.iter().find(|(_, e)| e.format > VERSION) {
            Some((item, e)) => Err(newer(folder::entry_path(item), e.format)),
            None => Ok(()),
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

/// Write the lockfile, as the stub when it has no entry left.
fn write_file(root: &Path, version: u64, binds: &Binds) -> Result<(), String> {
    let mut binds = binds.clone();
    if binds.is_empty() {
        binds.insert(MARKER.to_string(), "upgrade cargo-soothfast".to_string());
    }
    let doc = json!({ "version": version, "binds": binds });
    let text = serde_json::to_string_pretty(&doc).map_err(|e| e.to_string())?;
    std::fs::write(root.join(LOCKFILE), text + "\n").map_err(|e| format!("{LOCKFILE}: {e}"))
}

/// What [`accept`] left locked.
#[derive(Debug, PartialEq, Eq)]
pub struct Accepted {
    /// Binds now locked.
    pub locked: usize,
    /// Locked binds that no page binds, dropped under `allow_gone`.
    pub orphans: usize,
}

/// Lock `fresh`, writing a folder file for each bind whose fingerprint is
/// missing or different. Other entries stay as they are, so a scan of a few
/// pages keeps the rest. `bound` holds every target the scan found, and
/// `allow_gone` drops the locked binds outside it.
///
/// Lockfile entries of an older fingerprint format are dropped, since this
/// build cannot compare them. A newer format anywhere refuses the accept.
pub fn accept(
    root: &Path,
    fresh: &Binds,
    bound: &BTreeSet<&str>,
    allow_gone: bool,
) -> Result<Accepted, String> {
    let lock = read(root)?;
    lock.refuse_newer()?;
    let mut locked = lock.current_binds();
    let orphans = orphans(&locked, bound);
    let gone: BTreeSet<&str> = (orphans.iter().map(String::as_str))
        .filter(|_| allow_gone)
        .collect();
    for item in &gone {
        if lock.folder.contains_key(*item) {
            folder::remove(root, item)?;
        }
    }
    locked.retain(|k, _| !gone.contains(k.as_str()));
    let mut in_folder = lock.folder.keys().any(|k| locked.contains_key(k));
    for (item, fingerprint) in fresh {
        if lock.get(item) != Some((VERSION, fingerprint)) {
            folder::write(root, item, fingerprint)?;
            in_folder = true;
        }
    }
    let mut kept = lock.current_file();
    kept.retain(|k, _| locked.contains_key(k));
    let version = if in_folder || kept.is_empty() {
        FOLDER_VERSION
    } else {
        lock.version
    };
    if (version, &kept) != (lock.version, &lock.file) {
        write_file(root, version, &kept)?;
    }
    locked.extend(fresh.clone());
    Ok(Accepted {
        locked: locked.len(),
        orphans: orphans.len(),
    })
}

/// Move every lockfile entry into the folder and leave the stub, returning how
/// many moved. An entry the folder already holds is dropped. Running it again
/// changes nothing. A lockfile of another fingerprint format is refused.
pub fn migrate(root: &Path) -> Result<usize, String> {
    let lock = read(root)?;
    let format = lock.file_format();
    if format != VERSION {
        return Err(format!(
            "{LOCKFILE} is format v{format}, which this build cannot move: {}",
            format_advice(format)
        ));
    }
    if !root.join(LOCKFILE).exists() && lock.folder.is_empty() {
        return Ok(0);
    }
    let mut moved = 0;
    for (item, fingerprint) in &lock.file {
        if !lock.folder.contains_key(item) {
            folder::write(root, item, fingerprint)?;
            moved += 1;
        }
    }
    write_file(root, FOLDER_VERSION, &Binds::new())?;
    Ok(moved)
}

/// What to do about a lock in a `format` this build does not derive.
pub fn format_advice(format: u64) -> &'static str {
    if format < VERSION {
        "re-verify each bind, then `docs accept`"
    } else {
        "upgrade cargo-soothfast to match"
    }
}

/// The part of the lock `root` has, if any: [`LOCKFILE`], else [`FOLDER`].
pub fn present(root: &Path) -> Option<&'static str> {
    [LOCKFILE, FOLDER]
        .into_iter()
        .find(|path| root.join(path).exists())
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

    fn v2(root: &Path, pairs: &[(&str, &str)]) {
        write_file(root, VERSION, &binds(pairs)).unwrap();
    }

    fn lockfile_text(root: &Path) -> String {
        std::fs::read_to_string(root.join(LOCKFILE)).unwrap()
    }

    fn accept_all(root: &Path, pairs: &[(&str, &str)]) -> Result<Accepted, String> {
        let fresh = binds(pairs);
        let bound = fresh.keys().map(String::as_str).collect();
        accept(root, &fresh, &bound, false)
    }

    /// The condition under which a release that reads only the lockfile asks
    /// for an upgrade.
    fn old_release_asks_to_upgrade(root: &Path) -> bool {
        let doc: Value = serde_json::from_str(&lockfile_text(root)).unwrap();
        doc["version"] != 2 && !doc["binds"].as_object().unwrap().is_empty()
    }

    #[test]
    fn a_fresh_accept_writes_the_folder_and_the_stub() {
        let root = scratch("accept-fresh");
        let done = accept_all(&root, &[("a::x", "1111")]).unwrap();
        assert_eq!((done.locked, done.orphans), (1, 0));
        let entry = std::fs::read_to_string(root.join(FOLDER).join(file_name("a::x")));
        assert_eq!(entry.unwrap(), "2 1111\n");
        assert!(read(&root).unwrap().file.is_empty());
        assert!(old_release_asks_to_upgrade(&root));
    }

    #[test]
    fn long_targets_round_trip_through_accept_and_read() {
        let root = scratch("accept-long");
        let shared = format!("src/{}.ts", "a".repeat(200));
        let (one, two) = (format!("{shared}#one"), format!("{shared}#two"));
        // Byte 150 of the encoded form falls inside a `%2F`.
        let split = format!("{}/{}", "b".repeat(148), "c".repeat(60));
        let pairs = [(&*one, "11"), (&*two, "22"), (&*split, "33")];
        assert_eq!(accept_all(&root, &pairs).unwrap().locked, 3);
        assert_eq!(read(&root).unwrap().binds(), binds(&pairs));
        let line = std::fs::read_to_string(root.join(FOLDER).join(file_name(&split)));
        assert_eq!(line.unwrap(), format!("2 33 {split}\n"));
    }

    #[test]
    fn accept_writes_only_the_binds_that_differ() {
        let root = scratch("accept-differ");
        v2(&root, &[("a::x", "1111"), ("b::y", "2222")]);
        let done = accept_all(&root, &[("a::x", "9999"), ("b::y", "2222")]).unwrap();
        assert_eq!(done.locked, 2);
        let lock = read(&root).unwrap();
        assert_eq!(lock.folder.keys().collect::<Vec<_>>(), ["a::x"]);
        assert_eq!(lock.file, binds(&[("a::x", "1111"), ("b::y", "2222")]));
        assert_eq!(lock.version, FOLDER_VERSION);
        assert!(old_release_asks_to_upgrade(&root));
    }

    #[test]
    fn accept_with_nothing_to_write_leaves_the_lockfile_alone() {
        let root = scratch("accept-noop");
        let text = r#"{"version": 2, "binds": {"a::x": "1111", "b::y": "2222"}}"#;
        std::fs::write(root.join(LOCKFILE), text).unwrap();
        let done = accept_all(&root, &[("a::x", "1111")]).unwrap();
        assert_eq!((done.locked, done.orphans), (2, 1));
        assert_eq!(lockfile_text(&root), text);
        assert!(!root.join(FOLDER).exists());
    }

    #[test]
    fn allow_gone_drops_an_orphan_from_both_places() {
        let root = scratch("accept-gone");
        v2(&root, &[("gone::z", "2222"), ("a::x", "1111")]);
        put(&root, "gone::z", "2 3333\n");
        let fresh = binds(&[("a::x", "1111")]);
        let done = accept(&root, &fresh, &BTreeSet::from(["a::x"]), true).unwrap();
        assert_eq!((done.locked, done.orphans), (1, 1));
        assert_eq!(read(&root).unwrap().binds(), fresh);
        assert!(!root.join(FOLDER).join(file_name("gone::z")).exists());
    }

    #[test]
    fn v1_entries_are_dropped_and_relocked_in_the_folder() {
        let root = scratch("accept-v1");
        write_file(&root, 1, &binds(&[("a::x", "1111"), ("b::y", "2222")])).unwrap();
        let done = accept_all(&root, &[("a::x", "1111")]).unwrap();
        assert_eq!(done.locked, 1);
        let lock = read(&root).unwrap();
        assert!(lock.file.is_empty());
        assert_eq!(lock.binds(), binds(&[("a::x", "1111")]));
    }

    #[test]
    fn an_older_folder_entry_is_relocked() {
        let root = scratch("accept-older-entry");
        put(&root, "a::x", "1 1111\n");
        accept_all(&root, &[("a::x", "1111")]).unwrap();
        assert_eq!(read(&root).unwrap().get("a::x"), Some((VERSION, "1111")));
    }

    #[test]
    fn a_newer_lockfile_is_refused_rather_than_overwritten() {
        let root = scratch("accept-newer-file");
        write_file(&root, FOLDER_VERSION + 1, &binds(&[("a::x", "1111")])).unwrap();
        let before = lockfile_text(&root);
        let err = accept_all(&root, &[("a::x", "9999")]).unwrap_err();
        assert!(err.contains("upgrade cargo-soothfast"), "{err}");
        assert_eq!(lockfile_text(&root), before);
        assert!(!root.join(FOLDER).exists());
    }

    #[test]
    fn a_newer_folder_entry_is_refused_rather_than_overwritten() {
        let root = scratch("accept-newer-entry");
        put(&root, "a::x", "3 1111\n");
        let err = accept_all(&root, &[("a::x", "9999")]).unwrap_err();
        assert!(err.contains(&file_name("a::x")), "{err}");
        assert!(err.contains("upgrade cargo-soothfast"), "{err}");
        assert_eq!(read(&root).unwrap().get("a::x"), Some((3, "1111")));
    }

    fn put(root: &Path, item: &str, content: &str) {
        std::fs::create_dir_all(root.join(FOLDER)).unwrap();
        std::fs::write(root.join(FOLDER).join(file_name(item)), content).unwrap();
    }

    #[test]
    fn the_folder_wins_over_the_lockfile_per_item() {
        let root = scratch("folder-wins");
        v2(&root, &[("a::x", "1111"), ("b::y", "2222")]);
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
    fn migrate_moves_entries_without_overwriting_the_folder() {
        let root = scratch("migrate");
        v2(&root, &[("a::x", "1111"), ("b::y", "2222")]);
        put(&root, "a::x", "2 9999\n");
        assert_eq!(migrate(&root).unwrap(), 1);
        let lock = read(&root).unwrap();
        assert!(lock.file.is_empty());
        assert_eq!(lock.binds(), binds(&[("a::x", "9999"), ("b::y", "2222")]));
        assert!(old_release_asks_to_upgrade(&root));

        let stub = lockfile_text(&root);
        assert_eq!(migrate(&root).unwrap(), 0);
        assert_eq!(lockfile_text(&root), stub);
    }

    #[test]
    fn migrate_and_a_fresh_accept_write_the_same_stub() {
        let (moved, fresh) = (scratch("stub-moved"), scratch("stub-fresh"));
        v2(&moved, &[("a::x", "1111")]);
        migrate(&moved).unwrap();
        accept_all(&fresh, &[("b::y", "2222")]).unwrap();
        assert_eq!(lockfile_text(&moved), lockfile_text(&fresh));
    }

    #[test]
    fn migrate_without_a_lock_writes_nothing() {
        let root = scratch("migrate-nothing");
        assert_eq!(migrate(&root).unwrap(), 0);
        assert!(!root.join(LOCKFILE).exists());
    }

    #[test]
    fn migrate_refuses_another_format() {
        for (version, advice) in [(1, "`docs accept`"), (FOLDER_VERSION + 1, "upgrade")] {
            let root = scratch("migrate-format");
            write_file(&root, version, &binds(&[("a::x", "1111")])).unwrap();
            let before = lockfile_text(&root);
            let err = migrate(&root).unwrap_err();
            assert!(err.contains(advice), "{err}");
            assert_eq!(lockfile_text(&root), before);
            assert!(!root.join(FOLDER).exists());
        }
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
