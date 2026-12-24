//! Which workspace packages a change can affect.
//!
//! A changed file belongs to the package whose manifest dir holds it. That
//! package and every workspace package that depends on it is selected; a
//! dev-only edge selects the dependent without walking past it. Files that
//! change how everything builds, or that no package owns, select every
//! package.

use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::path::{Path, PathBuf};

use serde_json::Value;

use super::config::TestConfig;
use crate::lanes::inputs::LOCK_FILE;
use crate::lanes::lockfile::LockChange;
use crate::{glob, invoke};

/// Files whose change can alter every package's build.
pub(crate) const GLOBAL_FILES: &[&str] = &[
    "Cargo.toml",
    "Cargo.lock",
    "rust-toolchain",
    "rust-toolchain.toml",
    ".cargo/config",
    ".cargo/config.toml",
];

/// One workspace package, as far as test selection and running need it.
#[derive(Debug, Clone, PartialEq)]
pub struct Package {
    pub name: String,
    /// Manifest dir relative to the workspace root, `/`-separated; empty for
    /// a root package.
    pub dir: String,
    pub manifest_dir: PathBuf,
    /// Names of the packages this one declares a dependency on, any kind.
    pub deps: Vec<String>,
    /// The subset of `deps` declared only as dev-dependencies.
    pub dev_only: Vec<String>,
}

/// The packages selected, and why every one was if all were.
#[derive(Debug, PartialEq)]
pub struct Selection {
    pub names: BTreeSet<String>,
    pub everything_because: Option<String>,
}

/// The workspace's packages, from `cargo metadata`.
pub fn packages(root: &Path) -> io::Result<Vec<Package>> {
    Ok(parse_packages(
        &crate::workspace::metadata(None, true)?,
        root,
    ))
}

pub(crate) fn parse_packages(meta: &Value, root: &Path) -> Vec<Package> {
    meta["packages"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|p| {
            let manifest = PathBuf::from(p["manifest_path"].as_str()?);
            let manifest_dir = manifest.parent()?.to_path_buf();
            let dir = manifest_dir
                .strip_prefix(root)
                .ok()?
                .to_string_lossy()
                .replace('\\', "/");
            let edges: Vec<(&str, bool)> = p["dependencies"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|d| Some((d["name"].as_str()?, d["kind"].as_str() == Some("dev"))))
                .collect();
            let mut deps: Vec<String> = Vec::new();
            for (name, _) in &edges {
                if !deps.iter().any(|d| d == name) {
                    deps.push((*name).to_string());
                }
            }
            let dev_only = deps
                .iter()
                .filter(|d| edges.iter().all(|(n, dev)| n != d || *dev))
                .cloned()
                .collect();
            Some(Package {
                name: p["name"].as_str()?.to_string(),
                dir,
                manifest_dir,
                deps,
                dev_only,
            })
        })
        .collect()
}

fn matches_any(globs: &[String], file: &str) -> bool {
    globs.iter().any(|g| glob::matches(g, file))
}

/// What a change to one file reaches.
#[derive(Debug, PartialEq)]
pub enum Scope<'a> {
    /// Nothing: `ignore` covers it, or its package's allow-list leaves it out.
    Ignored,
    /// The named package and its dependents.
    Package(&'a str),
    /// Every package.
    Workspace,
}

/// What a change to `file` reaches. A declared input wins over everything,
/// then a file the owning package lists in its `files` claim wins over
/// `ignore`, reaching every package when it is build-wide. `ignore` wins over
/// a build-wide file, and a build-wide file or the package's own manifest wins
/// over the owning package's allow-list.
pub fn classify<'a>(pkgs: &'a [Package], cfg: &TestConfig, file: &str) -> Scope<'a> {
    classify_with(pkgs, cfg, file, true)
}

/// [`classify`] without the allow-lists narrowing a package to the files it
/// lists: a lane builds every file of its packages, but a claim still beats
/// `ignore`.
pub fn reach<'a>(pkgs: &'a [Package], cfg: &TestConfig, file: &str) -> Scope<'a> {
    classify_with(pkgs, cfg, file, false)
}

