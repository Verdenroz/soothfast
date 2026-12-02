//! Whether a stored baseline still answers the claims the docs make of its
//! lane's items.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use serde_json::Value;
use soothfast_docs::claims::{self, Claim};
use soothfast_docs::markdown;

use crate::baseline_merge::IMPORTED_KEY;
use crate::invoke;
use crate::lanes::slice::LISTERS_KEY;
use crate::unmeasured::{self, Unmeasured};

/// Every claim of the markdown files in `files`, or none when one cannot be
/// read, since a claim unseen could be the one the baseline lacks. A claim
/// that does not parse is left to the docs check, which fails it either way.
pub(in crate::plan) fn read(root: &Path, files: &BTreeMap<String, String>) -> Option<Vec<Claim>> {
    let mut all = Vec::new();
    for path in files.keys().filter(|f| f.ends_with(".md")) {
        let text = std::fs::read_to_string(root.join(path)).ok()?;
        let doc = markdown::scan(&text).ok()?;
        all.extend(
            doc.claims
                .iter()
                .filter_map(|c| claims::parse(&c.expr).ok()),
        );
    }
    Some(all)
}

/// Whether a claim reads an item under the crate name of `package`.
pub(in crate::plan) fn names_package(package: &str, claims: &[Claim]) -> bool {
    let krate = package.replace('-', "_");
    claims.iter().any(|claim| {
        std::iter::once(&claim.item)
            .chain(claim.minus.iter().map(|m| &m.item))
            .any(|item| invoke::id_pkg(item) == krate)
    })
}

/// Whether the lane `lane`, whose stored baseline is `baseline`, accounts for
/// `item`: a Rust lane's `owners`, the items its unmeasured entries name, or
/// an item under its package's name; an import lane's items.
fn owns(lane: &str, baseline: &Value, unmeasured: &[Unmeasured], item: &str) -> bool {
    let Some(package) = lane.strip_prefix("rust:") else {
        return baseline["items"].get(item).is_some();
    };
    unmeasured::owned_by(baseline, package)
        .iter()
        .any(|i| i == item)
        || unmeasured
            .iter()
            .any(|e| e.package == package && e.names(item))
        || package.replace('-', "_") == invoke::id_pkg(item)
}

/// Whether `baseline` holds every metric the `claims` read of the items the
/// lane accounts for.
pub(super) fn resolves(lane: &str, baseline: &Value, claims: &[Claim]) -> bool {
    let Ok(entries) = unmeasured::read(baseline) else {
        return false;
    };
    let owns = |item: &str| owns(lane, baseline, &entries, item);
    claims.iter().all(|claim| {
        let minus = claim.minus.iter().map(|m| (&m.item, &m.backend, &m.metric));
        let operands = std::iter::once((&claim.item, &claim.backend, &claim.metric)).chain(minus);
        operands
            .filter(|(item, ..)| owns(item))
            .all(|(item, backend, metric)| {
                let single = Claim {
                    item: item.clone(),
                    backend: backend.clone(),
                    metric: metric.clone(),
                    minus: None,
                    op: claim.op,
                    bound: claim.bound,
                };
                claims::values(&single, baseline).is_ok()
            })
    })
}

/// Whether a claim reads the walltime of an item the lane accounts for. A
/// stored walltime may come from another runner CPU than the claim's bound
/// was set on, so such a gate is measured fresh.
pub(super) fn walltime_claimed(lane: &str, baseline: &Value, claims: &[Claim]) -> bool {
    let entries = unmeasured::read(baseline).unwrap_or_default();
    claims.iter().any(|claim| {
        std::iter::once((&claim.item, &claim.backend))
            .chain(claim.minus.iter().map(|m| (&m.item, &m.backend)))
            .any(|(item, backend)| backend == "walltime" && owns(lane, baseline, &entries, item))
    })
}

/// Whether the slice `baseline` records an item another package lists too.
/// Which package lists what can change in a pull request the plan cannot
/// read, so such a gate is measured fresh.
pub(super) fn shares_items(baseline: &Value) -> bool {
    baseline[LISTERS_KEY]
        .as_object()
        .is_some_and(|l| !l.is_empty())
}

/// A carried gate as [`tied_to_fresh`] reads it: its lane, its stored
/// baseline and the run that stored it.
pub(super) type Gate<'a> = (&'a str, &'a Value, &'a str);

