use super::plan::Planned;
use super::*;

/// An id under the shared bench crate name that shard `index` of `count` owns.
fn owned_by(index: u64, count: u64) -> String {
    let shard = Shard { index, count };
    (0..)
        .map(|n| format!("soothfast::f{n}"))
        .find(|id| shard.owns(id))
        .unwrap()
}

fn item() -> Value {
    json!({ "alloc": { "allocs": 0, "bytes": 0 } })
}

/// Shard `index` of 3's baseline for package `core`: the item it owns,
/// recorded in `owners`, and the listing of every leg's.
fn shard_file(index: u64) -> (String, Value) {
    let listed: Vec<String> = (1..=3).map(|i| owned_by(i, 3)).collect();
    let own = owned_by(index, 3);
    let mut doc = json!({
        "version": 1,
        "shard": format!("{index}/3"),
        "listed": { "core": listed },
        "owners": { "core": [own] },
        "items": {},
    });
    doc["items"][own] = item();
    (format!("shard-{index}.json"), doc)
}

fn packages() -> Vec<String> {
    vec!["core".to_string()]
}

#[test]
fn a_shard_file_of_one_package_does_not_cover_another_though_ids_share_a_prefix() {
    let files: Vec<_> = (1..=3).map(shard_file).collect();
    let both = ["core".to_string(), "other".to_string()];
    let merged = merge(&files, 3, &both).unwrap();
    let entries = unmeasured::read(&merged).unwrap();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].package, "other");
    assert_eq!(entries[0].reason, Reason::NoMeasurement);
    assert_eq!(merged["owners"]["core"].as_array().unwrap().len(), 3);
}

#[test]
fn every_shard_merges_into_one_measured_baseline() {
    let files: Vec<_> = (1..=3).map(shard_file).collect();
    let merged = merge(&files, 3, &packages()).unwrap();
    assert_eq!(items(&merged).unwrap().len(), 3);
    assert_eq!(merged["unmeasured"], json!([]));
    assert!(merged.get(SHARD_KEY).is_none() && merged.get(LISTED_KEY).is_none());
}

#[test]
fn a_missing_shard_names_the_items_it_owns() {
    let files = vec![shard_file(1), shard_file(3)];
    let merged = merge(&files, 3, &packages()).unwrap();
    let entries = unmeasured::read(&merged).unwrap();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].reason, Reason::ShardMissing);
    assert_eq!(entries[0].items, [owned_by(2, 3)]);
    assert!(entries[0].detail.contains("shard 2/3"));
}

#[test]
fn a_package_no_leg_saved_names_no_item() {
    let merged = merge(&[], 1, &packages()).unwrap();
    let entries = unmeasured::read(&merged).unwrap();
    assert_eq!(entries[0].reason, Reason::NoMeasurement);
    assert!(entries[0].items.is_empty());
}

#[test]
fn a_file_of_another_split_is_a_count_error() {
    let err = merge(&[shard_file(1)], 2, &packages()).unwrap_err();
    assert!(matches!(err, MergeError::Count(_)));
}

#[test]
fn an_item_its_shard_does_not_own_is_corrupt() {
    let (label, mut doc) = shard_file(1);
    doc["items"][owned_by(2, 3)] = item();
    let err = merge(&[(label, doc)], 3, &packages()).unwrap_err();
    assert!(matches!(err, MergeError::Corrupt(_)));
}

#[test]
fn a_shard_saved_twice_or_a_bad_stamp_is_corrupt() {
    let twice = merge(&[shard_file(1), shard_file(1)], 3, &packages());
    assert!(matches!(twice, Err(MergeError::Corrupt(_))));
    let (label, mut doc) = shard_file(1);
    doc["shard"] = json!("first");
    let stamp = merge(&[(label, doc)], 3, &packages());
    assert!(matches!(stamp, Err(MergeError::Corrupt(_))));
}

#[test]
fn an_unsharded_baseline_is_shard_one_of_one() {
    let mut doc = json!({ "version": 1, "items": {}, "owners": { "core": ["core::a"] } });
    doc["items"]["core::a"] = item();
    let merged = merge(&[("head.json".into(), doc)], 1, &packages()).unwrap();
    assert_eq!(merged["unmeasured"], json!([]));
}

