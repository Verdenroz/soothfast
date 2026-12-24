use super::*;

const HEAD: &str = "0123456789abcdef0123456789abcdef01234567";

fn gate(item: &str, metric: &str, old: f64, new: f64) -> gate_lock::Record {
    gate_lock::Record {
        item: item.into(),
        metrics: [(metric.to_string(), new)].into(),
        reference: [(metric.to_string(), old)].into(),
        ..gate_lock::Record::default()
    }
}

fn bind(item: &str, at: &str) -> DocsEntry {
    DocsEntry {
        item: item.into(),
        fingerprint: "0123456789abcdef".into(),
        at: [at.to_string()].into(),
    }
}

/// The content of each `text` fence.
fn fences(body: &str) -> Vec<&str> {
    body.split("```text\n")
        .skip(1)
        .map(|rest| rest.split_once("```").unwrap().0)
        .collect()
}

#[test]
fn the_block_names_every_gate_item_and_lists_docs_binds_apart() {
    let found = Proposal {
        gate: vec![
            gate("pkg::a", "instructions", 288_000.0, 412_345.0),
            gate("pkg::b", "allocs", 0.0, 2.0),
        ],
        docs: vec![bind("pkg::item", "docs/x.md:12")],
    };
    let body = section(&found, HEAD, "c0ffee");
    assert_eq!(
        fences(&body),
        [
            "/soothfast accept 0123456789ab c0ffee\ngate pkg::a\ngate pkg::b\nreason: \n",
            "docs pkg::item\n    docs/x.md:12\n",
        ]
    );
    assert!(body.starts_with("\n<!-- soothfast-accept -->\n"), "{body}");
    assert!(body.ends_with("<!-- /soothfast-accept -->\n"), "{body}");
    assert!(body.contains("| `pkg::a` | instructions | 288000 -> 412345 | +43.2% |\n"));
    assert!(body.contains("| `pkg::b` | allocs | 0 -> 2 | n/a |\n"));
    assert!(body.contains("read again"));
}

#[test]
fn a_lone_docs_bind_is_named_in_the_block() {
    let found = Proposal {
        gate: Vec::new(),
        docs: vec![bind("pkg::item", "docs/x.md:12")],
    };
    let body = section(&found, HEAD, "c0ffee");
    assert_eq!(
        fences(&body)[0],
        "/soothfast accept 0123456789ab c0ffee\ndocs pkg::item\nreason: \n"
    );
    assert!(!body.contains("| item |"), "{body}");
}

#[test]
fn several_docs_binds_leave_the_block_for_the_reader_to_fill() {
    let found = Proposal {
        gate: Vec::new(),
        docs: vec![bind("a::x", "a.md:1"), bind("b::y", "b.md:2")],
    };
    assert_eq!(
        fences(&section(&found, HEAD, "c0ffee"))[0],
        "/soothfast accept 0123456789ab c0ffee\nreason: \n"
    );
}

#[test]
fn an_items_pipe_stays_in_its_cell_and_a_fraction_is_rounded() {
    let found = Proposal {
        gate: vec![gate("a|b::@octocat", "walltime_median_ns", 1.04, 2.06)],
        docs: Vec::new(),
    };
    let body = section(&found, HEAD, "c0ffee");
    assert!(
        body.contains("| `a\\|b::@octocat` | walltime_median_ns | 1.0 -> 2.1 |"),
        "{body}"
    );
}
