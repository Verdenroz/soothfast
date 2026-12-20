//! `cargo soothfast plan`: what the reusable workflow runs for this repo,
//! read from `soothfast.toml` and the cargo workspace at the root.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use crate::ci::checks::{self, Check};
use crate::ci::env::{CiEnv, Flags};
use crate::config::Config;
use crate::init::ci::{CLASSES, Ci, Pool};
use crate::init::ecosystem::{Project, Suite, slug};
use crate::init::{self, RustPlan};
use crate::landing::{self, PullRequest};
use crate::lanes::graph::Graph;
use crate::test::project::{
    Pins, TEST_ALL_LABEL, Verdict, changed_since, covered, suites_for, target_for, toolchain_for,
    touches, write_result,
};
use crate::{docs, invoke};

mod carry;
mod own;
use carry::{Carried, Recorded, Stamps};

/// What the command line asked for beyond `--github`.
#[derive(Default)]
struct Args {
    github: bool,
    base: Option<String>,
    labels: Vec<String>,
    results: Option<PathBuf>,
    pins: Pins,
    /// Legs the Rust gate is split into.
    shards: u64,
    /// Run only the first shard, which records every item for the others.
    first_shard_only: bool,
    pr: PullRequest,
    trigger: Trigger,
    /// The revision of the soothfast checkout the jobs run.
    rev: String,
    /// An identifier of the stable channel the jobs install.
    rust_stable: String,
    /// Where to write the fingerprints of the lanes a run may record.
    lanes: Option<PathBuf>,
    /// Where to write the baselines of the gates a run carries for the docs job.
    baselines: Option<PathBuf>,
}

/// The event that started the run.
#[derive(Default, Clone)]
struct Trigger {
    /// `github.event_name`.
    event: Option<String>,
    /// Whether the ref is the repository's default branch.
    default_branch: bool,
    /// Whether a pull request's head is in the repository it targets.
    own_repo: bool,
}

impl Trigger {
    /// Whether this is a pull request from outside the repository, whose
    /// checkout is not trusted to say where its jobs run.
    fn is_fork_pr(&self) -> bool {
        self.event.as_deref() == Some("pull_request") && !self.own_repo
    }

    /// The labels a job on `pool` tries: none for an event the pool leaves
    /// out, a fork pull request or a push off the default branch; `trusted`
    /// for a default-branch push; else `labels`.
    fn want(&self, ci: &Ci, pool: &Pool) -> Option<Vec<String>> {
        let event = self.event.as_deref()?;
        if !ci.pool_event(pool, event) {
            return None;
        }
        match event {
            "pull_request" if !self.own_repo => None,
            "push" if !self.default_branch => None,
            "push" => Some(pool.trusted.as_ref().unwrap_or(&pool.labels).clone()),
            _ => Some(pool.labels.clone()),
        }
    }
}

fn parse_args(args: &[String]) -> Result<Args, String> {
    let mut out = Args {
        shards: 1,
        ..Args::default()
    };
    let mut it = args.iter();
    while let Some(a) = it.next() {
        if a == "--github" {
            out.github = true;
            continue;
        }
        if a == "--first-shard-only" {
            out.first_shard_only = true;
            continue;
        }
        let value = it
            .next()
            .ok_or_else(|| format!("{a} needs a value"))?
            .clone();
        match a.as_str() {
            "--base" => out.base = Some(value),
            "--labels" => {
                out.labels = value
                    .split(',')
                    .filter(|l| !l.is_empty())
                    .map(String::from)
                    .collect()
            }
            "--results" => out.results = Some(PathBuf::from(value)),
            "--lanes" => out.lanes = Some(PathBuf::from(value)),
            "--baselines" => out.baselines = Some(PathBuf::from(value)),
            "--soothfast-rev" => out.rev = value,
            "--rust-stable" => out.rust_stable = value,
            "--shard" => match value.parse() {
                Ok(n) if n >= 1 => out.shards = n,
                _ => {
                    return Err(format!(
                        "--shard wants a count of at least 1, got {value:?}"
                    ));
                }
            },
            "--pr-author" => out.pr.author = given(value),
            "--head-ref" => out.pr.head_ref = given(value),
            "--head-repo" => out.pr.head_repo = given(value),
            "--repo" => out.pr.repo = given(value),
            "--verified-commits" => out.pr.verified_commits = value == "true",
            "--event" => out.trigger.event = given(value),
            "--default-branch" => out.trigger.default_branch = value == "true",
            "--java" => out.pins.java = Some(value),
            "--node" => out.pins.node = Some(value),
            other => return Err(format!("unknown plan arg {other:?}")),
        }
    }
    Ok(out)
}

/// A flag's value, or none for the empty string a workflow passes when it
/// has nothing to say.
fn given(value: String) -> Option<String> {
    Some(value).filter(|v| !v.is_empty())
}

pub fn run(args: &[String]) -> i32 {
    let args = match parse_args(args) {
        Ok(args) => args,
        Err(e) => return err(&e),
    };
    let root = invoke::project_root();
    let mut plan = match build(
        &root,
        args.base.as_deref(),
        args.labels,
        args.pins,
        args.shards,
        args.first_shard_only,
        &args.pr,
        &args.trigger,
        CiEnv::from_process(&Flags::default()).bot_regenerates(),
    ) {
        Ok(plan) => plan,
        Err(e) => return err(&e),
    };
    let stamps = Stamps {
        rev: args.rev,
        rust_stable: args.rust_stable,
        base: args.base.clone(),
    };
    plan.settle_lanes(&root, &stamps);
    if let Some(dir) = &args.lanes
        && let Err(e) = plan.write_lanes(dir)
    {
        return err(&e);
    }
    if let Some(dir) = &args.results
        && let Err(e) = plan.write_settled(dir)
    {
        return err(&e);
    }
    if let Some(dir) = &args.baselines
        && let Err(e) = plan.write_baselines(dir)
    {
        return err(&e);
    }
    if args.github {
        print!("{}", plan.outputs());
    } else {
        println!("{}", plan.matrix(true));
    }
    0
}

struct Plan {
    rust: Option<RustPlan>,
    projects: Vec<Project>,
    ci: Ci,
    trigger: Trigger,
    docs: bool,
    /// Whether `docs check` builds rustdoc, so needs a nightly at all.
    docs_binds_rust: bool,
    suites: Vec<Suite>,
    /// Labels a writer applied to the pull request.
    labels: Vec<String>,
    /// The files the change touches; none selects every project.
    changed: Option<BTreeSet<String>>,
    pins: Pins,
    /// Names of the tests a stored pass already covers.
    reused: BTreeSet<String>,
    shards: u64,
    first_shard_only: bool,
    /// The spec, proto, coverage, capture and site jobs.
    checks: Vec<Check>,
    /// Whether `[ci] pages = true` deploys the site the docs job builds.
    pages: bool,
    /// Whether `[ci] site_run` hooks the site build, which then reads the
    /// spec jobs' builds.
    site_hook: bool,
    /// `[ci] group`: the check kinds that share a job.
    group: Vec<String>,
    /// The workspace graph, which says which spec checks share crates.
    graph: Option<Graph>,
    /// `[ci] trend_url`, which the docs job fetches the series from.
    trend_url: Option<String>,
    /// Whether this is a soothfast-bot landing, which runs no lane.
    landing: bool,
    /// The lanes a stored pass covers, whose jobs are dropped.
    carried: Vec<Carried>,
    /// Every lane with a fingerprint, for a default-branch run to store.
    recorded: Vec<Recorded>,
    /// The gate packages left out because only a dependency changed.
    skipped: Vec<String>,
}

