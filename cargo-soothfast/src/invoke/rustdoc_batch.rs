//! Documenting several workspace crates in one `cargo doc`.
//!
//! One `cargo rustdoc` per crate resolves features for that crate alone, so a
//! dependency they share is re-checked under each crate's feature set before
//! anything is documented. One invocation resolves them once and lets cargo
//! document the crates in parallel. Each crate is asked for the exact features
//! another package's build enables in it, which a joint resolution reproduces
//! whichever crates are in the batch.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::SystemTime;

use serde_json::Value;

use super::rustdoc::{
    Features, crate_dirs, doc_json, run_teeing_stderr, rustdoc_store_key, rustdoc_toolchain,
};
use super::{RustdocFeatures, Visibility, cargo_messages, target_dir, timed, workspace_root};
use crate::{rustdoc_inputs, rustdocstore};

/// Put the private-items rustdoc JSON of each `Exactly` request the store
/// lacks into the store, built together, for [`super::rustdoc_json_for`] to
/// find. Other requests are left to that per-crate call, as is a crate that
/// fails or whose inputs cannot be read.
pub fn warm_rustdoc(crates: &[(String, RustdocFeatures)], dir: Option<&Path>) {
    let Ok(root) = dir.map_or_else(workspace_root, |d| Ok(d.to_path_buf())) else {
        return;
    };
    let toolchain = rustdoc_toolchain();
    let key_of = |pkg: &str, features: &str| {
        let keyed = Features::Exactly(features).key();
        rustdoc_store_key(
            pkg,
            dir,
            &root,
            keyed.as_deref(),
            Visibility::Private,
            &toolchain,
        )
    };
    let missing: Vec<(&str, &str, String)> = single_requests(crates)
        .into_iter()
        .filter_map(|(pkg, features)| {
            let key = key_of(pkg, features)?;
            (!rustdocstore::holds(&key, &root)).then_some((pkg, features, key))
        })
        .collect();
    if missing.len() < 2 {
        return;
    }
    let run = |batch: &[&(&str, &str, String)], tracked: bool| {
        let names: Vec<&str> = batch.iter().map(|(pkg, ..)| *pkg).collect();
        let features = joint_features(batch.iter().map(|(pkg, f, _)| (*pkg, *f)));
        let cmd = doc_command(&toolchain, &names, &features, dir, tracked);
        timed(&format!("cargo doc {} crates", names.len()), || {
            run_teeing_stderr(cmd)
        })
    };
    let started = SystemTime::now();
    let Ok(tracked) = run(&missing.iter().collect::<Vec<_>>(), true) else {
        return;
    };
    let Ok(target) = target_dir(dir) else { return };
    if !tracked.status.success() {
        return;
    }
    let found: Vec<(&(&str, &str, String), PathBuf)> = missing
        .iter()
        .filter_map(|m| Some((m, own_dep_info(&target, m.0, started)?)))
        .collect();
    if found.is_empty() {
        return;
    }
    // With `--emit=dep-info` rustdoc writes nothing else, so the JSON comes
    // from a second run without it.
    let Ok(plain) = run(&found.iter().map(|(m, _)| *m).collect::<Vec<_>>(), false) else {
        return;
    };
    let documented = documented(&plain.stdout);
    let messages: Vec<(Value, &[u8])> = tracked
        .stdout
        .split(|&b| b == b'\n')
        .filter_map(|line| Some((serde_json::from_slice(line).ok()?, line)))
        .collect();
    for ((pkg, features, key), dep_info) in found {
        let json = doc_json(&target, pkg);
        let lib = pkg.replace('-', "_");
        if documented.get(&lib) != Some(&feature_set(features)) || !written_since(&json, started) {
            continue;
        }
        let Some(dirs) = crate_dirs(pkg, dir) else {
            continue;
        };
        let inputs = rustdoc_inputs::collect(&root, &dep_info, &messages_within(&messages, &dirs));
        rustdocstore::store(key, key_of(pkg, features), &root, &inputs, started, &json);
    }
}

/// The `Exactly` requests whose package is asked for under that one set only.
/// A package asked for twice can be documented once, under neither set.
fn single_requests(crates: &[(String, RustdocFeatures)]) -> Vec<(&str, &str)> {
    let mut sets: BTreeMap<&str, BTreeSet<&RustdocFeatures>> = BTreeMap::new();
    for (pkg, features) in crates {
        sets.entry(pkg).or_default().insert(features);
    }
    sets.into_iter()
        .filter_map(|(pkg, s)| match Vec::from_iter(s).as_slice() {
            [RustdocFeatures::Exactly(f)] => Some((pkg, f.as_str())),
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
fn joint_features<'a>(crates: impl Iterator<Item = (&'a str, &'a str)>) -> String {
    crates
        .flat_map(|(pkg, features)| {
            feature_set(features)
                .into_iter()
                .map(move |f| format!("{pkg}/{f}"))
        })
        .collect::<Vec<_>>()
        .join(",")
}

fn doc_command(
    toolchain: &str,
    pkgs: &[&str],
    features: &str,
    dir: Option<&Path>,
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
    cmd.arg("--document-private-items");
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

/// The features each lib crate's documented unit was built with, by lib
/// crate name, from a run's artifact messages.
fn documented(stdout: &[u8]) -> BTreeMap<String, BTreeSet<String>> {
    cargo_messages(stdout)
        .filter(|m| m["reason"] == "compiler-artifact" && is_doc_unit(m))
        .filter_map(|m| {
            let lib = m["target"]["name"].as_str()?.replace('-', "_");
            let features = m["features"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|f| f.as_str().map(String::from))
                .collect();
            Some((lib, features))
        })
        .collect()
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

    #[test]
    fn each_crate_names_its_own_features() {
        let joint =
            joint_features([("types", "default,fmp"), ("fmp", ""), ("core", "crypto")].into_iter());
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

    #[test]
    fn only_documented_units_count_with_their_features() {
        let stdout = [
            r#"{"reason":"compiler-artifact","target":{"name":"fq-types"},"features":["fmp"],"filenames":["/t/doc/fq_types.json"]}"#,
            r#"{"reason":"compiler-artifact","target":{"name":"fq-core"},"features":[],"filenames":["/t/libfq_core.rmeta"]}"#,
        ]
        .join("\n");
        let fmp = BTreeSet::from(["fmp".to_string()]);
        assert_eq!(
            documented(stdout.as_bytes()),
            BTreeMap::from([("fq_types".to_string(), fmp)])
        );
    }

    #[test]
    fn only_a_package_asked_for_under_one_exact_set_is_batched() {
        let exactly = |f: &str| RustdocFeatures::Exactly(f.into());
        let crates = [
            ("types".to_string(), exactly("default")),
            ("types".to_string(), exactly("default,extra")),
            ("fmp".to_string(), exactly("")),
            ("fmp".to_string(), exactly("")),
            ("openfigi".to_string(), RustdocFeatures::Requested(None)),
        ];
        assert_eq!(single_requests(&crates), [("fmp", "")]);
    }
}
