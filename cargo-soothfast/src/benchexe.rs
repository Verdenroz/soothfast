//! The bench executable of a build: served from `binstore` when the tree
//! matches an entry, else built by cargo and kept for the next run.
//!
//! A stored executable is run directly, not through `cargo bench`. It gets the
//! working directory cargo gives a bench and the variables `CARGO_MANIFEST_DIR`
//! and `CARGO_PKG_NAME`; other `CARGO_*` variables, `LD_LIBRARY_PATH` and a
//! configured `runner` are not reproduced, so a tree with a runner is never
//! served.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::SystemTime;

use crate::binstore::{self, Request};
use crate::invoke::{self, Build, CommonArgs};
use crate::{rustdoc_inputs, store};

/// What picks one bench binary within a process.
#[derive(Clone, PartialEq, Eq)]
struct Id {
    pkg: String,
    target: String,
    features: Option<String>,
    discover: bool,
    dir: Option<PathBuf>,
    target_dir: Option<PathBuf>,
}

impl Id {
    fn new(
        common: &CommonArgs,
        dir: Option<&Path>,
        target_dir: Option<&Path>,
        build: Build,
    ) -> Option<Id> {
        Some(Id {
            pkg: common.pkg.clone()?,
            target: common.target.as_deref().unwrap_or("soothfast").to_string(),
            features: common.bench_features(dir).ok()?,
            discover: matches!(build, Build::Discover),
            dir: dir.map(Path::to_path_buf),
            target_dir: target_dir.map(Path::to_path_buf),
        })
    }
}

/// A build the store could hold, with the key its tree has before it starts.
struct Plan {
    id: Id,
    key: String,
    store: PathBuf,
    root: PathBuf,
    crate_dirs: Vec<PathBuf>,
    codegen_units: Option<String>,
    toolchain: Option<String>,
    rustc: String,
    cargo_home: String,
    env: Vec<(String, String)>,
}

type Plans = Vec<(Id, Option<Arc<Plan>>)>;

/// The plan for this build, worked out once per process. `None` when the build
/// cannot be keyed or is run by a cargo runner, and so is left to cargo.
fn plan(
    common: &CommonArgs,
    dir: Option<&Path>,
    target_dir: Option<&Path>,
    build: Build,
) -> Option<Arc<Plan>> {
    static PLANS: Mutex<Plans> = Mutex::new(Vec::new());
    let id = Id::new(common, dir, target_dir, build)?;
    let known = PLANS.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some((_, plan)) = known.iter().find(|(i, _)| *i == id) {
        return plan.clone();
    }
    drop(known);
    let plan = Plan::new(common, id.clone(), dir).map(Arc::new);
    PLANS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .push((id, plan.clone()));
    plan
}

impl Plan {
    fn new(common: &CommonArgs, id: Id, dir: Option<&Path>) -> Option<Plan> {
        let root = match dir {
            Some(d) => d.to_path_buf(),
            None => invoke::workspace_root().ok()?,
        };
        let cargo_home = std::env::var("CARGO_HOME")
            .or_else(|_| std::env::var("HOME").map(|h| format!("{h}/.cargo")))
            .ok()?;
        if runner_configured(&root, &cargo_home) {
            return None;
        }
        let toolchain = invoke::bench_toolchain();
        let mut plan = Plan {
            crate_dirs: invoke::crate_dirs(&id.pkg, dir)?,
            codegen_units: common
                .codegen_units_env()
                .filter(|_| !id.discover)
                .map(str::to_string),
            rustc: store::rustc_version(toolchain.as_deref(), &root)?,
            id,
            key: String::new(),
            store: binstore::dir()?,
            toolchain,
            cargo_home,
            env: store::build_env(&binstore::ENV_NAMES),
            root,
        };
        plan.key = plan.key_now()?;
        Some(plan)
    }

    fn key_now(&self) -> Option<String> {
        binstore::key(
            &self.root,
            &self.crate_dirs,
            &Request {
                pkg: &self.id.pkg,
                target: &self.id.target,
                profile: if self.id.discover { "dev" } else { "bench" },
                features: self.id.features.as_deref(),
                codegen_units: self.codegen_units.as_deref(),
                toolchain: self.toolchain.as_deref(),
                rustc: &self.rustc,
                cargo_home: &self.cargo_home,
                env: &self.env,
            },
        )
    }

    /// The stored executable, if its file is there and its inputs hold.
    fn load(&self) -> Option<PathBuf> {
        binstore::load(&self.store, &self.key, &self.root)
    }

    /// What stored executables stand for: a package's bench target built
    /// under one profile.
    fn group(&self) -> String {
        let profile = if self.id.discover { "dev" } else { "bench" };
        format!(
            "{}\u{1}{}\u{1}{}\u{1}{profile}",
            self.id.pkg,
            self.id.target,
            self.id.features.as_deref().unwrap_or(""),
        )
    }

    fn keep(&self, cargo_stdout: &[u8], exe: &Path, started: SystemTime) {
        let inputs = match rustdoc_inputs::collect_build(&self.root, exe, cargo_stdout) {
            Ok(inputs) => inputs,
            Err(why) => return self.not_stored(&format!("dep-info unreadable: {why}")),
        };
        let kept = binstore::store(
            &self.store,
            &self.key,
            self.key_now(),
            &self.root,
            &inputs,
            started,
            exe,
            &self.group(),
        );
        if let Err(skip) = kept
            && let Some(why) = skip.why()
        {
            self.not_stored(why);
        }
    }

