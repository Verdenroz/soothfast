use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use super::select::{
    Action, Item, Lane, Side, SpecPackage, State, Step, Wanted, select, select_base,
};
use super::stage::stage_entry;
use super::*;
use crate::config::Settings;
use crate::invoke::{CommonArgs, RustdocFeatures};

#[derive(Default)]
struct Fake {
    stored: BTreeSet<Item>,
    references: BTreeSet<String>,
    unchanged: BTreeSet<String>,
    staged: RefCell<Vec<String>>,
    generated: BTreeMap<String, Vec<String>>,
    aux_features: BTreeMap<String, String>,
    no_rust_binds: bool,
    looked_up: RefCell<Vec<Item>>,
    scanned: Cell<usize>,
}

impl State for Fake {
    fn stored(&self, item: &Item) -> bool {
        self.looked_up.borrow_mut().push(item.clone());
        self.stored.contains(item)
    }

    fn reference_stored(&self, pkg: &str) -> bool {
        self.references.contains(pkg)
    }

    fn inputs_unchanged(&self, pkg: &str) -> bool {
        self.unchanged.contains(pkg)
    }

    fn stage_reference(&self, pkg: &str) {
        self.staged.borrow_mut().push(pkg.to_string());
    }

    fn generated_from(&self, pkg: &str, _: Option<&str>) -> Option<Vec<(String, RustdocFeatures)>> {
        let names = self.generated.get(pkg)?;
        let features = |n: &String| match self.aux_features.get(n) {
            Some(f) => RustdocFeatures::Exactly(f.clone()),
            None => RustdocFeatures::Requested(None),
        };
        Some(names.iter().map(|n| (n.clone(), features(n))).collect())
    }

    fn docs_bind_rust(&self, _: &[PathBuf]) -> bool {
        self.scanned.set(self.scanned.get() + 1);
        !self.no_rust_binds
    }
}

fn bench(pkg: &str, side: Side) -> Item {
    Item::Bench {
        pkg: pkg.into(),
        side,
    }
}

fn routes(pkg: &str, target: &str) -> Item {
    Item::Routes {
        pkg: pkg.into(),
        target: target.into(),
        features: None,
    }
}

fn docs(pkg: &str, private: bool) -> Item {
    Item::Rustdoc {
        pkg: pkg.into(),
        private,
        features: RustdocFeatures::Requested(None),
        aux: false,
    }
}

fn aux_docs(pkg: &str) -> Item {
    Item::Rustdoc {
        pkg: pkg.into(),
        private: true,
        features: RustdocFeatures::Requested(None),
        aux: true,
    }
}

fn wanted() -> Wanted {
    Wanted {
        lanes: BTreeSet::from([Lane::Bench, Lane::Routes, Lane::Rustdoc]),
        packages: vec!["core".into(), "server".into()],
        settings: BTreeMap::new(),
        docs: vec!["core".into()],
        spec: vec![SpecPackage {
            pkg: "server".into(),
            target: "routes".into(),
            features: None,
        }],
        docs_features: None,
        docs_defaults: BTreeMap::new(),
        changelog: Vec::new(),
        docs_paths: Vec::new(),
        against_ref: Some("origin/main".into()),
        reuse_base: true,
        stage: None,
        shards: 1,
    }
}

fn actions(steps: &[Step]) -> Vec<(&Item, &Action)> {
    steps.iter().map(|s| (&s.item, &s.action)).collect()
}

#[test]
fn a_cold_store_builds_every_head_item() {
    let fake = Fake::default();
    let steps = select(&wanted(), &fake);
    assert_eq!(
        actions(&steps),
        [
            (&bench("core", Side::Head), &Action::Build),
            (&bench("server", Side::Head), &Action::Build),
            (&routes("server", "routes"), &Action::Build),
            (&docs("core", false), &Action::Build),
        ]
    );
}