/// One project's tests, or one suite's, and whether the change reaches them.
struct Candidate<'a> {
    name: String,
    project: &'a Project,
    suite: Option<&'a Suite>,
    reached: bool,
}

#[allow(clippy::too_many_arguments)]
fn build(
    root: &Path,
    base: Option<&str>,
    labels: Vec<String>,
    mut pins: Pins,
    shards: u64,
    first_shard_only: bool,
    pr: &PullRequest,
    trigger: &Trigger,
    capture_regenerated: bool,
) -> Result<Plan, String> {
    let mut rust = root
        .join("Cargo.toml")
        .is_file()
        .then(|| init::rust_plan(root))
        .transpose()?;
    let projects = init::manifest(root)?;
    let docs = match &rust {
        Some(rust) => !rust.docs_packages.is_empty(),
        None => !projects.is_empty() && init::has_markers(root),
    };
    let docs_binds_rust = docs_binds_rust(root, rust.as_ref());
    let suites = init::suites(root)?;
    if let Some(suite) = suites
        .iter()
        .find(|s| !projects.iter().any(|p| p.dir == s.project))
    {
        return Err(format!(
            "suite {:?} names {}, which is not a [[project]]",
            suite.label, suite.project
        ));
    }
    let changed = match base {
        Some(base) => changed_since(root, Some(base)).map_err(|e| e.to_string())?,
        None => None,
    };
    let trigger = Trigger {
        own_repo: pr.head_repo.is_some() && pr.head_repo == pr.repo,
        ..trigger.clone()
    };
    let mut ci = init::ci(root)?;
    if trigger.is_fork_pr() {
        ci = base_runner(root, base, ci);
    }
    let config = Config::load(root)?;
    let mut skip = config.ci()?;
    // Regeneration runs in the gate job, which needs a package to gate.
    if capture_regenerated && rust.as_ref().is_some_and(|r| !r.packages.is_empty()) {
        skip.push("capture".to_string());
    }
    let pages = config.pages()?;
    let trend_url = config.trend_url()?;
    let site_hook = config.site_run()?.is_some();
    let group = config.group()?;
    let checks = checks::planned(root, rust.is_some(), &skip)?;
    let graph = checks
        .iter()
        .any(|c| c.kind == "spec")
        .then(|| Graph::read(root))
        .flatten();
    if pins.java.is_some() || pins.node.is_some() {
        pins.runner = Some(ci.runs_on_json());
    }
    let landing = landing::detect(root, base, pr);
    let skipped = match (&mut rust, &changed) {
        (Some(rust), Some(touched)) if !landing && !labels.iter().any(|l| l == TEST_ALL_LABEL) => {
            own::leave_out(root, &config, rust, docs, touched)?
        }
        _ => Vec::new(),
    };
    let plan = Plan {
        rust,
        projects,
        ci,
        trigger,
        docs,
        docs_binds_rust,
        suites,
        labels,
        changed,
        pins,
        reused: BTreeSet::new(),
        shards,
        first_shard_only,
        checks,
        pages,
        site_hook,
        group,
        graph,
        trend_url,
        landing: false,
        carried: Vec::new(),
        recorded: Vec::new(),
        skipped,
    };
    let mut plan = if landing { plan.without_lanes() } else { plan };
    plan.check_names()?;
    plan.reused = plan.stored_passes(root)?;
    Ok(plan)
}

/// `ci` with the `[runner]` settings, pools and jobs a fork pull request's
/// checkout names replaced by the base branch's, so the fork cannot pick its
/// own runners. Settings the base cannot supply fall back to the defaults.
fn base_runner(root: &Path, base: Option<&str>, ci: Ci) -> Ci {
    let from_base = base
        .and_then(|b| invoke::git_in(root, &["show", &format!("{b}:soothfast.toml")]).ok())
        .and_then(|text| Ci::parse(&text).ok());
    if from_base.is_none() {
        eprintln!(
            "plan: could not read soothfast.toml at the base; a fork pull request runs on ubuntu-latest"
        );
    }
    let trusted = from_base.unwrap_or_default();
    Ci {
        labels: trusted.labels,
        image: trusted.image,
        events: trusted.events,
        heartbeat_ttl: trusted.heartbeat_ttl,
        pools: trusted.pools,
        jobs: trusted.jobs,
        ..ci
    }
}

/// Whether `docs check` would build rustdoc JSON for the `[docs] package`s.
fn docs_binds_rust(root: &Path, rust: Option<&RustPlan>) -> bool {
    if rust.is_none_or(|r| r.docs_packages.is_empty()) {
        return false;
    }
    docs::binds_rust_at(root.to_path_buf(), &[]).unwrap_or_else(|e| {
        eprintln!("plan: could not scan the docs ({e}); planning rustdoc anyway");
        true
    })
}

impl Plan {
    /// The plan of a landing: nothing to test, gate or check, so every lane
    /// job is skipped and the verdict has nothing to wait for.
    fn without_lanes(self) -> Plan {
        Plan {
            rust: None,
            projects: Vec::new(),
            docs: false,
            docs_binds_rust: false,
            suites: Vec::new(),
            checks: Vec::new(),
            pages: false,
            landing: true,
            ..self
        }
    }

    /// The matrix of entries, one per project and, with `rust`, one for the
    /// cargo workspace.
    fn matrix(&self, rust: bool) -> Value {
        let mut include = Vec::new();
        if rust && self.rust.is_some() {
            include.push(json!({
                "name": "rust",
                "ecosystem": "rust",
                "dir": ".",
                "packages": self.packages().join(" "),
            }));
        }
        for (project, name) in self.projects.iter().zip(names(&self.projects)) {
            let Some(bench) = &project.bench else {
                continue;
            };
            if self.carries(&format!("import:{name}")) {
                continue;
            }
            include.push(json!({
                "name": name,
                "ecosystem": project.ecosystem.name(),
                "dir": project.dir,
                "bench_cmd": bench.cmd,
                "bench_out": bench.out,
                "from": bench.from,
                "walltime": project.walltime.clone().unwrap_or_default(),
                "prefix": project.prefix.clone().unwrap_or_default(),
            }));
        }
        json!({ "include": include })
    }

    /// The gated packages no stored pass covers.
    fn packages(&self) -> Vec<&str> {
        let gated = self.rust.iter().flat_map(|r| &r.packages);
        gated
            .filter(|p| !self.carries(&format!("rust:{p}")))
            .map(String::as_str)
            .collect()
    }

    /// Whether the docs job runs.
    fn docs_job(&self) -> bool {
        self.docs && !self.carries("docs")
    }

    /// Whether the site builds from the docs job's merged baseline, in the
    /// docs job or the site job, which a job of the check matrix lacks.
    fn site_in_docs(&self) -> bool {
        self.docs && self.checks.iter().any(|c| c.kind == "site")
    }

    /// Whether the site builds in a job of its own after the spec jobs. Only
    /// a `site_run` hook reads their builds; `docs check` never does, so the
    /// docs job does not wait for them.
    fn site_job(&self) -> bool {
        self.site_in_docs() && self.site_hook && !self.carries("docs")
    }

    /// The checks that get a job, whichever job it is.
    fn pending_checks(&self) -> impl Iterator<Item = &Check> {
        let in_docs = self.site_in_docs();
        self.checks.iter().filter(move |c| {
            !(in_docs && c.kind == "site") && !self.carries(&format!("check:{}", c.name()))
        })
    }

