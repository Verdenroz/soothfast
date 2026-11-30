//! Documenting several workspace crates in one `cargo doc`.
//!
//! One `cargo rustdoc` per crate resolves features for that crate alone, so a
//! dependency they share is re-checked under each crate's feature set before
//! anything is documented. One invocation resolves them once and lets cargo
//! document the crates in parallel. A joint resolution can hand a crate more
//! features than it would get on its own. A crate's JSON depends on its own
//! features and on those of the crates it re-exports from, so it is stored
//! only when those match what its own request resolves to; the rest go to
//! another round.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::SystemTime;

use serde_json::Value;

use super::rustdoc::{
    crate_dirs, doc_json, run_teeing_stderr, rustdoc_store_key, rustdoc_toolchain, tree_features,
};
use super::{RustdocFeatures, Visibility, cargo_messages, target_dir, timed, workspace_root};
use crate::{rustdoc_inputs, rustdocstore};

/// Put the rustdoc JSON of each `(package, features)` the store lacks into
/// the store, built together, for [`super::rustdoc_json_for`] to find. What
/// it leaves out (a crate that fails, whose inputs cannot be read, or that is
/// asked for twice) that per-crate call builds and reports alone.
pub fn warm_rustdoc(
    crates: &[(String, RustdocFeatures)],
    dir: Option<&Path>,
    visibility: Visibility,
) {
    let Ok(root) = dir.map_or_else(workspace_root, |d| Ok(d.to_path_buf())) else {
        return;
    };
    let toolchain = rustdoc_toolchain();
    let key_of = |pkg: &str, features: &RustdocFeatures| {
        let keyed = features.borrowed().key();
        rustdoc_store_key(pkg, dir, &root, keyed.as_deref(), visibility, &toolchain)
    };
    let missing: Vec<(&str, &RustdocFeatures, String)> = single_requests(crates)
        .into_iter()
        .filter_map(|(pkg, features)| {
            let key = key_of(pkg, features)?;
            (!rustdocstore::holds(&key, &root)).then_some((pkg, features, key))
        })
        .collect();
    if missing.len() < 2 {
        return;
    }
    let mut pending: Vec<Request> = missing
        .into_iter()
        .filter_map(|(pkg, features, key)| Request::resolve(pkg, features, key, dir))
        .collect();
    let Ok(target) = target_dir(dir) else { return };
    let batch = Batch {
        root: &root,
        dir,
        target: &target,
        toolchain: &toolchain,
        visibility,
    };
    while pending.len() > 1 {
        let round = batch.run(&pending, |r| key_of(&r.pkg, &r.features));
        if round.stored.is_empty() {
            return;
        }
        pending.retain(|r| round.mismatched.contains(&r.pkg));
    }
}

/// What one batch did: the packages it stored, and those it built under
/// other features than their own builds would, which another round may store.
#[derive(Default)]
struct Round {
    stored: BTreeSet<String>,
    mismatched: BTreeSet<String>,
}

/// One crate to document: what to ask cargo for, and the features it and
/// every crate under it get when it is built on its own.
struct Request {
    pkg: String,
    features: RustdocFeatures,
    key: String,
    asked: BTreeSet<String>,
    expected: BTreeMap<String, BTreeSet<String>>,
}

impl Request {
    fn resolve(
        pkg: &str,
        features: &RustdocFeatures,
        key: String,
        dir: Option<&Path>,
    ) -> Option<Self> {
        let lib = lib_name(pkg);
        let names_dependency = |f: &str| f.contains('/');
        if matches!(features, RustdocFeatures::Requested(Some(f)) if names_dependency(f)) {
            return None;
        }
        let expected: BTreeMap<String, BTreeSet<String>> =
            tree_features(pkg, dir, features.borrowed())
                .ok()?
                .into_iter()
                .map(|(l, f)| (l, feature_set(&f)))
                .collect();
        Some(Request {
            pkg: pkg.to_string(),
            features: features.clone(),
            key,
            asked: expected.get(&lib)?.clone(),
            expected,
        })
    }

    /// Whether `built` documented the crate with its own features, and built
    /// every unit of each crate in `reexported` with the features its own
    /// build gives that crate.
    fn holds_in(&self, built: &Units, reexported: &BTreeSet<String>) -> bool {
        let lib = lib_name(&self.pkg);
        built.docs.get(&lib) == Some(&self.asked)
            && reexported
                .iter()
                .all(|l| match (self.expected.get(l), built.units.get(l)) {
                    (Some(want), Some(sets)) => sets.iter().all(|s| s == want),
                    _ => true,
                })
    }
}

