//! Whether building packages in one cargo call resolves each of them as it
//! would resolve alone. Cargo unifies features across the packages of a call,
//! so a package can compile with features only its neighbour enables.

use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::path::Path;
use std::process::Command;

use super::CommonArgs;
use super::bench::{bench_toolchain, joint_selection};

/// Each package's resolved dependency graph: package to the feature sets it
/// appears with, one per host or target node.
type Resolved = BTreeMap<String, BTreeSet<BTreeSet<String>>>;

/// The packages of `commons` whose graph resolves with more features in one
/// call than alone, each with the dependency and the extra features. Empty
/// when one call builds every package as a call of its own would.
pub(crate) fn unified_features(
    commons: &[CommonArgs],
    dir: Option<&Path>,
) -> io::Result<Vec<(String, String, Vec<String>)>> {
    let joint = resolved(commons, dir)?;
    let mut extra = Vec::new();
    for common in commons {
        let pkg = common.pkg.clone().unwrap_or_default();
        let alone = resolved(std::slice::from_ref(common), dir)?;
        let more = alone.iter().find_map(|(dep, sets)| {
            let joint_sets = joint.get(dep).filter(|j| *j != sets)?;
            let known: BTreeSet<&String> = sets.iter().flatten().collect();
            let mut extras: Vec<String> = joint_sets
                .iter()
                .flatten()
                .filter(|f| !known.contains(f))
                .cloned()
                .collect();
            if extras.is_empty() {
                extras = joint_sets.iter().flatten().cloned().collect();
            }
            Some((dep.clone(), extras))
        });
        if let Some((dep, extras)) = more {
            extra.push((pkg, dep, extras));
        }
    }
    Ok(extra)
}

/// `cargo tree` over the packages as a bench build resolves them: normal,
/// build and dev dependencies, with each package's enabled features.
fn resolved(commons: &[CommonArgs], dir: Option<&Path>) -> io::Result<Resolved> {
    let mut cmd = Command::new("cargo");
    if let Some(toolchain) = bench_toolchain() {
        cmd.arg(format!("+{toolchain}"));
    }
    cmd.arg("tree");
    cmd.args(joint_selection(commons, dir)?);
    cmd.args([
        "-e",
        "normal,build,dev",
        "--prefix",
        "none",
        "-f",
        "{p}|{f}",
    ]);
    if let Some(d) = dir {
        cmd.current_dir(d);
    }
    let out = cmd.output()?;
    if !out.status.success() {
        return Err(io::Error::other(format!(
            "cargo tree exited {}",
            out.status
        )));
    }
    Ok(parse(&String::from_utf8_lossy(&out.stdout)))
}

fn parse(tree: &str) -> Resolved {
    let mut resolved = Resolved::new();
    for line in tree.lines() {
        let Some((package, features)) = line.rsplit_once('|') else {
            continue;
        };
        let features = features.trim_end_matches(" (*)");
        let set = features
            .split(',')
            .filter(|f| !f.is_empty())
            .map(String::from)
            .collect();
        resolved.entry(package.to_string()).or_default().insert(set);
    }
    resolved
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_package_keeps_each_feature_set_it_appears_with() {
        let tree = "fq v0.1.0 (/w/fq)|gate\nfq v0.1.0 (/w/fq)|gate (*)\nfq v0.1.0 (/w/fq)|gate,extra\nserde v1.0.0|\n";
        let resolved = parse(tree);
        let set = |names: &[&str]| names.iter().map(|n| n.to_string()).collect::<BTreeSet<_>>();
        assert_eq!(
            resolved["fq v0.1.0 (/w/fq)"],
            BTreeSet::from([set(&["gate"]), set(&["gate", "extra"])])
        );
        assert_eq!(resolved["serde v1.0.0"], BTreeSet::from([set(&[])]));
    }
}