    fn check_matrix<'a>(&self, checks: impl Iterator<Item = &'a Check>) -> Value {
        checks::matrix(checks, self.graph.as_ref(), &self.group)
    }

    /// The checks the site job waits for.
    fn site_checks(&self) -> impl Iterator<Item = &Check> {
        let reads = self.site_job();
        self.pending_checks()
            .filter(move |c| reads && c.kind == "spec")
    }

    /// The checks that get a job of their own, apart from the site job's.
    fn matrix_checks(&self) -> impl Iterator<Item = &Check> {
        let reads = self.site_job();
        self.pending_checks()
            .filter(move |c| !(reads && c.kind == "spec"))
    }

    /// The site deploys when the file asks for it and builds from the docs
    /// job's baseline.
    fn site_deploy(&self) -> bool {
        self.pages && self.site_in_docs()
    }

    fn test_all(&self) -> bool {
        self.labels.iter().any(|l| l == TEST_ALL_LABEL)
    }

    /// The project tests and labelled suites, each with whether the change
    /// reaches it. `test-all` reaches every project.
    fn candidates(&self) -> Vec<Candidate<'_>> {
        let mut out = Vec::new();
        if !self.ci.runs_test() {
            return out;
        }
        for (project, name) in self.projects.iter().zip(names(&self.projects)) {
            if project.test.cmd.is_some() {
                let reached = self.test_all()
                    || self
                        .changed
                        .as_ref()
                        .is_none_or(|c| touches(&project.dir, &project.test.watch, c));
                out.push(Candidate {
                    name: name.clone(),
                    project,
                    suite: None,
                    reached,
                });
            }
            for suite in suites_for(&self.suites, &self.labels) {
                if suite.project == project.dir {
                    out.push(Candidate {
                        name: format!("{name}-{}", slug(&suite.label)),
                        project,
                        suite: Some(suite),
                        reached: true,
                    });
                }
            }
        }
        out
    }

    /// Each job and artifact is named after its test, so two cannot share
    /// a name.
    fn check_names(&self) -> Result<(), String> {
        let mut seen = BTreeSet::new();
        for (project, name) in self.projects.iter().zip(names(&self.projects)) {
            let suites = self.suites.iter().filter(|s| s.project == project.dir);
            let suites = suites.map(|s| format!("{name}-{}", slug(&s.label)));
            let own = project.test.cmd.is_some().then(|| name.clone());
            for test in own.into_iter().chain(suites) {
                if !seen.insert(test.clone()) {
                    return Err(format!(
                        "two tests are named {test:?}; rename a project or a suite label"
                    ));
                }
            }
        }
        Ok(())
    }

    /// The names of reached tests that a stored pass covers. `test-all`
    /// ignores the store.
    fn stored_passes(&self, root: &Path) -> Result<BTreeSet<String>, String> {
        if self.test_all() {
            return Ok(BTreeSet::new());
        }
        let mut tests = Vec::new();
        for c in self.candidates().into_iter().filter(|c| c.reached) {
            let target = target_for(c.project, c.suite)?;
            let toolchain = toolchain_for(c.project.ecosystem, &self.pins);
            tests.push((c.name, target, toolchain));
        }
        covered(root, &tests).map_err(|e| e.to_string())
    }

    /// One entry per reached test with no stored pass: the only tests a job
    /// has to run.
    fn test_matrix(&self) -> Value {
        let include: Vec<Value> = self
            .candidates()
            .into_iter()
            .filter(|c| c.reached && !self.reused.contains(&c.name))
            .map(|c| {
                json!({
                    "name": c.name,
                    "ecosystem": c.project.ecosystem.name(),
                    "dir": c.project.dir,
                    "suite": c.suite.map(|s| s.label.as_str()).unwrap_or_default(),
                    "toolchain": toolchain_for(c.project.ecosystem, &self.pins),
                })
            })
            .collect();
        json!({ "include": include })
    }

    /// The result name of every test the plan covers, for the verdict job to
    /// expect.
    fn test_expect(&self) -> String {
        let names: Vec<String> = self
            .candidates()
            .into_iter()
            .map(|c| format!("test-{}", c.name))
            .collect();
        names.join(" ")
    }

    /// The tests that need no job, and why.
    fn settled(&self) -> Vec<(String, String, Verdict)> {
        self.candidates()
            .into_iter()
            .filter_map(|c| {
                let verdict = match (c.reached, self.reused.contains(&c.name)) {
                    (false, _) => Verdict::Skipped,
                    (true, true) => Verdict::Reused,
                    (true, false) => return None,
                };
                Some((c.name, c.project.dir.clone(), verdict))
            })
            .collect()
    }

    /// A result file in `dir` for each test that needs no job.
    fn write_settled(&self, dir: &Path) -> Result<(), String> {
        let settled = self.settled();
        if settled.is_empty() && self.carried.is_empty() && self.skipped.is_empty() {
            return Ok(());
        }
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        for (name, project, verdict) in settled {
            let path = dir.join(format!("{name}.json"));
            write_result(&path, &format!("test-{name}"), &project, verdict, &[], 0.0)?;
        }
        self.write_carried(dir)
    }

    /// The legs the Rust gate runs as, each with its `I/N` shard and the
    /// `I-of-N` form that names its artifacts; one leg with neither when
    /// there is no shard.
    fn shard_legs(&self) -> Value {
        if self.shards <= 1 {
            return json!({ "include": [{ "shard": "", "slug": "" }] });
        }
        let last = if self.first_shard_only {
            1
        } else {
            self.shards
        };
        let legs: Vec<Value> = (1..=last)
            .map(|i| {
                let n = self.shards;
                json!({ "shard": format!("{i}/{n}"), "slug": format!("{i}-of-{n}") })
            })
            .collect();
        json!({ "include": legs })
    }

    /// What each job class asks of the picker, from the pool it runs on: the
    /// labels to try, none when it stays hosted, the image for the hosted
    /// fallback and the heartbeat ttl. `regen` holds the image of the pool
    /// `bench` runs on, which it reads the bench jobs' output in.
    fn placement_want(&self) -> Value {
        let entry = |class: &str| match self.ci.pool_for(class) {
            Some(pool) => json!({
                "want": self.trigger.want(&self.ci, pool),
                "image": self.ci.pool_image(pool).unwrap_or(""),
                "ttl": self.ci.pool_ttl(pool),
            }),
            None => json!({ "want": null, "image": "", "ttl": self.ci.default_ttl() }),
        };
        let mut map: serde_json::Map<String, Value> = CLASSES
            .iter()
            .map(|class| (class.to_string(), entry(class)))
            .collect();
        map.insert(
            "regen".into(),
            json!({ "want": null, "image": map["bench"]["image"], "ttl": map["bench"]["ttl"] }),
        );
        Value::Object(map)
    }

    /// `key=value` lines for `$GITHUB_OUTPUT`. The matrix holds only the
    /// non-Rust projects: the cargo workspace gates through its own job.
    fn outputs(&self) -> String {
        let docs_package = self
            .rust
            .as_ref()
            .map(|r| r.docs_packages.join(" "))
            .unwrap_or_default();
        let packages = self.packages().join(" ");
        let tests = self.test_matrix();
        format!(
            "matrix={}\nprojects={}\nrust={}\ntest={}\npackages={packages}\ndocs={}\ndocs_package={docs_package}\ndocs_binds_rust={}\ntest_matrix={}\ntest_projects={}\ntest_all={}\ntest_expect={}\nshards={}\nruns_on={}\nplacement_want={}\nlanding={}\nchecks={}\nchecks_any={}\nchecks_docs={}\nchecks_docs_any={}\nchecks_expect={}\nsite_in_docs={}\nsite_job={}\nsite_deploy={}\ntrend_url={}\n",
            self.matrix(false),
            !self.matrix(false)["include"]
                .as_array()
                .is_none_or(Vec::is_empty),
            self.rust.is_some(),
            self.rust.is_some() && self.ci.runs_test(),
            self.docs_job(),
            self.docs_binds_rust && !self.carries("docs"),
            tests,
            !tests["include"].as_array().is_none_or(Vec::is_empty),
            self.test_all(),
            self.test_expect(),
            self.shard_legs(),
            self.ci.runs_on_json(),
            self.placement_want(),
            self.landing,
            self.check_matrix(self.matrix_checks()),
            self.matrix_checks().next().is_some(),
            self.check_matrix(self.site_checks()),
            self.site_checks().next().is_some(),
            self.checks
                .iter()
                .map(Check::name)
                .collect::<Vec<_>>()
                .join(" "),
            self.site_in_docs() && !self.carries("docs") && !self.site_job(),
            self.site_job(),
            self.site_deploy(),
            self.trend_url
                .as_deref()
                .filter(|_| self.site_deploy())
                .unwrap_or_default(),
        )
    }
}

