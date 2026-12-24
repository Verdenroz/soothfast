//! Whether a change to the accepts only removes some, which is the one change
//! a bot may land: an accept added or changed stays a human decision.

use std::collections::BTreeMap;
use std::path::Path;

use super::file::{at, only_removes, read};
use super::{DIR, Entries, LOCKFILE, Record, git, records, show};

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
    let gone: Vec<&String> = old.keys().filter(|path| !new.contains_key(*path)).collect();
    if revives(root, base, &gone, &new, &now)? {
        return Ok(None);
    }
    paths.extend(gone.into_iter().cloned());
    Ok(Some(paths))
}

/// Whether removing the records at `gone` leaves one they superseded behind, or
/// hands a metric no remaining record holds back to [`LOCKFILE`].
fn revives(
    root: &Path,
    base: &str,
    gone: &[&String],
    left: &Files,
    entries: &Entries,
) -> Result<bool, String> {
    let removed = records_at(root, base, gone.iter().copied())?;
    let superseded = |older: &String| left.contains_key(&format!("{DIR}/{older}"));
    if removed.iter().any(|r| r.supersedes.iter().any(superseded)) {
        return Ok(true);
    }
    let mut exposed: Vec<(&str, &str)> = removed
        .iter()
        .filter_map(|r| Some((r, entries.get(&r.item)?)))
        .flat_map(|(r, entry)| {
            r.metrics
                .keys()
                .filter(|metric| entry.metrics.contains_key(*metric))
                .map(|metric| (r.item.as_str(), metric.as_str()))
        })
        .collect();
    if exposed.is_empty() {
        return Ok(false);
    }
    for other in records_at(root, base, left.keys())? {
        exposed
            .retain(|(item, metric)| other.item != *item || !other.metrics.contains_key(*metric));
    }
    Ok(!exposed.is_empty())
}

/// The records among `paths` as `rev` holds them.
fn records_at<'a>(
    root: &Path,
    rev: &str,
    paths: impl Iterator<Item = &'a String>,
) -> Result<Vec<Record>, String> {
    let named = paths.filter_map(|path| {
        let name = path.strip_prefix(DIR)?.strip_prefix('/')?;
        records::is_record_name(name).then_some((path, name))
    });
    named
        .map(|(path, name)| Record::parse(name, &show(root, rev, path)?))
        .collect()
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

#[cfg(test)]
mod tests;