#[test]
fn a_failed_gate_s_stub_accounts_for_its_package_sharded_or_not() {
    let stub = |shard: Option<&str>| {
        let mut doc = json!({
            "version": 1,
            "items": {},
            "unmeasured": [{ "package": "core", "reason": "gate-failed", "detail": "failed", "items": ["core::a"] }],
        });
        if let Some(s) = shard {
            doc["shard"] = json!(s);
            doc["listed"] = json!({ "core": [] });
        }
        doc
    };
    let unsharded = merge(&[("head.json".into(), stub(None))], 1, &packages()).unwrap();
    let sharded = merge(&[("a.json".into(), stub(Some("1/1")))], 1, &packages()).unwrap();
    for merged in [unsharded, sharded] {
        let entries = unmeasured::read(&merged).unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].reason, Reason::GateFailed);
    }
}

#[test]
fn an_imported_baseline_merges_beside_the_shards_without_counting_as_one() {
    let imported = json!({
        "version": 1,
        "items": { "jmh::Parse.run": { "imported": "jmh", "walltime": { "median_ns": 5.0 } } },
        "assertions": [],
    });
    let mut files: Vec<_> = (1..=3).map(shard_file).collect();
    files.push(("import.json".into(), imported));
    let merged = merge(&files, 3, &packages()).unwrap();
    assert_eq!(merged["items"]["jmh::Parse.run"]["imported"], "jmh");
    assert_eq!(merged["unmeasured"], json!([]));
}

#[test]
fn an_item_in_two_files_is_corrupt() {
    let imported = json!({ "items": { "jmh::a": { "imported": "jmh" } } });
    let twice = [
        ("a.json".into(), imported.clone()),
        ("b.json".into(), imported),
    ];
    assert!(matches!(merge(&twice, 1, &[]), Err(MergeError::Corrupt(_))));
}