/// What one run built: each documented lib's features, and the feature sets
/// of every unit by lib name.
#[derive(Default)]
struct Units {
    docs: BTreeMap<String, BTreeSet<String>>,
    units: BTreeMap<String, BTreeSet<BTreeSet<String>>>,
}

struct Batch<'a> {
    root: &'a Path,
    dir: Option<&'a Path>,
    target: &'a Path,
    toolchain: &'a str,
    visibility: Visibility,
}

impl Batch<'_> {
    /// Document `requests` together and store each that came out as its own
    /// build would. Returns the packages stored.
    fn run(&self, requests: &[Request], key_now: impl Fn(&Request) -> Option<String>) -> Round {
        let mut round = Round::default();
        let started = SystemTime::now();
        let Ok(tracked) = self.doc(requests.iter(), true) else {
            return round;
        };
        if !tracked.status.success() {
            return round;
        }
        let found: Vec<(&Request, PathBuf)> = requests
            .iter()
            .filter_map(|r| Some((r, own_dep_info(self.target, &r.pkg, started)?)))
            .collect();
        if found.is_empty() {
            return round;
        }
        // With `--emit=dep-info` rustdoc writes nothing else, so the JSON comes
        // from a second run without it.
        let Ok(plain) = self.doc(found.iter().map(|(r, _)| *r), false) else {
            return round;
        };
        let built = built(&plain.stdout);
        let messages: Vec<(Value, &[u8])> = tracked
            .stdout
            .split(|&b| b == b'\n')
            .filter_map(|line| Some((serde_json::from_slice(line).ok()?, line)))
            .collect();
        for (request, dep_info) in found {
            let json = doc_json(self.target, &request.pkg);
            if !written_since(&json, started) {
                continue;
            }
            let Some(reexported) = reexported_from(&json) else {
                continue;
            };
            if !request.holds_in(&built, &reexported) {
                round.mismatched.insert(request.pkg.clone());
                continue;
            }
            let Some(dirs) = crate_dirs(&request.pkg, self.dir) else {
                continue;
            };
            let inputs =
                rustdoc_inputs::collect(self.root, &dep_info, &messages_within(&messages, &dirs));
            let now = key_now(request);
            rustdocstore::store(&request.key, now, self.root, &inputs, started, &json);
            if rustdocstore::holds(&request.key, self.root) {
                round.stored.insert(request.pkg.clone());
            }
        }
        round
    }

    fn doc<'r>(
        &self,
        requests: impl Iterator<Item = &'r Request>,
        tracked: bool,
    ) -> std::io::Result<super::rustdoc::Built> {
        let requests: Vec<&Request> = requests.collect();
        let names: Vec<&str> = requests.iter().map(|r| r.pkg.as_str()).collect();
        let features = joint_features(requests.iter().map(|r| (r.pkg.as_str(), &r.asked)));
        let cmd = doc_command(
            self.toolchain,
            &names,
            &features,
            self.dir,
            self.visibility,
            tracked,
        );
        timed(&format!("cargo doc {} crates", names.len()), || {
            run_teeing_stderr(cmd)
        })
    }
}

/// The crates the JSON at `json` re-exports items from.
fn reexported_from(json: &Path) -> Option<BTreeSet<String>> {
    let doc: Value = serde_json::from_str(&std::fs::read_to_string(json).ok()?).ok()?;
    Some(soothfast_docs::surface::reexported_crates(&doc))
}

fn lib_name(pkg: &str) -> String {
    pkg.replace('-', "_")
}

/// The requests whose package is asked for under one feature set only. A
/// package asked for twice can be documented once, under neither set.
fn single_requests(crates: &[(String, RustdocFeatures)]) -> Vec<(&str, &RustdocFeatures)> {
    let mut sets: BTreeMap<&str, BTreeSet<&RustdocFeatures>> = BTreeMap::new();
    for (pkg, features) in crates {
        sets.entry(pkg).or_default().insert(features);
    }
    sets.into_iter()
        .filter_map(|(pkg, s)| match Vec::from_iter(s).as_slice() {
            [features] => Some((pkg, *features)),
            _ => None,
        })
        .collect()
}

fn feature_set(features: &str) -> BTreeSet<String> {
    features
        .split(',')
        .map(str::trim)
        .filter(|f| !f.is_empty())
        .map(String::from)
        .collect()
}

fn written_since(path: &Path, started: SystemTime) -> bool {
    std::fs::metadata(path)
        .and_then(|m| m.modified())
        .is_ok_and(|at| at >= started)
}

