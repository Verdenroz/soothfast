//! What a lane reads, and the fingerprint of it.
//!
//! A fingerprint errs wide: an input it holds too many of costs a lane that
//! could have been carried, one it lacks carries a pass that no longer
//! stands.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use super::graph::Graph;
use super::lockfile::Lock;
use crate::init::ecosystem::Project;
use crate::runcache::hashed;
use crate::store::is_scratch;
use crate::test::config::TestConfig;
use crate::test::project::{Pins, toolchain_for};
use crate::test::select::{Scope, claims_lock, reach};
use crate::{binstore, glob};

/// The lock file a `rust:` lane reads by its entries.
pub const LOCK_FILE: &str = "Cargo.lock";

/// A set of files a lane reads.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum Reads {
    /// The files that build everything, and those of these packages.
    Closure(BTreeSet<String>),
    /// A project's directory and its watch globs.
    Project { dir: String, watch: Vec<String> },
    /// Every markdown file.
    Markdown,
    /// Everything under a directory.
    Under(String),
    /// These files.
    Files(BTreeSet<String>),
}

/// One unit of work a pull request may skip: its name, what it reads, and
/// the settings of its command.
#[derive(Debug, Clone, PartialEq)]
pub struct Lane {
    pub id: String,
    pub reads: Vec<Reads>,
    salt: Vec<String>,
    /// The digest of the `Cargo.lock` entries a Rust lane's packages reach,
    /// read in place of the whole file.
    lock: Option<String>,
    /// Whether the lane builds a bench binary, which `[test] inputs` do not
    /// feed.
    bench: bool,
}

impl Lane {
    /// A lane that reads everything `parts` do, and `more`.
    pub fn union(id: &str, parts: &[&Lane], more: Vec<Reads>) -> Lane {
        let reads: BTreeSet<Reads> = parts
            .iter()
            .flat_map(|l| l.reads.iter().cloned())
            .chain(more)
            .collect();
        let salt: BTreeSet<String> = parts.iter().flat_map(|l| l.salt.iter().cloned()).collect();
        Lane {
            id: id.into(),
            reads: reads.into_iter().collect(),
            salt: salt.into_iter().collect(),
            lock: None,
            bench: parts.iter().all(|l| l.bench),
        }
    }
}

/// What the lanes of one run share.
pub struct Setup {
    /// Names the soothfast build that runs the lanes.
    pub tool: String,
    /// The current stable channel, which the jobs install by name.
    pub rust_stable: String,
    /// The runner labels as JSON.
    pub runner: String,
    pub shards: u64,
    pub pins: Pins,
}

/// The tree at head, as the lanes read it.
pub struct Inputs<'a> {
    files: &'a BTreeMap<String, String>,
    graph: Option<Graph>,
    test: TestConfig,
    bench_test: TestConfig,
    ci_inputs: Vec<String>,
    salt: Vec<String>,
    rust_stable: String,
    pins: Pins,
    lock: Option<Lock>,
}