fn classify_with<'a>(pkgs: &'a [Package], cfg: &TestConfig, file: &str, narrow: bool) -> Scope<'a> {
    if matches_any(&cfg.inputs, file) {
        return Scope::Workspace;
    }
    let global = GLOBAL_FILES.contains(&file);
    if matches_any(&cfg.ignore, file) {
        let claimed = (!cfg.packages.is_empty())
            .then(|| owned(pkgs, file))
            .flatten()
            .filter(|(pkg, rel)| claims(cfg, pkg, rel));
        return match claimed {
            Some(_) if global => Scope::Workspace,
            Some((pkg, _)) => Scope::Package(&pkg.name),
            None => Scope::Ignored,
        };
    }
    if global {
        return Scope::Workspace;
    }
    let Some((pkg, rel)) = owned(pkgs, file) else {
        return Scope::Workspace;
    };
    match cfg.packages.get(&pkg.name) {
        Some(list) if narrow && rel != "Cargo.toml" && !matches_any(&list.files, rel) => {
            Scope::Ignored
        }
        _ => Scope::Package(&pkg.name),
    }
}

/// The package that owns `file`, and the path relative to its dir.
fn owned<'a, 'f>(pkgs: &'a [Package], file: &'f str) -> Option<(&'a Package, &'f str)> {
    owner(pkgs, file).map(|pkg| {
        let rel = match pkg.dir.as_str() {
            "" => file,
            dir => &file[dir.len() + 1..],
        };
        (pkg, rel)
    })
}

fn claims(cfg: &TestConfig, pkg: &Package, rel: &str) -> bool {
    cfg.packages
        .get(&pkg.name)
        .is_some_and(|list| matches_any(&list.files, rel))
}

/// Whether `pkg`'s `files` claim lists the workspace `Cargo.lock`, which a
/// build script or test of it reads as a file (`../Cargo.lock` from a nested
/// member), so any change to the lock reaches it.
pub fn claims_lock(cfg: &TestConfig, pkg: &Package) -> bool {
    let depth = pkg.dir.split('/').filter(|s| !s.is_empty()).count();
    let rel = format!("{}{LOCK_FILE}", "../".repeat(depth));
    claims(cfg, pkg, &rel)
}

/// Each `ignore` glob that matches files only of packages whose `files`
/// claim lists them, so it removes nothing: with the packages that claim them.
pub fn shadowed_ignores<'a>(
    pkgs: &[Package],
    cfg: &'a TestConfig,
    files: impl Iterator<Item = &'a str> + Clone,
) -> Vec<(&'a str, BTreeSet<String>)> {
    cfg.ignore
        .iter()
        .filter_map(|glob| {
            let mut claimers = BTreeSet::new();
            for file in files.clone().filter(|f| glob::matches(glob, f)) {
                let (pkg, rel) = owned(pkgs, file)?;
                if matches_any(&cfg.inputs, file) || !claims(cfg, pkg, rel) {
                    return None;
                }
                claimers.insert(pkg.name.clone());
            }
            (!claimers.is_empty()).then_some((glob.as_str(), claimers))
        })
        .collect()
}

/// Select the packages `changed` (root-relative paths) can affect, a
/// changed `Cargo.lock` reaching every package.
#[cfg(test)]
pub fn select(pkgs: &[Package], changed: &BTreeSet<String>, cfg: &TestConfig) -> Selection {
    select_locked(
        pkgs,
        changed,
        cfg,
        &Err("its two sides were not read".into()),
    )
}

/// Like `select`, a changed `Cargo.lock` reaching the packages whose resolved
/// closure, on either side, holds a changed entry, or whose `files` claim
/// lists the lock. Every package is selected
/// when `lock` says why, or a package has no entry on one side.
pub fn select_locked(
    pkgs: &[Package],
    changed: &BTreeSet<String>,
    cfg: &TestConfig,
    lock: &Result<LockChange, String>,
) -> Selection {
    let mut direct = BTreeSet::new();
    for file in changed {
        match classify(pkgs, cfg, file) {
            Scope::Workspace if file == LOCK_FILE && !matches_any(&cfg.inputs, file) => {
                let change = match lock {
                    Ok(change) => change,
                    Err(why) => return everything(pkgs, &format!("{LOCK_FILE}: {why}")),
                };
                for pkg in pkgs {
                    if claims_lock(cfg, pkg) {
                        direct.insert(pkg.name.as_str());
                        continue;
                    }
                    match change.reaches(&pkg.name) {
                        Some(true) => {
                            direct.insert(pkg.name.as_str());
                        }
                        Some(false) => {}
                        None => {
                            let why =
                                format!("{LOCK_FILE} has no entry for {} on one side", pkg.name);
                            return everything(pkgs, &why);
                        }
                    }
                }
            }
            Scope::Workspace => return everything(pkgs, file),
            Scope::Ignored => {}
            Scope::Package(name) => {
                direct.insert(name);
            }
        }
    }
    Selection {
        names: with_dependents(pkgs, direct),
        everything_because: None,
    }
}