/// One `--features` value naming each crate's own features by package.
fn joint_features<'a>(crates: impl Iterator<Item = (&'a str, &'a BTreeSet<String>)>) -> String {
    crates
        .flat_map(|(pkg, features)| features.iter().map(move |f| format!("{pkg}/{f}")))
        .collect::<Vec<_>>()
        .join(",")
}

fn doc_command(
    toolchain: &str,
    pkgs: &[&str],
    features: &str,
    dir: Option<&Path>,
    visibility: Visibility,
    tracked: bool,
) -> Command {
    let mut cmd = Command::new("cargo");
    cmd.args([
        &format!("+{toolchain}"),
        "doc",
        "--lib",
        "--no-deps",
        "--keep-going",
    ]);
    for pkg in pkgs {
        cmd.args(["-p", pkg]);
    }
    cmd.arg("--no-default-features");
    if !features.is_empty() {
        cmd.args(["--features", features]);
    }
    if visibility == Visibility::Private {
        cmd.arg("--document-private-items");
    }
    cmd.args(["-Zunstable-options", "--output-format", "json"]);
    cmd.arg("--message-format=json-render-diagnostics");
    if tracked {
        add_rustdoc_flag(&mut cmd, "--emit=dep-info");
    }
    if let Some(d) = dir {
        cmd.current_dir(d);
    }
    cmd
}

/// Append `flag` to the rustdoc flags cargo would otherwise use. The
/// environment replaces `build.rustdocflags` outright, while `--config`
/// arrays extend what the config files set.
fn add_rustdoc_flag(cmd: &mut Command, flag: &str) {
    if let Ok(encoded) = std::env::var("CARGO_ENCODED_RUSTDOCFLAGS") {
        let joined = if encoded.is_empty() {
            flag.to_string()
        } else {
            format!("{encoded}\u{1f}{flag}")
        };
        cmd.env("CARGO_ENCODED_RUSTDOCFLAGS", joined);
    } else if let Ok(flags) = std::env::var("RUSTDOCFLAGS") {
        cmd.env("RUSTDOCFLAGS", format!("{flags} {flag}"));
    } else {
        cmd.arg(format!("--config=build.rustdocflags=[\"{flag}\"]"));
    }
}

/// What a run's artifact messages say it built.
fn built(stdout: &[u8]) -> Units {
    let mut built = Units::default();
    for msg in cargo_messages(stdout).filter(|m| m["reason"] == "compiler-artifact") {
        let Some(lib) = msg["target"]["name"].as_str().map(lib_name) else {
            continue;
        };
        let features: BTreeSet<String> = (msg["features"].as_array().into_iter().flatten())
            .filter_map(|f| f.as_str().map(String::from))
            .collect();
        if is_doc_unit(&msg) {
            built.docs.insert(lib.clone(), features.clone());
        }
        built.units.entry(lib).or_default().insert(features);
    }
    built
}

fn is_doc_unit(msg: &Value) -> bool {
    msg["filenames"][0]
        .as_str()
        .is_some_and(|f| f.ends_with(".json"))
}

/// The dep-info rustdoc wrote for `pkg`'s lib in its output directory: `doc/`, or
/// `<profile>/build/<pkg>/<hash>/out/` in cargo's per-package layout. Only one
/// written since `started` counts.
fn own_dep_info(target: &Path, pkg: &str, started: SystemTime) -> Option<PathBuf> {
    let file = format!("{}.d", pkg.replace('-', "_"));
    let mut candidates = vec![target.join("doc").join(&file)];
    for profile in std::fs::read_dir(target).into_iter().flatten().flatten() {
        let units = profile.path().join("build").join(pkg);
        for unit in std::fs::read_dir(units).into_iter().flatten().flatten() {
            candidates.push(unit.path().join("out").join(&file));
        }
    }
    candidates
        .into_iter()
        .filter_map(|p| Some((std::fs::metadata(&p).ok()?.modified().ok()?, p)))
        .filter(|(at, _)| *at >= started)
        .max_by_key(|(at, _)| *at)
        .map(|(_, p)| p)
}