impl<'a> Inputs<'a> {
    /// `files` is every file of the tree by blob id. `test` is the `[test]`
    /// table: a lane reads every file of the packages it builds, and a file a
    /// package claims even when `ignore` covers it. Without a tool name no
    /// lane has a fingerprint.
    pub fn new(
        files: &'a BTreeMap<String, String>,
        graph: Option<Graph>,
        test: TestConfig,
        ci_inputs: Vec<String>,
        setup: Setup,
    ) -> Option<Inputs<'a>> {
        if setup.tool.is_empty() {
            return None;
        }
        let env = binstore::ENV_NAMES
            .iter()
            .map(|n| n.to_string())
            .chain(["RUSTFLAGS".into(), "CARGO_ENCODED_RUSTFLAGS".into()])
            .chain(test.env.iter().cloned())
            .map(|n| format!("{n}={}", std::env::var(&n).unwrap_or_default()));
        let pins = Pins {
            runner: Some(setup.runner.clone()),
            ..setup.pins
        };
        let toml = files.get("soothfast.toml").map_or("", String::as_str);
        let salt = [
            format!("toml={toml}"),
            format!("cli={}", env!("CARGO_PKG_VERSION")),
            format!("tool={}", setup.tool),
            format!("runner={}", setup.runner),
            format!("shards={}", setup.shards),
            format!("java={}", pins.java.as_deref().unwrap_or_default()),
            format!("node={}", pins.node.as_deref().unwrap_or_default()),
        ]
        .into_iter()
        .chain(env)
        .collect();
        Some(Inputs {
            files,
            graph,
            bench_test: TestConfig {
                inputs: Vec::new(),
                ..test.clone()
            },
            test,
            ci_inputs,
            salt,
            rust_stable: setup.rust_stable,
            pins,
            lock: None,
        })
    }

    /// Reads the head's `Cargo.lock` as a graph, so a `rust:` lane reads only
    /// the entries its packages reach.
    pub fn with_lock(self, lock: Option<Lock>) -> Inputs<'a> {
        Inputs { lock, ..self }
    }

    /// The lane that builds and runs `package`, or none when the workspace
    /// has no such package or the stable channel is unknown.
    pub fn rust(&self, id: &str, package: &str) -> Option<Lane> {
        let closure = self.graph.as_ref()?.closure(package);
        if closure.is_empty() || self.rust_stable.is_empty() {
            return None;
        }
        let lock = (id.starts_with("rust:") && self.lock_by_entries(&closure))
            .then(|| closure_digest(self.lock.as_ref()?, &closure))
            .flatten();
        let salt = [format!("stable={}", self.rust_stable)]
            .into_iter()
            .chain(lock.iter().map(|d| format!("lock={d}")))
            .collect();
        Some(Lane {
            id: id.into(),
            reads: vec![Reads::Closure(closure)],
            salt,
            lock,
            bench: id.starts_with("rust:"),
        })
    }

    /// The lane that benches a non-Rust project.
    pub fn project(&self, id: &str, project: &Project) -> Option<Lane> {
        let bench = project.bench.as_ref()?;
        let toolchain = toolchain_for(project.ecosystem, &self.pins);
        let settings = [
            ("cmd", bench.cmd.as_str()),
            ("out", &bench.out),
            ("from", &bench.from),
            ("walltime", project.walltime.as_deref().unwrap_or_default()),
            ("prefix", project.prefix.as_deref().unwrap_or_default()),
            ("toolchain", &toolchain),
        ];
        Some(Lane {
            id: id.into(),
            reads: vec![Reads::Project {
                dir: project.dir.clone(),
                watch: project.test.watch.clone(),
            }],
            salt: settings.map(|(k, v)| format!("{k}={v}")).to_vec(),
            lock: None,
            bench: false,
        })
    }

    /// Whether `lane` reads `file`.
    pub fn reads(&self, lane: &Lane, file: &str) -> bool {
        let digested = lane.lock.is_some() && file == LOCK_FILE;
        !is_scratch(Path::new(file))
            && (self.declared(file)
                || (!digested && lane.reads.iter().any(|r| self.read_by(lane, r, file))))
    }

    /// Whether `file` is one a `[ci] inputs` glob names.
    pub fn declared(&self, file: &str) -> bool {
        self.ci_inputs.iter().any(|g| glob::matches(g, file))
    }

    /// Whether a Rust lane may read `Cargo.lock` by its entries: only when
    /// the lock reaches every package as a build-wide file, as test selection
    /// narrows it, not as a declared input or not at all, and no package of
    /// `closure` claims the lock as a file it reads.
    fn lock_by_entries(&self, closure: &BTreeSet<String>) -> bool {
        let pkgs = self.graph.as_ref().map_or(&[][..], Graph::packages);
        !self.test.inputs.iter().any(|g| glob::matches(g, LOCK_FILE))
            && reach(pkgs, &self.test, LOCK_FILE) == Scope::Workspace
            && !pkgs
                .iter()
                .any(|p| closure.contains(&p.name) && claims_lock(&self.test, p))
    }

    /// What a lane whose fingerprint digests its `Cargo.lock` entries adds to
    /// its delta: the digest of the same entries in `base`, when they differ.
    /// `None` when `base` cannot say.
    pub fn lock_delta(&self, lane: &Lane, base: Option<&Lock>) -> Option<String> {
        let Some(head) = &lane.lock else {
            return Some(String::new());
        };
        let names = lane.reads.iter().find_map(|r| match r {
            Reads::Closure(names) => Some(names),
            _ => None,
        })?;
        let base = closure_digest(base?, names)?;
        Some(if base == *head { String::new() } else { base })
    }

    fn read_by(&self, lane: &Lane, reads: &Reads, file: &str) -> bool {
        match reads {
            Reads::Closure(names) => {
                let pkgs = self.graph.as_ref().map_or(&[][..], Graph::packages);
                let test = if lane.bench {
                    &self.bench_test
                } else {
                    &self.test
                };
                match reach(pkgs, test, file) {
                    Scope::Workspace => true,
                    Scope::Package(name) => names.contains(name),
                    Scope::Ignored => false,
                }
            }
            Reads::Project { dir, watch } => {
                dir == "." || under(dir, file) || watch.iter().any(|g| glob::matches(g, file))
            }
            Reads::Markdown => file.ends_with(".md"),
            Reads::Under(dir) => under(dir, file),
            Reads::Files(paths) => paths.contains(file),
        }
    }

    /// The digest of `lane`'s settings and of every file it reads.
    pub fn fingerprint(&self, lane: &Lane) -> String {
        let files = self
            .files
            .iter()
            .filter(|(f, _)| self.reads(lane, f))
            .map(|(f, id)| format!("{f}\u{0}{id}"));
        let parts: Vec<String> = ["lane-fingerprint-v1".to_string(), lane.id.clone()]
            .into_iter()
            .chain(self.salt.iter().cloned())
            .chain(lane.salt.iter().cloned())
            .chain(files)
            .collect();
        hashed(&parts)
    }
}

