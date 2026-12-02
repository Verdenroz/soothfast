//! What a prebuild run wants built, and the steps that follow from what the
//! stores and run cache already hold.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::path::PathBuf;

use crate::config::Settings;
use crate::invoke::RustdocFeatures;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub(super) enum Lane {
    Bench,
    Routes,
    Rustdoc,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub(super) enum Side {
    Head,
    Base,
}

/// One thing a later job reads from a store.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub(super) enum Item {
    Bench {
        pkg: String,
        side: Side,
    },
    Routes {
        pkg: String,
        target: String,
        features: Option<String>,
    },
    Rustdoc {
        pkg: String,
        private: bool,
        features: RustdocFeatures,
        /// A workspace crate documented beside a spec's own package, whose
        /// failure costs that crate's types their schemas and nothing else.
        aux: bool,
    },
}

impl Item {
    pub(super) fn pkg(&self) -> &str {
        match self {
            Item::Bench { pkg, .. } | Item::Routes { pkg, .. } | Item::Rustdoc { pkg, .. } => pkg,
        }
    }

    /// The item without what does not tell two requests for it apart.
    pub(super) fn identity(&self) -> Item {
        match self {
            Item::Rustdoc {
                pkg,
                private,
                features,
                ..
            } => Item::Rustdoc {
                pkg: pkg.clone(),
                private: *private,
                features: features.clone(),
                aux: false,
            },
            other => other.clone(),
        }
    }
}

impl fmt::Display for Item {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Item::Bench { pkg, side } => {
                let side = if *side == Side::Head {
                    "head"
                } else {
                    "merge-base"
                };
                write!(f, "bench executable {pkg} ({side})")
            }
            Item::Routes { pkg, target, .. } => write!(f, "routes executable {pkg} ({target})"),
            Item::Rustdoc { pkg, private, .. } => {
                let scope = if *private { "private" } else { "public" };
                write!(f, "rustdoc json {pkg} ({scope} items)")
            }
        }
    }
}

#[derive(Debug, PartialEq)]
pub(super) enum Action {
    Build,
    Stored,
    /// Nothing is needed: its consumer would not build it.
    Covered,
}

#[derive(Debug, PartialEq)]
pub(super) struct Step {
    pub(super) item: Item,
    pub(super) action: Action,
}

#[derive(Clone, Debug)]
pub(super) struct SpecPackage {
    pub(super) pkg: String,
    pub(super) target: String,
    /// `--features`, else the package's `spec` defaults.
    pub(super) features: Option<String>,
}

/// What the caller asked to have ready.
#[derive(Clone)]
pub(super) struct Wanted {
    pub(super) lanes: BTreeSet<Lane>,
    pub(super) packages: Vec<String>,
    /// The bench target and features each gated package resolves, where they
    /// differ from `--bench` and `--features`.
    pub(super) settings: BTreeMap<String, Settings>,
    pub(super) docs: Vec<String>,
    pub(super) spec: Vec<SpecPackage>,
    /// The `--features` `docs check` is given: `--docs-features`, never the
    /// gate's own.
    pub(super) docs_features: Option<String>,
    /// Each docs package's `docs` default features, read when
    /// `--docs-features` is absent.
    pub(super) docs_defaults: BTreeMap<String, String>,
    /// The packages `report changelog` reads the public surface of at HEAD,
    /// each with the features it resolves for them.
    pub(super) changelog: Vec<(String, Option<String>)>,
    /// The PATHS `docs check` is given; empty means the `[docs] paths` scope.
    pub(super) docs_paths: Vec<PathBuf>,
    pub(super) against_ref: Option<String>,
    pub(super) reuse_base: bool,
    pub(super) stage: Option<PathBuf>,
    /// Legs the gate is split into, which decide the run-cache keys a stored
    /// merge-base run is looked up under.
    pub(super) shards: u64,
}

/// What the stores and the run cache hold.
pub(super) trait State {
    fn stored(&self, item: &Item) -> bool;
    /// Whether the run cache holds the merge-base run the gate would reuse
    /// for `pkg`.
    fn reference_stored(&self, pkg: &str) -> bool;
    /// Whether the merge-base would build the same bench executable as HEAD
    /// for `pkg`, which the gate then measures once.
    fn inputs_unchanged(&self, pkg: &str) -> bool;
    /// Hand the stored merge-base run of `pkg` to the gate job, if one is.
    fn stage_reference(&self, pkg: &str);
    /// The workspace crates to document with `pkg`, or `None` when none of
    /// its specs is generated from the code.
    fn generated_from(
        &self,
        pkg: &str,
        features: Option<&str>,
    ) -> Option<Vec<(String, RustdocFeatures)>>;
    /// Whether the docs `docs check` scans under `paths` bind a Rust item,
    /// the one case in which it builds rustdoc JSON for its packages.
    fn docs_bind_rust(&self, paths: &[PathBuf]) -> bool;
}

