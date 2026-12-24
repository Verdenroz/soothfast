//! Two branches that accept binds, merged with plain `git merge`.

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::process::{Command, Output};

use soothfast_docs::lockfile::{self, Binds, LOCKFILE};

struct Repo(PathBuf);

impl Repo {
    /// A repository on `main` with whatever `base` locks committed.
    fn new(tag: &str, base: impl FnOnce(&Repo)) -> Repo {
        let dir =
            std::env::temp_dir().join(format!("soothfast-merge-{}-{tag}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let repo = Repo(dir);
        repo.git_ok(&["init", "-q", "-b", "main"]);
        base(&repo);
        repo.commit();
        repo
    }

    fn git(&self, args: &[&str]) -> Output {
        Command::new("git")
            .args(["-c", "commit.gpgsign=false", "-c", "tag.gpgsign=false"])
            .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
            .args(args)
            .current_dir(&self.0)
            .output()
            .unwrap()
    }

    fn git_ok(&self, args: &[&str]) {
        let out = self.git(args);
        assert!(out.status.success(), "git {args:?}: {out:?}");
    }

    fn commit(&self) {
        self.git_ok(&["add", "-A"]);
        self.git_ok(&["commit", "-q", "--allow-empty", "-m", "c"]);
    }

    /// Commit `ours` and `theirs` on two branches of `main`, then merge them.
    fn merge(&self, ours: impl FnOnce(&Repo), theirs: impl FnOnce(&Repo)) -> bool {
        self.git_ok(&["checkout", "-q", "-b", "theirs"]);
        theirs(self);
        self.commit();
        self.git_ok(&["checkout", "-q", "-b", "ours", "main"]);
        ours(self);
        self.commit();
        self.git(&["merge", "--no-edit", "theirs"]).status.success()
    }

    /// `docs accept` over pages that bind exactly the items of `pages`.
    fn accept(&self, pages: &[(&str, &str)]) {
        let fresh = binds(pages);
        let bound: BTreeSet<&str> = fresh.keys().map(String::as_str).collect();
        lockfile::accept(&self.0, &fresh, &bound, true).unwrap();
    }

    fn locked(&self) -> Binds {
        lockfile::read(&self.0).unwrap().binds()
    }

    fn write_v2(&self, pairs: &[(&str, &str)]) {
        let doc = serde_json::json!({ "version": 2, "binds": binds(pairs) });
        let text = serde_json::to_string_pretty(&doc).unwrap() + "\n";
        std::fs::write(self.0.join(LOCKFILE), text).unwrap();
    }
}

impl Drop for Repo {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).ok();
    }
}

fn binds(pairs: &[(&str, &str)]) -> Binds {
    pairs
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
}

const BASE: [(&str, &str); 3] = [("a::x", "11"), ("a::y", "22"), ("a::z", "33")];

fn folder_base(repo: &Repo) {
    repo.accept(&BASE);
}

fn v2_base(repo: &Repo) {
    repo.write_v2(&BASE);
}

#[test]
fn accepts_of_neighbouring_binds_merge() {
    for (tag, base) in [
        ("near-folder", folder_base as fn(&Repo)),
        ("near-v2", v2_base),
    ] {
        let repo = Repo::new(tag, base);
        assert!(repo.merge(
            |r| r.accept(&[("a::x", "aa"), ("a::y", "22"), ("a::z", "33")]),
            |r| r.accept(&[("a::x", "11"), ("a::y", "bb"), ("a::z", "33")]),
        ));
        assert_eq!(
            repo.locked(),
            binds(&[("a::x", "aa"), ("a::y", "bb"), ("a::z", "33")])
        );
    }
}

#[test]
fn new_binds_at_one_spot_in_the_sort_order_merge() {
    let repo = Repo::new("same-spot", folder_base);
    let with = |extra: (&'static str, &'static str)| {
        move |r: &Repo| r.accept(&[BASE[0], BASE[1], BASE[2], extra])
    };
    assert!(repo.merge(with(("a::xa", "aa")), with(("a::xb", "bb"))));
    assert_eq!(repo.locked().len(), 5);
}

#[test]
fn the_first_accept_on_both_branches_merges() {
    let repo = Repo::new("first", |_| {});
    assert!(repo.merge(
        |r| r.accept(&[("a::x", "aa")]),
        |r| r.accept(&[("a::y", "bb")]),
    ));
    assert_eq!(repo.locked(), binds(&[("a::x", "aa"), ("a::y", "bb")]));
}

#[test]
fn one_bind_changed_two_ways_conflicts() {
    for (tag, base) in [
        ("two-ways-folder", folder_base as fn(&Repo)),
        ("two-ways-v2", v2_base),
    ] {
        let repo = Repo::new(tag, base);
        assert!(!repo.merge(
            |r| r.accept(&[("a::x", "aa"), ("a::y", "22"), ("a::z", "33")]),
            |r| r.accept(&[("a::x", "bb"), ("a::y", "22"), ("a::z", "33")]),
        ));
        let err = lockfile::read(&repo.0).unwrap_err();
        assert!(err.contains(&lockfile::file_name("a::x")), "{err}");
    }
}

#[test]
fn the_same_change_on_both_branches_merges() {
    let repo = Repo::new("same-change", v2_base);
    let change = |r: &Repo| r.accept(&[("a::x", "aa"), ("a::y", "22"), ("a::z", "33")]);
    assert!(repo.merge(change, change));
    assert_eq!(repo.locked()["a::x"], "aa");
}

#[test]
fn unbinding_one_item_and_changing_another_merge() {
    for (tag, base) in [
        ("unbind-folder", folder_base as fn(&Repo)),
        ("unbind-v2", v2_base),
    ] {
        let repo = Repo::new(tag, base);
        assert!(repo.merge(
            |r| r.accept(&[("a::x", "11"), ("a::z", "33")]),
            |r| r.accept(&[("a::x", "11"), ("a::y", "22"), ("a::z", "cc")]),
        ));
        assert_eq!(repo.locked(), binds(&[("a::x", "11"), ("a::z", "cc")]));
    }
}

fn migrate(repo: &Repo) {
    lockfile::migrate(&repo.0).unwrap();
}

#[test]
fn two_branches_migrating_merge() {
    let repo = Repo::new("both-migrate", v2_base);
    assert!(repo.merge(migrate, migrate));
    assert_eq!(repo.locked(), binds(&BASE));
}

#[test]
fn accepting_a_new_bind_while_the_other_branch_migrates_merges() {
    let new = ("b::new", "44");
    let accept = move |r: &Repo| r.accept(&[BASE[0], BASE[1], BASE[2], new]);
    for (tag, migrate_is_ours) in [("migrate-ours", true), ("migrate-theirs", false)] {
        let repo = Repo::new(tag, v2_base);
        let merged = if migrate_is_ours {
            repo.merge(migrate, accept)
        } else {
            repo.merge(accept, migrate)
        };
        assert!(merged);
        assert_eq!(repo.locked(), binds(&[BASE[0], BASE[1], BASE[2], new]));
        assert!(lockfile::read(&repo.0).unwrap().file.is_empty());
    }
}

/// Neither branch's file exists in the base, so git cannot tell which of the
/// two fingerprints is the newer one.
#[test]
fn changing_a_bind_while_the_other_branch_migrates_it_conflicts() {
    let repo = Repo::new("migrate-changed", v2_base);
    assert!(!repo.merge(|r| r.accept(&[("a::x", "aa"), BASE[1], BASE[2]]), migrate,));
    let err = lockfile::read(&repo.0).unwrap_err();
    assert!(err.contains(&lockfile::file_name("a::x")), "{err}");
}