/// The digest of every entry `names` reach in `lock`, or none when one of
/// them has no entry of its own.
fn closure_digest(lock: &Lock, names: &BTreeSet<String>) -> Option<String> {
    let mut keys = BTreeSet::new();
    for name in names {
        keys.extend(lock.closure(name)?);
    }
    Some(lock.digest(&keys))
}

fn under(dir: &str, file: &str) -> bool {
    file.strip_prefix(dir)
        .is_some_and(|rest| rest.starts_with('/'))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::init::ecosystem::{Bench, Ecosystem, Tests};
    use crate::test::config::AllowList;
    use crate::test::fixture::TempRepo;
    use crate::test::project::Files;
    use serde_json::json;
    use std::path::Path;

    fn graph(root: &Path) -> Graph {
        let pkg = |name: &str, deps: &[&str]| {
            json!({
                "name": name,
                "manifest_path": format!("{}/{name}/Cargo.toml", root.display()),
                "dependencies": deps.iter().map(|d| json!({ "name": d })).collect::<Vec<_>>(),
            })
        };
        let meta = json!({ "packages": [
            pkg("app", &["lib"]),
            pkg("lib", &["fixtures"]),
            pkg("fixtures", &[]),
            pkg("sibling", &["lib"]),
        ]});
        Graph::from_metadata(&meta, root).unwrap()
    }

    fn repo(tag: &str) -> TempRepo {
        let repo = TempRepo::new(tag);
        for f in [
            "app/src/lib.rs",
            "lib/src/lib.rs",
            "fixtures/src/lib.rs",
            "sibling/src/lib.rs",
            "Cargo.lock",
            "soothfast.toml",
            "web/a.js",
            "docs/page.md",
            "assets/x.txt",
        ] {
            repo.write(f, "1");
        }
        repo.git(&["add", "."]);
        repo
    }

    fn setup() -> Setup {
        Setup {
            tool: "t1".into(),
            rust_stable: "1.90".into(),
            runner: "\"ubuntu-latest\"".into(),
            shards: 1,
            pins: Pins::default(),
        }
    }

    fn inputs<'a>(
        files: &'a BTreeMap<String, String>,
        root: &Path,
        test: TestConfig,
    ) -> Inputs<'a> {
        Inputs::new(files, Some(graph(root)), test, Vec::new(), setup()).unwrap()
    }

    fn print(repo: &TempRepo, test: TestConfig, id: &str, package: &str) -> String {
        let files = Files::read(&repo.root).unwrap();
        let inputs = inputs(files.ids(), &repo.root, test);
        inputs.fingerprint(&inputs.rust(id, package).unwrap())
    }

    fn app(repo: &TempRepo) -> String {
        print(repo, TestConfig::default(), "rust:app", "app")
    }

    /// A lock where `fixtures` reads `serde` and only `sibling` reads `clap`.
    fn lock_text(serde: &str, clap: &str) -> String {
        let crates = "registry+https://github.com/rust-lang/crates.io-index";
        let member = |name: &str, deps: &[&str]| {
            let deps: String = deps.iter().map(|d| format!(" \"{d}\",\n")).collect();
            format!(
                "[[package]]\nname = \"{name}\"\nversion = \"0.1.0\"\ndependencies = [\n{deps}]\n\n"
            )
        };
        let foreign = |name: &str, version: &str| {
            format!(
                "[[package]]\nname = \"{name}\"\nversion = \"{version}\"\nsource = \"{crates}\"\n\n"
            )
        };
        [
            "version = 4\n\n".to_string(),
            member("app", &["lib"]),
            foreign("clap", clap),
            member("fixtures", &["serde"]),
            member("lib", &["fixtures"]),
            foreign("serde", serde),
            member("sibling", &["clap", "lib"]),
        ]
        .concat()
    }

    fn locked(repo: &TempRepo, id: &str, package: &str) -> String {
        let files = Files::read(&repo.root).unwrap();
        let text = std::fs::read_to_string(repo.root.join(LOCK_FILE)).unwrap();
        let inputs = inputs(files.ids(), &repo.root, TestConfig::default())
            .with_lock(Some(Lock::parse(&text).unwrap()));
        inputs.fingerprint(&inputs.rust(id, package).unwrap())
    }

    #[test]
    fn a_rust_lane_reads_only_the_lock_entries_its_packages_reach() {
        let repo = repo("lane-fp-lock");
        repo.write(LOCK_FILE, &lock_text("1.0.0", "4.0.0"));
        let (app, sibling) = (
            locked(&repo, "rust:app", "app"),
            locked(&repo, "rust:sibling", "sibling"),
        );
        let docs = locked(&repo, "docs:app", "app");
        repo.write(LOCK_FILE, &lock_text("1.0.0", "4.1.0"));
        assert_eq!(app, locked(&repo, "rust:app", "app"));
        assert_ne!(sibling, locked(&repo, "rust:sibling", "sibling"));
        assert_ne!(docs, locked(&repo, "docs:app", "app"));
        repo.write(LOCK_FILE, &lock_text("1.0.1", "4.1.0"));
        assert_ne!(app, locked(&repo, "rust:app", "app"));
    }

    #[test]
    fn a_declared_or_ignored_lock_is_not_read_by_its_entries() {
        let repo = repo("lane-fp-lock-declared");
        repo.write(LOCK_FILE, &lock_text("1.0.0", "4.0.0"));
        let files = Files::read(&repo.root).unwrap();
        let head = || Some(Lock::parse(&lock_text("1.0.0", "4.0.0")).unwrap());
        let lane = |test: TestConfig| {
            let inputs = inputs(files.ids(), &repo.root, test).with_lock(head());
            let lane = inputs.rust("rust:app", "app").unwrap();
            (lane.lock.is_some(), inputs.reads(&lane, LOCK_FILE))
        };
        assert_eq!(lane(TestConfig::default()), (true, false));
        let declared = TestConfig {
            inputs: vec![LOCK_FILE.into()],
            ..TestConfig::default()
        };
        assert_eq!(lane(declared), (false, true));
        let ignored = TestConfig {
            ignore: vec![LOCK_FILE.into()],
            ..TestConfig::default()
        };
        assert_eq!(lane(ignored), (false, false));
    }

    #[test]
    fn a_lane_whose_package_claims_the_lock_reads_it_whole() {
        let repo = repo("lane-fp-lock-claimed");
        repo.write(LOCK_FILE, &lock_text("1.0.0", "4.0.0"));
        let files = Files::read(&repo.root).unwrap();
        let mut test = TestConfig::default();
        test.packages.insert(
            "fixtures".into(),
            AllowList {
                header: String::new(),
                files: vec!["src/**".into(), "../Cargo.lock".into()],
            },
        );
        let head = Some(Lock::parse(&lock_text("1.0.0", "4.0.0")).unwrap());
        let inputs = inputs(files.ids(), &repo.root, test).with_lock(head);
        let app = inputs.rust("rust:app", "app").unwrap();
        assert!(app.lock.is_none() && inputs.reads(&app, LOCK_FILE));
    }

    #[test]
    fn a_lock_delta_names_the_base_entries_only_when_they_differ() {
        let repo = repo("lane-fp-lock-delta");
        let files = Files::read(&repo.root).unwrap();
        let head = Lock::parse(&lock_text("1.0.0", "4.0.0")).unwrap();
        let inputs = inputs(files.ids(), &repo.root, TestConfig::default()).with_lock(Some(head));
        let app = inputs.rust("rust:app", "app").unwrap();
        let same = Lock::parse(&lock_text("1.0.0", "4.1.0")).unwrap();
        let moved = Lock::parse(&lock_text("0.9.0", "4.0.0")).unwrap();
        assert_eq!(inputs.lock_delta(&app, Some(&same)), Some(String::new()));
        assert!(
            inputs
                .lock_delta(&app, Some(&moved))
                .is_some_and(|d| !d.is_empty())
        );
        assert_eq!(inputs.lock_delta(&app, None), None);
        let docs = inputs.rust("docs:app", "app").unwrap();
        assert_eq!(inputs.lock_delta(&docs, None), Some(String::new()));
    }

    #[test]
    fn a_package_and_everything_it_reaches_move_its_fingerprint() {
        let repo = repo("lane-fp-closure");
        let first = app(&repo);
        assert_eq!(first, app(&repo));
        for file in ["app/src/lib.rs", "lib/src/lib.rs", "fixtures/src/lib.rs"] {
            repo.write(file, "2");
            assert_ne!(first, app(&repo), "{file}");
            repo.write(file, "1");
        }
        assert_eq!(first, app(&repo));
    }

    #[test]
    fn a_sibling_package_leaves_it_alone_and_a_file_no_package_owns_does_not() {
        let repo = repo("lane-fp-sibling");
        let first = app(&repo);
        repo.write("sibling/src/lib.rs", "2");
        assert_eq!(first, app(&repo));
        repo.write("web/a.js", "2");
        assert_ne!(first, app(&repo));
    }

    #[test]
    fn a_build_wide_file_moves_every_rust_lane() {
        let repo = repo("lane-fp-wide");
        let first = app(&repo);
        let sibling = print(&repo, TestConfig::default(), "rust:sibling", "sibling");
        repo.write("Cargo.lock", "2");
        assert_ne!(first, app(&repo));
        let moved = print(&repo, TestConfig::default(), "rust:sibling", "sibling");
        assert_ne!(sibling, moved);
    }

    #[test]
    fn the_test_ignore_list_applies() {
        let repo = repo("lane-fp-ignore");
        let ignoring = || TestConfig {
            ignore: vec!["assets/**".into()],
            ..TestConfig::default()
        };
        let before = print(&repo, ignoring(), "rust:app", "app");
        let unignored = app(&repo);
        repo.write("assets/x.txt", "2");
        assert_eq!(before, print(&repo, ignoring(), "rust:app", "app"));
        assert_ne!(unignored, app(&repo));
    }

    #[test]
    fn a_claimed_ignored_file_moves_the_lane_of_its_package() {
        let repo = repo("lane-fp-claim");
        let ignoring = || {
            let mut test = TestConfig {
                ignore: vec!["**/*.txt".into()],
                ..TestConfig::default()
            };
            test.packages.insert(
                "lib".into(),
                AllowList {
                    header: String::new(),
                    files: vec!["data.txt".into()],
                },
            );
            test
        };
        let before = print(&repo, ignoring(), "rust:app", "app");
        repo.write("lib/data.txt", "x");
        assert_ne!(before, print(&repo, ignoring(), "rust:app", "app"));
        let before = print(&repo, ignoring(), "rust:app", "app");
        repo.write("lib/other.txt", "x");
        assert_eq!(before, print(&repo, ignoring(), "rust:app", "app"));
    }

    #[test]
    fn a_package_allow_list_does_not_narrow_a_lane() {
        let repo = repo("lane-fp-allow");
        let narrow = || {
            let mut test = TestConfig::default();
            test.packages.insert(
                "lib".into(),
                AllowList {
                    header: String::new(),
                    files: vec!["src/**".into()],
                },
            );
            test
        };
        let before = print(&repo, narrow(), "rust:app", "app");
        repo.write("lib/data.json", "x");
        assert_ne!(before, print(&repo, narrow(), "rust:app", "app"));
    }

    #[test]
    fn each_shared_setting_moves_the_fingerprint() {
        let repo = repo("lane-fp-salt");
        let files = Files::read(&repo.root).unwrap();
        let print = |edit: &dyn Fn(&mut Setup, &mut Vec<String>)| {
            let mut setup = setup();
            let mut ci_inputs = Vec::new();
            edit(&mut setup, &mut ci_inputs);
            let test = TestConfig::default();
            let all = Inputs::new(files.ids(), Some(graph(&repo.root)), test, ci_inputs, setup);
            let inputs = all.unwrap();
            inputs.fingerprint(&inputs.rust("rust:app", "app").unwrap())
        };
        let first = print(&|_, _| {});
        assert_eq!(first, print(&|_, _| {}));
        assert_ne!(first, print(&|s, _| s.tool = "t2".into()));
        assert_ne!(first, print(&|s, _| s.rust_stable = "1.91".into()));
        assert_ne!(first, print(&|s, _| s.runner = "\"macos-latest\"".into()));
        assert_ne!(first, print(&|s, _| s.shards = 2));
        assert_ne!(first, print(&|s, _| s.pins.java = Some("17".into())));
        assert_ne!(first, print(&|s, _| s.pins.node = Some("22".into())));
        assert_ne!(first, print(&|_, c| c.push("sibling/**".into())));
    }

    #[test]
    fn the_root_soothfast_toml_moves_every_lane() {
        let repo = repo("lane-fp-toml");
        let first = app(&repo);
        repo.write("soothfast.toml", "[gate]\n");
        assert_ne!(first, app(&repo));
    }

    #[test]
    fn a_ci_input_glob_is_read_by_every_lane() {
        let repo = repo("lane-fp-ci-inputs");
        let files = Files::read(&repo.root).unwrap();
        let graph = Some(graph(&repo.root));
        let globs = vec!["web/**".into()];
        let all = Inputs::new(files.ids(), graph, TestConfig::default(), globs, setup());
        let inputs = all.unwrap();
        let lane = inputs.rust("rust:app", "app").unwrap();
        assert!(inputs.reads(&lane, "web/a.js"));
        assert!(!inputs.reads(&lane, "sibling/src/lib.rs"));
    }

    #[test]
    fn a_lane_without_a_tool_a_workspace_or_a_stable_channel_has_no_fingerprint() {
        let repo = repo("lane-fp-none");
        let files = Files::read(&repo.root).unwrap();
        let test = TestConfig::default;
        let mut untooled = setup();
        untooled.tool = String::new();
        assert!(Inputs::new(files.ids(), None, test(), vec![], untooled).is_none());
        let blind = Inputs::new(files.ids(), None, test(), vec![], setup()).unwrap();
        assert!(blind.rust("rust:app", "app").is_none());
        let mut unstable = setup();
        unstable.rust_stable = String::new();
        let graph = Some(graph(&repo.root));
        let inputs = Inputs::new(files.ids(), graph, test(), vec![], unstable).unwrap();
        assert!(inputs.rust("rust:app", "app").is_none());
        let inputs = inputs_of(&files, &repo);
        assert!(inputs.rust("rust:ghost", "ghost").is_none());
    }

    fn inputs_of<'a>(files: &'a Files, repo: &TempRepo) -> Inputs<'a> {
        inputs(files.ids(), &repo.root, TestConfig::default())
    }

    fn web() -> Project {
        Project {
            ecosystem: Ecosystem::Node,
            dir: "web".into(),
            bench: Some(Bench {
                cmd: "npm run bench".into(),
                out: "out.json".into(),
                from: "vitest".into(),
            }),
            walltime: None,
            prefix: None,
            test: Tests {
                watch: vec!["assets/**".into()],
                ..Tests::default()
            },
        }
    }

    #[test]
    fn a_project_lane_reads_its_directory_its_watch_globs_and_its_command() {
        let repo = repo("lane-fp-project");
        let print = |project: &Project| {
            let files = Files::read(&repo.root).unwrap();
            let inputs = inputs_of(&files, &repo);
            inputs.fingerprint(&inputs.project("import:node", project).unwrap())
        };
        let first = print(&web());
        repo.write("app/src/lib.rs", "2");
        assert_eq!(first, print(&web()));
        repo.write("web/a.js", "2");
        let moved = print(&web());
        assert_ne!(first, moved);
        repo.write("assets/x.txt", "2");
        assert_ne!(moved, print(&web()));
        let mut other = web();
        other.bench.as_mut().unwrap().cmd = "npm run other".into();
        assert_ne!(print(&web()), print(&other));
        other.bench = None;
        let files = Files::read(&repo.root).unwrap();
        assert!(
            inputs_of(&files, &repo)
                .project("import:node", &other)
                .is_none()
        );
    }

    #[test]
    fn the_docs_lane_reads_what_its_parts_do_and_every_markdown_file() {
        let repo = repo("lane-fp-docs");
        let files = Files::read(&repo.root).unwrap();
        let test = TestConfig {
            ignore: vec!["book/**".into()],
            ..TestConfig::default()
        };
        let inputs = inputs(files.ids(), &repo.root, test);
        let rust = inputs.rust("rust:sibling", "sibling").unwrap();
        let project = inputs.project("import:node", &web()).unwrap();
        let docs = Lane::union("docs", &[&rust, &project], vec![Reads::Markdown]);
        assert!(inputs.reads(&docs, "docs/page.md"));
        assert!(inputs.reads(&docs, "web/a.js"));
        assert!(inputs.reads(&docs, "sibling/src/lib.rs"));
        assert!(!inputs.reads(&docs, "app/src/lib.rs"));
        let site = Lane::union("check:site", &[&docs], vec![Reads::Under("book".into())]);
        assert!(inputs.reads(&site, "book/intro.txt"));
        assert!(!inputs.reads(&docs, "book/intro.txt"));
    }

    #[test]
    fn an_ignored_markdown_file_moves_the_docs_lane_and_no_rust_lane() {
        let repo = repo("lane-fp-ignored-md");
        let files = Files::read(&repo.root).unwrap();
        let test = TestConfig {
            ignore: vec!["docs/**".into()],
            ..TestConfig::default()
        };
        let inputs = inputs(files.ids(), &repo.root, test);
        let rust = inputs.rust("rust:app", "app").unwrap();
        let docs = Lane::union("docs", &[&rust], vec![Reads::Markdown]);
        assert!(!inputs.reads(&rust, "docs/page.md"));
        assert!(inputs.reads(&docs, "docs/page.md"));
    }

    #[test]
    fn a_bind_accepted_into_the_folder_moves_a_rust_lane() {
        let repo = repo("lane-fp-lock-folder");
        let before = app(&repo);
        repo.write("soothfast.lock.d/docs/app.run@00000000", "2 00ff\n");
        repo.git(&["add", "."]);
        assert_ne!(before, app(&repo));
    }

    #[test]
    fn the_scratch_paths_of_a_job_are_not_inputs() {
        let repo = repo("lane-fp-scratch");
        let first = app(&repo);
        repo.write(".soothfast-action/action.yml", "1");
        repo.write(".soothfast/lanes/x", "1");
        assert_eq!(first, app(&repo));
        repo.write(".soothfast/lanes/x", "2");
        assert_eq!(first, app(&repo));
        let files = Files::read(&repo.root).unwrap();
        let inputs = inputs_of(&files, &repo);
        let lane = inputs.rust("rust:app", "app").unwrap();
        assert!(!inputs.reads(&lane, ".soothfast-action/action.yml"));
        assert!(!inputs.reads(&lane, ".soothfast/lanes/x"));
    }

    #[test]
    fn a_deleted_file_is_still_read_by_the_lane_that_read_it() {
        let repo = repo("lane-fp-gone");
        let files = Files::read(&repo.root).unwrap();
        let inputs = inputs_of(&files, &repo);
        let lane = inputs.rust("rust:app", "app").unwrap();
        assert!(inputs.reads(&lane, "lib/src/removed.rs"));
        assert!(!inputs.reads(&lane, "sibling/src/removed.rs"));
    }
}