/// Each project's name: its ecosystem, plus its directory when another
/// project shares the ecosystem.
pub(crate) fn names(projects: &[Project]) -> Vec<String> {
    projects
        .iter()
        .map(|p| {
            let name = p.ecosystem.name();
            if projects
                .iter()
                .filter(|q| q.ecosystem == p.ecosystem)
                .count()
                == 1
            {
                return name.to_string();
            }
            match p.dir.as_str() {
                "." => format!("{name}-root"),
                dir => format!(
                    "{name}-{}",
                    dir.replace(|c: char| !c.is_ascii_alphanumeric(), "-")
                ),
            }
        })
        .collect()
}

fn err(msg: &str) -> i32 {
    eprintln!("plan: {msg}");
    2
}

#[cfg(test)]
pub(in crate::plan) mod tests {
    use super::*;
    use crate::init::bot::Landing;
    use crate::init::ecosystem::{Bench, Ecosystem, Tests};
    use crate::landing::Allowed;

    pub(in crate::plan) fn project(ecosystem: Ecosystem, dir: &str) -> Project {
        Project {
            ecosystem,
            dir: dir.into(),
            bench: Some(Bench {
                cmd: "run {out}".into(),
                out: "soothfast-bench.json".into(),
                from: "jmh".into(),
            }),
            walltime: None,
            prefix: None,
            test: Tests::default(),
        }
    }

    pub(in crate::plan) fn plan(rust: Option<&[&str]>, projects: Vec<Project>) -> Plan {
        Plan {
            rust: rust.map(|packages| RustPlan {
                packages: packages.iter().map(|p| p.to_string()).collect(),
                docs_packages: Vec::new(),
            }),
            projects,
            ci: Ci::default(),
            trigger: Trigger::default(),
            docs: false,
            docs_binds_rust: false,
            suites: Vec::new(),
            labels: Vec::new(),
            changed: None,
            pins: Pins {
                runner: Some("Linux X64".into()),
                ..Pins::default()
            },
            reused: BTreeSet::new(),
            shards: 1,
            first_shard_only: false,
            checks: Vec::new(),
            pages: false,
            site_hook: false,
            group: Vec::new(),
            graph: None,
            trend_url: None,
            landing: false,
            carried: Vec::new(),
            recorded: Vec::new(),
            skipped: Vec::new(),
        }
    }

    #[test]
    fn the_gate_runs_as_one_leg_or_one_per_shard() {
        let mut p = plan(Some(&["a"]), vec![]);
        assert_eq!(
            p.shard_legs(),
            json!({ "include": [{ "shard": "", "slug": "" }] })
        );
        p.shards = 3;
        assert_eq!(
            p.shard_legs()["include"][1],
            json!({ "shard": "2/3", "slug": "2-of-3" })
        );
        assert!(
            p.outputs()
                .contains("shards={\"include\":[{\"shard\":\"1/3\",\"slug\":\"1-of-3\"}")
        );
    }

    #[test]
    fn a_push_keeps_only_the_first_shard() {
        let mut p = plan(Some(&["a"]), vec![]);
        p.shards = 3;
        p.first_shard_only = true;
        assert_eq!(
            p.shard_legs(),
            json!({ "include": [{ "shard": "1/3", "slug": "1-of-3" }] })
        );
        assert!(
            parse_args(&["--first-shard-only".to_string()])
                .unwrap()
                .first_shard_only
        );
    }

    #[test]
    fn the_shard_flag_is_parsed() {
        let argv = |l: &[&str]| l.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(parse_args(&argv(&["--shard", "3"])).unwrap().shards, 3);
        assert_eq!(parse_args(&argv(&[])).unwrap().shards, 1);
        assert!(parse_args(&argv(&["--shard", "0"])).is_err());
        assert!(parse_args(&argv(&["--shard", "many"])).is_err());
    }