    fn not_stored(&self, why: &str) {
        note_once(&self.id.pkg, why);
    }

    /// `exe` run as `cargo bench` would, before any runner argument.
    fn command(&self, exe: &Path) -> Option<Command> {
        let package_dir = self.crate_dirs.first()?;
        let mut cmd = Command::new(exe);
        cmd.current_dir(package_dir)
            .env("CARGO_MANIFEST_DIR", package_dir)
            .env("CARGO_PKG_NAME", &self.id.pkg)
            .arg("--bench");
        Some(cmd)
    }
}

/// Whether cargo would hand the executable to a configured runner. Any mention
/// of one counts, since a runner changes what is measured.
fn runner_configured(root: &Path, cargo_home: &str) -> bool {
    let in_env = std::env::vars_os().any(|(name, _)| {
        name.to_str()
            .is_some_and(|n| n.starts_with("CARGO_TARGET_") && n.ends_with("_RUNNER"))
    });
    let home = Path::new(cargo_home);
    in_env
        || [
            root.join(".cargo/config.toml"),
            root.join(".cargo/config"),
            home.join("config.toml"),
            home.join("config"),
        ]
        .iter()
        .any(|f| std::fs::read_to_string(f).is_ok_and(|text| text.contains("runner")))
}

/// The command that runs this build's bench executable, when the store can
/// supply it. With `fill`, a miss is built and kept first, so one cargo
/// invocation both builds and serves. `None` leaves the run to `cargo bench`.
pub fn run_command(
    common: &CommonArgs,
    dir: Option<&Path>,
    target_dir: Option<&Path>,
    build: Build,
    fill: bool,
) -> Option<Command> {
    let plan = plan(common, dir, target_dir, build)?;
    let exe = match plan.load() {
        Some(exe) => exe,
        None if fill => resolve(Some(&plan), || {
            cargo_build(common, dir, target_dir, build).ok()
        })?,
        None => return None,
    };
    plan.command(&exe)
}

/// Whether the store holds this build's executable.
pub fn is_stored(
    common: &CommonArgs,
    dir: Option<&Path>,
    target_dir: Option<&Path>,
    build: Build,
) -> bool {
    stored(common, dir, target_dir, build).is_some()
}

/// The ids `exe`, `common`'s bench executable when one is built, lists, or
/// why there are none to read.
pub fn listing(common: &CommonArgs, exe: Option<&Path>) -> Result<Vec<String>, String> {
    let pkg = common.pkg.as_deref().unwrap_or("the workspace");
    let exe = exe.ok_or_else(|| format!("{pkg} has no built bench executable to list"))?;
    invoke::listed_ids(exe, common.filter.as_deref()).ok_or_else(|| {
        format!(
            "{pkg}'s bench target lists nothing: `{} --list` failed",
            exe.display()
        )
    })
}

/// Whether the store can hold this build's executable at all.
pub fn storable(common: &CommonArgs, build: Build) -> bool {
    plan(common, None, None, build).is_some()
}

/// `common`'s bench executable a build already left in the target dir, for a
/// build the store cannot hold; nothing is built. With `--features` set,
/// nothing in the target dir tells which features a build had, so none is.
pub fn already_built(common: &CommonArgs) -> Option<PathBuf> {
    if common.bench_features(None).ok()?.is_some() {
        return None;
    }
    let target = common.target.as_deref().unwrap_or("soothfast");
    let meta = crate::workspace::metadata(None, true).ok()?;
    let src = crate::workspace::bench_src_in(&meta, common.pkg.as_deref()?, target)?;
    let root = Path::new(meta["workspace_root"].as_str()?);
    let mut deps = PathBuf::from(meta["target_directory"].as_str()?);
    if let Ok(triple) = std::env::var("CARGO_BUILD_TARGET") {
        deps.push(triple);
    }
    newest_built(
        &deps.join("release").join("deps"),
        target,
        Path::new(&src),
        root,
    )
}

/// The newest executable in `deps` of bench `target` whose dep-info names
/// `src`, the bench's own source file, so another package's bench of the
/// same name is never taken. Dep-info names workspace files relative to
/// `root`, where cargo runs rustc.
fn newest_built(deps: &Path, target: &str, src: &Path, root: &Path) -> Option<PathBuf> {
    let prefix = format!("{}-", target.replace('-', "_"));
    let names_src = |info: &Path| {
        let text = std::fs::read_to_string(info).unwrap_or_default();
        let first = text.lines().next().unwrap_or_default();
        let deps = first.split_whitespace().skip(1);
        deps.into_iter().any(|dep| root.join(dep) == src)
    };
    std::fs::read_dir(deps)
        .ok()?
        .flatten()
        .map(|entry| entry.path())
        .filter(|p| p.extension().is_some_and(|x| x == "d"))
        .filter(|p| {
            (p.file_name().and_then(|n| n.to_str())).is_some_and(|n| n.starts_with(&prefix))
        })
        .filter(|info| names_src(info))
        .map(|info| info.with_extension(""))
        .filter(|exe| exe.is_file())
        .max_by_key(|exe| exe.metadata().and_then(|m| m.modified()).ok())
}