#[test]
fn what_is_stored_is_not_built_again() {
    let fake = Fake {
        stored: BTreeSet::from([bench("core", Side::Head), docs("core", false)]),
        ..Fake::default()
    };
    let steps = select(&wanted(), &fake);
    let built: Vec<_> = steps
        .iter()
        .filter(|s| s.action == Action::Build)
        .map(|s| &s.item)
        .collect();
    assert_eq!(
        built,
        [&bench("server", Side::Head), &routes("server", "routes")]
    );
}

#[test]
fn a_lane_builds_only_its_own_items() {
    let fake = Fake::default();
    for (lane, expected) in [
        (Lane::Routes, vec![routes("server", "routes")]),
        (Lane::Rustdoc, vec![docs("core", false)]),
    ] {
        let wanted = Wanted {
            lanes: BTreeSet::from([lane]),
            ..wanted()
        };
        let items: Vec<_> = select(&wanted, &fake).into_iter().map(|s| s.item).collect();
        assert_eq!(items, expected);
    }
}

#[test]
fn a_generated_spec_adds_the_private_rustdoc_of_its_package_and_crates() {
    let fake = Fake {
        generated: BTreeMap::from([(
            "server".to_string(),
            vec!["core".to_string(), "types".to_string()],
        )]),
        ..Fake::default()
    };
    let wanted = Wanted {
        lanes: BTreeSet::from([Lane::Rustdoc]),
        ..wanted()
    };
    let items: Vec<_> = select(&wanted, &fake).into_iter().map(|s| s.item).collect();
    assert_eq!(
        items,
        [
            docs("core", false),
            docs("server", true),
            aux_docs("core"),
            aux_docs("types"),
        ]
    );
}

#[test]
fn an_aux_crate_is_documented_under_the_features_its_spec_enables() {
    let fake = Fake {
        generated: BTreeMap::from([("server".to_string(), vec!["core".to_string()])]),
        aux_features: BTreeMap::from([("core".to_string(), "default,fmp".to_string())]),
        ..Fake::default()
    };
    let wanted = Wanted {
        lanes: BTreeSet::from([Lane::Rustdoc]),
        docs: Vec::new(),
        ..wanted()
    };
    let items: Vec<_> = select(&wanted, &fake).into_iter().map(|s| s.item).collect();
    let exact_core = Item::Rustdoc {
        pkg: "core".into(),
        private: true,
        features: RustdocFeatures::Exactly("default,fmp".into()),
        aux: true,
    };
    assert_eq!(items, [docs("server", true), exact_core]);
}

#[test]
fn a_crate_two_specs_share_is_built_once() {
    let fake = Fake {
        generated: BTreeMap::from([
            ("a".to_string(), vec!["shared".to_string()]),
            ("b".to_string(), vec!["shared".to_string()]),
        ]),
        ..Fake::default()
    };
    let spec = |pkg: &str| SpecPackage {
        pkg: pkg.into(),
        target: "soothfast".into(),
        features: None,
    };
    let wanted = Wanted {
        lanes: BTreeSet::from([Lane::Rustdoc]),
        docs: Vec::new(),
        spec: vec![spec("a"), spec("b")],
        ..wanted()
    };
    let shared = aux_docs("shared");
    let count = select(&wanted, &fake)
        .iter()
        .filter(|s| s.item == shared)
        .count();
    assert_eq!(count, 1);
}

#[test]
fn only_a_failed_head_bench_stops_the_merge_base_side() {
    let failed = |item| {
        (
            Step {
                item,
                action: Action::Build,
            },
            Outcome::Failed("x".into()),
        )
    };
    assert!(head_benches_built(&[failed(routes("server", "routes"))]));
    assert!(head_benches_built(&[failed(docs("core", false))]));
    assert!(!head_benches_built(&[failed(bench("core", Side::Head))]));
}

