use super::*;
use crate::test::fixture::TempDir;

const HEAD: &str = "0123456789abcdef0123456789abcdef01234567";
const ON: &str = "[bot]\naccept = true\n";

fn lane(tag: &str, lines: &str) -> (TempDir, Target) {
    let results = TempDir::new(&format!("offer-{tag}"));
    fs::create_dir_all(&*results).unwrap();
    fs::write(results.join("docs.accept"), lines).unwrap();
    let target = Target {
        pull_request: 12,
        head: HEAD.into(),
        dir: results.join("out"),
    };
    (results, target)
}

const BIND: &str =
    "{\"docs\":{\"item\":\"d::x\",\"fingerprint\":\"0123456789abcdef\",\"at\":[\"a.md:1\"]}}\n";

#[test]
fn the_checksum_names_the_file_written() {
    let (results, target) = lane("written", BIND);
    let offered = offer(&results, &target, ON).unwrap().unwrap();
    let sum = offered.checksum.unwrap();
    assert!(offered.section.contains(&sum), "{}", offered.section);
    let file = fs::read(target.dir.join("proposal.json")).unwrap();
    assert_eq!(sum, checksum(&file));
    let doc: serde_json::Value = serde_json::from_slice(&file).unwrap();
    assert_eq!(doc["pull_request"], 12);
    assert_eq!(doc["head"], HEAD);
}

#[test]
fn nothing_is_written_unless_accept_is_on_and_there_is_something() {
    for (tag, lines, config) in [
        ("off", BIND, "[bot]\nlabels = true\n"),
        ("typo", BIND, "[bot]\naccept = \"true\"\n"),
        ("empty", "", ON),
    ] {
        let (results, target) = lane(tag, lines);
        assert_eq!(offer(&results, &target, config), Ok(None), "{tag}");
        assert!(!target.dir.exists(), "{tag}");
    }
}

#[test]
fn a_section_over_half_the_comment_offers_only_the_cli() {
    let lines: String = (0..100)
        .map(|i| BIND.replace("d::x", &format!("d::{}{i}", "x".repeat(400))))
        .collect();
    let (results, target) = lane("long", &lines);
    let offered = offer(&results, &target, ON).unwrap().unwrap();
    assert_eq!(offered.checksum, None);
    assert!(offered.section.contains("gate accept"));
    assert_eq!(offered.section.trim().lines().count(), 1);
    assert!(!target.dir.exists());
}