    #[test]
    fn the_matrix_has_a_rust_entry_and_one_per_project() {
        let p = plan(
            Some(&["a", "b"]),
            vec![project(Ecosystem::Gradle, "client")],
        );
        let all = p.matrix(true);
        let entries = all["include"].as_array().unwrap();
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0]["ecosystem"], "rust");
        assert_eq!(entries[0]["packages"], "a b");
        assert_eq!(entries[1]["name"], "gradle");
        assert_eq!(entries[1]["dir"], "client");
        assert_eq!(entries[1]["bench_cmd"], "run {out}");
    }

    #[test]
    fn the_github_outputs_keep_rust_out_of_the_project_matrix() {
        let p = plan(Some(&["a"]), vec![project(Ecosystem::Python, "py")]);
        let out = p.outputs();
        assert!(
            out.contains("projects=true\nrust=true\ntest=true\npackages=a\n"),
            "{out}"
        );
        let matrix = out.lines().next().unwrap().strip_prefix("matrix=").unwrap();
        let matrix: Value = serde_json::from_str(matrix).unwrap();
        assert_eq!(matrix["include"].as_array().unwrap().len(), 1);
        let pure = plan(None, vec![]).outputs();
        assert!(pure.contains("projects=false\nrust=false\n"), "{pure}");
        let checks = "checks={\"include\":[]}\nchecks_any=false\nchecks_docs={\"include\":[]}\nchecks_docs_any=false\nchecks_expect=\nsite_in_docs=false\nsite_job=false\nsite_deploy=false\ntrend_url=\n";
        assert!(pure.ends_with(checks), "{pure}");
    }

    #[test]
    fn run_yml_forwards_every_output_the_plan_prints() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../.github/workflows/run.yml");
        let workflow = std::fs::read_to_string(&path).unwrap();
        let out = plan(Some(&["a"]), vec![]).outputs();
        for key in out
            .lines()
            .filter_map(|l| l.split_once('=').map(|(k, _)| k))
        {
            let line = format!("      {key}: ${{{{ steps.plan.outputs.{key} }}}}\n");
            assert!(
                workflow.contains(&line),
                "run.yml's plan job does not forward {key}"
            );
        }
    }

    #[test]
    fn the_reusable_workflows_declare_the_version_they_ship_in() {
        let line = format!(
            "  SOOTHFAST_WORKFLOW_VERSION: \"{}\"\n",
            env!("CARGO_PKG_VERSION")
        );
        for name in ["run.yml", "comment.yml"] {
            let path = Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../.github/workflows")
                .join(name);
            let workflow = std::fs::read_to_string(&path).unwrap();
            assert!(
                workflow.contains(&line),
                "{name} does not declare SOOTHFAST_WORKFLOW_VERSION {}",
                env!("CARGO_PKG_VERSION")
            );
        }
    }

    #[test]
    fn shipped_toolchain_installs_never_self_update_rustup() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        let mut files = vec![
            root.join(".github/workflows/run.yml"),
            root.join(".github/workflows/comment.yml"),
            root.join("action.yml"),
        ];
        let mut dirs = vec![root.join("action")];
        while let Some(dir) = dirs.pop() {
            for entry in std::fs::read_dir(dir).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    dirs.push(path);
                } else {
                    files.push(path);
                }
            }
        }
        for path in files {
            let text = std::fs::read_to_string(&path).unwrap();
            for line in text
                .lines()
                .filter(|l| l.contains("rustup toolchain install"))
            {
                assert!(
                    line.contains("--no-self-update"),
                    "{} installs a toolchain without --no-self-update: {}",
                    path.display(),
                    line.trim()
                );
            }
        }
    }

    #[test]
    fn the_docs_job_builds_the_site_when_there_is_one() {
        let site = || Check {
            kind: "site",
            package: None,
            rustdoc: true,
        };
        let mut p = plan(Some(&["a"]), vec![]);
        p.checks = vec![site()];
        let alone = p.outputs();
        assert!(alone.contains("checks_any=true\nchecks_docs={\"include\":[]}\nchecks_docs_any=false\nchecks_expect=site\nsite_in_docs=false\n"));
        p.docs = true;
        p.pages = true;
        let with_docs = p.outputs();
        let moved = "checks={\"include\":[]}\nchecks_any=false\nchecks_docs={\"include\":[]}\nchecks_docs_any=false\nchecks_expect=site\nsite_in_docs=true\nsite_job=false\nsite_deploy=true\ntrend_url=\n";
        assert!(with_docs.ends_with(moved), "{with_docs}");
    }

    #[test]
    fn a_hook_moves_the_site_to_a_job_that_waits_for_the_spec_checks() {
        let check = |kind, package: Option<&str>| Check {
            kind,
            package: package.map(String::from),
            rustdoc: true,
        };
        let mut p = plan(Some(&["a"]), vec![]);
        p.docs = true;
        p.checks = vec![
            check("site", None),
            check("spec", Some("a")),
            check("proto", Some("a")),
        ];
        let slugs = |m: Value| -> Vec<String> {
            m["include"]
                .as_array()
                .unwrap()
                .iter()
                .map(|e| e["slug"].as_str().unwrap().to_string())
                .collect()
        };
        assert!(slugs(p.check_matrix(p.site_checks())).is_empty());
        assert_eq!(
            slugs(p.check_matrix(p.matrix_checks())),
            ["spec-a", "proto-a"]
        );
        p.site_hook = true;
        assert_eq!(slugs(p.check_matrix(p.site_checks())), ["spec-a"]);
        assert_eq!(slugs(p.check_matrix(p.matrix_checks())), ["proto-a"]);
        let out = p.outputs();
        assert!(
            out.contains(
                "checks_docs_any=true\nchecks_expect=site spec-a proto-a\nsite_in_docs=false\nsite_job=true\n"
            ),
            "{out}"
        );
    }

    #[test]
    fn the_plan_carries_the_trend_url_only_when_the_site_deploys() {
        let site = Check {
            kind: "site",
            package: None,
            rustdoc: true,
        };
        let mut p = plan(Some(&["a"]), vec![]);
        p.checks = vec![site];
        p.docs = true;
        p.trend_url = Some("https://o.github.io/r".into());
        assert!(p.outputs().ends_with("site_deploy=false\ntrend_url=\n"));
        p.pages = true;
        assert!(
            p.outputs()
                .ends_with("site_deploy=true\ntrend_url=https://o.github.io/r\n")
        );
    }

    #[test]
    fn the_ci_table_picks_the_runners_and_drops_the_test_job() {
        let mut p = plan(Some(&["a"]), vec![]);
        p.ci = Ci::parse("[runner]\nlabels = [\"self-hosted\", \"linux\"]\n\n[test]\nci = false\n")
            .unwrap();
        let out = p.outputs();
        assert!(out.contains("rust=true\ntest=false\n"), "{out}");
        assert!(
            out.contains("runs_on=[\"self-hosted\",\"linux\"]\n"),
            "{out}"
        );
    }

    const IMAGE: &str =
        "ghcr.io/o/runner@sha256:0000000000000000000000000000000000000000000000000000000000000000";
    const SMALL_IMAGE: &str =
        "ghcr.io/o/small@sha256:1111111111111111111111111111111111111111111111111111111111111111";

    fn ci_of(text: &str) -> Ci {
        Ci::parse(&format!("[runner]\nimage = \"{IMAGE}\"\n{text}")).unwrap()
    }

    /// One pool, `big`, for the bench and test classes.
    fn one_pool() -> Ci {
        ci_of(
            "[runner.pools.big]\nlabels = [\"self-hosted\", \"big\"]\ntrusted = [\"self-hosted\", \"big-trusted\"]\n\n[runner.jobs]\nbench = \"big\"\ntest = \"big\"\n",
        )
    }

    /// `big` for bench and test, `small` for docs.
    fn two_pools() -> Ci {
        ci_of(&format!(
            "[runner.pools.big]\nlabels = [\"self-hosted\", \"big\"]\ntrusted = [\"self-hosted\", \"big-trusted\"]\n\n[runner.pools.small]\nlabels = [\"self-hosted\", \"small\"]\nimage = \"{SMALL_IMAGE}\"\nheartbeat_ttl = 90\n\n[runner.jobs]\nbench = \"big\"\ntest = \"big\"\ndocs = \"small\"\n"
        ))
    }

    fn trigger(event: &str, default_branch: bool, own_repo: bool) -> Trigger {
        Trigger {
            event: Some(event.into()),
            default_branch,
            own_repo,
        }
    }

    fn want_of(t: &Trigger, ci: &Ci, class: &str) -> Option<Vec<String>> {
        t.want(ci, ci.pool_for(class)?)
    }

    #[test]
    fn pools_serve_the_repos_own_changes_and_default_branch_pushes() {
        let ci = one_pool();
        let own = trigger("pull_request", false, true);
        assert_eq!(want_of(&own, &ci, "bench").unwrap(), ["self-hosted", "big"]);
        let fork = trigger("pull_request", false, false);
        assert!(want_of(&fork, &ci, "bench").is_none());
        let push = trigger("push", true, false);
        assert_eq!(
            want_of(&push, &ci, "bench").unwrap(),
            ["self-hosted", "big-trusted"]
        );
        assert!(want_of(&trigger("push", false, false), &ci, "bench").is_none());
        assert!(want_of(&Trigger::default(), &ci, "bench").is_none());
        assert!(want_of(&own, &ci, "site").is_none());
        let no_trusted =
            ci_of("[runner.pools.p]\nlabels = [\"h\"]\n[runner.jobs]\nbench = \"p\"\n");
        assert_eq!(want_of(&push, &no_trusted, "bench").unwrap(), ["h"]);
    }

    #[test]
    fn events_choose_which_events_use_a_pool() {
        let jobs = "[runner.jobs]\nbench = \"p\"\n";
        let with = |events: &str| {
            ci_of(&format!(
                "events = {events}\n[runner.pools.p]\nlabels = [\"h\"]\n{jobs}"
            ))
        };
        let dispatch = trigger("workflow_dispatch", false, false);
        assert!(want_of(&dispatch, &one_pool(), "bench").is_none());
        let allowed = with("[\"workflow_dispatch\", \"merge_group\"]");
        for event in ["workflow_dispatch", "merge_group"] {
            let t = trigger(event, false, false);
            assert_eq!(want_of(&t, &allowed, "bench").unwrap(), ["h"], "{event}");
        }
        assert!(want_of(&trigger("pull_request", false, true), &allowed, "bench").is_none());
        assert!(want_of(&trigger("push", true, false), &allowed, "bench").is_none());
        let listed = with("[\"pull_request\", \"push\"]");
        assert!(want_of(&trigger("pull_request", false, false), &listed, "bench").is_none());
        assert!(want_of(&trigger("push", false, false), &listed, "bench").is_none());
        let own = trigger("pull_request", false, true);
        assert!(want_of(&own, &with("[\"push\"]"), "bench").is_none());
    }

    #[test]
    fn a_pool_overrides_the_events_of_the_runner_table() {
        let ci = ci_of(
            "events = [\"push\"]\n[runner.pools.p]\nlabels = [\"h\"]\nevents = [\"pull_request\"]\n[runner.jobs]\nbench = \"p\"\n",
        );
        assert!(want_of(&trigger("pull_request", false, true), &ci, "bench").is_some());
        assert!(want_of(&trigger("push", true, false), &ci, "bench").is_none());
    }

    fn placement(p: &Plan) -> Value {
        let out = p.outputs();
        let line = out
            .lines()
            .find_map(|l| l.strip_prefix("placement_want="))
            .unwrap();
        serde_json::from_str(line).unwrap()
    }

    #[test]
    fn one_pool_places_its_classes_and_leaves_the_rest_hosted() {
        let mut p = plan(Some(&["a"]), vec![]);
        p.ci = one_pool();
        p.trigger = trigger("pull_request", false, true);
        let map = placement(&p);
        for class in ["bench", "test"] {
            let entry = json!({ "want": ["self-hosted", "big"], "image": IMAGE, "ttl": 180 });
            assert_eq!(map[class], entry, "{class}");
        }
        for class in ["check", "docs", "site"] {
            let hosted = json!({ "want": null, "image": "", "ttl": 180 });
            assert_eq!(map[class], hosted, "{class}");
        }
        assert_eq!(
            map["regen"],
            json!({ "want": null, "image": IMAGE, "ttl": 180 })
        );
        assert!(p.outputs().contains("runs_on=\"ubuntu-latest\"\n"));
    }

    #[test]
    fn two_pools_split_the_classes_with_their_own_image_and_ttl() {
        let mut p = plan(Some(&["a"]), vec![]);
        p.ci = two_pools();
        p.trigger = trigger("pull_request", false, true);
        let map = placement(&p);
        assert_eq!(map["bench"]["want"], json!(["self-hosted", "big"]));
        assert_eq!(map["test"]["want"], json!(["self-hosted", "big"]));
        assert_eq!(
            map["docs"],
            json!({ "want": ["self-hosted", "small"], "image": SMALL_IMAGE, "ttl": 90 })
        );
        assert_eq!(map["bench"]["image"], IMAGE);
        assert_eq!(map["regen"]["image"], IMAGE);
        p.ci.jobs.remove("bench");
        assert_eq!(placement(&p)["regen"]["image"], "");
    }

    #[test]
    fn a_hosted_event_keeps_the_images_and_drops_every_want() {
        let mut p = plan(Some(&["a"]), vec![]);
        p.ci = two_pools();
        for t in [
            Trigger::default(),
            trigger("pull_request", false, false),
            trigger("push", false, false),
            trigger("workflow_dispatch", false, false),
            trigger("schedule", false, false),
        ] {
            p.trigger = t;
            let map = placement(&p);
            for class in ["bench", "test", "docs"] {
                assert!(map[class]["want"].is_null(), "{class}");
            }
            assert_eq!(map["bench"]["image"], IMAGE);
            assert_eq!(map["docs"]["image"], SMALL_IMAGE);
        }
    }

    #[test]
    fn without_pools_no_class_is_placed() {
        let mut p = plan(Some(&["a"]), vec![]);
        p.ci = ci_of("heartbeat_ttl = 90\n");
        p.trigger = trigger("push", true, false);
        let map = placement(&p);
        for class in CLASSES {
            assert_eq!(
                map[class],
                json!({ "want": null, "image": "", "ttl": 90 }),
                "{class}"
            );
        }
    }

    fn base_repo(tag: &str, toml: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("soothfast-base-{}-{tag}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let git = |args: &[&str]| {
            let mut all = vec!["-c", "user.name=t", "-c", "user.email=t@t"];
            all.extend(args);
            invoke::git_in(&dir, &all).unwrap()
        };
        git(&["init", "-q", "-b", "main"]);
        std::fs::write(dir.join("soothfast.toml"), toml).unwrap();
        git(&["add", "-A"]);
        git(&["commit", "-qm", "base"]);
        dir
    }

    #[test]
    fn a_fork_takes_its_runner_settings_from_the_base() {
        let base = "[runner]\nlabels = [\"ubuntu-24.04\"]\n";
        let root = base_repo("fork", base);
        let fork = "[runner]\nlabels = [\"self-hosted\", \"mine\"]\n\n[runner.pools.p]\nlabels = [\"self-hosted\", \"mine\"]\n\n[runner.jobs]\nbench = \"p\"\n\n[test]\nci = false\n";
        let checkout = Ci::parse(fork).unwrap();
        let ci = base_runner(&root, Some("main"), checkout.clone());
        assert_eq!(ci.runs_on_json(), "\"ubuntu-24.04\"");
        assert!(ci.pools.is_empty() && ci.jobs.is_empty());
        assert!(
            !ci.runs_test(),
            "settings outside [runner] stay the checkout's"
        );
        let unreadable = base_runner(&root, Some("nope"), checkout.clone());
        assert_eq!(unreadable.runs_on_json(), "\"ubuntu-latest\"");
        assert!(unreadable.pools.is_empty());
        let none = base_runner(&root, None, checkout);
        assert_eq!(none.runs_on_json(), "\"ubuntu-latest\"");
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn only_a_pull_request_from_outside_is_a_fork() {
        assert!(trigger("pull_request", false, false).is_fork_pr());
        assert!(!trigger("pull_request", false, true).is_fork_pr());
        assert!(!trigger("push", true, false).is_fork_pr());
        assert!(!Trigger::default().is_fork_pr());
    }

    #[test]
    fn the_trigger_flags_are_parsed() {
        let argv = |l: &[&str]| l.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let args = parse_args(&argv(&["--event", "push", "--default-branch", "true"])).unwrap();
        assert_eq!(args.trigger.event.as_deref(), Some("push"));
        assert!(args.trigger.default_branch);
        let none = parse_args(&argv(&["--event", "", "--default-branch", ""])).unwrap();
        assert!(none.trigger.event.is_none() && !none.trigger.default_branch);
        assert!(!args.trigger.own_repo);
    }

    fn testable(ecosystem: Ecosystem, dir: &str, watch: &[&str]) -> Project {
        let mut p = project(ecosystem, dir);
        p.test = Tests {
            cmd: Some("run tests".into()),
            watch: watch.iter().map(|g| g.to_string()).collect(),
            ..Tests::default()
        };
        p
    }

    fn test_names(p: &Plan) -> Vec<String> {
        let matrix = p.test_matrix();
        let entries = matrix["include"].as_array().unwrap();
        entries
            .iter()
            .map(|e| e["name"].as_str().unwrap().to_string())
            .collect()
    }

    #[test]
    fn the_test_matrix_holds_the_projects_the_change_reaches() {
        let mut p = plan(
            None,
            vec![
                testable(Ecosystem::Gradle, "client", &["gradle/libs.versions.toml"]),
                testable(Ecosystem::Node, "web", &[]),
                project(Ecosystem::Python, "py"),
            ],
        );
        assert_eq!(test_names(&p), ["gradle", "node"]);
        p.changed = Some(["web/a.js".to_string()].into());
        assert_eq!(test_names(&p), ["node"]);
        p.changed = Some(["gradle/libs.versions.toml".to_string()].into());
        assert_eq!(test_names(&p), ["gradle"]);
        p.changed = Some(BTreeSet::new());
        assert!(test_names(&p).is_empty());
        p.labels = vec![TEST_ALL_LABEL.into()];
        assert!(p.test_all());
        assert_eq!(test_names(&p), ["gradle", "node"]);
        assert!(
            p.outputs()
                .contains("test_projects=true\ntest_all=true\ntest_expect=")
        );
    }

    #[test]
    fn a_test_only_project_stays_out_of_the_gate_matrix() {
        let mut only = testable(Ecosystem::Python, "py", &[]);
        only.bench = None;
        let p = plan(None, vec![only]);
        let out = p.outputs();
        assert!(out.contains("projects=false\n"), "{out}");
        assert!(p.matrix(false)["include"].as_array().unwrap().is_empty());
        assert_eq!(test_names(&p), ["python"]);
    }

    #[test]
    fn the_verdict_job_expects_every_candidate_even_a_settled_one() {
        let mut p = plan(
            None,
            vec![
                testable(Ecosystem::Gradle, "client", &[]),
                testable(Ecosystem::Node, "web", &[]),
            ],
        );
        p.changed = Some(["client/A.java".to_string()].into());
        assert_eq!(p.test_expect(), "test-gradle test-node");
        assert!(
            p.outputs()
                .contains("test_expect=test-gradle test-node\nshards=")
        );
    }

    #[test]
    fn a_reused_or_untouched_test_needs_no_job() {
        let mut p = plan(
            None,
            vec![
                testable(Ecosystem::Gradle, "client", &[]),
                testable(Ecosystem::Node, "web", &[]),
            ],
        );
        p.changed = Some(["client/A.java".to_string()].into());
        let matrix = p.test_matrix();
        assert_eq!(matrix["include"][0]["toolchain"], "gradle  Linux X64");
        assert_eq!(test_names(&p), ["gradle"]);
        p.reused.insert("gradle".into());
        assert!(test_names(&p).is_empty());
        let settled = p.settled();
        let verdicts: Vec<_> = settled.iter().map(|(n, _, v)| (n.as_str(), *v)).collect();
        assert_eq!(
            verdicts,
            [("gradle", Verdict::Reused), ("node", Verdict::Skipped)]
        );
        assert!(p.outputs().contains("test_projects=false\n"));
    }

    #[test]
    fn settled_results_are_written_one_file_each() {
        let mut p = plan(None, vec![testable(Ecosystem::Node, "web", &[])]);
        p.changed = Some(BTreeSet::new());
        let dir = std::env::temp_dir().join(format!("soothfast-settled-{}", std::process::id()));
        p.write_settled(&dir).unwrap();
        let doc: Value =
            serde_json::from_str(&std::fs::read_to_string(dir.join("node.json")).unwrap()).unwrap();
        assert_eq!(doc["verdict"], "skipped");
        assert_eq!(doc["name"], "test-node");
        assert_eq!(doc["kind"], "test");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn plan_flags_are_parsed() {
        let argv = |l: &[&str]| l.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let a = parse_args(&argv(&["--github", "--labels", "a,b", "--java", "21"])).unwrap();
        assert!(a.github);
        assert_eq!(a.labels, ["a", "b"]);
        assert_eq!(a.pins.java.as_deref(), Some("21"));
        assert!(parse_args(&argv(&["--base"])).is_err());
        assert!(parse_args(&argv(&["--nope", "x"])).is_err());
    }

    #[test]
    fn ci_false_drops_the_project_tests_too() {
        let mut p = plan(None, vec![testable(Ecosystem::Node, "web", &[])]);
        assert_eq!(test_names(&p), ["node"]);
        p.ci = Ci::parse("[test]\nci = false\n").unwrap();
        assert!(test_names(&p).is_empty());
        assert!(p.settled().is_empty());
        assert!(p.outputs().contains("test_projects=false\n"));
    }

    #[test]
    fn two_tests_with_one_name_are_rejected() {
        let mut p = plan(
            None,
            vec![
                testable(Ecosystem::Node, "a", &[]),
                testable(Ecosystem::Node, "a-b", &[]),
            ],
        );
        assert!(p.check_names().is_ok());
        p.suites = vec![Suite {
            label: "b".into(),
            project: "a".into(),
            cmd: "c".into(),
        }];
        let err = p.check_names().unwrap_err();
        assert!(err.contains("two tests are named"), "{err}");
    }

    #[test]
    fn a_suite_joins_the_matrix_when_its_label_is_applied() {
        let mut p = plan(None, vec![testable(Ecosystem::Node, "web", &[])]);
        p.suites = vec![Suite {
            label: "soothfast:e2e".into(),
            project: "web".into(),
            cmd: "npm run e2e".into(),
        }];
        p.changed = Some(BTreeSet::new());
        assert!(test_names(&p).is_empty());
        assert!(p.outputs().contains("test_projects=false\n"));
        p.labels = vec!["soothfast:e2e".into()];
        assert_eq!(test_names(&p), ["node-soothfast-e2e"]);
        assert_eq!(p.test_matrix()["include"][0]["suite"], "soothfast:e2e");
    }

    #[test]
    fn projects_sharing_an_ecosystem_are_named_by_directory() {
        let projects = vec![
            project(Ecosystem::Python, "."),
            project(Ecosystem::Python, "plugin/x"),
            project(Ecosystem::Node, "web"),
        ];
        assert_eq!(names(&projects), ["python-root", "python-plugin-x", "node"]);
    }

    #[test]
    fn rustdoc_is_planned_only_for_docs_that_bind_rust() {
        let dir = std::env::temp_dir().join(format!("soothfast-plan-binds-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let readme = |bind: &str| {
            let text = format!("<!-- soothfast:bind {bind} -->\nx.\n<!-- /soothfast:bind -->\n");
            std::fs::write(dir.join("README.md"), text).unwrap();
        };
        let rust = |docs: &[&str]| RustPlan {
            packages: Vec::new(),
            docs_packages: docs.iter().map(|d| d.to_string()).collect(),
        };
        readme("src/util.py#parse");
        assert!(!docs_binds_rust(&dir, Some(&rust(&["scry"]))));
        readme("scry::run");
        assert!(docs_binds_rust(&dir, Some(&rust(&["scry"]))));
        assert!(!docs_binds_rust(&dir, Some(&rust(&[]))));
        assert!(!docs_binds_rust(&dir, None));
        let _ = std::fs::remove_dir_all(&dir);

        let mut p = plan(Some(&["a"]), vec![]);
        assert!(p.outputs().contains("\ndocs_binds_rust=false\n"));
        p.docs_binds_rust = true;
        assert!(p.outputs().contains("\ndocs_binds_rust=true\n"));
    }

    fn landing_pr() -> PullRequest {
        PullRequest {
            author: Some("soothfast-bot[bot]".into()),
            head_ref: Some("bot/soothfast-update".into()),
            head_repo: Some("acme/items".into()),
            repo: Some("acme/items".into()),
            verified_commits: true,
        }
    }

    /// The outputs of a repository with every kind of lane, planned for `pr`
    /// changing `changed`. It generates `api/openapi.yaml`, an SDK under
    /// `sdk/python` and a changelog, and lands `TREND.md` from its own job.
    fn planned(pr: &PullRequest, changed: &[&str]) -> String {
        let mut p = plan(Some(&["a"]), vec![testable(Ecosystem::Node, "web", &[])]);
        p.docs = true;
        p.checks = vec![Check {
            kind: "spec",
            package: Some("a".into()),
            rustdoc: true,
        }];
        let bot = Landing::parse("[bot]\nlanding_paths = [\"TREND.md\"]\n").unwrap();
        let allowed = Allowed {
            files: ["CHANGELOG.md".to_string(), "api/openapi.yaml".to_string()].into(),
            dirs: vec!["sdk/python".into()],
            globs: bot.paths.clone(),
            ..Allowed::default()
        };
        let changed = changed.iter().map(|c| c.to_string()).collect();
        let p = match landing::is_landing(pr, &bot, &allowed, &changed) {
            true => p.without_lanes(),
            false => p,
        };
        p.outputs()
    }

    fn runs_every_lane(out: &str) -> bool {
        out.contains("\nrust=true\ntest=true\npackages=a\ndocs=true\n")
            && out.contains("\ntest_projects=true\n")
            && out.contains("\nlanding=false\n")
            && out.contains("\nchecks_any=true\n")
    }

    const LANDED: [&str; 4] = [
        "CHANGELOG.md",
        "api/openapi.yaml",
        "sdk/python/acme/models.py",
        "TREND.md",
    ];

    #[test]
    fn a_landing_plans_no_lane() {
        let out = planned(&landing_pr(), &LANDED);
        assert!(
            out.starts_with("matrix={\"include\":[]}\nprojects=false\nrust=false\ntest=false\npackages=\ndocs=false\ndocs_package=\ndocs_binds_rust=false\ntest_matrix={\"include\":[]}\ntest_projects=false\ntest_all=false\ntest_expect=\n"),
            "{out}"
        );
        assert!(
            out.ends_with("landing=true\nchecks={\"include\":[]}\nchecks_any=false\nchecks_docs={\"include\":[]}\nchecks_docs_any=false\nchecks_expect=\nsite_in_docs=false\nsite_job=false\nsite_deploy=false\ntrend_url=\n"),
            "{out}"
        );
    }

    #[test]
    fn a_pull_request_the_bot_did_not_open_runs_every_lane() {
        for author in [
            Some("octocat"),
            Some("other-bot[bot]"),
            Some("soothfast-bot"),
            None,
        ] {
            let pr = PullRequest {
                author: author.map(String::from),
                ..landing_pr()
            };
            assert!(runs_every_lane(&planned(&pr, &LANDED)), "{author:?}");
        }
    }

    #[test]
    fn a_branch_outside_bot_runs_every_lane() {
        for head_ref in [Some("fix/bot/soothfast-update"), Some("bot"), None] {
            let pr = PullRequest {
                head_ref: head_ref.map(String::from),
                ..landing_pr()
            };
            assert!(runs_every_lane(&planned(&pr, &LANDED)), "{head_ref:?}");
        }
    }

    #[test]
    fn a_fork_head_runs_every_lane() {
        for head_repo in [Some("mallory/items"), None] {
            let pr = PullRequest {
                head_repo: head_repo.map(String::from),
                ..landing_pr()
            };
            assert!(runs_every_lane(&planned(&pr, &LANDED)), "{head_repo:?}");
        }
        let unknown = PullRequest {
            head_repo: None,
            repo: None,
            ..landing_pr()
        };
        assert!(runs_every_lane(&planned(&unknown, &LANDED)));
    }

    #[test]
    fn unverified_commits_run_every_lane() {
        let pr = PullRequest {
            verified_commits: false,
            ..landing_pr()
        };
        assert!(runs_every_lane(&planned(&pr, &LANDED)));
        let argv = |l: &[&str]| l.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert!(!parse_args(&argv(&[])).unwrap().pr.verified_commits);
        for value in ["false", "", "yes"] {
            let args = parse_args(&argv(&["--verified-commits", value])).unwrap();
            assert!(!args.pr.verified_commits, "{value:?}");
        }
        assert!(
            parse_args(&argv(&["--verified-commits", "true"]))
                .unwrap()
                .pr
                .verified_commits
        );
    }

    #[test]
    fn one_path_outside_the_landing_set_runs_every_lane() {
        for outside in [
            "src/lib.rs",
            "api/other.yaml",
            "sdk/python-extra/a.py",
            "docs/TREND.md",
        ] {
            let changed = [&LANDED[..], &[outside]].concat();
            assert!(
                runs_every_lane(&planned(&landing_pr(), &changed)),
                "{outside}"
            );
        }
        assert!(runs_every_lane(&planned(&landing_pr(), &[])));
    }

    #[test]
    fn a_file_regen_lands_by_pathspec_but_does_not_generate_runs_every_lane() {
        let out = planned(&landing_pr(), &["CHANGELOG.md", ".github/workflows/ci.yml"]);
        assert!(runs_every_lane(&out), "{out}");
        assert!(runs_every_lane(&planned(
            &landing_pr(),
            &["web/package.json"]
        )));
    }

    #[test]
    fn a_changed_soothfast_toml_at_any_depth_runs_every_lane() {
        let wide = |changed: &[&str]| {
            let bot = Landing::parse("[bot]\nlanding_paths = [\"**\"]\n").unwrap();
            let allowed = Allowed {
                globs: bot.paths.clone(),
                ..Allowed::default()
            };
            let changed = changed.iter().map(|c| c.to_string()).collect();
            landing::is_landing(&landing_pr(), &bot, &allowed, &changed)
        };
        assert!(wide(&["src/lib.rs"]));
        assert!(!wide(&["soothfast.toml"]));
        assert!(!wide(&["src/lib.rs", "crates/api/soothfast.toml"]));
        assert!(wide(&["docs/soothfast.toml.md"]));
    }

    #[test]
    fn the_bot_is_the_one_the_bot_table_names() {
        let bot = Landing::parse("[bot]\nslug = \"acme-bot\"\n").unwrap();
        let allowed = Allowed {
            files: ["CHANGELOG.md".to_string()].into(),
            ..Allowed::default()
        };
        let changed = ["CHANGELOG.md".to_string()].into();
        assert!(!landing::is_landing(
            &landing_pr(),
            &bot,
            &allowed,
            &changed
        ));
        let pr = PullRequest {
            author: Some("acme-bot[bot]".into()),
            ..landing_pr()
        };
        assert!(landing::is_landing(&pr, &bot, &allowed, &changed));
    }

    #[test]
    fn the_pull_request_flags_are_parsed() {
        let argv = |l: &[&str]| l.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let flags = [
            "--pr-author",
            "soothfast-bot[bot]",
            "--head-ref",
            "bot/soothfast-update",
            "--head-repo",
            "acme/items",
            "--repo",
            "acme/items",
            "--verified-commits",
            "true",
        ];
        assert_eq!(parse_args(&argv(&flags)).unwrap().pr, landing_pr());
        let empty = parse_args(&argv(&["--pr-author", "", "--head-ref", ""])).unwrap();
        assert_eq!(empty.pr, PullRequest::default());
    }
}