/// This build's executable, if the store holds it; nothing is built.
pub fn stored(
    common: &CommonArgs,
    dir: Option<&Path>,
    target_dir: Option<&Path>,
    build: Build,
) -> Option<PathBuf> {
    plan(common, dir, target_dir, build).and_then(|plan| plan.load())
}

/// What the stored build of this bench executable read, when the store holds
/// it and its list is complete.
pub fn stored_inputs(common: &CommonArgs) -> Option<store::Inputs> {
    let exe = stored(common, None, None, Build::Measure)?;
    store::Inputs::of_entry(&exe).filter(store::Inputs::complete)
}

/// Path of the bench executable, from the store or else from
/// `cargo bench --no-run`, which then fills the store.
pub fn executable(
    common: &CommonArgs,
    dir: Option<&Path>,
    target_dir: Option<&Path>,
    build: Build,
) -> Option<PathBuf> {
    let plan = plan(common, dir, target_dir, build);
    if plan.is_none()
        && let Some(pkg) = common.pkg.as_deref()
    {
        note_once(
            pkg,
            "the build cannot be keyed or a cargo runner is configured",
        );
    }
    let label = format!("bench executable {}", common.pkg.as_deref().unwrap_or(""));
    let failure = std::cell::RefCell::new(String::new());
    let exe = invoke::timed(&label, || {
        resolve(plan.as_deref(), || {
            cargo_build(common, dir, target_dir, build)
                .map_err(|stderr| *failure.borrow_mut() = stderr)
                .ok()
        })
    });
    if exe.is_none() {
        eprintln!("{}", failure.borrow());
    }
    exe
}

/// Build the executables of `commons` that the store lacks in one cargo
/// invocation and keep each, so the per-package lookups after it hit the
/// store. A package whose build cannot be keyed is left to its own build, and
/// so is every package when one call would not build them as they build alone.
pub fn build_together(
    commons: &[CommonArgs],
    dir: Option<&Path>,
    target_dir: Option<&Path>,
) -> std::io::Result<()> {
    let missing: Vec<(CommonArgs, Arc<Plan>)> = commons
        .iter()
        .filter_map(|common| {
            let plan = plan(common, dir, target_dir, Build::Measure)?;
            plan.load().is_none().then(|| (common.clone(), plan))
        })
        .collect();
    if missing.len() < 2 {
        return Ok(());
    }
    let joined: Vec<CommonArgs> = missing.iter().map(|(common, _)| common.clone()).collect();
    let graphs = match joint_graphs(&joined, dir) {
        Ok(Some(graphs)) => graphs,
        Ok(None) => return Ok(()),
        Err(e) => {
            eprintln!("prebuild: not building together: {e}");
            return Ok(());
        }
    };
    let started = SystemTime::now();
    let out = invoke::joint_bench_command(&joined, dir, target_dir)?.output()?;
    if !out.status.success() {
        return Err(std::io::Error::other(format!(
            "cargo bench --no-run exited {}",
            out.status
        )));
    }
    for ((common, plan), graph) in missing.iter().zip(&graphs) {
        let target = common.target.as_deref().unwrap_or("soothfast");
        let package_dir = plan.crate_dirs.first().map(PathBuf::as_path);
        if let Some(exe) = invoke::bench_artifact_in(&out.stdout, target, package_dir) {
            plan.keep(&invoke::messages_within(&out.stdout, graph), &exe, started);
        }
    }
    Ok(())
}

/// What a joint build of `commons` is checked against: each package's
/// dependency graph, for the inputs it keeps. `None`, after saying why, when
/// the packages would not build as they build alone.
fn joint_graphs(
    commons: &[CommonArgs],
    dir: Option<&Path>,
) -> std::io::Result<Option<Vec<BTreeSet<String>>>> {
    let meta = crate::workspace::metadata(dir, false)?;
    let targets: BTreeSet<&str> = commons
        .iter()
        .map(|c| c.target.as_deref().unwrap_or("soothfast"))
        .collect();
    for common in commons {
        let pkg = common.pkg.as_deref().unwrap_or_default();
        let own = common.target.as_deref().unwrap_or("soothfast");
        if let Some(other) = targets
            .iter()
            .find(|t| **t != own && crate::workspace::bench_target_in(&meta, pkg, t))
        {
            eprintln!(
                "prebuild: not building together: {pkg} also has a bench target {other} that the call would build"
            );
            return Ok(None);
        }
    }
    let extra = invoke::unified_features(commons, dir)?;
    for (pkg, dep, features) in &extra {
        eprintln!(
            "prebuild: not building together: {pkg} would compile {dep} with {} that it does not enable alone",
            features.join(", ")
        );
    }
    if !extra.is_empty() {
        return Ok(None);
    }
    let mut graphs = Vec::new();
    for common in commons {
        let pkg = common.pkg.as_deref().unwrap_or_default();
        let manifest = invoke::crate_dirs(pkg, dir)
            .and_then(|dirs| dirs.first().map(|d| d.join("Cargo.toml")))
            .unwrap_or_default();
        let graph = crate::workspace::dependency_closure(&meta, &manifest);
        if graph.is_empty() {
            return Err(std::io::Error::other(format!(
                "no dependency graph for {pkg}"
            )));
        }
        graphs.push(graph);
    }
    Ok(Some(graphs))
}