pub(super) fn step(item: Item, state: &impl State) -> Step {
    let action = if state.stored(&item) {
        Action::Stored
    } else {
        Action::Build
    };
    Step { item, action }
}

/// The steps for HEAD's tree, in the order they run.
pub(super) fn select(wanted: &Wanted, state: &impl State) -> Vec<Step> {
    let mut items = Vec::new();
    let changelog: Vec<Item> = wanted
        .changelog
        .iter()
        .map(|(pkg, features)| Item::Rustdoc {
            pkg: pkg.clone(),
            private: false,
            features: RustdocFeatures::Requested(features.clone()),
            aux: false,
        })
        .collect();
    if wanted.lanes.contains(&Lane::Bench) {
        items.extend(wanted.packages.iter().map(|pkg| Item::Bench {
            pkg: pkg.clone(),
            side: Side::Head,
        }));
    }
    if wanted.lanes.contains(&Lane::Routes) {
        items.extend(wanted.spec.iter().map(|s| Item::Routes {
            pkg: s.pkg.clone(),
            target: s.target.clone(),
            features: s.features.clone(),
        }));
    }
    if wanted.lanes.contains(&Lane::Rustdoc) {
        let rustdoc =
            |pkg: &str, private: bool, features: RustdocFeatures, aux: bool| Item::Rustdoc {
                pkg: pkg.to_string(),
                private,
                features,
                aux,
            };
        items.extend(wanted.docs.iter().map(|pkg| {
            let features = wanted
                .docs_features
                .clone()
                .or_else(|| wanted.docs_defaults.get(pkg).cloned());
            rustdoc(pkg, false, RustdocFeatures::Requested(features), false)
        }));
        items.extend(changelog.iter().cloned());
        for s in &wanted.spec {
            let Some(aux) = state.generated_from(&s.pkg, s.features.as_deref()) else {
                continue;
            };
            let own = RustdocFeatures::Requested(s.features.clone());
            items.push(rustdoc(&s.pkg, true, own, false));
            items.extend(aux.into_iter().map(|(pkg, f)| rustdoc(&pkg, true, f, true)));
        }
    }
    // One item per crate, visibility and features; it is an aux crate only if
    // every requester wanted it as one.
    let mut seen: BTreeMap<Item, usize> = BTreeMap::new();
    let mut unique: Vec<Item> = Vec::new();
    for item in items {
        match seen.get(&item.identity()) {
            Some(&at) => {
                if let (Item::Rustdoc { aux, .. }, Item::Rustdoc { aux: wanted, .. }) =
                    (&mut unique[at], &item)
                {
                    *aux &= *wanted;
                }
            }
            None => {
                seen.insert(item.identity(), unique.len());
                unique.push(item);
            }
        }
    }
    let unbound = wanted.lanes.contains(&Lane::Rustdoc)
        && !wanted.docs.is_empty()
        && !state.docs_bind_rust(&wanted.docs_paths);
    unique
        .into_iter()
        .map(|item| match item {
            Item::Rustdoc { private: false, .. }
                if unbound && !changelog.contains(&item.identity()) =>
            {
                Step {
                    item,
                    action: Action::Covered,
                }
            }
            item => step(item, state),
        })
        .collect()
}

/// The steps for the merge-base's tree. A package whose bench inputs are
/// unchanged or whose merge-base run is stored needs no executable of that
/// side.
pub(super) fn select_base(wanted: &Wanted, state: &impl State) -> Vec<Step> {
    if !wanted.lanes.contains(&Lane::Bench) || wanted.against_ref.is_none() {
        return Vec::new();
    }
    wanted
        .packages
        .iter()
        .map(|pkg| {
            let item = Item::Bench {
                pkg: pkg.clone(),
                side: Side::Base,
            };
            if state.inputs_unchanged(pkg) || (wanted.reuse_base && state.reference_stored(pkg)) {
                return Step {
                    item,
                    action: Action::Covered,
                };
            }
            step(item, state)
        })
        .collect()
}

/// Whether the merge-base side needs no build and no worktree: every package
/// has unchanged inputs or a stored run. The stored runs of all packages are
/// staged either way, since the gate job reads them.
pub(super) fn base_skipped(wanted: &Wanted, state: &impl State) -> bool {
    let mut needed = wanted
        .packages
        .iter()
        .filter(|p| !state.inputs_unchanged(p));
    let skipped = needed.all(|p| wanted.reuse_base && state.reference_stored(p));
    if skipped {
        wanted
            .packages
            .iter()
            .for_each(|p| state.stage_reference(p));
    }
    skipped
}

#[derive(Debug, PartialEq)]
pub(super) enum Outcome {
    Built,
    Stored,
    Covered,
    /// Built, but the store did not keep it; the consumer builds it again.
    Unstored,
    Failed(String),
}