#[test]
fn staging_copies_the_resolved_entry_and_what_belongs_to_it() {
    let root = std::env::temp_dir().join(format!("soothfast-stage-{}", std::process::id()));
    let (store, stage) = (root.join("bins"), root.join("out"));
    std::fs::create_dir_all(&store).unwrap();
    for name in [
        "k1-d.bin",
        "k1-d.bin.extents",
        "k1.manifest",
        "k1.group",
        "k1-old.bin",
        "k2-d.bin",
    ] {
        std::fs::write(store.join(name), name).unwrap();
    }
    stage_entry(&store.join("k1-d.bin"), &stage);
    let mut names: Vec<_> = std::fs::read_dir(stage.join("bins"))
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    assert_eq!(
        names,
        ["k1-d.bin", "k1-d.bin.extents", "k1.group", "k1.manifest"]
    );
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn a_spec_package_feature_keys_its_rustdoc_but_not_the_docs_check_one() {
    let fake = Fake {
        generated: BTreeMap::from([("server".to_string(), Vec::new())]),
        ..Fake::default()
    };
    let wanted = Wanted {
        lanes: BTreeSet::from([Lane::Rustdoc]),
        spec: vec![SpecPackage {
            pkg: "server".into(),
            target: "routes".into(),
            features: Some("bench-gate".into()),
        }],
        ..wanted()
    };
    let features: Vec<_> = select(&wanted, &fake)
        .into_iter()
        .map(|s| match s.item {
            Item::Rustdoc { features, .. } => features,
            other => panic!("{other}"),
        })
        .collect();
    assert_eq!(
        features,
        [
            RustdocFeatures::Requested(None),
            RustdocFeatures::Requested(Some("bench-gate".to_string())),
        ]
    );
}

#[test]
fn a_crate_wanted_whole_by_one_spec_and_as_aux_by_another_is_not_aux() {
    let fake = Fake {
        generated: BTreeMap::from([
            ("a".to_string(), vec!["b".to_string()]),
            ("b".to_string(), Vec::new()),
        ]),
        ..Fake::default()
    };
    let spec = |pkg: &str| SpecPackage {
        pkg: pkg.into(),
        target: "soothfast".into(),
        features: None,
    };
    let wanted = Wanted {
        lanes: BTreeSet::from([Lane::Rustdoc]),
        docs: Vec::new(),
        spec: vec![spec("a"), spec("b")],
        ..wanted()
    };
    let items: Vec<_> = select(&wanted, &fake).into_iter().map(|s| s.item).collect();
    assert_eq!(items, [docs("a", true), docs("b", true)]);
}

#[test]
fn a_stored_merge_base_run_leaves_that_side_unbuilt() {
    let fake = Fake {
        references: BTreeSet::from(["core".to_string()]),
        stored: BTreeSet::new(),
        ..Fake::default()
    };
    let steps = select_base(&wanted(), &fake);
    assert_eq!(
        actions(&steps),
        [
            (&bench("core", Side::Base), &Action::Covered),
            (&bench("server", Side::Base), &Action::Build),
        ]
    );
}

#[test]
fn a_stored_merge_base_executable_is_not_built_again() {
    let fake = Fake {
        stored: BTreeSet::from([bench("server", Side::Base)]),
        ..Fake::default()
    };
    let steps = select_base(&wanted(), &fake);
    assert_eq!(steps[1].action, Action::Stored);
    assert_eq!(steps[0].action, Action::Build);
}

#[test]
fn declining_to_reuse_the_base_builds_it_whatever_the_run_cache_holds() {
    let fake = Fake {
        references: BTreeSet::from(["core".to_string(), "server".to_string()]),
        ..Fake::default()
    };
    let wanted = Wanted {
        reuse_base: false,
        ..wanted()
    };
    assert!(
        select_base(&wanted, &fake)
            .iter()
            .all(|s| s.action == Action::Build)
    );
}

#[test]
fn no_ref_or_no_bench_lane_has_no_merge_base_side() {
    let fake = Fake::default();
    let no_ref = Wanted {
        against_ref: None,
        ..wanted()
    };
    let no_bench = Wanted {
        lanes: BTreeSet::from([Lane::Rustdoc]),
        ..wanted()
    };
    assert!(select_base(&no_ref, &fake).is_empty());
    assert!(select_base(&no_bench, &fake).is_empty());
}

fn argv(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| s.to_string()).collect()
}

