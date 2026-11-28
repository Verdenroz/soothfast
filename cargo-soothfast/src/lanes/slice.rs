//! The part of a run's baselines that one gate lane measured.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Map, Value, json};

use crate::baseline_merge::LISTED_KEY;
use crate::invoke;
use crate::unmeasured::{self, OWNERS_KEY};

/// The slice key naming, for each item the package lists or that carries its
/// name, every package of the run that lists it, when another one does.
pub const LISTERS_KEY: &str = "listers";

/// What the `legs` of a gate (one baseline per shard) measured of `package`,
/// as a baseline of its own. `None` unless exactly `expect` legs account for
/// the package by their owners, since a missing leg would carry a partial run,
/// and `None` when a leg holds an assertion with no id, which no package can
/// claim. An item several packages list, in any leg, is kept only by the one
/// that registers it, so two slices never hold the same item.
/// `listed` are the run's other baselines, such as carried slices, read only
/// for which packages list an item.
pub fn rust(package: &str, legs: &[&Value], listed: &[&Value], expect: usize) -> Option<Value> {
    let all: Vec<&Value> = legs.iter().chain(listed).copied().collect();
    let listers = listers(&all);
    let owning: Vec<&&Value> = legs
        .iter()
        .filter(|leg| leg[OWNERS_KEY][package].is_array())
        .collect();
    let idless = |a: &Value| a["id"].as_str().is_none_or(str::is_empty);
    let unattributable = owning.iter().any(|leg| {
        leg["assertions"]
            .as_array()
            .into_iter()
            .flatten()
            .any(idless)
    });
    if owning.len() != expect || unattributable {
        return None;
    }
    let mut items = Map::new();
    let mut owned = Vec::new();
    let mut entries = Vec::new();
    let mut assertions = Vec::new();
    for leg in &owning {
        let ids = kept(leg, package, &listers);
        for id in &ids {
            if let Some(item) = leg["items"].get(id) {
                items.insert(id.clone(), item.clone());
            }
        }
        for a in leg["assertions"].as_array().into_iter().flatten() {
            if a["id"]
                .as_str()
                .is_some_and(|id| ids.iter().any(|o| o == id))
            {
                assertions.push(a.clone());
            }
        }
        entries.extend(
            unmeasured::read(leg)
                .ok()?
                .iter()
                .filter(|e| e.package == package)
                .map(unmeasured::Unmeasured::to_json),
        );
        owned.extend(ids);
    }
    let mut slice = json!({
        "version": 1,
        "items": items,
        "assertions": assertions,
        "unmeasured": entries,
        OWNERS_KEY: { package: owned },
    });
    let others: Map<String, Value> = listers
        .iter()
        .filter(|(id, by)| {
            (by.contains(package) || invoke::id_pkg(id) == package.replace('-', "_"))
                && by.iter().any(|p| p != package)
        })
        .map(|(id, by)| (id.clone(), json!(by)))
        .collect();
    if !others.is_empty() {
        slice[LISTERS_KEY] = Value::Object(others);
    }
    for key in ["noise_pct", "build", "created_unix"] {
        if let Some(v) = owning.iter().find_map(|leg| leg.get(key)) {
            slice[key] = v.clone();
        }
    }
    Some(slice)
}

/// Every package each item of `legs` is listed by, from their owners and
/// listings together.
fn listers(legs: &[&Value]) -> BTreeMap<String, BTreeSet<String>> {
    let mut by_id: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for leg in legs {
        for key in [OWNERS_KEY, LISTED_KEY] {
            for (package, ids) in leg[key].as_object().into_iter().flatten() {
                for id in ids
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                {
                    by_id
                        .entry(id.to_string())
                        .or_default()
                        .insert(package.clone());
                }
            }
        }
    }
    by_id
}

