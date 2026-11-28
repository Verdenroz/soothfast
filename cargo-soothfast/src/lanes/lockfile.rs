//! `Cargo.lock` as a dependency graph, so a lock change reaches only the
//! packages whose resolved closure it touches.
//!
//! The lock is cargo's resolve over every feature, target and dependency
//! kind, so the entries reachable from a member's own entry are a superset of
//! the dependencies any build of that member resolves. A build script or test
//! that reads the lock as a file reads all of it, which a package declares
//! with a `files` claim on it. Only the subset of the format cargo
//! writes is read: anything else is a parse failure, and the caller then
//! treats the whole file as changed.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use super::inputs::LOCK_FILE;
use crate::invoke;
use crate::runcache::hashed;

/// One `[[package]]` entry's identity: name, version and source, with no
/// source for a workspace member or a path dependency.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Key {
    pub name: String,
    pub version: String,
    pub source: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
struct Entry {
    checksum: Option<String>,
    deps: Vec<Key>,
}

/// A parsed lock: every entry with its resolved dependencies, and the text
/// outside the entries (the format version, `[metadata]`, patch tables).
#[derive(Debug, PartialEq)]
pub struct Lock {
    header: String,
    entries: BTreeMap<Key, Entry>,
}

/// An entry as written, before its dependency strings are resolved.
#[derive(Default)]
struct Raw {
    name: Option<String>,
    version: Option<String>,
    source: Option<String>,
    checksum: Option<String>,
    deps: Vec<String>,
}

impl Lock {
    /// The lock in `text`, or why it is not the subset cargo writes. A
    /// dependency string must name exactly one entry.
    pub fn parse(text: &str) -> Result<Lock, String> {
        let mut header = String::new();
        let mut raws: Vec<Raw> = Vec::new();
        let mut in_package = false;
        let mut lines = text.lines();
        while let Some(line) = lines.next() {
            let line = line.trim_end();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            if line == "[[package]]" {
                raws.push(Raw::default());
                in_package = true;
                continue;
            }
            if line.starts_with('[') {
                in_package = false;
            }
            let Some(raw) = raws.last_mut().filter(|_| in_package) else {
                header.push_str(line);
                header.push('\n');
                continue;
            };
            let (key, value) = line
                .split_once(" = ")
                .ok_or_else(|| format!("unreadable line {line:?}"))?;
            match key {
                "name" => raw.name = Some(string(value)?),
                "version" => raw.version = Some(string(value)?),
                "source" => raw.source = Some(string(value)?),
                "checksum" => raw.checksum = Some(string(value)?),
                "dependencies" => raw.deps = array(value, &mut lines)?,
                other => return Err(format!("unknown package key {other:?}")),
            }
        }
        resolve(header, raws)
    }

    /// The lock committed at `rev` beside `root`, which may lie below the
    /// repository's top level.
    pub fn at(root: &Path, rev: &str) -> Result<Lock, String> {
        let text = invoke::git_in(root, &["show", &format!("{rev}:./{LOCK_FILE}")])
            .map_err(|_| format!("{rev} has no {LOCK_FILE}"))?;
        Lock::parse(&text).map_err(|e| format!("the {LOCK_FILE} at {rev} does not parse: {e}"))
    }

    /// The entries `member`, a workspace package, reaches, its own included;
    /// `None` when no single sourceless entry carries its name.
    pub fn closure(&self, member: &str) -> Option<BTreeSet<Key>> {
        let mut own = self
            .entries
            .keys()
            .filter(|k| k.name == member && k.source.is_none());
        let start = own.next()?.clone();
        if own.next().is_some() {
            return None;
        }
        let mut seen = BTreeSet::new();
        let mut queue = vec![start];
        while let Some(key) = queue.pop() {
            if let Some(entry) = self.entries.get(&key)
                && seen.insert(key)
            {
                queue.extend(entry.deps.iter().cloned());
            }
        }
        Some(seen)
    }

    /// The digest of the header and of the `keys` entries, which moves with
    /// any change a build of those entries could see.
    pub fn digest(&self, keys: &BTreeSet<Key>) -> String {
        let entries = keys
            .iter()
            .filter_map(|k| self.entries.get(k).map(|e| (k, e)))
            .map(|(k, e)| format!("{k:?}\u{0}{e:?}"));
        let parts: Vec<String> = ["cargo-lock-v1".to_string(), self.header.clone()]
            .into_iter()
            .chain(entries)
            .collect();
        hashed(&parts)
    }

    /// The entries that differ between `base` and `head`, or why the change
    /// reaches every package: a changed header, or an entry whose name and
    /// version stayed while its source moved.
    pub fn changed(base: &Lock, head: &Lock) -> Result<BTreeSet<Key>, String> {
        if base.header != head.header {
            return Err("Cargo.lock's version or a table outside its packages changed".into());
        }
        if let Some((name, version)) = only_in(base, head)
            .intersection(&only_in(head, base))
            .next()
        {
            return Err(format!(
                "Cargo.lock moved {name} {version} to another source"
            ));
        }
        let differs = |a: &Lock, b: &Lock| -> Vec<Key> {
            a.entries
                .iter()
                .filter(|(k, e)| b.entries.get(*k) != Some(*e))
                .map(|(k, _)| k.clone())
                .collect()
        };
        Ok(differs(base, head)
            .into_iter()
            .chain(differs(head, base))
            .collect())
    }