#[test]
fn a_shard_stamp_refuses_another_shard_and_an_unsharded_run() {
    let root = std::env::temp_dir().join(format!("soothfast-stamp-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let first = Shard { index: 1, count: 2 };
    let second = Shard { index: 2, count: 2 };
    assert!(check_shard_in(&root, "head", first).is_ok());
    stamp_shard_in(&root, "head", first, "core", &["core::a".into()]).unwrap();
    assert!(check_shard_in(&root, "head", first).is_ok());
    assert!(check_shard_in(&root, "head", second).is_err());
    let unsharded = json!({ "items": { "core::a": item() } });
    invoke::write_baseline_in(&root, "plain", &unsharded).unwrap();
    assert!(check_shard_in(&root, "plain", first).is_err());
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn baseline_mark_on_a_broken_build_drops_the_old_numbers_and_still_fails() {
    let root = std::env::temp_dir().join(format!("soothfast-mark-broken-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let stale =
        json!({ "version": 1, "items": { "core::a": item() }, "owners": { "core": ["core::a"] } });
    invoke::write_baseline_in(&root, "head", &stale).unwrap();
    let common = invoke::CommonArgs {
        pkg: Some("core".into()),
        ..invoke::CommonArgs::default()
    };
    let rc = mark_listed(
        &root,
        "head",
        &common,
        Reason::NoParent,
        "no parent",
        Err("core's bench target did not build".into()),
    );
    assert_eq!(rc, 2);
    let doc = invoke::load_baseline_in(&root, "head").unwrap().unwrap();
    assert_eq!(doc["items"], json!({}));
    let entries = unmeasured::read(&doc).unwrap();
    assert!(entries[0].items == ["core::a"] && entries[0].reason == Reason::NoParent);
    let reading = crate::docs_claims::Against::new(&doc)
        .unwrap()
        .evaluate("core::a.alloc.allocs <= 0");
    assert!(matches!(
        reading,
        crate::docs_claims::Reading::Decided(crate::docs_claims::Outcome::NotEvaluated(
            Reason::NoParent,
            _
        ))
    ));
    let unlisted = crate::docs_claims::Against::new(&doc)
        .unwrap()
        .evaluate("core::b.alloc.allocs <= 0");
    assert!(matches!(
        unlisted,
        crate::docs_claims::Reading::Decided(crate::docs_claims::Outcome::Failed(_))
    ));
    let _ = std::fs::remove_dir_all(&root);
}

fn ungated<'a>(event: &'a str, imports: &'a [String]) -> Ungated<'a> {
    Ungated { event, imports }
}

#[test]
fn an_event_the_gate_skips_writes_one_entry_for_everything_but_imports() {
    let imports = ["jmh".to_string()];
    let event = ungated("workflow_dispatch", &imports);
    let merged = merge_on(&[], 1, &packages(), &Planned::new(), Some(&event)).unwrap();
    let entries = unmeasured::read(&merged).unwrap();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].reason, Reason::NotGatedOnEvent);
    assert_eq!(entries[0].except_imported.as_deref(), Some(&imports[..]));
    assert!(entries[0].detail.contains("workflow_dispatch"));
}

#[test]
fn a_shard_that_errored_before_listing_is_named_from_the_other_shards_listing() {
    let listed: Vec<String> = (1..=2).map(|i| owned_by(i, 2)).collect();
    let mut first = json!({
        "version": 1, "shard": "1/2", "listed": { "core": listed }, "items": {},
        "owners": { "core": [owned_by(1, 2)] },
    });
    first["items"][owned_by(1, 2)] = item();
    let errored = json!({
        "version": 1, "shard": "2/2", "listed": { "core": [] }, "items": {},
        "unmeasured": [{ "package": "core", "reason": "gate-failed",
                         "detail": "the gate errored", "items": [] }],
    });
    let files = [("1.json".into(), first), ("2.json".into(), errored)];
    let merged = merge(&files, 2, &packages()).unwrap();
    let named: Vec<Unmeasured> = unmeasured::read(&merged)
        .unwrap()
        .into_iter()
        .filter(|e| !e.items.is_empty())
        .collect();
    assert_eq!(named.len(), 1);
    assert_eq!(named[0].reason, Reason::GateFailed);
    assert_eq!(named[0].items, [owned_by(2, 2)]);
}

#[test]
fn an_ungated_event_counts_an_item_a_file_marks_imported_as_imported() {
    let imported = json!({
        "version": 1, "imported": "bench",
        "items": { "bench::x": { "imported": "bench", "walltime": { "median_ns": 5.0 } } },
    });
    let event = ungated("push", &[]);
    let merged = merge_on(
        &[("i.json".into(), imported)],
        1,
        &[],
        &Planned::new(),
        Some(&event),
    )
    .unwrap();
    let entry = &unmeasured::read(&merged).unwrap()[0];
    assert_eq!(
        entry.except_imported.as_deref(),
        Some(&["bench".to_string()][..])
    );
    assert!(!entry.names("bench::y"));
}

/// Checks one claim on `core::f0` against `merged`, as an edited claim:
/// the merge-base never made it.
fn edited_claim_failures(merged: &Value) -> u32 {
    let doc = markdown_claim("core::f0.alloc.allocs <= 0");
    let never_made = || Ok(crate::docs_claims::Claims::new());
    crate::docs_claims::check(&[("a.md", &doc)], Some(merged), never_made).unwrap()
}

fn markdown_claim(expr: &str) -> soothfast_docs::markdown::Doc {
    soothfast_docs::markdown::scan(&format!("<!-- soothfast:claim {expr} -->\n")).unwrap()
}

#[test]
fn an_edited_claim_on_a_merge_group_event_is_not_evaluated() {
    let event = ungated("merge_group", &[]);
    let merged = merge_on(&[], 1, &packages(), &Planned::new(), Some(&event)).unwrap();
    assert_eq!(edited_claim_failures(&merged), 0);
}

/// A gate's baseline of `core` that names `core::f0` for `reason`.
fn stub(reason: &str) -> Value {
    json!({
        "version": 1,
        "items": {},
        "owners": { "core": ["core::f0"] },
        "unmeasured": [{ "package": "core", "reason": reason, "detail": reason,
                         "items": ["core::f0"] }],
    })
}

#[test]
fn a_claim_on_a_parentless_commit_with_no_base_ref_is_not_evaluated() {
    let merged = merge(&[("head.json".into(), stub("no-parent"))], 1, &packages()).unwrap();
    assert_eq!(edited_claim_failures(&merged), 0);
}

#[test]
fn an_edited_claim_a_failed_gate_could_have_measured_still_fails() {
    let merged = merge(&[("head.json".into(), stub("gate-failed"))], 1, &packages()).unwrap();
    assert_eq!(edited_claim_failures(&merged), 1);
}

#[test]
fn an_ungated_event_still_names_a_covered_package_s_missing_shard() {
    let event = ungated("push", &[]);
    let files = [shard_file(1), shard_file(3)];
    let merged = merge_on(&files, 3, &packages(), &Planned::new(), Some(&event)).unwrap();
    let entries = unmeasured::read(&merged).unwrap();
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[0].reason, Reason::ShardMissing);
    assert_eq!(entries[0].items, [owned_by(2, 3)]);
    assert_eq!(entries[1].reason, Reason::NotGatedOnEvent);
}

#[test]
fn a_rust_id_an_import_also_holds_fails_naming_both_files() {
    let rust = json!({ "items": { "jmh::a": item() }, "owners": { "core": ["jmh::a"] } });
    let imported = json!({ "items": { "jmh::a": { "imported": "jmh" } } });
    let files = [("rust.json".into(), rust), ("import.json".into(), imported)];
    let Err(MergeError::Corrupt(why)) = merge(&files, 1, &packages()) else {
        panic!("a colliding id must fail the merge");
    };
    assert!(
        why.contains("import.json") && why.contains("rust.json"),
        "{why}"
    );
}

#[test]
fn a_package_whose_listing_is_empty_is_accounted_for() {
    let doc = json!({ "version": 1, "items": {}, "owners": { "core": [] } });
    let merged = merge(&[("head.json".into(), doc)], 1, &packages()).unwrap();
    assert!(unmeasured::read(&merged).unwrap().is_empty());
}

fn plan_of(pkg: &str, ids: &[&str]) -> Planned {
    Planned::from([(
        pkg.to_string(),
        ids.iter().map(|id| id.to_string()).collect(),
    )])
}

#[test]
fn a_leg_that_uploaded_nothing_has_its_items_named_from_the_plan() {
    let plan = plan_of("core", &["core::a", "core::b"]);
    let merged = merge_on(&[], 1, &packages(), &plan, None).unwrap();
    let entries = unmeasured::read(&merged).unwrap();
    assert_eq!(entries[0].reason, Reason::NoMeasurement);
    assert_eq!(entries[0].items, ["core::a", "core::b"]);
    let unchanged = || {
        Ok(crate::docs_claims::Claims::from([(
            "a.md".to_string(),
            "core::a.alloc.allocs <= 0".to_string(),
        )]))
    };
    let named = markdown_claim("core::a.alloc.allocs <= 0");
    assert_eq!(
        crate::docs_claims::check(&[("a.md", &named)], Some(&merged), unchanged).unwrap(),
        0,
        "an unchanged claim on a planned item is not evaluated"
    );
    let typo = markdown_claim("core::typo.alloc.allocs <= 0");
    let none = || Ok(crate::docs_claims::Claims::new());
    assert_eq!(
        crate::docs_claims::check(&[("a.md", &typo)], Some(&merged), none).unwrap(),
        1,
        "a claim on an item no plan names still fails"
    );
}

#[test]
fn baseline_plan_adds_each_package_s_listing_to_one_file() {
    let dir = crate::test::fixture::TempDir::new("plan-file");
    std::fs::create_dir_all(&*dir).unwrap();
    let file = dir.join("plan.json");
    plan::add(&file, "core", &["core::a".into()]).unwrap();
    plan::add(&file, "app", &["app::x".into()]).unwrap();
    let doc: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    assert!(plan::is_plan(&doc));
    assert_eq!(doc["listed"]["core"], json!(["core::a"]));
    assert_eq!(doc["listed"]["app"], json!(["app::x"]));
}

#[test]
fn an_import_item_is_never_covered_by_a_silent_leg_s_entry() {
    let imported = json!({
        "version": 1, "imported": "jmh",
        "items": { "jmh::a": { "imported": "jmh", "walltime": { "median_ns": 5.0 } } },
    });
    let plan = plan_of("core", &["core::a"]);
    let files = [("import.json".into(), imported)];
    let merged = merge_on(&files, 1, &packages(), &plan, None).unwrap();
    let entries = unmeasured::read(&merged).unwrap();
    assert!(entries.iter().all(|e| e.items == ["core::a"]));
    let claim = markdown_claim("jmh::missing.walltime.median_ns < 1ms");
    let unchanged = || {
        Ok(crate::docs_claims::Claims::from([(
            "a.md".to_string(),
            "jmh::missing.walltime.median_ns < 1ms".to_string(),
        )]))
    };
    assert_eq!(
        crate::docs_claims::check(&[("a.md", &claim)], Some(&merged), unchanged).unwrap(),
        1
    );
}

#[test]
fn an_assertion_with_no_id_is_kept_once_across_shards() {
    let global = json!({ "kind": "build", "ok": true, "detail": "" });
    let files: Vec<(String, Value)> = (1..=3)
        .map(|i| {
            let (label, mut doc) = shard_file(i);
            doc["assertions"] = json!([global.clone()]);
            (label, doc)
        })
        .collect();
    let merged = merge(&files, 3, &packages()).unwrap();
    assert_eq!(merged["assertions"], json!([global]));
}

#[test]
fn a_plan_file_reads_back_each_package_s_ids_and_refuses_a_baseline() {
    let dir = crate::test::fixture::TempDir::new("plan-read");
    std::fs::create_dir_all(&*dir).unwrap();
    let file = dir.join("plan.json");
    plan::add(&file, "core", &["core::a".into()]).unwrap();
    assert_eq!(plan::read(&file).unwrap(), plan_of("core", &["core::a"]));
    let baseline = dir.join("head.json");
    std::fs::write(&baseline, r#"{"version":1,"items":{}}"#).unwrap();
    assert!(plan::read(&baseline).is_err());
}

#[test]
fn a_claim_naming_no_item_merges_once_whatever_its_shards_report() {
    let global = json!({ "id": "", "kind": "build", "ok": true, "detail": "size" });
    let files: Vec<(String, Value)> = (1..=3)
        .map(|i| {
            let (label, mut doc) = shard_file(i);
            doc["assertions"] = json!([global.clone()]);
            (label, doc)
        })
        .collect();
    let merged = merge(&files, 3, &packages()).unwrap();
    assert_eq!(merged["assertions"], json!([global]));
    let shards = (1..=3).map(|index| Shard { index, count: 3 });
    let keeping: Vec<u64> = shards
        .filter(|s| s.owns_claim(""))
        .map(|s| s.index)
        .collect();
    assert_eq!(
        keeping,
        [1, 2, 3],
        "every shard keeps it, in case shard 1 saves nothing"
    );
}

#[test]
fn a_failing_copy_of_a_claim_naming_no_item_wins_the_merge() {
    let claim = |ok: bool| json!({ "id": "", "kind": "build", "ok": ok, "detail": "size" });
    let files: Vec<(String, Value)> = (1..=3)
        .map(|i| {
            let (label, mut doc) = shard_file(i);
            doc["assertions"] = json!([claim(i != 2)]);
            (label, doc)
        })
        .collect();
    let merged = merge(&files, 3, &packages()).unwrap();
    assert_eq!(merged["assertions"], json!([claim(false)]));
}

#[test]
fn repeated_plan_files_add_up() {
    let dir = crate::test::fixture::TempDir::new("plan-union");
    std::fs::create_dir_all(&*dir).unwrap();
    let (first, second) = (dir.join("a.json"), dir.join("b.json"));
    plan::add(&first, "core", &["core::a".into()]).unwrap();
    plan::add(&second, "core", &["core::b".into()]).unwrap();
    plan::add(&second, "app", &["app::x".into()]).unwrap();
    let mut planned = Planned::new();
    plan::read_into(&first, &mut planned).unwrap();
    plan::read_into(&second, &mut planned).unwrap();
    assert_eq!(planned["core"].len(), 2);
    assert_eq!(planned["app"].len(), 1);
}

fn carried_file(package: &str, id: &str) -> (String, Value) {
    let doc = json!({
        "version": 1,
        "carried": [package],
        "owners": { package: [id] },
        "items": { id: item() },
        "noise_pct": 2.0,
    });
    (format!("{package}.json"), doc)
}

#[test]
fn a_carried_package_merges_beside_fresh_shards_without_being_unaccounted() {
    let mut files: Vec<_> = (1..=3).map(shard_file).collect();
    files.push(carried_file("cli", "cli::a"));
    let both = vec!["core".to_string(), "cli".to_string()];
    let merged = merge(&files, 3, &both).unwrap();
    assert!(merged["items"].get("cli::a").is_some());
    assert_eq!(merged["owners"]["cli"], json!(["cli::a"]));
    assert!(merged.get("noise_pct").is_none());
    assert_eq!(merged["unmeasured"], json!([]));
}

#[test]
fn every_package_carried_merges_with_no_leg() {
    let files = [
        carried_file("core", "core::a"),
        carried_file("cli", "cli::a"),
    ];
    let both = vec!["core".to_string(), "cli".to_string()];
    let merged = merge(&files, 3, &both).unwrap();
    assert_eq!(merged["items"].as_object().unwrap().len(), 2);
    assert_eq!(merged["unmeasured"], json!([]));
}

#[test]
fn a_carried_import_never_supplies_noise_or_build() {
    let import = json!({
        "version": 1,
        "carried": [],
        "imported": "node",
        "items": { "node::t": item() },
        "noise_pct": 9.0,
        "build": {"secs": 1},
    });
    let files = [
        ("import-node.json".to_string(), import),
        carried_file("core", "core::a"),
    ];
    let merged = merge(&files, 3, &["core".to_string()]).unwrap();
    assert_eq!(merged["noise_pct"], 2.0);
    assert!(merged.get("build").is_none());
}

/// A fresh leg of `cli` and a carried slice of `core` that both hold the
/// shared `core::s`, each saved by `fresh` and `carried`.
fn shared(fresh: &str, carried: &str) -> Vec<(String, Value)> {
    let copy =
        |by: &str, allocs: u64| json!({"alloc": {"allocs": allocs, "bytes": 0}, "saved_by": by});
    let leg = json!({
        "version": 1,
        "owners": {"cli": ["cli::x", "core::s"]},
        "items": {"cli::x": item(), "core::s": copy(fresh, 9)},
        "assertions": [{"id": "core::s", "kind": "alloc", "detail": "fresh", "ok": false}],
    });
    let slice = json!({
        "version": 1,
        "carried": ["core"],
        "owners": {"core": ["core::a", "core::s"]},
        "items": {"core::a": item(), "core::s": copy(carried, 0)},
        "assertions": [{"id": "core::s", "kind": "alloc", "detail": "carried", "ok": true}],
    });
    vec![("core.json".into(), slice), ("head.json".into(), leg)]
}

#[test]
fn the_registrants_copy_of_a_shared_item_stands_whichever_file_holds_it() {
    let both = vec!["core".to_string(), "cli".to_string()];
    let merged = merge(&shared("cli", "core"), 1, &both).unwrap();
    assert_eq!(merged["items"]["core::s"]["saved_by"], "core");
    assert_eq!(merged["assertions"].as_array().unwrap().len(), 1);
    assert_eq!(merged["assertions"][0]["detail"], "carried");
    let against = crate::docs_claims::Against::new(&merged).unwrap();
    assert!(matches!(
        against.evaluate("core::s.alloc.allocs <= 0"),
        crate::docs_claims::Reading::Decided(crate::docs_claims::Outcome::Holds(_))
    ));
    let merged = merge(&shared("core", "cli"), 1, &both).unwrap();
    assert_eq!(merged["items"]["core::s"]["saved_by"], "core");
    assert_eq!(merged["assertions"][0]["detail"], "fresh");
}

#[test]
fn a_shared_item_no_one_registers_keeps_its_carried_copy() {
    let mut files = shared("cli", "tool");
    for (_, doc) in &mut files {
        let copy = doc["items"]["core::s"].take();
        doc["items"]["util::s"] = copy;
        doc["assertions"] = json!([]);
        for ids in doc["owners"].as_object_mut().unwrap().values_mut() {
            for id in ids.as_array_mut().unwrap() {
                if id == "core::s" {
                    *id = json!("util::s");
                }
            }
        }
    }
    let both = vec!["core".to_string(), "cli".to_string()];
    let merged = merge(&files, 1, &both).unwrap();
    assert_eq!(merged["items"]["util::s"]["saved_by"], "tool");
}

#[test]
fn two_carried_files_holding_one_item_are_corrupt() {
    let files = vec![carried_file("core", "x::a"), carried_file("cli", "x::a")];
    assert!(matches!(
        merge(&files, 3, &packages()),
        Err(MergeError::Corrupt(_))
    ));
}

#[test]
fn a_package_not_carried_is_still_accounted_for() {
    let files = [carried_file("cli", "cli::a")];
    let merged = merge(&files, 1, &packages()).unwrap();
    assert_eq!(merged["unmeasured"][0]["package"], "core");
}

#[test]
fn a_fresh_leg_decides_noise_and_build_over_a_carried_file() {
    let (label, mut leg) = shard_file(1);
    leg["noise_pct"] = json!(1.0);
    leg["build"] = json!({"seconds": 1});
    let (carried_label, mut carried) = carried_file("cli", "cli::a");
    carried["build"] = json!({"seconds": 99});
    let both = vec!["core".to_string(), "cli".to_string()];
    let files = [(carried_label.clone(), carried.clone()), (label, leg)];
    let merged = merge(&files, 3, &both).unwrap();
    assert_eq!(merged["noise_pct"], 1.0);
    assert_eq!(merged["build"], json!({"seconds": 1}));
    let alone = merge(&[(carried_label, carried)], 3, &["cli".to_string()]).unwrap();
    assert_eq!(alone["noise_pct"], 2.0);
    assert_eq!(alone["build"], json!({"seconds": 99}));
}