#[test]
fn arguments_name_packages_lanes_and_the_routes_target() {
    let args = parse(&argv(&[
        "-p",
        "core",
        "--docs",
        "core",
        "--spec",
        "server:routes",
        "--spec",
        "other",
        "--only",
        "routes",
        "--against-ref",
        "origin/main",
        "--no-reuse-base",
    ]))
    .unwrap();
    let w = args.wanted;
    assert_eq!(w.packages, ["core"]);
    assert_eq!(w.docs, ["core"]);
    assert_eq!(
        w.spec.iter().map(|s| s.target.as_str()).collect::<Vec<_>>(),
        ["routes", "soothfast"]
    );
    assert_eq!(w.lanes, BTreeSet::from([Lane::Routes]));
    assert_eq!(w.against_ref.as_deref(), Some("origin/main"));
    assert!(!w.reuse_base);
}

#[test]
fn no_lane_named_means_every_lane() {
    let w = parse(&argv(&["-p", "core"])).unwrap().wanted;
    assert_eq!(w.lanes.len(), 3);
    assert!(parse(&argv(&["--only", "everything"])).is_err());
    assert!(parse(&argv(&["--nope"])).is_err());
}

fn rustdoc_lane(docs: &[&str]) -> Wanted {
    Wanted {
        lanes: BTreeSet::from([Lane::Rustdoc]),
        docs: docs.iter().map(|d| d.to_string()).collect(),
        ..wanted()
    }
}

#[test]
fn a_docs_package_without_rust_binds_is_skipped_and_never_keyed() {
    let fake = Fake {
        generated: BTreeMap::from([("server".to_string(), Vec::new())]),
        no_rust_binds: true,
        ..Fake::default()
    };
    let steps = select(&rustdoc_lane(&["scry"]), &fake);
    assert_eq!(
        actions(&steps),
        [
            (&docs("scry", false), &Action::Covered),
            (&docs("server", true), &Action::Build),
        ]
    );
    assert_eq!(*fake.looked_up.borrow(), [docs("server", true)]);
    assert_eq!(
        described(&steps[0].item, &Outcome::Covered),
        "rustdoc json scry (no Rust binds)"
    );
}

fn docs_under(pkg: &str, features: &str) -> Item {
    Item::Rustdoc {
        pkg: pkg.into(),
        private: false,
        features: RustdocFeatures::Requested(Some(features.into())),
        aux: false,
    }
}

#[test]
fn the_changelogs_packages_add_their_public_rustdoc_under_its_features() {
    let wanted = Wanted {
        changelog: vec![("core".into(), Some("full".into()))],
        ..rustdoc_lane(&["core"])
    };
    let steps = select(&wanted, &Fake::default());
    assert_eq!(
        actions(&steps),
        [
            (&docs("core", false), &Action::Build),
            (&docs_under("core", "full"), &Action::Build),
        ]
    );
}

#[test]
fn a_changelog_package_the_docs_already_build_adds_nothing() {
    let wanted = Wanted {
        changelog: vec![("core".into(), None)],
        ..rustdoc_lane(&["core"])
    };
    let steps = select(&wanted, &Fake::default());
    assert_eq!(actions(&steps), [(&docs("core", false), &Action::Build)]);
}

