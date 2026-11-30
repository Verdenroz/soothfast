//! `ci coverage`: reports every coverage dimension of each workspace library,
//! and fails a package only on a minimum its configuration sets.

use super::each;
use super::env::CiEnv;
use std::path::Path;

use crate::config::Config;
use crate::invoke::{self, RustdocFeatures, Visibility};
use crate::workspace;

fn command(pkg: &str) -> Vec<String> {
    ["coverage", "report", "-p", pkg, "--check"]
        .map(String::from)
        .to_vec()
}

pub(super) fn configured_at(root: &Path) -> Result<Vec<String>, String> {
    let meta = workspace::metadata(Some(root), true).map_err(|e| e.to_string())?;
    Ok(workspace::lib_crates_in(&meta))
}

fn configured() -> Result<Vec<String>, String> {
    configured_at(&invoke::project_root())
}

/// Entry point for `ci coverage`. Each package's public rustdoc, which its
/// report reads first, is built for all of them together beforehand.
pub fn run(env: &CiEnv, args: &[String]) -> i32 {
    let none = "ci coverage: no workspace member has a library target";
    let packages = match each::named_or("coverage", args, configured) {
        Ok(packages) => packages,
        Err(code) => return code,
    };
    warm(&packages);
    each::run_packages(env, "coverage", &[], none, || Ok(packages), command)
}

/// The rustdoc `coverage report` asks for first: each package's public items
/// under the features its coverage resolves to.
fn warm(packages: &[String]) {
    let Ok(config) = Config::load(&invoke::project_root()) else {
        return;
    };
    let requests: Vec<(String, RustdocFeatures)> = packages
        .iter()
        .filter_map(|pkg| {
            let own = config.resolve_coverage(std::slice::from_ref(pkg)).ok()?;
            Some((pkg.clone(), RustdocFeatures::Requested(own.features)))
        })
        .collect();
    invoke::warm_rustdoc(&requests, None, Visibility::Public);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_package_runs_a_checked_coverage_report() {
        assert_eq!(
            command("core"),
            ["coverage", "report", "-p", "core", "--check"]
        );
    }
}