/// Every package, with the reason.
pub fn everything(pkgs: &[Package], because: &str) -> Selection {
    Selection {
        names: pkgs.iter().map(|p| p.name.clone()).collect(),
        everything_because: Some(because.to_string()),
    }
}

/// The package with the longest manifest dir holding `file`.
fn owner<'a>(pkgs: &'a [Package], file: &str) -> Option<&'a Package> {
    pkgs.iter()
        .filter(|p| {
            p.dir.is_empty()
                || file
                    .strip_prefix(p.dir.as_str())
                    .is_some_and(|rest| rest.starts_with('/'))
        })
        .max_by_key(|p| p.dir.len())
}

/// A dev-dependent is selected, since its tests link the changed package, but
/// the walk stops there: its library, and so its own dependents, are unchanged.
fn with_dependents(pkgs: &[Package], direct: BTreeSet<&str>) -> BTreeSet<String> {
    let mut dependents: BTreeMap<&str, Vec<(&str, bool)>> = BTreeMap::new();
    for p in pkgs {
        for d in &p.deps {
            let dev = p.dev_only.contains(d);
            dependents
                .entry(d.as_str())
                .or_default()
                .push((&p.name, dev));
        }
    }
    let mut seen: BTreeSet<&str> = direct.clone();
    let mut walked: BTreeSet<&str> = direct.clone();
    let mut queue: Vec<&str> = direct.into_iter().collect();
    while let Some(name) = queue.pop() {
        for &(dep, dev) in dependents.get(name).into_iter().flatten() {
            seen.insert(dep);
            if !dev && walked.insert(dep) {
                queue.push(dep);
            }
        }
    }
    seen.into_iter().map(String::from).collect()
}

/// `name` and every workspace package it depends on, transitively.
pub fn with_dependencies(pkgs: &[Package], name: &str) -> BTreeSet<String> {
    let mut seen: BTreeSet<&str> = BTreeSet::from([name]);
    let mut queue = vec![name];
    while let Some(next) = queue.pop() {
        let deps = pkgs.iter().find(|p| p.name == next).map(|p| &p.deps);
        for dep in deps.into_iter().flatten() {
            if pkgs.iter().any(|p| p.name == *dep) && seen.insert(dep) {
                queue.push(dep);
            }
        }
    }
    seen.into_iter().map(String::from).collect()
}

/// Workspace-relative paths changed since `base`'s merge-base with HEAD,
/// plus uncommitted and untracked ones. The workspace may sit below the git
/// toplevel; `--relative` and `ls-files` both report paths from `root`.
pub fn changed_files(root: &Path, base: &str) -> io::Result<BTreeSet<String>> {
    let range = format!("{base}...HEAD");
    let mut files = BTreeSet::new();
    for args in [
        vec!["diff", "--name-only", "--no-renames", "--relative", &range],
        vec!["diff", "--name-only", "--no-renames", "--relative", "HEAD"],
        vec!["ls-files", "--others", "--exclude-standard"],
    ] {
        let mut full = vec!["-c", "core.quotepath=false"];
        full.extend(args);
        files.extend(invoke::git_in(root, &full)?.lines().map(String::from));
    }
    Ok(files)
}

/// Whether `base` and HEAD share history; an unknown `base` is an error.
pub fn has_merge_base(root: &Path, base: &str) -> io::Result<bool> {
    let commit = format!("{base}^{{commit}}");
    invoke::git_in(root, &["rev-parse", "--verify", "--quiet", &commit])
        .map_err(|_| io::Error::other(format!("unknown ref {base:?}; pass --base REF")))?;
    Ok(invoke::git_in(root, &["merge-base", base, "HEAD"]).is_ok())
}