    /// Whether the `changed` entries reach `member` in `base` or in `head`;
    /// `None` when either lock has no entry for it.
    pub fn reaches(
        base: &Lock,
        head: &Lock,
        member: &str,
        changed: &BTreeSet<Key>,
    ) -> Option<bool> {
        let (from_base, from_head) = (base.closure(member)?, head.closure(member)?);
        Some(from_base.union(&from_head).any(|k| changed.contains(k)))
    }
}

/// Both sides of a `Cargo.lock` change and the entries it changed.
pub struct LockChange {
    pub base: Lock,
    pub head: Lock,
    pub changed: BTreeSet<Key>,
}

impl LockChange {
    /// The lock at `merge_base` against the one in the work tree at `root`,
    /// or why the change must reach every package.
    pub fn read(root: &Path, merge_base: &str) -> Result<LockChange, String> {
        let head = std::fs::read_to_string(root.join(LOCK_FILE))
            .map_err(|e| format!("cannot read the head lock: {e}"))?;
        let base = Lock::at(root, merge_base)?;
        let head = Lock::parse(&head).map_err(|e| format!("the head lock does not parse: {e}"))?;
        let changed = Lock::changed(&base, &head)?;
        Ok(LockChange {
            base,
            head,
            changed,
        })
    }

    /// Whether the change reaches `member`; `None` when either side has no
    /// entry for it.
    pub fn reaches(&self, member: &str) -> Option<bool> {
        Lock::reaches(&self.base, &self.head, member, &self.changed)
    }
}

/// The name and version of each entry of `a` that `b` lacks.
fn only_in<'a>(a: &'a Lock, b: &Lock) -> BTreeSet<(&'a str, &'a str)> {
    a.entries
        .keys()
        .filter(|k| !b.entries.contains_key(*k))
        .map(|k| (k.name.as_str(), k.version.as_str()))
        .collect()
}

/// A quoted TOML string as cargo writes it: no escapes.
fn string(value: &str) -> Result<String, String> {
    value
        .strip_prefix('"')
        .and_then(|v| v.strip_suffix('"'))
        .filter(|v| !v.contains(['"', '\\']))
        .map(str::to_string)
        .ok_or_else(|| format!("unreadable string {value:?}"))
}

/// A string array: `[` then one `"item",` a line until `]`, or `[]`.
fn array<'a>(
    value: &str,
    lines: &mut impl Iterator<Item = &'a str>,
) -> Result<Vec<String>, String> {
    match value {
        "[]" => Ok(Vec::new()),
        "[" => {
            let mut out = Vec::new();
            for line in lines.by_ref() {
                let item = line.trim();
                if item == "]" {
                    return Ok(out);
                }
                out.push(string(item.strip_suffix(',').unwrap_or(item))?);
            }
            Err("unterminated dependencies array".into())
        }
        other => Err(format!("unreadable dependencies {other:?}")),
    }
}

fn resolve(header: String, raws: Vec<Raw>) -> Result<Lock, String> {
    let mut keys = Vec::with_capacity(raws.len());
    for raw in &raws {
        let (Some(name), Some(version)) = (&raw.name, &raw.version) else {
            return Err("a package lacks its name or version".into());
        };
        keys.push(Key {
            name: name.clone(),
            version: version.clone(),
            source: raw.source.clone(),
        });
    }
    let mut entries = BTreeMap::new();
    for (key, raw) in keys.iter().zip(raws) {
        let deps = raw
            .deps
            .iter()
            .map(|d| dependency(d, &keys))
            .collect::<Result<Vec<_>, _>>()?;
        let entry = Entry {
            checksum: raw.checksum,
            deps,
        };
        if entries.insert(key.clone(), entry).is_some() {
            return Err(format!("{} {} is listed twice", key.name, key.version));
        }
    }
    Ok(Lock { header, entries })
}

/// The one entry of `keys` the dependency string `dep` names: `name`,
/// `name version` or `name version (source)`.
fn dependency(dep: &str, keys: &[Key]) -> Result<Key, String> {
    let mut parts = dep.splitn(3, ' ');
    let name = parts.next().unwrap_or_default();
    let version = parts.next();
    let source = parts
        .next()
        .map(|s| {
            s.strip_prefix('(')
                .and_then(|s| s.strip_suffix(')'))
                .ok_or(())
        })
        .transpose()
        .map_err(|()| format!("unreadable dependency {dep:?}"))?;
    let mut found = keys.iter().filter(|k| {
        k.name == name
            && version.is_none_or(|v| k.version == v)
            && source.is_none_or(|s| k.source.as_deref() == Some(s))
    });
    match (found.next(), found.next()) {
        (Some(key), None) => Ok(key.clone()),
        _ => Err(format!(
            "dependency {dep:?} does not name exactly one package"
        )),
    }
}

#[cfg(test)]
mod tests;
