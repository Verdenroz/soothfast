use std::path::Path;

use super::*;

const HEAD: &str = "0123456789abcdef0123456789abcdef01234567";

fn example() -> Proposal {
    let numbers = |v: f64| [("instructions".to_string(), v)].into();
    Proposal {
        gate: vec![gate_lock::Record {
            item: "pkg::bench".into(),
            head_fingerprint: "00ff00ff00ff00ff".into(),
            metrics: numbers(412_345.0),
            reference: numbers(288_000.0),
            supersedes: vec!["pkg.bench@0123456789abcdef.json".into()],
            ..gate_lock::Record::default()
        }],
        docs: vec![DocsEntry {
            item: "demo::Wrapper<T, U>::get".into(),
            fingerprint: "0123456789abcdef".into(),
            at: ["docs/x.md:12".to_string()].into(),
        }],
    }
}

/// The Worker's tests read the same file.
#[test]
fn a_proposal_is_the_fixture_byte_for_byte() {
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("../bot/test/fixtures/proposal.json");
    let file = example().file(12, HEAD).unwrap();
    assert_eq!(
        String::from_utf8(file).unwrap(),
        std::fs::read_to_string(fixture).unwrap()
    );
}

#[test]
fn the_checksum_is_32_hex_of_the_files_digest() {
    assert_eq!(checksum(b"abc"), "ba7816bf8f01cfea414140de5dae2223");
}

#[test]
fn a_proposal_past_a_cap_has_no_file() {
    let entry = example().docs.remove(0);
    let many = |count: usize, item: String| Proposal {
        gate: Vec::new(),
        docs: (0..count)
            .map(|i| DocsEntry {
                item: format!("{item}{i}"),
                ..entry.clone()
            })
            .collect(),
    };
    assert!(many(800, "a".into()).file(1, HEAD).is_some());
    assert!(many(801, "a".into()).file(1, HEAD).is_none());
    assert!(many(800, "é".repeat(700)).file(1, HEAD).is_none());
}
