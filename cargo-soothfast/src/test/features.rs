//! The `--features` a run hands cargo, narrowed to what the selected
//! packages can take.
//!
//! cargo rejects `-p a --features b/f` when `b` is neither a selected
//! package nor a dependency of one, and a bare `f` when no selected package
//! declares it. A change that selects only some packages must not fail on
//! features meant for the others, so those specs are dropped and named.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;

use super::select::Package;

/// Each workspace package's declared feature names, from `cargo metadata`.
pub type Features = BTreeMap<String, BTreeSet<String>>;

pub fn parse(meta: &Value) -> Features {
    meta["packages"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|p| {
            let names = p["features"].as_object()?.keys().cloned().collect();
            Some((p["name"].as_str()?.to_string(), names))
        })
        .collect()
}

/// `cargo_args` with every feature spec the `selected` packages cannot take
/// removed, and the removed specs. A `pkg/feature` spec stays when `pkg` is
/// selected or a direct dependency of a selected package, which is where
/// cargo looks it up; a bare feature stays when a selected package declares
/// it, as cargo requires. `--all-features` and the rest pass through.
pub fn narrow(
    cargo_args: &[String],
    selected: &[String],
    pkgs: &[Package],
    features: &Features,
) -> (Vec<String>, Vec<String>) {
    let chosen: Vec<&Package> = pkgs.iter().filter(|p| selected.contains(&p.name)).collect();
    let takes = |spec: &str| match spec.split_once('/') {
        Some((pkg, _)) => {
            let pkg = pkg.trim_end_matches('?');
            chosen
                .iter()
                .any(|p| p.name == pkg || p.deps.iter().any(|d| d == pkg))
        }
        None => chosen
            .iter()
            .any(|p| features.get(&p.name).is_some_and(|f| f.contains(spec))),
    };
    let mut out = Vec::with_capacity(cargo_args.len());
    let mut dropped = Vec::new();
    let keep = |list: &str, dropped: &mut Vec<String>| -> String {
        let (kept, gone): (Vec<&str>, Vec<&str>) = list
            .split([',', ' '])
            .filter(|s| !s.is_empty())
            .partition(|s| takes(s));
        dropped.extend(gone.into_iter().map(str::to_string));
        kept.join(",")
    };
    let mut args = cargo_args.iter();
    while let Some(arg) = args.next() {
        let (flag, list) = if arg == "--features" || arg == "-F" {
            match args.next() {
                Some(list) => (arg.as_str(), list.as_str()),
                None => {
                    out.push(arg.clone());
                    continue;
                }
            }
        } else if let Some(list) = arg.strip_prefix("--features=") {
            ("--features", list)
        } else if let Some(list) = arg.strip_prefix("-F").filter(|l| !l.is_empty()) {
            ("-F", list)
        } else {
            out.push(arg.clone());
            continue;
        };
        let kept = keep(list, &mut dropped);
        if !kept.is_empty() {
            out.extend([flag.to_string(), kept]);
        }
    }
    (out, dropped)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn pkg(name: &str, deps: &[&str]) -> Package {
        Package {
            name: name.into(),
            dir: name.into(),
            manifest_dir: PathBuf::from("/ws").join(name),
            deps: deps.iter().map(|d| d.to_string()).collect(),
        }
    }

    fn workspace() -> (Vec<Package>, Features) {
        let pkgs = vec![
            pkg("finance-query", &["serde"]),
            pkg("server", &["finance-query"]),
            pkg("docs-check", &[]),
        ];
        let features = Features::from([
            (
                "finance-query".into(),
                BTreeSet::from(["full".into(), "polars".into()]),
            ),
            ("server".into(), BTreeSet::from(["full".into()])),
            ("docs-check".into(), BTreeSet::new()),
        ]);
        (pkgs, features)
    }

    fn argv(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn a_docs_only_selection_drops_the_library_features() {
        let (pkgs, features) = workspace();
        let args = argv(&["--features", "finance-query/full", "--release"]);
        let (out, dropped) = narrow(&args, &["docs-check".into()], &pkgs, &features);
        assert_eq!(out, ["--release"]);
        assert_eq!(dropped, ["finance-query/full"]);
    }

    #[test]
    fn a_spec_for_a_selected_package_or_its_dependency_stays() {
        let (pkgs, features) = workspace();
        let args = argv(&["--features=finance-query/full,serde/derive,docs-check/x"]);
        let (out, dropped) = narrow(&args, &["server".into()], &pkgs, &features);
        assert_eq!(out, ["--features", "finance-query/full"]);
        assert_eq!(dropped, ["serde/derive", "docs-check/x"]);
        let (out, _) = narrow(&args, &["finance-query".into()], &pkgs, &features);
        assert_eq!(out, ["--features", "finance-query/full,serde/derive"]);
    }

    #[test]
    fn a_bare_feature_stays_while_a_selected_package_declares_it() {
        let (pkgs, features) = workspace();
        let args = argv(&["-F", "full polars"]);
        let both = ["server".to_string(), "docs-check".to_string()];
        let (out, dropped) = narrow(&args, &both, &pkgs, &features);
        assert_eq!(out, ["-F", "full"]);
        assert_eq!(dropped, ["polars"]);
        let (out, dropped) = narrow(&argv(&["-Ffull"]), &["docs-check".into()], &pkgs, &features);
        assert!(out.is_empty());
        assert_eq!(dropped, ["full"]);
    }

    #[test]
    fn other_flags_pass_through() {
        let (pkgs, features) = workspace();
        let args = argv(&[
            "--all-features",
            "--no-default-features",
            "--profile=release",
        ]);
        let (out, dropped) = narrow(&args, &["docs-check".into()], &pkgs, &features);
        assert_eq!(out, args);
        assert!(dropped.is_empty());
    }
}
