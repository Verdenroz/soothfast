//! The part of the verdict comment that offers a proposal. Its items are the
//! pull request's own names under a write-access author, so each sits in a
//! code span or fence, which the contract's items cannot close. The Worker
//! reads the first fence as the command and takes each line starting `docs `.

use std::collections::BTreeMap;

use super::{DocsEntry, Proposal};
use crate::gate_lock;

const OFFERED_HEAD: usize = 12;

pub fn section(found: &Proposal, head: &str, checksum: &str) -> String {
    format!(
        "\n<!-- soothfast-accept -->\n### Accept from a comment\n\n\
         To accept these, post the block below as a new comment with a reason after `reason:`.\n\
         {}{}{}<!-- /soothfast-accept -->\n",
        table(&found.gate),
        command(found, head, checksum),
        binds(&found.docs),
    )
}

fn table(gate: &[gate_lock::Record]) -> String {
    if gate.is_empty() {
        return String::new();
    }
    let rows: String = gate.iter().map(rows).collect();
    format!("\n| item | metric | reference -> new | change |\n| --- | --- | --- | --- |\n{rows}")
}

fn rows(record: &gate_lock::Record) -> String {
    // A bare pipe ends a table cell even inside a code span.
    let item = record.item.replace('|', "\\|");
    record
        .metrics
        .iter()
        .map(|(metric, new)| {
            let (old, change) = change(&record.reference, metric, *new);
            format!(
                "| `{item}` | {metric} | {old} -> {} | {change} |\n",
                number(*new)
            )
        })
        .collect()
}

/// The reference value of `metric` and how far `new` moved from it.
fn change(reference: &BTreeMap<String, f64>, metric: &str, new: f64) -> (String, String) {
    let Some(old) = reference.get(metric) else {
        return ("n/a".into(), "n/a".into());
    };
    let percent = if *old > 0.0 {
        format!("{:+.1}%", (new - old) / old * 100.0)
    } else {
        "n/a".into()
    };
    (number(*old), percent)
}

fn number(n: f64) -> String {
    if n.fract() == 0.0 {
        format!("{n}")
    } else {
        format!("{n:.1}")
    }
}

/// The comment to post. A docs bind is named only when it is all there is to
/// accept, since each one is accepted after its prose is read.
fn command(found: &Proposal, head: &str, checksum: &str) -> String {
    let head = &head[..OFFERED_HEAD.min(head.len())];
    let mut lines: String = found
        .gate
        .iter()
        .map(|r| format!("gate {}\n", r.item))
        .collect();
    if let ([], [only]) = (&found.gate[..], &found.docs[..]) {
        lines = format!("docs {}\n", only.item);
    }
    format!("\n```text\n/soothfast accept {head} {checksum}\n{lines}reason: \n```\n")
}

fn binds(docs: &[DocsEntry]) -> String {
    if docs.is_empty() {
        return String::new();
    }
    let lines: String = docs
        .iter()
        .map(|d| {
            let pages: String = d.at.iter().map(|at| format!("    {at}\n")).collect();
            format!("docs {}\n{pages}", d.item)
        })
        .collect();
    format!(
        "\nA docs bind is accepted only after its prose has been read again. \
         Add the `docs` line of each one you have read; the pages that bind it are under it.\n\
         \n```text\n{lines}```\n"
    )
}

#[cfg(test)]
mod tests;
