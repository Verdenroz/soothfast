//! `action/land.sh` lands the deletion of an accept record, with a stub `gh`
//! standing in for the API.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

const GH: &str = r#"#!/bin/sh
case "$*" in
"repo view"*) echo main ;;
*git/ref/heads/main*) git rev-parse HEAD ;;
*git/ref/heads/*) [ -n "${STUB_BRANCH-}" ] || exit 1; echo "$STUB_BRANCH" ;;
*/compare/*) printf '{"status":"ahead","merge_base_commit":{"sha":"%s"},"total_commits":1,"commits":[{"author":{"login":"soothfast-bot[bot]"}}]}' "$(git rev-parse HEAD)" ;;
*recursive=1*) printf '%s' "$STUB_LISTING" ;;
*git/trees*) cat >"$STUB_TREE"; echo tree ;;
*git/commits/*) echo branch-tree ;;
*git/commits*) cat >/dev/null; echo commit ;;
"pr create"*) echo https://example.invalid/pull/1 ;;
*/rules/*) echo 0 ;;
esac
"#;

const RECORDS: [&str; 2] = [
    "soothfast.lock.d/gate/pkg.a@0123456789abcdef.json",
    "soothfast.lock.d/gate/pkg.b@0123456789abcdef.json",
];

fn git(dir: &Path, args: &[&str]) {
    let identity = [
        "-c",
        "user.name=t",
        "-c",
        "user.email=t@t",
        "-c",
        "commit.gpgsign=false",
    ];
    let status = Command::new("git")
        .args(identity)
        .args(args)
        .current_dir(dir)
        .status()
        .unwrap();
    assert!(status.success(), "git {args:?}");
}

/// A repository whose two records have been deleted but not staged.
fn deleted_records(root: &Path) -> PathBuf {
    let work = root.join("work");
    fs::create_dir_all(work.join("soothfast.lock.d/gate")).unwrap();
    for record in RECORDS {
        fs::write(work.join(record), format!("{record}\n")).unwrap();
    }
    fs::write(work.join("README.md"), "one\n").unwrap();
    git(&work, &["init", "-q"]);
    git(&work, &["add", "-A"]);
    git(&work, &["commit", "-q", "-m", "x"]);
    for record in RECORDS {
        fs::remove_file(work.join(record)).unwrap();
    }
    work
}

/// The paths `land.sh` sends to be deleted. `branch` is the bot branch's tip
/// to commit on, if it has one, and `held` what the base tree lists.
fn landed(tag: &str, branch: &str, held: &[&str], truncated: bool) -> Vec<String> {
    let root = std::env::temp_dir().join(format!("soothfast-land-{tag}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    let work = deleted_records(&root);
    let bin = root.join("bin");
    fs::create_dir_all(&bin).unwrap();
    fs::write(bin.join("gh"), GH).unwrap();
    Command::new("chmod")
        .arg("+x")
        .arg(bin.join("gh"))
        .status()
        .unwrap();
    let held: Vec<_> = held
        .iter()
        .map(|path| serde_json::json!({ "path": path }))
        .collect();
    let listing = serde_json::json!({ "tree": held, "truncated": truncated });
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("../action/land.sh");
    let path = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap());
    let status = Command::new("bash")
        .arg(script)
        .current_dir(&work)
        .env("PATH", path)
        .env("STUB_TREE", root.join("tree.json"))
        .env("STUB_BRANCH", branch)
        .env("STUB_LISTING", listing.to_string())
        .env("TOKEN", "t")
        .env("APP_SLUG", "soothfast-bot")
        .env("TITLE", "chore: regenerate")
        .env("PATHS", RECORDS.join(" "))
        .env("GITHUB_REPOSITORY", "acme/items")
        .status()
        .unwrap();
    assert!(status.success());
    let sent = fs::read_to_string(root.join("tree.json")).unwrap();
    fs::remove_dir_all(&root).unwrap();
    let sent: serde_json::Value = serde_json::from_str(&sent).unwrap();
    sent["tree"]
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| {
            assert!(entry["sha"].is_null(), "{entry}");
            entry["path"].as_str().unwrap().to_string()
        })
        .collect()
}

#[test]
fn a_deleted_record_lands_as_a_deletion() {
    assert_eq!(landed("plain", "", &RECORDS, false), RECORDS);
}

#[test]
fn a_deletion_the_bot_branch_already_made_is_not_sent_again() {
    let held = [RECORDS[1]];
    assert_eq!(landed("made", "tip", &held, false), held);
}

#[test]
fn a_truncated_listing_leaves_the_deletions_as_they_are() {
    assert_eq!(landed("truncated", "tip", &[], true), RECORDS);
}