/// Say once per process why `pkg`'s executable is not kept.
fn note_once(pkg: &str, why: &str) {
    static SAID: Mutex<Vec<String>> = Mutex::new(Vec::new());
    let line = format!("soothfast: {pkg} not stored: {why}");
    let mut said = SAID.lock().unwrap_or_else(PoisonError::into_inner);
    if !said.contains(&line) {
        eprintln!("{line}");
        said.push(line);
    }
}

/// Why `cargo bench --no-run` left no bench executable.
#[derive(Debug, PartialEq)]
pub enum NoBuild {
    /// Cargo exited non-zero; its stderr.
    Failed(String),
    /// Cargo could not be started or named no bench executable.
    Other(String),
}

impl NoBuild {
    fn text(self) -> String {
        match self {
            NoBuild::Failed(text) | NoBuild::Other(text) => text,
        }
    }
}

/// Build the bench executable with `cargo bench --no-run` and keep nothing,
/// so the `cargo bench` that follows finds it fresh.
pub fn build_only(
    common: &CommonArgs,
    dir: Option<&Path>,
    target_dir: Option<&Path>,
    build: Build,
) -> Result<(), NoBuild> {
    let target = common.target.as_deref().unwrap_or("soothfast");
    let mut cmd = no_run_command(common, dir, target_dir, build)
        .map_err(|e| NoBuild::Other(e.to_string()))?;
    let out = cmd.output().map_err(|e| NoBuild::Other(e.to_string()))?;
    built(out, target).map(|_| ())
}

fn cargo_build(
    common: &CommonArgs,
    dir: Option<&Path>,
    target_dir: Option<&Path>,
    build: Build,
) -> Result<Built, String> {
    let target = common.target.as_deref().unwrap_or("soothfast");
    let mut cmd = no_run_command(common, dir, target_dir, build).map_err(|e| e.to_string())?;
    let out = cmd.output().map_err(|e| e.to_string())?;
    built(out, target).map_err(NoBuild::text)
}

/// `cargo bench --no-run` for the bench target, with rustc's diagnostics
/// rendered on stderr and cargo's messages on stdout.
fn no_run_command(
    common: &CommonArgs,
    dir: Option<&Path>,
    target_dir: Option<&Path>,
    build: Build,
) -> std::io::Result<Command> {
    let pkgs: Vec<&str> = common.pkg.as_deref().into_iter().collect();
    let mut cmd = invoke::bench_build_command(common, dir, target_dir, build, &pkgs)?;
    cmd.args(["--no-run", "--message-format=json-render-diagnostics"]);
    cmd.stdout(Stdio::piped());
    cmd.stderr(Stdio::piped());
    Ok(cmd)
}

/// The executable a finished `cargo bench --no-run` names for `target`.
fn built(out: std::process::Output, target: &str) -> Result<Built, NoBuild> {
    if !out.status.success() {
        return Err(NoBuild::Failed(
            String::from_utf8_lossy(&out.stderr).into_owned(),
        ));
    }
    let exe = invoke::bench_artifact(&out.stdout, target)
        .ok_or_else(|| NoBuild::Other("cargo named no bench executable".to_string()))?;
    Ok(Built {
        exe,
        cargo_stdout: out.stdout,
    })
}

/// What a cargo build left: the executable and the messages that name its inputs.
struct Built {
    exe: PathBuf,
    cargo_stdout: Vec<u8>,
}

