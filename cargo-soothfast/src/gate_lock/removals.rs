//! Whether a change to the accepts only removes some, which is the one change
//! a bot may land: an accept added or changed stays a human decision.

use std::collections::BTreeMap;
use std::path::Path;

use super::{DIR, Entries, LOCKFILE, Record, at, only_removes, read, records};
use crate::invoke::git_in;

/// File contents under [`DIR`] by path, as blob ids.
type Files = BTreeMap<String, String>;

/// The paths, from `root`, that change between `base` and `head` (the work
/// tree when `None`), if every change removes an accept. `None` when one adds
/// or changes an accept, or brings a superseded one back.
pub fn removals(
    root: &Path,
    base: &str,
    head: Option<&str>,
) -> Result<Option<Vec<String>>, String> {
    let was = at(root, base)?;
    let now = match head {
        Some(rev) => at(root, rev)?,
        None => read(root)?,
    };
    let mut paths = Vec::new();
    if was != now {
        if !only_removes(&was, &now) {
            return Ok(None);
        }
        paths.push(LOCKFILE.to_string());
    }
    let old = committed(root, base)?;
    let new = match head {
        Some(rev) => committed(root, rev)?,
        None => work_tree(root)?,
    };
    if new.iter().any(|(path, id)| old.get(path) != Some(id)) {
        return Ok(None);
    }
    for path in old.keys().filter(|path| !new.contains_key(*path)) {
        if revives(root, base, path, &new, &now)? {
            return Ok(None);
        }
        paths.push(path.clone());
    }
    Ok(Some(paths))
}

/// Whether removing the record at `path` leaves one it superseded behind, or
/// hands a metric no other record holds back to [`LOCKFILE`].
fn revives(
    root: &Path,
    base: &str,
    path: &str,
    left: &Files,
    entries: &Entries,
) -> Result<bool, String> {
    let Some(removed) = record_at(root, base, path)? else {
        return Ok(false);
    };
    let superseded = |older: &String| left.contains_key(&format!("{DIR}/{older}"));
    if removed.supersedes.iter().any(superseded) {
        return Ok(true);
    }
    let Some(entry) = entries.get(&removed.item) else {
        return Ok(false);
    };
    let mut exposed: Vec<&String> = removed
        .metrics
        .keys()
        .filter(|metric| entry.metrics.contains_key(*metric))
        .collect();
    if exposed.is_empty() {
        return Ok(false);
    }
    for path in left.keys() {
        if let Some(other) = record_at(root, base, path)?
            && other.item == removed.item
        {
            exposed.retain(|metric| !other.metrics.contains_key(*metric));
        }
    }
    Ok(!exposed.is_empty())
}

/// The record at `path` as `rev` holds it; `None` for any other file.
fn record_at(root: &Path, rev: &str, path: &str) -> Result<Option<Record>, String> {
    let Some(name) = path
        .strip_prefix(DIR)
        .and_then(|rest| rest.strip_prefix('/'))
        .filter(|name| records::is_record_name(name))
    else {
        return Ok(None);
    };
    let text = git(root, &["show", &format!("{rev}:./{path}")])?;
    Record::parse(name, &text).map(Some)
}

fn committed(root: &Path, rev: &str) -> Result<Files, String> {
    let listing = git(root, &["ls-tree", "-r", "-z", rev, "--", DIR])?;
    Ok(listing
        .split_terminator('\0')
        .filter_map(|line| {
            let (meta, path) = line.split_once('\t')?;
            Some((path.to_string(), meta.rsplit(' ').next()?.to_string()))
        })
        .collect())
}

fn work_tree(root: &Path) -> Result<Files, String> {
    let listing = git(
        root,
        &[
            "ls-files",
            "-z",
            "--cached",
            "--others",
            "--exclude-standard",
            "--",
            DIR,
        ],
    )?;
    let paths: Vec<&str> = listing
        .split_terminator('\0')
        .filter(|path| root.join(path).is_file())
        .collect();
    if paths.is_empty() {
        return Ok(Files::new());
    }
    let mut args = vec!["hash-object", "--"];
    args.extend(&paths);
    let ids = git(root, &args)?;
    Ok(paths
        .iter()
        .zip(ids.lines())
        .map(|(path, id)| (path.to_string(), id.to_string()))
        .collect())
}

fn git(root: &Path, args: &[&str]) -> Result<String, String> {
    git_in(root, args).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests;
