//! Subprocess plumbing: run the user's soothfast bench binary via `cargo bench`,
//! parse its JSONL, and read/write baseline files.

use std::process::Command;
use std::time::Instant;

mod args;
mod baseline;
mod bench;
mod git;
mod harness;
mod hostenv;
mod root;
mod run;
mod rustdoc;
mod rustdoc_batch;
mod unify;
mod worktree;

pub use args::{CommonArgs, Shard};
pub use baseline::{
    SaveScope, baseline_path, id_pkg, load_baseline, load_baseline_in, save_baseline,
    save_baseline_in, write_baseline_in,
};
pub(crate) use bench::{
    Build, bench_artifact, bench_artifact_in, bench_build_command, bench_toolchain,
    joint_bench_command, messages_within,
};
pub use bench::{
    bench_executable, build_link_map, cargo_messages, listed_ids, prebuild_benches, run_bench,
    run_bench_dir, run_bench_in, run_bench_raw, run_discovery, run_discovery_in,
};
pub use git::{git, git_in};
pub use harness::{HarnessSync, harness_versions, sync_harness_versions, tree_is_clean};
pub(crate) use harness::{harness_predating_setup_exclusion, lock_packages};
#[cfg(test)]
pub use hostenv::Guest;
pub use hostenv::{HostEnv, host_env, list_items};
pub use root::{
    PkgMeta, buildcost_base_target_dir, buildcost_target_dir, pkg_dir, pkg_meta, project_root,
    target_dir, workspace_root, worktree_target_dir,
};
use run::saved_items;
pub use run::{
    AssertionOutcome, ItemMetrics, Reused, Run, collect, pair, run_from_items_value,
    run_to_items_value,
};
pub(crate) use rustdoc::{RUSTDOC_FORMAT_VERSION, crate_dirs};
pub use rustdoc::{
    RustdocFeatures, Visibility, dependency_features, rustdoc_build, rustdoc_holds,
    rustdoc_json_all, rustdoc_json_exactly, rustdoc_json_for, rustdoc_json_in, rustdoc_key_for,
};
pub use rustdoc_batch::warm_rustdoc;
pub(crate) use unify::unified_features;
pub use worktree::{
    forget_missing_worktree, sync_untracked_cargo_config, with_merge_base_worktree,
};

/// Run `f`, printing its wall time to stderr when `SOOTHFAST_TIMINGS` is set.
pub fn timed<T>(label: &str, f: impl FnOnce() -> T) -> T {
    if std::env::var_os("SOOTHFAST_TIMINGS").is_none() {
        return f();
    }
    let start = Instant::now();
    let out = f();
    eprintln!(
        "soothfast-timing: {label} {:.1}s",
        start.elapsed().as_secs_f64()
    );
    out
}

/// `cargo [+toolchain] tree`, uncoloured whatever `CARGO_TERM_COLOR` says, since
/// callers parse its lines and a coloured ` (*)` marker reads as a feature.
pub(crate) fn cargo_tree(toolchain: Option<&str>) -> Command {
    let mut cmd = Command::new("cargo");
    if let Some(tc) = toolchain {
        cmd.arg(format!("+{tc}"));
    }
    cmd.args(["tree", "--color", "never"]);
    cmd
}

#[cfg(test)]
mod cargo_tree_tests {
    #[test]
    fn cargo_tree_output_stays_plain_when_colour_is_forced() {
        let out = super::cargo_tree(None)
            .env("CARGO_TERM_COLOR", "always")
            .args(["-p", "cargo-soothfast", "-e", "normal"])
            .args(["--prefix", "none", "-f", "{lib}|{f}"])
            .current_dir(env!("CARGO_MANIFEST_DIR"))
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let text = String::from_utf8_lossy(&out.stdout);
        assert!(text.contains("(*)"), "expected a repeated package: {text}");
        assert!(!text.contains('\x1b'), "{text}");
    }
}
