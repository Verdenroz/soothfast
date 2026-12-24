use serde_json::{Value, json};

use super::*;
use crate::test::fixture::TempDir;

fn gate(item: &str, value: f64) -> Value {
    json!({ "gate": {
        "item": item, "base_fingerprint": "", "head_fingerprint": "00ff00ff00ff00ff",
        "metrics": { "instructions": value }, "reference": { "instructions": 1.0 },
        "supersedes": [],
    } })
}

fn docs(item: &str, fingerprint: &str, at: &str) -> Value {
    json!({ "docs": { "item": item, "fingerprint": fingerprint, "at": [at] } })
}

fn results(tag: &str, lanes: &[(&str, Vec<Value>)]) -> TempDir {
    let dir = TempDir::new(&format!("proposal-{tag}"));
    for (path, lines) in lanes {
        let path = dir.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let text: String = lines.iter().map(|l| format!("{l}\n")).collect();
        fs::write(path, text).unwrap();
    }
    dir
}

fn items(found: &Proposal) -> (Vec<&str>, Vec<&str>) {
    (
        found.gate.iter().map(|r| r.item.as_str()).collect(),
        found.docs.iter().map(|d| d.item.as_str()).collect(),
    )
}

#[test]
fn entries_of_every_lane_are_merged_sorted_and_counted_once() {
    let fp = "0123456789abcdef";
    let dir = results(
        "merge",
        &[
            ("b/core.accept", vec![gate("z::b", 2.0), gate("a::b", 2.0)]),
            ("a/core.accept", vec![gate("a::b", 2.0)]),
            ("docs.accept", vec![docs("d::x", fp, "b.md:1")]),
            ("claims.accept", vec![docs("d::x", fp, "a.md:2")]),
            ("core.json", vec![gate("not::read", 2.0)]),
        ],
    );
    let found = read(&dir);
    assert_eq!(items(&found), (vec!["a::b", "z::b"], vec!["d::x"]));
    let at: Vec<&str> = found.docs[0].at.iter().map(String::as_str).collect();
    assert_eq!(at, ["a.md:2", "b.md:1"]);
}

#[test]
fn an_item_two_lanes_disagree_about_is_left_out() {
    let dir = results(
        "conflict",
        &[
            (
                "a.accept",
                vec![
                    gate("a::b", 2.0),
                    docs("d::x", "0123456789abcdef", "a.md:1"),
                ],
            ),
            (
                "b.accept",
                vec![
                    gate("a::b", 3.0),
                    docs("d::x", "fedcba9876543210", "a.md:1"),
                ],
            ),
            (
                "c.accept",
                vec![
                    gate("a::b", 2.0),
                    docs("d::x", "0123456789abcdef", "a.md:1"),
                ],
            ),
        ],
    );
    assert_eq!(read(&dir), Proposal::default());
}

#[test]
fn what_the_contract_does_not_allow_is_left_out() {
    let patched = |key: &str, value: Value| {
        let mut entry = gate("bad::item", 2.0);
        entry["gate"][key] = value;
        entry
    };
    let long = "x".repeat(501);
    let mut nothing_measured = patched("metrics", json!({}));
    nothing_measured["gate"]["reference"] = json!({});
    let lines = vec![
        patched("item", json!("a`b")),
        patched("item", json!(" a")),
        patched("item", json!("a\nb")),
        patched("item", json!("a\u{2028}b")),
        patched("item", json!("")),
        patched("item", json!("x <!-- /soothfast-accept -->")),
        patched("item", json!(long)),
        patched("head_fingerprint", json!("XY")),
        patched("base_fingerprint", json!("0".repeat(17))),
        patched("metrics", json!({ "Bad Name": 1 })),
        patched("metrics", json!({ "instructions": -1 })),
        patched("reference", json!([1])),
        patched("reference", json!({})),
        patched("reference", json!({ "allocs": 1 })),
        nothing_measured,
        patched("supersedes", json!(["../a@0123456789abcdef.json"])),
        patched("supersedes", json!(["a.json"])),
        patched("supersedes", json!(["any words@0123456789abcdef.json"])),
        patched("supersedes", json!(vec!["a@0123456789abcdef.json"; 101])),
        docs("bad::docs", "00ff", "a.md:1"),
        json!("not an entry"),
        gate("Wrapper<T, U>::get", 2.0),
    ];
    let dir = results("hostile", &[("a.accept", lines)]);
    assert_eq!(items(&read(&dir)), (vec!["Wrapper<T, U>::get"], vec![]));
}

#[test]
fn a_symlinked_file_is_not_read() {
    let dir = results("link", &[("real.txt", vec![gate("a::b", 2.0)])]);
    std::os::unix::fs::symlink(dir.join("real.txt"), dir.join("link.accept")).unwrap();
    assert_eq!(read(&dir), Proposal::default());
}