/// The default branch to diff against: `origin/HEAD`, else the first of
/// `origin/master`, `origin/main`, `master`, `main` that exists.
pub fn default_base(root: &Path) -> io::Result<String> {
    let git = |args: &[&str]| invoke::git_in(root, args);
    if let Ok(head) = git(&["symbolic-ref", "--short", "refs/remotes/origin/HEAD"]) {
        return Ok(head);
    }
    ["origin/master", "origin/main", "master", "main"]
        .into_iter()
        .find(|b| git(&["rev-parse", "--verify", "--quiet", b]).is_ok())
        .map(String::from)
        .ok_or_else(|| io::Error::other("no default branch found; pass --base REF"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lanes::lockfile::Lock;
    use crate::test::fixture::TempRepo;
    use serde_json::json;

    fn pkg(name: &str, dir: &str, deps: &[&str]) -> Package {
        Package {
            name: name.into(),
            dir: dir.into(),
            manifest_dir: PathBuf::from("/ws").join(dir),
            deps: deps.iter().map(|d| d.to_string()).collect(),
            dev_only: Vec::new(),
        }
    }

    fn dev(mut p: Package, deps: &[&str]) -> Package {
        p.deps.extend(deps.iter().map(|d| d.to_string()));
        p.dev_only.extend(deps.iter().map(|d| d.to_string()));
        p
    }

    fn graph() -> Vec<Package> {
        vec![
            pkg("core", "core", &[]),
            pkg("macros", "core/macros", &[]),
            pkg("server", "server", &["core"]),
            pkg("cli", "cli", &["server"]),
            pkg("unrelated", "unrelated", &[]),
        ]
    }

    fn files(list: &[&str]) -> BTreeSet<String> {
        list.iter().map(|f| f.to_string()).collect()
    }

    fn names(sel: &Selection) -> Vec<&str> {
        sel.names.iter().map(String::as_str).collect()
    }

    #[test]
    fn a_change_selects_its_package_and_transitive_dependents() {
        let sel = select(
            &graph(),
            &files(&["core/src/lib.rs"]),
            &TestConfig::default(),
        );
        assert_eq!(names(&sel), ["cli", "core", "server"]);
        assert_eq!(sel.everything_because, None);
    }

    #[test]
    fn a_folder_lock_file_reaches_what_the_lockfile_does() {
        let cfg = TestConfig {
            ignore: vec!["*.md".into(), "docs/**".into()],
            ..TestConfig::default()
        };
        for file in ["soothfast.lock", "soothfast.lock.d/docs/a.b@00000000"] {
            assert_eq!(classify(&graph(), &cfg, file), Scope::Workspace, "{file}");
        }
    }

    #[test]
    fn a_package_with_its_transitive_dependencies() {
        let pkgs = graph();
        let got = |name| {
            with_dependencies(&pkgs, name)
                .into_iter()
                .collect::<Vec<_>>()
        };
        assert_eq!(got("cli"), ["cli", "core", "server"]);
        assert_eq!(got("core"), ["core"]);
    }

    #[test]
    fn the_longest_manifest_dir_owns_a_nested_file() {
        let sel = select(
            &graph(),
            &files(&["core/macros/src/lib.rs"]),
            &TestConfig::default(),
        );
        assert_eq!(names(&sel), ["macros"]);
    }

    #[test]
    fn a_sibling_dir_sharing_a_prefix_does_not_own_the_file() {
        let sel = select(
            &graph(),
            &files(&["server-extras/x.rs"]),
            &TestConfig::default(),
        );
        assert_eq!(
            sel.everything_because.as_deref(),
            Some("server-extras/x.rs")
        );
    }

    #[test]
    fn dev_dependents_count() {
        let pkgs = vec![
            pkg("lib", "lib", &[]),
            pkg("fixtures", "fixtures", &["lib"]),
        ];
        let sel = select(&pkgs, &files(&["lib/a.rs"]), &TestConfig::default());
        assert_eq!(names(&sel), ["fixtures", "lib"]);
    }

    #[test]
    fn the_walk_stops_at_a_dev_dependent() {
        let pkgs = vec![
            pkg("provider", "provider", &["types"]),
            pkg("facade", "facade", &["provider"]),
            dev(pkg("types", "types", &[]), &["facade"]),
            pkg("other", "other", &["types"]),
        ];
        let sel = select(&pkgs, &files(&["provider/a.rs"]), &TestConfig::default());
        assert_eq!(names(&sel), ["facade", "provider", "types"]);
    }

    #[test]
    fn a_dependency_cycle_terminates() {
        let pkgs = vec![pkg("a", "a", &["b"]), pkg("b", "b", &["a"])];
        let sel = select(&pkgs, &files(&["a/x.rs"]), &TestConfig::default());
        assert_eq!(names(&sel), ["a", "b"]);
    }

    #[test]
    fn global_files_select_everything() {
        for f in [
            "Cargo.lock",
            "Cargo.toml",
            "rust-toolchain.toml",
            ".cargo/config.toml",
        ] {
            let sel = select(&graph(), &files(&[f]), &TestConfig::default());
            assert_eq!(sel.names.len(), 5, "{f}");
            assert!(sel.everything_because.unwrap().starts_with(f), "{f}");
        }
    }

    #[test]
    fn a_declared_input_inside_a_package_selects_everything() {
        let cfg = TestConfig {
            inputs: vec!["unrelated/shared/**".into()],
            ..TestConfig::default()
        };
        let sel = select(&graph(), &files(&["unrelated/shared/f.json"]), &cfg);
        assert_eq!(sel.names.len(), 5);
        assert_eq!(
            sel.everything_because.as_deref(),
            Some("unrelated/shared/f.json")
        );
    }

    #[test]
    fn a_declared_input_wins_over_ignore() {
        let cfg = TestConfig {
            ignore: vec!["docs/**".into()],
            inputs: vec!["docs/claims.md".into()],
            ..TestConfig::default()
        };
        let sel = select(&graph(), &files(&["docs/claims.md"]), &cfg);
        assert_eq!(sel.names.len(), 5);
    }

    #[test]
    fn a_package_files_claim_wins_over_ignore() {
        let mut cfg = TestConfig {
            ignore: vec!["**/*.md".into()],
            ..TestConfig::default()
        };
        allow(&mut cfg, "core", &["src/**", "NOTES.md"]);
        let sel = select(&graph(), &files(&["core/NOTES.md"]), &cfg);
        assert_eq!(names(&sel), ["cli", "core", "server"]);
    }

    #[test]
    fn an_ignored_file_no_package_claims_selects_nothing() {
        let mut cfg = TestConfig {
            ignore: vec!["**/*.md".into()],
            ..TestConfig::default()
        };
        allow(&mut cfg, "core", &["src/**"]);
        let sel = select(
            &graph(),
            &files(&["core/NOTES.md", "server/NOTES.md"]),
            &cfg,
        );
        assert!(sel.names.is_empty());
        assert_eq!(sel.everything_because, None);
    }

    #[test]
    fn a_declared_input_wins_over_a_claim_and_ignore() {
        let mut cfg = TestConfig {
            ignore: vec!["**/*.md".into()],
            inputs: vec!["core/NOTES.md".into()],
            ..TestConfig::default()
        };
        allow(&mut cfg, "core", &["NOTES.md"]);
        let sel = select(&graph(), &files(&["core/NOTES.md"]), &cfg);
        assert_eq!(sel.names.len(), 5);
    }

    #[test]
    fn a_file_outside_every_package_selects_everything() {
        let sel = select(&graph(), &files(&["README.md"]), &TestConfig::default());
        assert_eq!(sel.names.len(), 5);
    }

    #[test]
    fn an_ignored_file_selects_nothing() {
        let cfg = TestConfig {
            ignore: vec!["docs/**".into(), "*.md".into()],
            ..TestConfig::default()
        };
        let sel = select(&graph(), &files(&["docs/a.md", "README.md"]), &cfg);
        assert!(sel.names.is_empty());
        assert_eq!(sel.everything_because, None);
    }

    #[test]
    fn ignore_does_not_cover_a_package_file_it_does_not_match() {
        let cfg = TestConfig {
            ignore: vec!["docs/**".into()],
            ..TestConfig::default()
        };
        let sel = select(&graph(), &files(&["docs/a.md", "unrelated/b.rs"]), &cfg);
        assert_eq!(names(&sel), ["unrelated"]);
    }

    #[test]
    fn no_change_selects_nothing() {
        let sel = select(&graph(), &BTreeSet::new(), &TestConfig::default());
        assert!(sel.names.is_empty());
    }

    #[test]
    fn workspace_wide_covers_globals_and_unowned_files_unless_ignored() {
        let cfg = TestConfig {
            ignore: vec!["*.md".into()],
            ..TestConfig::default()
        };
        let pkgs = graph();
        let wide = |f: &str| classify(&pkgs, &cfg, f) == Scope::Workspace;
        assert!(wide(".cargo/config.toml"));
        assert!(wide("Makefile"));
        assert!(!wide("README.md"));
        assert!(!wide("core/src/lib.rs"));
    }

    #[test]
    fn metadata_becomes_packages_with_relative_dirs() {
        let meta = json!({ "packages": [{
            "name": "core",
            "manifest_path": "/ws/core/Cargo.toml",
            "dependencies": [{ "name": "serde" }, { "name": "macros" }]
        }]});
        let pkgs = parse_packages(&meta, Path::new("/ws"));
        assert_eq!(pkgs[0].dir, "core");
        assert_eq!(pkgs[0].deps, ["serde", "macros"]);
    }

    #[test]
    fn a_dependency_is_dev_only_when_no_other_edge_names_it() {
        let meta = json!({ "packages": [{
            "name": "types",
            "manifest_path": "/ws/types/Cargo.toml",
            "dependencies": [
                { "name": "facade", "kind": "dev" },
                { "name": "derive", "kind": "dev" },
                { "name": "derive", "kind": null }
            ]
        }]});
        let pkgs = parse_packages(&meta, Path::new("/ws"));
        assert_eq!(pkgs[0].deps, ["facade", "derive"]);
        assert_eq!(pkgs[0].dev_only, ["facade"]);
    }

    #[test]
    fn changes_are_reported_from_a_workspace_below_the_git_toplevel() {
        let repo = TempRepo::new("sel");
        repo.write("rust/pkg/a.rs", "a");
        repo.write("outside.txt", "o");
        repo.git(&["add", "."]);
        repo.commit();
        repo.write("rust/pkg/a.rs", "b");
        repo.write("rust/pkg/new.rs", "n");
        repo.write("outside.txt", "p");
        let got = changed_files(&repo.root.join("rust"), "HEAD").unwrap();
        assert_eq!(got, files(&["pkg/a.rs", "pkg/new.rs"]));
    }

    #[test]
    fn unrelated_history_has_no_merge_base_and_an_unknown_ref_is_an_error() {
        let repo = TempRepo::new("mb");
        repo.write("a", "a");
        repo.git(&["add", "."]);
        repo.commit();
        let first = repo.git(&["rev-parse", "HEAD"]);
        repo.git(&["checkout", "-q", "--orphan", "other"]);
        repo.write("a", "b");
        repo.git(&["add", "."]);
        repo.commit();
        assert!(has_merge_base(&repo.root, "HEAD").unwrap());
        assert!(!has_merge_base(&repo.root, &first).unwrap());
        assert!(has_merge_base(&repo.root, "nope").is_err());
    }

    fn allow(cfg: &mut TestConfig, name: &str, files: &[&str]) {
        let list = crate::test::config::AllowList {
            header: format!("test.packages.{name}"),
            files: files.iter().map(|f| f.to_string()).collect(),
        };
        cfg.packages.insert(name.into(), list);
    }

    /// A root package `app`, with `core` nested under it and `tool` depending
    /// on it.
    fn rooted() -> Vec<Package> {
        vec![
            pkg("app", "", &["core"]),
            pkg("core", "core", &[]),
            pkg("tool", "tool", &["app"]),
        ]
    }

    /// A lock change between two locks where `core` reads `serde` (or `cc`,
    /// a build dependency) and `tool` reads `clap`.
    fn lock_change(before: &[(&str, &str)], after: &[(&str, &str)]) -> Result<LockChange, String> {
        let crates = "registry+https://github.com/rust-lang/crates.io-index";
        let text = |versions: &[(&str, &str)]| {
            let foreign: String = versions
                .iter()
                .map(|(n, v)| {
                    format!(
                        "[[package]]\nname = \"{n}\"\nversion = \"{v}\"\nsource = \"{crates}\"\n\n"
                    )
                })
                .collect();
            let member = |name: &str, deps: &[&str]| {
                let deps: String = deps.iter().map(|d| format!(" \"{d}\",\n")).collect();
                format!(
                    "[[package]]\nname = \"{name}\"\nversion = \"0.1.0\"\ndependencies = [\n{deps}]\n\n"
                )
            };
            format!(
                "version = 4\n\n{foreign}{}{}{}",
                member("app", &["core"]),
                member("core", &["cc", "serde"]),
                member("tool", &["app", "clap"]),
            )
        };
        let (base, head) = (
            Lock::parse(&text(before)).unwrap(),
            Lock::parse(&text(after)).unwrap(),
        );
        let changed = Lock::changed(&base, &head)?;
        Ok(LockChange {
            base,
            head,
            changed,
        })
    }

    fn versions(
        serde: &'static str,
        cc: &'static str,
        clap: &'static str,
    ) -> [(&'static str, &'static str); 3] {
        [("serde", serde), ("cc", cc), ("clap", clap)]
    }

    #[test]
    fn a_lock_change_selects_the_packages_whose_closure_it_touches() {
        let pkgs = rooted();
        let lock = files(&["Cargo.lock"]);
        let cfg = TestConfig::default();
        let clap = lock_change(
            &versions("1.0.0", "1.0.0", "4.0.0"),
            &versions("1.0.0", "1.0.0", "4.1.0"),
        );
        assert_eq!(names(&select_locked(&pkgs, &lock, &cfg, &clap)), ["tool"]);
        let serde = lock_change(
            &versions("1.0.0", "1.0.0", "4.0.0"),
            &versions("1.0.1", "1.0.0", "4.0.0"),
        );
        let sel = select_locked(&pkgs, &lock, &cfg, &serde);
        assert_eq!(names(&sel), ["app", "core", "tool"]);
        assert_eq!(sel.everything_because, None);
    }

    #[test]
    fn a_build_dependency_only_bump_selects_its_package_and_dependents() {
        let cc = lock_change(
            &versions("1.0.0", "1.0.0", "4.0.0"),
            &versions("1.0.0", "1.1.0", "4.0.0"),
        );
        let sel = select_locked(
            &rooted(),
            &files(&["Cargo.lock"]),
            &TestConfig::default(),
            &cc,
        );
        assert_eq!(names(&sel), ["app", "core", "tool"]);
        assert_eq!(sel.everything_because, None);
    }

    #[test]
    fn a_lock_that_cannot_be_narrowed_selects_everything_and_says_why() {
        let pkgs = vec![
            pkg("app", "", &["core"]),
            pkg("core", "core", &[]),
            pkg("new", "new", &[]),
        ];
        let lock = files(&["Cargo.lock"]);
        let cfg = TestConfig::default();
        let change = lock_change(
            &versions("1.0.0", "1.0.0", "4.0.0"),
            &versions("1.0.0", "1.0.0", "4.1.0"),
        );
        let sel = select_locked(&pkgs, &lock, &cfg, &change);
        assert_eq!(names(&sel), ["app", "core", "new"]);
        assert!(sel.everything_because.unwrap().contains("no entry for new"));
        let sel = select_locked(
            &rooted(),
            &lock,
            &cfg,
            &Err("the head lock does not parse".into()),
        );
        assert!(sel.everything_because.unwrap().contains("does not parse"));
    }

    #[test]
    fn a_package_that_claims_the_lock_is_selected_on_any_lock_change() {
        let mut cfg = TestConfig::default();
        allow(&mut cfg, "core", &["src/**", "../Cargo.lock"]);
        let clap = lock_change(
            &versions("1.0.0", "1.0.0", "4.0.0"),
            &versions("1.0.0", "1.0.0", "4.1.0"),
        );
        let sel = select_locked(&rooted(), &files(&["Cargo.lock"]), &cfg, &clap);
        assert_eq!(names(&sel), ["app", "core", "tool"]);
        assert_eq!(sel.everything_because, None);
        let mut root = TestConfig::default();
        allow(&mut root, "app", &["src/**", "Cargo.lock"]);
        let sel = select_locked(&rooted(), &files(&["Cargo.lock"]), &root, &clap);
        assert_eq!(names(&sel), ["app", "tool"]);
    }

    #[test]
    fn a_declared_lock_input_still_selects_everything() {
        let cfg = TestConfig {
            inputs: vec!["Cargo.lock".into()],
            ..TestConfig::default()
        };
        let clap = lock_change(
            &versions("1.0.0", "1.0.0", "4.0.0"),
            &versions("1.0.0", "1.0.0", "4.1.0"),
        );
        let sel = select_locked(&rooted(), &files(&["Cargo.lock"]), &cfg, &clap);
        assert_eq!(names(&sel), ["app", "core", "tool"]);
        assert_eq!(sel.everything_because.as_deref(), Some("Cargo.lock"));
    }

    #[test]
    fn a_root_allow_list_keeps_unlisted_root_files_from_selecting() {
        let mut cfg = TestConfig::default();
        allow(&mut cfg, "app", &["src/**", "tests/**", "docs/**"]);
        let pkgs = rooted();
        assert_eq!(classify(&pkgs, &cfg, "docker-compose.yml"), Scope::Ignored);
        assert_eq!(
            classify(&pkgs, &cfg, ".github/workflows/ci.yml"),
            Scope::Ignored
        );
        assert_eq!(
            classify(&pkgs, &cfg, "docs/guide.md"),
            Scope::Package("app")
        );
        let sel = select(&pkgs, &files(&["NEW_FILE.md", "monitoring/x.yml"]), &cfg);
        assert!(sel.names.is_empty(), "{:?}", sel.names);
        let sel = select(&pkgs, &files(&["src/lib.rs"]), &cfg);
        assert_eq!(names(&sel), ["app", "tool"]);
    }

    #[test]
    fn a_nested_members_file_is_the_members_whatever_the_root_lists() {
        let mut cfg = TestConfig::default();
        allow(&mut cfg, "app", &["src/**"]);
        let pkgs = rooted();
        assert_eq!(
            classify(&pkgs, &cfg, "core/src/lib.rs"),
            Scope::Package("core")
        );
        assert_eq!(
            classify(&pkgs, &cfg, "core/README.md"),
            Scope::Package("core")
        );
        let sel = select(&pkgs, &files(&["core/src/lib.rs"]), &cfg);
        assert_eq!(names(&sel), ["app", "core", "tool"]);
    }

    #[test]
    fn an_ignore_every_file_of_which_a_package_claims_is_shadowed() {
        let mut cfg = TestConfig {
            ignore: vec!["src/gen/**".into(), "docs/**".into(), "core/x.txt".into()],
            ..TestConfig::default()
        };
        allow(&mut cfg, "app", &["src/**"]);
        let tree = ["src/gen/a.rs", "src/gen/b.rs", "docs/a.md", "src/lib.rs"];
        let shadowed = shadowed_ignores(&rooted(), &cfg, tree.iter().copied());
        assert_eq!(
            shadowed,
            [("src/gen/**", BTreeSet::from(["app".to_string()]))]
        );
        allow(&mut cfg, "app", &["src/**", "docs/**"]);
        let partly = ["src/gen/a.rs", "docs/a.md", "core/x.txt"];
        let shadowed = shadowed_ignores(&rooted(), &cfg, partly.iter().copied());
        assert_eq!(
            shadowed.iter().map(|(g, _)| *g).collect::<Vec<_>>(),
            ["src/gen/**", "docs/**"]
        );
    }

    #[test]
    fn inputs_build_wide_files_and_an_unclaimed_ignore_beat_a_list() {
        let mut cfg = TestConfig {
            inputs: vec!["fixtures/**".into()],
            ignore: vec!["generated/**".into(), "src/generated/**".into()],
            ..TestConfig::default()
        };
        allow(&mut cfg, "app", &["src/**"]);
        let pkgs = rooted();
        assert_eq!(classify(&pkgs, &cfg, "fixtures/a.json"), Scope::Workspace);
        assert_eq!(classify(&pkgs, &cfg, "generated/x.rs"), Scope::Ignored);
        assert_eq!(
            classify(&pkgs, &cfg, "src/generated/x.rs"),
            Scope::Package("app")
        );
        for global in ["Cargo.toml", "Cargo.lock", ".cargo/config.toml"] {
            assert_eq!(classify(&pkgs, &cfg, global), Scope::Workspace, "{global}");
        }
    }

    #[test]
    fn a_claimed_build_wide_file_still_reaches_every_package() {
        let mut cfg = TestConfig {
            ignore: vec!["Cargo.lock".into()],
            ..TestConfig::default()
        };
        assert_eq!(classify(&rooted(), &cfg, "Cargo.lock"), Scope::Ignored);
        allow(&mut cfg, "app", &["Cargo.lock"]);
        assert_eq!(classify(&rooted(), &cfg, "Cargo.lock"), Scope::Workspace);
    }

    #[test]
    fn reach_keeps_a_claim_over_ignore_but_not_the_lists_narrowing() {
        let mut cfg = TestConfig {
            ignore: vec!["**/generated/**".into()],
            ..TestConfig::default()
        };
        allow(&mut cfg, "core", &["src/**"]);
        let pkgs = rooted();
        assert_eq!(classify(&pkgs, &cfg, "core/notes.txt"), Scope::Ignored);
        assert_eq!(reach(&pkgs, &cfg, "core/notes.txt"), Scope::Package("core"));
        assert_eq!(
            reach(&pkgs, &cfg, "core/src/generated/x.rs"),
            Scope::Package("core")
        );
        assert_eq!(reach(&pkgs, &cfg, "src/generated/x.rs"), Scope::Ignored);
    }

    #[test]
    fn a_nested_members_list_is_relative_to_its_own_dir() {
        let mut cfg = TestConfig::default();
        allow(&mut cfg, "core", &["src/**"]);
        let pkgs = rooted();
        assert_eq!(
            classify(&pkgs, &cfg, "core/src/lib.rs"),
            Scope::Package("core")
        );
        assert_eq!(classify(&pkgs, &cfg, "core/notes.txt"), Scope::Ignored);
        assert_eq!(
            classify(&pkgs, &cfg, "core/Cargo.toml"),
            Scope::Package("core")
        );
        assert_eq!(classify(&pkgs, &cfg, "core/sub/Cargo.toml"), Scope::Ignored);
        assert_eq!(classify(&pkgs, &cfg, "src/lib.rs"), Scope::Package("app"));
        assert_eq!(classify(&pkgs, &cfg, "notes.txt"), Scope::Package("app"));
    }
}