/// The lanes of `carried` that must run after all: a claim subtracting one
/// item from another reads both from one run, so a carried lane it ties to an
/// item no carried lane holds, or to a carried lane of another stored run,
/// runs too. The exceptions are a `buildcost::` item and one under the prefix
/// of a carried import that lacks it, which no gate measures; any other item,
/// a removed one included, ties. A lane whose unmeasured list does not read
/// runs, as [`resolves`] has it. A carried lane does not hold an item whose
/// registrant is among the `running` packages, since the docs read the
/// registrant's fresh copy.
pub(super) fn tied_to_fresh(
    carried: &[Gate],
    running: &BTreeSet<&str>,
    claims: &[Claim],
) -> BTreeSet<String> {
    let registered_fresh = |lane: &str, item: &str| {
        let own = lane.strip_prefix("rust:");
        running
            .iter()
            .any(|p| Some(*p) != own && p.replace('-', "_") == invoke::id_pkg(item))
    };
    let mut dropped = BTreeSet::new();
    let mut lanes: Vec<(&str, &Value, &str, Vec<Unmeasured>)> = Vec::new();
    for (lane, b, run) in carried {
        match unmeasured::read(b) {
            Ok(entries) => lanes.push((lane, b, run, entries)),
            Err(_) => {
                dropped.insert(lane.to_string());
            }
        }
    }
    loop {
        let owner = |item: &str| {
            lanes
                .iter()
                .find(|(lane, b, _, e)| {
                    !dropped.contains(*lane)
                        && !registered_fresh(lane, item)
                        && owns(lane, b, e, item)
                })
                .map(|(lane, _, run, _)| (lane.to_string(), *run))
        };
        let prefixes: BTreeSet<&str> = lanes
            .iter()
            .filter(|(lane, ..)| lane.starts_with("import:") && !dropped.contains(*lane))
            .flat_map(|(_, b, ..)| imported_prefixes(b))
            .collect();
        let measurable = |item: &str| {
            !item.starts_with("buildcost::")
                && !prefixes.iter().any(|p| item.starts_with(&format!("{p}::")))
        };
        let mut more = BTreeSet::new();
        for claim in claims.iter().filter(|c| c.minus.is_some()) {
            let items = std::iter::once(&claim.item).chain(claim.minus.iter().map(|m| &m.item));
            let mut fresh = false;
            let owners: Vec<(String, &str)> = items
                .filter_map(|i| {
                    let found = owner(i);
                    fresh |= found.is_none() && measurable(i);
                    found
                })
                .collect();
            let runs: BTreeSet<&str> = owners.iter().map(|(_, run)| *run).collect();
            if fresh || runs.len() > 1 {
                more.extend(owners.into_iter().map(|(lane, _)| lane));
            }
        }
        if more.is_empty() {
            return dropped;
        }
        dropped.extend(more);
    }
}

/// Each of `carried` that holds an item another one holds, which stale
/// listers can leave in two slices. Both run, so neither number is read
/// from another run than the claims tie it to.
pub(super) fn overlapping(carried: &[Gate]) -> BTreeSet<String> {
    let ids = |b: &Value| -> Vec<String> {
        b["items"]
            .as_object()
            .into_iter()
            .flatten()
            .map(|(id, _)| id.clone())
            .collect()
    };
    let mut holders: BTreeMap<String, BTreeSet<&str>> = BTreeMap::new();
    for (lane, baseline, _) in carried {
        for id in ids(baseline) {
            holders.entry(id).or_default().insert(lane);
        }
    }
    holders
        .into_values()
        .filter(|lanes| lanes.len() > 1)
        .flatten()
        .map(str::to_string)
        .collect()
}

/// The prefixes an import baseline's items were imported under.
fn imported_prefixes(baseline: &Value) -> impl Iterator<Item = &str> {
    let items = baseline["items"].as_object().into_iter().flatten();
    baseline[IMPORTED_KEY]
        .as_str()
        .into_iter()
        .chain(items.filter_map(|(_, v)| v["imported"].as_str()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn every_slice_holding_an_item_another_holds_is_dropped() {
        let core = json!({"items": {"core::a": {}, "core::s": {}}});
        let cli = json!({"items": {"cli::x": {}, "core::s": {}}});
        let tool = json!({"items": {"tool::t": {}}});
        let carried = [
            ("rust:core", &core, "1"),
            ("rust:cli", &cli, "1"),
            ("rust:tool", &tool, "1"),
        ];
        assert_eq!(
            overlapping(&carried),
            BTreeSet::from(["rust:core", "rust:cli"].map(String::from))
        );
    }

    #[test]
    fn a_lane_whose_unmeasured_list_does_not_read_is_dropped() {
        let good = json!({"owners": {"core": ["core::a"]}, "items": {"core::a": {}}});
        let bad = json!({"owners": {"cli": ["cli::x"]}, "unmeasured": [{"package": 1}]});
        let carried = [("rust:core", &good, "1"), ("rust:cli", &bad, "1")];
        let dropped = tied_to_fresh(&carried, &BTreeSet::new(), &[]);
        assert_eq!(dropped, BTreeSet::from(["rust:cli".to_string()]));
    }
}
