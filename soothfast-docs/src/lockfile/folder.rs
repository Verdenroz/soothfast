//! `soothfast.lock.d/docs/`: one file per bound item, so accepts of different
//! binds never touch the same file.

use std::collections::BTreeMap;
use std::path::Path;

use soothfast_registry::fnv1a;

use super::VERSION;

/// Folder of per-item lock files, relative to the workspace root.
pub const FOLDER: &str = "soothfast.lock.d/docs";

/// One item's lock file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// Fingerprint format the entry was written under.
    pub format: u64,
    /// Fingerprint (hex).
    pub fingerprint: String,
}

/// Longest encoded item a file name spells out in full, which keeps every name
/// under the 255 bytes a file system allows.
const LONG: usize = 150;

/// The file name that locks `item`: the path with `::` as `.` and other bytes
/// outside `[A-Za-z0-9_-]` percent-encoded, then `@` and a hash of the path. A
/// path over 150 encoded bytes is cut there and takes the whole hash, and its
/// file's content names the item.
pub fn file_name(item: &str) -> String {
    let encoded = encode_item(item);
    let hash = fnv1a(item.as_bytes());
    if encoded.len() <= LONG {
        // The hash keeps `a::b` and `a::B` apart on case-insensitive file systems.
        return format!("{encoded}@{:08x}", hash as u32);
    }
    let cut = match encoded[..LONG].rfind('%') {
        Some(at) if at + 3 > LONG => at,
        _ => LONG,
    };
    format!("{}@{hash:016x}", &encoded[..cut])
}

fn encode_item(item: &str) -> String {
    let segments: Vec<String> = item.split("::").map(encode).collect();
    segments.join(".")
}