/// The stored executable when `plan` has one, else what `build` makes, kept
/// for the next run. Cargo is not asked on a hit.
fn resolve(plan: Option<&Plan>, build: impl FnOnce() -> Option<Built>) -> Option<PathBuf> {
    if let Some(exe) = plan.and_then(Plan::load) {
        return Some(exe);
    }
    let started = SystemTime::now();
    let built = build()?;
    if let Some(plan) = plan {
        plan.keep(&built.cargo_stdout, &built.exe, started);
    }
    Some(built.exe)
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use serde_json::json;

    use super::*;
    use crate::store::testing::Repo;

    /// The build step over a bench `b` whose body is `main`, run without the
    /// host's target, flags or wrapper.
    fn build_bench(repo: &Repo, main: &str, bench: &str) -> Result<Built, NoBuild> {
        repo.write(
            "Cargo.toml",
            "[package]\nname = \"m\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n\
             [[bench]]\nname = \"b\"\nharness = false\n",
        );
        repo.write("src/lib.rs", "");
        repo.write("benches/b.rs", main);
        let common = CommonArgs {
            pkg: Some("m".into()),
            target: Some("b".into()),
            ..CommonArgs::default()
        };
        let target = repo.0.join("target");
        let mut cmd =
            no_run_command(&common, Some(&repo.0), Some(&target), Build::Measure).unwrap();
        for var in ["CARGO_BUILD_TARGET", "RUSTFLAGS", "RUSTC_WRAPPER"] {
            cmd.env_remove(var);
        }
        built(cmd.output().unwrap(), bench)
    }

    #[test]
    fn the_build_step_renders_a_failed_build_and_leaves_a_failing_run_to_the_run() {
        let repo = Repo::new("build-step");
        let Err(NoBuild::Failed(stderr)) = build_bench(&repo, "fn main() { nope() }\n", "b") else {
            panic!("a bench that does not compile built");
        };
        assert!(stderr.contains("error[E0425]"), "{stderr}");
        let exits = "fn main() { std::process::exit(3) }\n";
        let other = build_bench(&repo, exits, "other").err();
        assert!(matches!(other, Some(NoBuild::Other(_))), "{other:?}");
        let built = build_bench(&repo, exits, "b").unwrap();
        let status = Command::new(&built.exe).status().unwrap();
        assert_eq!(status.code(), Some(3));
    }

    fn two_packages(repo: &Repo) {
        repo.write(
            "Cargo.toml",
            "[workspace]\nmembers = [\"fq\", \"srv\"]\nresolver = \"2\"\n",
        );
        repo.write(
            "fq/Cargo.toml",
            "[package]\nname = \"fq\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n\
             [features]\ngate = []\n\n[[bench]]\nname = \"soothfast\"\nharness = false\n",
        );
        repo.write("fq/src/lib.rs", "");
        repo.write("fq/benches/soothfast.rs", "fn main() {}\n");
        repo.write(
            "srv/Cargo.toml",
            "[package]\nname = \"srv\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n\
             [dependencies]\nfq = { path = \"../fq\" }\n\n\
             [[bench]]\nname = \"services\"\nharness = false\n",
        );
        repo.write("srv/src/lib.rs", "");
        repo.write("srv/benches/services.rs", "fn main() {}\n");
    }

    fn member(pkg: &str, target: &str, features: Option<&str>) -> CommonArgs {
        CommonArgs {
            pkg: Some(pkg.into()),
            target: Some(target.into()),
            features: features.map(Into::into),
            ..CommonArgs::default()
        }
    }

    #[test]
    fn one_joint_invocation_yields_each_packages_own_executable() {
        let repo = Repo::new("joint");
        two_packages(&repo);
        let commons = [
            member("fq", "soothfast", Some("gate")),
            member("srv", "services", None),
        ];
        let target = repo.0.join("target");
        let mut cmd = invoke::joint_bench_command(&commons, Some(&repo.0), Some(&target)).unwrap();
        for var in ["CARGO_BUILD_TARGET", "RUSTFLAGS", "RUSTC_WRAPPER"] {
            cmd.env_remove(var);
        }
        let args: Vec<_> = cmd
            .get_args()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        assert!(
            args.windows(2).any(|w| w == ["--features", "fq/gate"]),
            "{args:?}"
        );
        let out = cmd.stderr(Stdio::null()).output().unwrap();
        assert!(out.status.success());
        let exes: Vec<_> = commons
            .iter()
            .map(|c| {
                let dir = repo.0.join(c.pkg.as_deref().unwrap());
                invoke::bench_artifact_in(&out.stdout, c.target.as_deref().unwrap(), Some(&dir))
                    .unwrap()
            })
            .collect();
        assert_ne!(exes[0], exes[1]);
        assert!(exes.iter().all(|exe| exe.is_file()));
    }

    fn commons() -> [CommonArgs; 2] {
        [
            member("fq", "soothfast", None),
            member("srv", "services", None),
        ]
    }

    #[test]
    fn packages_that_resolve_alike_unify_no_features() {
        let repo = Repo::new("unify-alike");
        two_packages(&repo);
        let extra = invoke::unified_features(&commons(), Some(&repo.0)).unwrap();
        assert!(extra.is_empty(), "{extra:?}");
    }

    #[test]
    fn a_neighbour_enabling_a_feature_is_named_with_the_package_it_changes() {
        let repo = Repo::new("unify-extra");
        two_packages(&repo);
        repo.write(
            "fq/Cargo.toml",
            "[package]\nname = \"fq\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n\
             [features]\ngate = []\nextra = []\n\n[[bench]]\nname = \"soothfast\"\nharness = false\n",
        );
        repo.write(
            "srv/Cargo.toml",
            "[package]\nname = \"srv\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n\
             [dependencies]\nfq = { path = \"../fq\", features = [\"extra\"] }\n\n\
             [[bench]]\nname = \"services\"\nharness = false\n",
        );
        let extra = invoke::unified_features(&commons(), Some(&repo.0)).unwrap();
        let [(pkg, dep, features)] = extra.as_slice() else {
            panic!("{extra:?}");
        };
        assert_eq!(
            (pkg.as_str(), features.as_slice()),
            ("fq", ["extra".to_string()].as_slice())
        );
        assert!(dep.starts_with("fq v0.1.0"), "{dep}");
    }

    #[test]
    fn a_package_that_does_not_compile_fails_the_joint_call_and_not_its_neighbour_alone() {
        let repo = Repo::new("joint-failure");
        two_packages(&repo);
        repo.write("srv/benches/services.rs", "fn main() { nope() }\n");
        let target = repo.0.join("target");
        let mut joint =
            invoke::joint_bench_command(&commons(), Some(&repo.0), Some(&target)).unwrap();
        joint.stderr(Stdio::null());
        assert!(!joint.output().unwrap().status.success());
        let [fq, _] = commons();
        let mut alone = no_run_command(&fq, Some(&repo.0), Some(&target), Build::Measure).unwrap();
        assert!(alone.output().unwrap().status.success());
    }

    #[test]
    fn a_neighbours_same_named_bench_would_be_built_too_so_the_call_is_refused() {
        let repo = Repo::new("joint-same-name");
        two_packages(&repo);
        repo.write(
            "fq/Cargo.toml",
            "[package]\nname = \"fq\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n\
             [[bench]]\nname = \"soothfast\"\nharness = false\n\n\
             [[bench]]\nname = \"services\"\nharness = false\n",
        );
        repo.write("fq/benches/services.rs", "fn main() {}\n");
        assert!(joint_graphs(&commons(), Some(&repo.0)).unwrap().is_none());
    }

    #[test]
    fn each_package_of_a_joint_build_gets_its_own_graph() {
        let repo = Repo::new("joint-graphs");
        two_packages(&repo);
        let graphs = joint_graphs(&commons(), Some(&repo.0)).unwrap().unwrap();
        assert!(graphs[0].len() < graphs[1].len());
    }

    #[test]
    fn a_feature_naming_a_dependency_cannot_be_qualified_for_a_joint_build() {
        let repo = Repo::new("joint-dep-feature");
        two_packages(&repo);
        let commons = [
            member("fq", "soothfast", Some("serde/std")),
            member("srv", "services", None),
        ];
        let err = invoke::joint_bench_command(&commons, Some(&repo.0), None).err();
        assert!(err.is_some_and(|e| e.to_string().contains("serde/std")));
    }

    #[test]
    fn an_artifact_is_taken_from_the_package_whose_manifest_it_names() {
        let message = |dir: &str, exe: &str| {
            json!({
                "reason": "compiler-artifact",
                "manifest_path": format!("{dir}/Cargo.toml"),
                "target": {"name": "soothfast", "kind": ["bench"]},
                "executable": exe,
            })
            .to_string()
        };
        let stdout = format!(
            "{}\n{}\n",
            message("/w", "/t/root-1"),
            message("/w/b", "/t/b-2")
        );
        let found =
            |dir| invoke::bench_artifact_in(stdout.as_bytes(), "soothfast", Some(Path::new(dir)));
        assert_eq!(found("/w/b"), Some(PathBuf::from("/t/b-2")));
        assert_eq!(found("/w"), Some(PathBuf::from("/t/root-1")));
    }

    #[test]
    fn messages_are_kept_only_for_the_packages_of_a_graph() {
        let line = |id: &str| json!({"reason": "compiler-artifact", "package_id": id}).to_string();
        let stdout = format!(
            "{}\n{}\n{{\"reason\":\"build-finished\"}}\n",
            line("a"),
            line("b")
        );
        let kept = invoke::messages_within(stdout.as_bytes(), &BTreeSet::from(["a".to_string()]));
        let text = String::from_utf8(kept).unwrap();
        assert!(
            text.contains("\"a\"") && !text.contains("\"b\"") && text.contains("build-finished")
        );
    }

    #[test]
    fn a_dependency_closure_follows_dependencies_from_the_named_manifest() {
        let node = |id: &str, deps: &[&str]| json!({"id": id, "dependencies": deps});
        let package = |id: &str, manifest: &str| json!({"id": id, "manifest_path": manifest});
        let meta = json!({
            "packages": [package("root", "/w/Cargo.toml"), package("m", "/w/m/Cargo.toml")],
            "resolve": {"nodes": [node("root", &["dep"]), node("m", &["leaf"]), node("dep", &[]), node("leaf", &[])]},
        });
        let closure = crate::workspace::dependency_closure(&meta, Path::new("/w/m/Cargo.toml"));
        assert_eq!(
            closure,
            BTreeSet::from(["m".to_string(), "leaf".to_string()])
        );
    }

    fn plan(repo: &Repo, store: PathBuf) -> Plan {
        let mut plan = Plan {
            id: Id {
                pkg: "app".into(),
                target: "soothfast".into(),
                features: None,
                discover: false,
                dir: None,
                target_dir: None,
            },
            key: String::new(),
            store,
            root: repo.0.clone(),
            crate_dirs: repo.dirs().to_vec(),
            codegen_units: Some("1".into()),
            toolchain: None,
            rustc: "rustc 1.99.0".into(),
            cargo_home: "/home/x/.cargo".into(),
            env: Vec::new(),
        };
        plan.key = plan.key_now().unwrap();
        plan
    }

    /// What `cargo bench --no-run` leaves for the app package: an executable,
    /// its dep-info and the message naming both.
    fn fake_build(repo: &Repo, bytes: &[u8]) -> Built {
        fake_build_in(repo, "release", bytes)
    }

    fn fake_build_in(repo: &Repo, profile_dir: &str, bytes: &[u8]) -> Built {
        let deps = repo.0.join("target").join(profile_dir).join("deps");
        std::fs::create_dir_all(&deps).unwrap();
        let exe = deps.join("soothfast-1a2b");
        std::fs::write(&exe, bytes).unwrap();
        std::fs::write(
            deps.join("soothfast-1a2b.d"),
            format!("{}: app/src/lib.rs docs/guide.md\n", exe.display()),
        )
        .unwrap();
        let message = json!({
            "reason": "compiler-artifact",
            "package_id": "path+file:///w/app#app@0.1.0",
            "manifest_path": repo.0.join("app/Cargo.toml"),
            "target": {"name": "soothfast", "kind": ["bench"]},
            "filenames": [exe],
            "executable": exe,
        });
        Built {
            exe,
            cargo_stdout: message.to_string().into_bytes(),
        }
    }

    /// The same build when the package also has a build script, whose artifact
    /// names the linked `build-script-build` beside the hashed file.
    fn fake_build_with_script(repo: &Repo, bytes: &[u8]) -> Built {
        let mut built = fake_build(repo, bytes);
        let dir = repo.0.join("target/release/build/app-9f");
        std::fs::create_dir_all(&dir).unwrap();
        let hashed = dir.join("build_script_build-9f");
        std::fs::write(&hashed, "script").unwrap();
        std::fs::write(
            dir.join("build_script_build-9f.d"),
            format!("{}: app/build.rs\n", hashed.display()),
        )
        .unwrap();
        let linked = dir.join("build-script-build");
        let _ = std::fs::remove_file(&linked);
        std::fs::hard_link(&hashed, &linked).unwrap();
        let message = json!({
            "reason": "compiler-artifact",
            "package_id": "path+file:///w/app#app@0.1.0",
            "manifest_path": repo.0.join("app/Cargo.toml"),
            "target": {"name": "build-script-build", "kind": ["custom-build"],
                       "src_path": repo.0.join("app/build.rs")},
            "filenames": [linked],
        });
        built
            .cargo_stdout
            .extend(format!("\n{message}").into_bytes());
        built
    }

    fn resolve_counting(plan: &Plan, repo: &Repo, bytes: &[u8]) -> (PathBuf, u32) {
        let builds = Cell::new(0);
        let exe = resolve(Some(plan), || {
            builds.set(builds.get() + 1);
            Some(fake_build(repo, bytes))
        })
        .unwrap();
        (exe, builds.get())
    }

    #[test]
    fn a_hit_skips_cargo_and_returns_the_same_bytes() {
        let repo = Repo::new("exe-hit");
        repo.write("docs/guide.md", "one\n");
        let store = repo.store_dir();
        let plan = plan(&repo, store.clone());
        let bytes = b"bench bytes".to_vec();

        let (built, builds) = resolve_counting(&plan, &repo, &bytes);
        assert_eq!(builds, 1);
        assert!(!built.starts_with(&store));

        let (hit, builds) = resolve_counting(&plan, &repo, b"never built");
        assert_eq!(builds, 0);
        assert!(hit.starts_with(&store));
        assert_eq!(std::fs::read(hit).unwrap(), bytes);
    }

    #[test]
    fn an_edit_to_a_file_the_build_read_is_a_miss() {
        let repo = Repo::new("exe-read");
        repo.write("docs/guide.md", "one\n");
        let store = repo.store_dir();
        let plan = plan(&repo, store);
        resolve_counting(&plan, &repo, b"one");
        repo.write("docs/guide.md", "two\n");
        let (exe, builds) = resolve_counting(&plan, &repo, b"two");
        assert_eq!(builds, 1);
        assert_eq!(std::fs::read(exe).unwrap(), b"two");
    }

    #[test]
    fn a_docs_only_edit_is_a_hit_and_a_source_edit_is_not() {
        let repo = Repo::new("exe-docs");
        repo.write("docs/guide.md", "one\n");
        let store = repo.store_dir();
        resolve_counting(&plan(&repo, store.clone()), &repo, b"one");

        repo.write("README.md", "edited\n");
        let (_, builds) = resolve_counting(&plan(&repo, store.clone()), &repo, b"x");
        assert_eq!(builds, 0);

        repo.write("app/src/lib.rs", "pub fn app() -> u8 { 0 }\n");
        let (_, builds) = resolve_counting(&plan(&repo, store), &repo, b"y");
        assert_eq!(builds, 1);
    }

    #[test]
    fn a_package_with_a_build_script_is_stored() {
        let repo = Repo::new("exe-script");
        repo.write("app/build.rs", "fn main() {}\n");
        let store = repo.store_dir();
        let plan = plan(&repo, store);
        for expected in [1, 0] {
            let builds = Cell::new(0);
            resolve(Some(&plan), || {
                builds.set(builds.get() + 1);
                Some(fake_build_with_script(&repo, b"one"))
            })
            .unwrap();
            assert_eq!(builds.get(), expected);
        }
        repo.write("app/build.rs", "fn main() { println!(); }\n");
        let (_, builds) = resolve_counting(&self::plan(&repo, plan.store.clone()), &repo, b"y");
        assert_eq!(builds, 1);
    }

    #[test]
    fn a_dev_profile_routes_build_is_stored_apart_from_the_bench_one() {
        let repo = Repo::new("exe-routes");
        let store = repo.store_dir();
        let bench = plan(&repo, store.clone());
        let mut routes = plan(&repo, store);
        routes.id.discover = true;
        routes.codegen_units = None;
        routes.key = routes.key_now().unwrap();
        assert_ne!(routes.key, bench.key);
        assert_ne!(routes.group(), bench.group());
        for expected in [1, 0] {
            let builds = Cell::new(0);
            let exe = resolve(Some(&routes), || {
                builds.set(builds.get() + 1);
                Some(fake_build_in(&repo, "debug", b"routes"))
            })
            .unwrap();
            assert_eq!(builds.get(), expected);
            assert_eq!(std::fs::read(exe).unwrap(), b"routes");
        }
        assert!(routes.load().is_some());
        assert!(bench.load().is_none());
    }

    #[test]
    fn a_scratch_directory_made_during_the_build_does_not_stop_the_store() {
        let repo = Repo::new("exe-scratch");
        let store = repo.store_dir();
        repo.write(".gitignore", "/target\n");
        let mut plan = plan(&repo, store);
        plan.crate_dirs = vec![repo.0.clone()];
        plan.key = plan.key_now().unwrap();
        for expected in [1, 0] {
            let builds = Cell::new(0);
            resolve(Some(&plan), || {
                builds.set(builds.get() + 1);
                repo.write(".soothfast-action/Cargo.toml", "[package]\n");
                repo.write(".soothfast-branch/runs/a.json", "{}");
                Some(fake_build(&repo, b"one"))
            })
            .unwrap();
            assert_eq!(builds.get(), expected);
        }
        assert!(plan.load().is_some());
    }

    #[test]
    fn a_build_without_readable_dep_info_is_not_stored() {
        let repo = Repo::new("exe-nodep");
        let store = repo.store_dir();
        let plan = plan(&repo, store);
        for _ in 0..2 {
            let builds = Cell::new(0);
            resolve(Some(&plan), || {
                builds.set(builds.get() + 1);
                let built = fake_build(&repo, b"one");
                std::fs::remove_file(built.exe.with_extension("d")).unwrap();
                Some(built)
            })
            .unwrap();
            assert_eq!(builds.get(), 1);
        }
    }

    #[test]
    fn the_head_and_a_worktree_build_of_a_group_keep_an_entry_each() {
        let head = Repo::new("exe-head");
        let base = Repo::new("exe-base");
        let store = head.store_dir();
        let (head_plan, base_plan) = (plan(&head, store.clone()), plan(&base, store));
        let (head_exe, _) = resolve_counting(&head_plan, &head, b"head");
        let (base_exe, _) = resolve_counting(&base_plan, &base, b"base");
        assert_eq!(head_plan.group(), base_plan.group());
        for (p, r) in [(&head_plan, &head), (&base_plan, &base)] {
            let (_, builds) = resolve_counting(p, r, b"never built");
            assert_eq!(builds, 0);
        }
        assert!(head_exe.exists() && base_exe.exists());
    }

    #[test]
    fn a_stored_run_gets_the_working_directory_and_package_variables() {
        let repo = Repo::new("exe-env");
        let plan = plan(&repo, repo.store_dir());
        let cmd = plan.command(Path::new("/x/bench")).unwrap();
        assert_eq!(cmd.get_current_dir(), Some(repo.0.join("app").as_path()));
        let envs: Vec<_> = cmd
            .get_envs()
            .map(|(k, v)| (k.to_str().unwrap(), v.and_then(|v| v.to_str())))
            .collect();
        let manifest_dir = repo.0.join("app");
        assert_eq!(
            envs,
            [
                ("CARGO_MANIFEST_DIR", manifest_dir.to_str()),
                ("CARGO_PKG_NAME", Some("app")),
            ]
        );
        let args: Vec<_> = cmd.get_args().collect();
        assert_eq!(args, ["--bench"]);
    }

    #[test]
    fn a_configured_runner_is_noticed() {
        let repo = Repo::new("exe-runner");
        assert!(!runner_configured(&repo.0, "/nowhere"));
        repo.write(
            ".cargo/config.toml",
            "[target.x86_64-unknown-linux-gnu]\nrunner = \"qemu\"\n",
        );
        assert!(runner_configured(&repo.0, "/nowhere"));
    }

    #[test]
    fn an_already_built_bench_is_found_by_its_own_source_never_another_package_s() {
        let dir = crate::test::fixture::TempDir::new("already-built");
        std::fs::create_dir_all(&*dir).unwrap();
        let write = |name: &str, src: &str| {
            let exe = dir.join(name);
            std::fs::write(&exe, b"exe").unwrap();
            std::fs::write(
                exe.with_extension("d"),
                format!("{}: {src}\n", exe.display()),
            )
            .unwrap();
        };
        write("soothfast-aaaa", "core/benches/soothfast.rs Cargo.toml");
        write("soothfast-bbbb", "app/benches/soothfast.rs Cargo.toml");
        let root = Path::new("/w");
        let src = |pkg: &str| PathBuf::from(format!("/w/{pkg}/benches/soothfast.rs"));
        let found = newest_built(&dir, "soothfast", &src("app"), root);
        assert_eq!(found, Some(dir.join("soothfast-bbbb")));
        assert_eq!(newest_built(&dir, "soothfast", &src("web"), root), None);
    }
}