#[test]
fn a_changelog_package_is_built_when_the_docs_bind_no_rust() {
    let fake = Fake {
        no_rust_binds: true,
        ..Fake::default()
    };
    let wanted = Wanted {
        changelog: vec![("core".into(), None), ("scry".into(), None)],
        ..rustdoc_lane(&["core"])
    };
    let steps = select(&wanted, &fake);
    assert_eq!(
        actions(&steps),
        [
            (&docs("core", false), &Action::Build),
            (&docs("scry", false), &Action::Build),
        ]
    );
}

#[test]
fn the_changelog_is_not_prebuilt_outside_the_rustdoc_lane() {
    let wanted = Wanted {
        lanes: BTreeSet::from([Lane::Bench]),
        changelog: vec![("core".into(), None)],
        ..wanted()
    };
    let steps = select(&wanted, &Fake::default());
    assert!(
        steps
            .iter()
            .all(|s| !matches!(s.item, Item::Rustdoc { .. }))
    );
}

#[test]
fn the_changelog_flag_names_a_package() {
    let w = parse(&argv(&["--changelog", "scry", "--only", "rustdoc"]))
        .unwrap()
        .wanted;
    assert_eq!(w.changelog.len(), 1);
    assert_eq!(w.changelog[0].0, "scry");
}

#[test]
fn a_docs_package_is_keyed_as_docs_check_looks_it_up() {
    let pkg = "soothfast-registry";
    let wanted = rustdoc_lane(&[pkg]);
    let steps = select(&wanted, &Fake::default());
    let Item::Rustdoc {
        private, features, ..
    } = &steps[0].item
    else {
        panic!("{}", steps[0].item);
    };
    assert_eq!(
        (*private, features),
        (false, &RustdocFeatures::Requested(None))
    );
    let common = CommonArgs::default();
    let memo = Memo::default();
    let live = Live {
        common: &common,
        settings: &BTreeMap::new(),
        base: None,
        base_sha: String::new(),
        stage: None,
        shards: 1,
        reuse_base: true,
        memo: &memo,
    };
    assert_eq!(
        live.rustdoc_key(&steps[0].item),
        invoke::rustdoc_key_for(
            pkg,
            &RustdocFeatures::Requested(None),
            invoke::Visibility::Public
        )
    );
}

#[test]
fn a_spec_package_is_built_when_the_docs_bind_no_rust() {
    let fake = Fake {
        generated: BTreeMap::from([("server".to_string(), vec!["core".to_string()])]),
        no_rust_binds: true,
        ..Fake::default()
    };
    assert_eq!(
        actions(&select(&rustdoc_lane(&["scry"]), &fake)),
        [
            (&docs("scry", false), &Action::Covered),
            (&docs("server", true), &Action::Build),
            (&aux_docs("core"), &Action::Build),
        ]
    );
}

#[test]
fn docs_paths_want_at_least_one_path() {
    assert!(parse(&argv(&["--docs-paths"])).is_err());
    assert!(parse(&argv(&["--docs-paths", "--docs", "scry"])).is_err());
}

#[test]
fn docs_paths_and_features_are_parsed_apart_from_the_gate() {
    let w = parse(&argv(&[
        "--docs-paths",
        "README.md",
        "guide",
        "--features",
        "bench-gate",
        "--docs",
        "scry",
    ]))
    .unwrap()
    .wanted;
    assert_eq!(
        w.docs_paths,
        [PathBuf::from("README.md"), PathBuf::from("guide")]
    );
    assert_eq!(w.docs, ["scry"]);
    assert_eq!(w.docs_features, None);
}

#[test]
fn the_docs_are_not_scanned_without_the_rustdoc_lane() {
    let fake = Fake {
        no_rust_binds: true,
        ..Fake::default()
    };
    let wanted = Wanted {
        lanes: BTreeSet::from([Lane::Bench]),
        ..wanted()
    };
    select(&wanted, &fake);
    assert_eq!(fake.scanned.get(), 0);
}