/// The messages that bear on a crate whose local sources are `dirs`: every
/// registry package's, and the workspace packages' among `dirs`, leaving out
/// the documented units, whose own dep-info is read apart.
fn messages_within(messages: &[(Value, &[u8])], dirs: &[PathBuf]) -> Vec<u8> {
    let mut kept = Vec::new();
    for (msg, line) in messages {
        if is_doc_unit(msg) {
            continue;
        }
        let local = msg["package_id"]
            .as_str()
            .is_some_and(|id| id.starts_with("path+"));
        let within = msg["manifest_path"]
            .as_str()
            .and_then(|m| Path::new(m).parent())
            .is_some_and(|d| dirs.iter().any(|w| w == d));
        if !local || within || msg["manifest_path"].is_null() {
            kept.extend_from_slice(line);
            kept.push(b'\n');
        }
    }
    kept
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(features: &[&str]) -> BTreeSet<String> {
        features.iter().map(|f| f.to_string()).collect()
    }

    #[test]
    fn each_crate_names_its_own_features() {
        let (types, fmp, core) = (set(&["default", "fmp"]), set(&[]), set(&["crypto"]));
        let joint = joint_features([("types", &types), ("fmp", &fmp), ("core", &core)].into_iter());
        assert_eq!(joint, "types/default,types/fmp,core/crypto");
    }

    #[test]
    fn a_crate_keeps_only_the_messages_of_what_it_builds_on() {
        let msg = |id: &str, manifest: &str, file: &str| {
            serde_json::json!({
                "reason": "compiler-artifact",
                "package_id": id,
                "manifest_path": manifest,
                "filenames": [file],
            })
            .to_string()
        };
        let stdout = [
            msg(
                "path+file:///ws/types#0.1.0",
                "/ws/types/Cargo.toml",
                "/t/libtypes.rmeta",
            ),
            msg(
                "path+file:///ws/other#0.1.0",
                "/ws/other/Cargo.toml",
                "/t/libother.rmeta",
            ),
            msg(
                "path+file:///ws/types#0.1.0",
                "/ws/types/Cargo.toml",
                "/t/doc/types.json",
            ),
            msg(
                "registry+https://x#serde@1.0.0",
                "/r/serde/Cargo.toml",
                "/t/libserde.rmeta",
            ),
        ]
        .join("\n");
        let parsed: Vec<(Value, &[u8])> = stdout
            .split('\n')
            .map(|l| (serde_json::from_str(l).unwrap(), l.as_bytes()))
            .collect();
        let kept = messages_within(&parsed, &[PathBuf::from("/ws/types")]);
        let kept = String::from_utf8(kept).unwrap();
        assert!(kept.contains("libtypes.rmeta"));
        assert!(kept.contains("libserde.rmeta"));
        assert!(!kept.contains("libother.rmeta"));
        assert!(!kept.contains("types.json"));
    }

    fn unit(name: &str, features: &[&str], file: &str) -> String {
        serde_json::json!({
            "reason": "compiler-artifact",
            "package_id": format!("path+file:///ws/{name}#0.1.0"),
            "target": {"name": name},
            "features": features,
            "filenames": [file],
        })
        .to_string()
    }

    fn request(pkg: &str, expected: &[(&str, &[&str])]) -> Request {
        let expected: BTreeMap<String, BTreeSet<String>> = expected
            .iter()
            .map(|(lib, f)| (lib.to_string(), set(f)))
            .collect();
        Request {
            pkg: pkg.into(),
            features: RustdocFeatures::Requested(None),
            key: String::new(),
            asked: expected[&lib_name(pkg)].clone(),
            expected,
        }
    }

    #[test]
    fn a_crate_holds_unless_a_crate_it_reexports_from_built_otherwise() {
        let stdout = [
            unit("types", &["fmp", "kraken"], "/t/libtypes.rmeta"),
            unit("fmp", &[], "/t/doc/fmp.json"),
        ]
        .join("\n");
        let built = built(stdout.as_bytes());
        let fmp = request("fmp", &[("fmp", &[]), ("types", &["fmp"])]);
        assert!(fmp.holds_in(&built, &BTreeSet::new()));
        assert!(!fmp.holds_in(&built, &set(&["types"])));
        let both = request("fmp", &[("fmp", &[]), ("types", &["fmp", "kraken"])]);
        assert!(both.holds_in(&built, &set(&["types"])));
    }

    #[test]
    fn a_doc_unit_built_with_other_features_does_not_hold() {
        let stdout = unit("types", &["fmp"], "/t/doc/types.json");
        let types = request("types", &[("types", &[])]);
        assert!(!types.holds_in(&built(stdout.as_bytes()), &BTreeSet::new()));
    }

    #[test]
    fn a_package_asked_for_under_two_feature_sets_is_left_out() {
        let exactly = |f: &str| RustdocFeatures::Exactly(f.into());
        let crates = [
            ("types".to_string(), exactly("default")),
            ("types".to_string(), exactly("default,extra")),
            ("fmp".to_string(), exactly("")),
            ("fmp".to_string(), exactly("")),
            ("openfigi".to_string(), RustdocFeatures::Requested(None)),
        ];
        let single: Vec<&str> = single_requests(&crates).iter().map(|(p, _)| *p).collect();
        assert_eq!(single, ["fmp", "openfigi"]);
    }
}