fn encode(segment: &str) -> String {
    segment
        .bytes()
        .map(|b| match b {
            b'_' | b'-' => char::from(b).to_string(),
            _ if b.is_ascii_alphanumeric() => char::from(b).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

fn decode(segment: &str) -> Option<String> {
    let mut out = Vec::new();
    let mut bytes = segment.bytes();
    while let Some(b) = bytes.next() {
        if b == b'%' {
            let hex = [bytes.next()?, bytes.next()?];
            out.push(u8::from_str_radix(std::str::from_utf8(&hex).ok()?, 16).ok()?);
        } else {
            out.push(b);
        }
    }
    String::from_utf8(out).ok()
}

/// The item the file `name` locks, `listed` being the one its content names.
/// `None` when `name` is not exactly that item's file name, or when the content
/// names an item the name already spells, or omits one it cuts.
fn item_of(name: &str, listed: Option<&str>) -> Option<String> {
    let item = match listed {
        Some(item) => item.to_string(),
        None => {
            let (encoded, _) = name.rsplit_once('@')?;
            let segments: Option<Vec<String>> = encoded.split('.').map(decode).collect();
            segments?.join("::")
        }
    };
    let long = encode_item(&item).len() > LONG;
    (long == listed.is_some() && file_name(&item) == name).then_some(item)
}

/// A content line: the entry, and the item when the line names it.
fn parse(content: &str) -> Option<(Entry, Option<&str>)> {
    let fields: Vec<&str> = content.trim_end().split(' ').collect();
    let blank = |f: &&str| f.is_empty() || f.contains(char::is_whitespace);
    if fields.iter().any(blank) {
        return None;
    }
    let (format, fingerprint, item) = match fields[..] {
        [format, fingerprint] => (format, fingerprint, None),
        [format, fingerprint, item] => (format, fingerprint, Some(item)),
        _ => return None,
    };
    let entry = Entry {
        format: format.parse().ok()?,
        fingerprint: fingerprint.to_string(),
    };
    Some((entry, item))
}

/// Every entry under `root`'s folder, by item. A missing folder is empty and
/// dotfiles are skipped.
pub(super) fn read(root: &Path) -> Result<BTreeMap<String, Entry>, String> {
    let dir = root.join(FOLDER);
    let mut entries = BTreeMap::new();
    if !dir.exists() {
        return Ok(entries);
    }
    for file in std::fs::read_dir(&dir).map_err(|e| format!("{FOLDER}: {e}"))? {
        let file = file.map_err(|e| format!("{FOLDER}: {e}"))?;
        let name = file.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') {
            continue;
        }
        let at = format!("{FOLDER}/{name}");
        let content = std::fs::read_to_string(file.path()).map_err(|e| format!("{at}: {e}"))?;
        let (entry, listed) = parse(&content)
            .ok_or_else(|| format!("{at}: expected one line, `<format> <fingerprint>`"))?;
        let item = item_of(&name, listed)
            .ok_or_else(|| format!("{at}: not the file name of the item it locks"))?;
        entries.insert(item, entry);
    }
    Ok(entries)
}

/// Lock `item` at `fingerprint`, in the current format.
pub(super) fn write(root: &Path, item: &str, fingerprint: &str) -> Result<(), String> {
    std::fs::create_dir_all(root.join(FOLDER)).map_err(|e| format!("{FOLDER}: {e}"))?;
    let at = format!("{FOLDER}/{}", file_name(item));
    let named = if encode_item(item).len() > LONG {
        format!(" {item}")
    } else {
        String::new()
    };
    std::fs::write(root.join(&at), format!("{VERSION} {fingerprint}{named}\n"))
        .map_err(|e| format!("{at}: {e}"))
}

pub(super) fn remove(root: &Path, item: &str) -> Result<(), String> {
    let at = format!("{FOLDER}/{}", file_name(item));
    std::fs::remove_file(root.join(&at)).map_err(|e| format!("{at}: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lockfile::scratch;

    fn put(root: &Path, name: &str, content: &str) {
        std::fs::create_dir_all(root.join(FOLDER)).unwrap();
        std::fs::write(root.join(FOLDER).join(name), content).unwrap();
    }

    #[test]
    fn names_round_trip() {
        for item in [
            "a::b",
            "a::B",
            "src/app.ts#Foo.bar",
            "demo::Wrapper<T, U>::get",
            "démo::naïve",
            "a:::b",
            "a::.b",
            "50%::@x",
        ] {
            let name = file_name(item);
            assert_eq!(item_of(&name, None).as_deref(), Some(item), "{name}");
            assert!(name.is_ascii() && !name.contains(['/', ':', '<']), "{name}");
        }
    }

    #[test]
    fn names_spell_the_path_and_hash_it() {
        assert!(file_name("a::b").starts_with("a.b@"));
        assert!(file_name("src/app.ts#Foo.bar").starts_with("src%2Fapp%2Ets%23Foo%2Ebar@"));
    }

    #[test]
    fn names_differ_beyond_letter_case() {
        let (lower, upper) = (file_name("a::b"), file_name("a::B"));
        assert!(!lower.eq_ignore_ascii_case(&upper));
    }

    #[test]
    fn a_name_is_only_accepted_in_its_one_spelling() {
        let name = file_name("a::b");
        let hash = name.rsplit_once('@').unwrap().1;
        for wrong in [
            "a.b".to_string(),
            "a.b@00000000".to_string(),
            format!("a.c@{hash}"),
            format!("%61.b@{hash}"),
            format!("a.%zz@{hash}"),
            format!("a.b%@{hash}"),
        ] {
            assert_eq!(item_of(&wrong, None), None, "{wrong}");
        }
    }

    fn long_item(tail: &str) -> String {
        format!("src/{}.ts#{tail}", "a".repeat(200))
    }

    #[test]
    fn a_long_name_is_cut_and_takes_the_whole_hash() {
        let (one, two) = (file_name(&long_item("one")), file_name(&long_item("two")));
        let (prefix, hash) = one.rsplit_once('@').unwrap();
        assert_eq!((prefix.len(), hash.len()), (LONG, 16));
        assert!(two.starts_with(prefix));
        assert_ne!(one, two);
    }

    #[test]
    fn a_long_name_is_not_cut_inside_an_encoded_byte() {
        for before in [LONG - 1, LONG - 2] {
            let item = format!("{}/{}", "a".repeat(before), "b".repeat(20));
            let name = file_name(&item);
            assert_eq!(name.rsplit_once('@').unwrap().0, "a".repeat(before));
        }
        let item = format!("{}/{}", "a".repeat(LONG - 3), "b".repeat(20));
        let name = file_name(&item);
        assert!(name.rsplit_once('@').unwrap().0.ends_with("%2F"), "{name}");
    }

    #[test]
    fn a_long_entry_is_read_by_the_item_its_content_names() {
        let root = scratch("folder-long");
        let item = long_item("run");
        put(&root, &file_name(&item), &format!("2 00ff {item}\n"));
        assert_eq!(read(&root).unwrap()[&item].fingerprint, "00ff");
    }

    #[test]
    fn content_must_name_the_item_exactly_when_the_name_is_cut() {
        let item = long_item("run");
        for (name, content) in [
            (file_name(&item), "2 00ff\n".to_string()),
            (file_name(&item), format!("2 00ff {}\n", long_item("other"))),
            (file_name("a::b"), "2 00ff a::b\n".to_string()),
        ] {
            let root = scratch("folder-long-wrong");
            put(&root, &name, &content);
            let err = read(&root).unwrap_err();
            assert!(err.contains(&name), "{content:?}: {err}");
        }
    }

    #[test]
    fn entries_are_read_by_item_and_dotfiles_ignored() {
        let root = scratch("folder-read");
        put(&root, &file_name("a::b"), "2 00ff00ff00ff00ff\n");
        put(&root, ".DS_Store", "junk");
        let entries = read(&root).unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries["a::b"].format, 2);
        assert_eq!(entries["a::b"].fingerprint, "00ff00ff00ff00ff");
    }

    #[test]
    fn a_bad_name_is_an_error_naming_the_file() {
        let root = scratch("folder-name");
        put(&root, "a.b@00000000", "2 00ff\n");
        let err = read(&root).unwrap_err();
        assert!(err.contains("soothfast.lock.d/docs/a.b@00000000"), "{err}");
    }

    #[test]
    fn unparseable_content_is_an_error_naming_the_file() {
        let name = file_name("a::b");
        for content in [
            "",
            "2\n",
            "00ff\n",
            "x 00ff\n",
            "2 00 ff\n",
            "<<<<<<< HEAD\n2 00ff\n=======\n2 11ff\n>>>>>>> b\n",
        ] {
            let root = scratch("folder-content");
            put(&root, &name, content);
            let err = read(&root).unwrap_err();
            assert!(err.contains(&name), "{content:?}: {err}");
        }
    }
}