#[test]
fn a_docs_package_takes_its_default_features_unless_the_flag_names_some() {
    let defaults = BTreeMap::from([("core".to_string(), "full".to_string())]);
    let features = |wanted: &Wanted| match &select(wanted, &Fake::default())[0].item {
        Item::Rustdoc { features, .. } => features.clone(),
        other => panic!("{other}"),
    };
    let from_file = Wanted {
        docs_defaults: defaults.clone(),
        ..rustdoc_lane(&["core"])
    };
    assert_eq!(
        features(&from_file),
        RustdocFeatures::Requested(Some("full".into()))
    );
    let from_flag = Wanted {
        docs_features: Some("lean".into()),
        docs_defaults: defaults,
        ..rustdoc_lane(&["core"])
    };
    assert_eq!(
        features(&from_flag),
        RustdocFeatures::Requested(Some("lean".into()))
    );
}

#[test]
fn a_spec_package_names_its_target_and_takes_the_features_flag() {
    let w = parse(&argv(&[
        "--spec",
        "a:routes",
        "--spec",
        "b",
        "--features",
        "full",
    ]))
    .unwrap()
    .wanted;
    let named: Vec<_> = w
        .spec
        .iter()
        .map(|s| (s.pkg.as_str(), s.target.as_str(), s.features.as_deref()))
        .collect();
    assert_eq!(
        named,
        [
            ("a", "routes", Some("full")),
            ("b", "soothfast", Some("full"))
        ]
    );
}

#[test]
fn each_package_is_built_with_its_own_target_and_features_when_the_packages_differ() {
    let settings = BTreeMap::from([
        (
            "core".to_string(),
            Settings {
                features: Some("bench-gate".into()),
                ..Settings::default()
            },
        ),
        (
            "server".to_string(),
            Settings {
                target: Some("services".into()),
                ..Settings::default()
            },
        ),
    ]);
    let common = CommonArgs::default();
    let memo = Memo::default();
    let live = Live {
        common: &common,
        settings: &settings,
        base: None,
        base_sha: String::new(),
        stage: None,
        shards: 1,
        reuse_base: true,
        memo: &memo,
    };
    let (core, server) = (live.one("core", None), live.one("server", None));
    assert_eq!(
        (core.target, core.features),
        (None, Some("bench-gate".into()))
    );
    assert_eq!(
        (server.target, server.features),
        (Some("services".into()), None)
    );
}

#[test]
fn a_package_with_unchanged_bench_inputs_gets_no_merge_base_build() {
    let fake = Fake {
        unchanged: BTreeSet::from(["core".to_string()]),
        ..Fake::default()
    };
    let steps = select_base(&wanted(), &fake);
    assert_eq!(
        actions(&steps),
        [
            (&bench("core", Side::Base), &Action::Covered),
            (&bench("server", Side::Base), &Action::Build),
        ]
    );
}

#[test]
fn unchanged_bench_inputs_skip_the_merge_base_even_without_reusing_it() {
    let fake = Fake {
        unchanged: BTreeSet::from(["core".to_string(), "server".to_string()]),
        ..Fake::default()
    };
    let wanted = Wanted {
        reuse_base: false,
        ..wanted()
    };
    assert!(
        select_base(&wanted, &fake)
            .iter()
            .all(|s| s.action == Action::Covered)
    );
}

#[test]
fn skipping_the_merge_base_still_stages_every_packages_reference() {
    let fake = Fake {
        unchanged: BTreeSet::from(["core".to_string()]),
        references: BTreeSet::from(["server".to_string()]),
        ..Fake::default()
    };
    assert!(base_skipped(&wanted(), &fake));
    assert_eq!(*fake.staged.borrow(), ["core", "server"]);
}

#[test]
fn a_package_that_needs_the_merge_base_keeps_it_built() {
    let fake = Fake {
        unchanged: BTreeSet::from(["core".to_string()]),
        ..Fake::default()
    };
    assert!(!base_skipped(&wanted(), &fake));
    assert!(fake.staged.borrow().is_empty());
}
