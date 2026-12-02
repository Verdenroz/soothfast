//! The stored run of an ancestor of the merge-base, taken as the merge-base's
//! when nothing between them can change the bench binary.

use std::collections::BTreeSet;
use std::path::Path;

use crate::invoke;

/// How far back along first parents a stored run is looked for. The run cache
/// keeps few runs, so older ones are gone.
const DEPTH: usize = 64;

/// The first-parent ancestors of `sha`, nearest first, not `sha` itself.
pub(super) fn ancestors(root: &Path, sha: &str) -> Vec<String> {
    let depth = (DEPTH + 1).to_string();
    invoke::git_in(
        root,
        &["rev-list", "--first-parent", "--max-count", &depth, sha],
    )
    .map(|list| list.lines().skip(1).map(String::from).collect())
    .unwrap_or_default()
}

/// The files under `root` that differ between `from` and `to`, named from
/// `root`.
pub(super) fn touched(root: &Path, from: &str, to: &str) -> Option<BTreeSet<String>> {
    let list = invoke::git_in(
        root,
        &[
            "-c",
            "core.quotepath=false",
            "diff",
            "--name-only",
            "--no-renames",
            "--relative",
            from,
            to,
        ],
    )
    .ok()?;
    Some(list.lines().map(String::from).collect())
}

/// What `found` returns for the nearest of `ancestors` that has something,
/// when `clean` holds for that ancestor. A farther one is never tried, since
/// its distance to the merge-base only adds files.
pub(super) fn nearest<T>(
    ancestors: impl IntoIterator<Item = String>,
    found: impl Fn(&str) -> Option<T>,
    clean: impl Fn(&str) -> bool,
) -> Option<(String, T)> {
    let (ancestor, hit) = ancestors
        .into_iter()
        .find_map(|a| found(&a).map(|hit| (a, hit)))?;
    clean(&ancestor).then_some((ancestor, hit))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test::fixture::TempRepo;

    fn names(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn the_nearest_stored_ancestor_is_taken_when_it_is_clean() {
        let found = |a: &str| (a != "a").then(|| a.to_uppercase());
        let got = nearest(names(&["a", "b", "c"]), found, |_| true);
        assert_eq!(got, Some(("b".to_string(), "B".to_string())));
    }

    #[test]
    fn a_dirty_nearest_ancestor_is_not_passed_over_for_a_farther_one() {
        let seen = std::cell::RefCell::new(Vec::new());
        let clean = |a: &str| {
            seen.borrow_mut().push(a.to_string());
            a == "c"
        };
        let got = nearest(names(&["a", "b", "c"]), |_| Some(()), clean);
        assert_eq!(got, None);
        assert_eq!(seen.into_inner(), ["a"]);
    }

    #[test]
    fn no_stored_ancestor_is_no_reference() {
        assert_eq!(nearest(names(&["a"]), |_| None::<()>, |_| true), None);
    }

    #[test]
    fn touched_names_files_from_a_project_below_the_repository_root() {
        let repo = TempRepo::new("ancestor-subdir");
        repo.write("sub/a.txt", "1");
        repo.write("other.txt", "1");
        repo.git(&["add", "-A"]);
        repo.commit();
        let from = repo.git(&["rev-parse", "HEAD"]);
        repo.write("sub/a.txt", "2");
        repo.write("other.txt", "2");
        repo.git(&["add", "-A"]);
        repo.commit();
        let to = repo.git(&["rev-parse", "HEAD"]);
        assert_eq!(
            touched(&repo.root.join("sub"), &from, &to),
            Some(BTreeSet::from(["a.txt".to_string()]))
        );
    }

    #[test]
    fn ancestors_follow_first_parents_and_touched_names_the_diff() {
        let repo = TempRepo::new("ancestors");
        let mut shas = Vec::new();
        for (file, text) in [("a.txt", "1"), ("b.txt", "2"), ("c.txt", "3")] {
            repo.write(file, text);
            repo.git(&["add", "-A"]);
            repo.commit();
            shas.push(repo.git(&["rev-parse", "HEAD"]));
        }
        assert_eq!(
            ancestors(&repo.root, &shas[2]),
            [shas[1].clone(), shas[0].clone()]
        );
        assert_eq!(
            touched(&repo.root, &shas[0], &shas[2]),
            Some(BTreeSet::from(["b.txt".to_string(), "c.txt".to_string()]))
        );
    }
}