/// The items of `leg` that `package` owns and keeps: a shared item goes to
/// its registrant, or to the first lister when none registers it.
fn kept(leg: &Value, package: &str, listers: &BTreeMap<String, BTreeSet<String>>) -> Vec<String> {
    unmeasured::owned_by(leg, package)
        .into_iter()
        .filter(|id| {
            let by: Vec<String> = listers.get(id).into_iter().flatten().cloned().collect();
            by.len() < 2
                || unmeasured::registrant(id, &by)
                    .or(by.first())
                    .is_some_and(|p| p == package)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn leg(owned: &[(&str, &[&str])], measured: &[&str]) -> Value {
        let items: Map<String, Value> = measured
            .iter()
            .map(|id| (id.to_string(), json!({"perfcnt": {"instructions": 1}})))
            .collect();
        let owners: Map<String, Value> = owned
            .iter()
            .map(|(p, ids)| (p.to_string(), json!(ids)))
            .collect();
        json!({"version": 1, "items": items, "owners": owners, "noise_pct": 2.0})
    }

    #[test]
    fn a_package_keeps_only_its_own_items_from_every_leg() {
        let a = leg(
            &[("core", &["core::a"]), ("cli", &["cli::x"])],
            &["core::a", "cli::x"],
        );
        let b = leg(&[("core", &["core::b"]), ("cli", &[])], &["core::b"]);
        let slice = rust("core", &[&a, &b], &[], 2).unwrap();
        let ids: Vec<&String> = slice["items"].as_object().unwrap().keys().collect();
        assert_eq!(ids, ["core::a", "core::b"]);
        assert_eq!(slice["owners"]["core"], json!(["core::a", "core::b"]));
        assert!(slice["owners"].get("cli").is_none());
        assert_eq!(slice["noise_pct"], 2.0);
    }

    #[test]
    fn a_shared_item_lands_only_in_its_registrants_slice() {
        let a = leg(
            &[
                ("core", &["core::a", "core::s"]),
                ("cli", &["cli::x", "core::s", "other::t"]),
                ("aux", &["other::t"]),
            ],
            &["core::a", "core::s", "cli::x", "other::t"],
        );
        let core = rust("core", &[&a], &[], 1).unwrap();
        let cli = rust("cli", &[&a], &[], 1).unwrap();
        let aux = rust("aux", &[&a], &[], 1).unwrap();
        assert_eq!(core["owners"]["core"], json!(["core::a", "core::s"]));
        assert_eq!(cli["owners"]["cli"], json!(["cli::x"]));
        assert_eq!(aux["owners"]["aux"], json!(["other::t"]));
        assert!(cli["items"].get("core::s").is_none());
        let mut seen = std::collections::BTreeSet::new();
        for slice in [&core, &cli, &aux] {
            for id in slice["items"].as_object().unwrap().keys() {
                assert!(seen.insert(id.clone()), "{id} is in two slices");
            }
        }
        assert_eq!(seen.len(), 4);
    }

    #[test]
    fn sharing_is_read_across_legs() {
        let one = leg(
            &[("core", &["core::a", "core::s"])],
            &["core::a", "core::s"],
        );
        let two = leg(&[("cli", &["cli::x", "core::s"])], &["cli::x"]);
        let core = rust("core", &[&one, &two], &[], 1).unwrap();
        let cli = rust("cli", &[&one, &two], &[], 1).unwrap();
        assert_eq!(core["owners"]["core"], json!(["core::a", "core::s"]));
        assert_eq!(cli["owners"]["cli"], json!(["cli::x"]));
        assert_eq!(core[LISTERS_KEY], json!({"core::s": ["cli", "core"]}));
        assert_eq!(cli[LISTERS_KEY], json!({"core::s": ["cli", "core"]}));
    }

    #[test]
    fn a_carried_listers_listing_counts_for_sharing_only() {
        let fresh = leg(&[("cli", &["cli::x", "core::s"])], &["cli::x", "core::s"]);
        let carried = json!({
            "carried": ["core"],
            "owners": {"core": ["core::a", "core::s"]},
            "items": {"core::a": {}, "core::s": {}},
        });
        let cli = rust("cli", &[&fresh], &[&carried], 1).unwrap();
        assert_eq!(cli["owners"]["cli"], json!(["cli::x"]));
        assert_eq!(cli[LISTERS_KEY], json!({"core::s": ["cli", "core"]}));
        assert_eq!(rust("core", &[&fresh], &[&carried], 1), None);
    }

    #[test]
    fn a_missing_leg_or_missing_ownership_gives_no_slice() {
        let a = leg(&[("core", &["core::a"])], &["core::a"]);
        assert_eq!(rust("core", &[&a], &[], 2), None);
        let old = json!({"version": 1, "items": {"core::a": {}}});
        assert_eq!(rust("core", &[&old], &[], 1), None);
        assert_eq!(rust("cli", &[&a], &[], 1), None);
    }

    #[test]
    fn an_assertion_with_no_id_gives_no_slice() {
        let mut a = leg(&[("core", &["core::a"])], &["core::a"]);
        a["assertions"] = json!([{"kind": "alloc", "detail": "d", "ok": true}]);
        assert_eq!(rust("core", &[&a], &[], 1), None);
    }

    #[test]
    fn assertions_and_unmeasured_entries_follow_their_package() {
        let mut a = leg(
            &[("core", &["core::a"]), ("cli", &["cli::x"])],
            &["core::a"],
        );
        a["assertions"] = json!([
            {"id": "core::a", "ok": true},
            {"id": "cli::x", "ok": false},
        ]);
        a["unmeasured"] = json!([
            {"package": "cli", "reason": "no-measurement", "detail": "d", "items": ["cli::x"]},
        ]);
        let slice = rust("core", &[&a], &[], 1).unwrap();
        assert_eq!(slice["assertions"], json!([{"id": "core::a", "ok": true}]));
        assert_eq!(slice["unmeasured"], json!([]));
        let cli = rust("cli", &[&a], &[], 1).unwrap();
        assert_eq!(cli["unmeasured"][0]["package"], "cli");
        assert_eq!(cli["assertions"], json!([{"id": "cli::x", "ok": false}]));
    }
}
