//! `ci regen`: regenerates the derived files a default-branch push lands and
//! prints which paths to land. It never commits or pushes.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;

use super::capture::{self, Regenerated};
use super::env::{CiEnv, Event};
use crate::config::Config;
use crate::{gate_lock, invoke, landing, sdk_config, spec_config, workspace};

const DEFAULT_BASELINE: &str = "base";
const SPEC_PATHS: [&str; 3] = ["*.yaml", "*.yml", "*.json"];
const UNCHANGED: &str = "paths=\nchanged=false\n";

/// Whether the bot regenerates the generated files of the run `env`
/// describes. The workflow regenerates in its gate job, which runs only in a
/// workspace with a package to gate.
pub(super) fn bot_regenerates(env: &CiEnv) -> Result<bool, String> {
    if !env.bot_regenerates() {
        return Ok(false);
    }
    let root = invoke::workspace_root().map_err(|e| e.to_string())?;
    Ok(!workspace::bench_crates("soothfast", Some(&root))?.is_empty())
}

/// Whether the bot regenerates the generated files of the run `env`
/// describes before they reach the default branch, as `bot_regenerates` does
/// for the default branch itself.
pub(super) fn regenerated_after_landing(env: &CiEnv) -> Result<bool, String> {
    if !env.regenerated_after_landing() {
        return Ok(false);
    }
    let root = invoke::workspace_root().map_err(|e| e.to_string())?;
    Ok(!workspace::bench_crates("soothfast", Some(&root))?.is_empty())
}

/// Where the bot regenerates what a skipped check compares.
pub(super) fn landing_note(env: &CiEnv) -> &'static str {
    if env.into_default_branch || env.event != Event::PullRequest {
        "regenerated on the default branch"
    } else {
        "regenerated once the stack lands on the default branch"
    }
}

/// What the repo configures for regeneration.
#[derive(Debug, Default, PartialEq)]
struct Inputs {
    baseline: String,
    changelog: bool,
    gated: Vec<String>,
    changelog_packages: Vec<String>,
    specs: Vec<String>,
    sdks: Vec<Sdk>,
    captures: Vec<Regenerated>,
    hook: Option<Hook>,
}

/// A package with `[[sdk]]` entries and the paths they write, from the
/// repository root.
#[derive(Debug, PartialEq)]
struct Sdk {
    package: String,
    paths: Vec<String>,
}

/// The adopter's own regeneration command and the pathspecs it may change.
#[derive(Debug, PartialEq)]
struct Hook {
    run: String,
    paths: Vec<String>,
}

#[derive(Debug, PartialEq)]
enum Step {
    Measure(String),
    Changelog(Vec<String>),
    SpecGen(String),
    SdkGen(String),
    Capture { package: String, paths: Vec<String> },
    Hook(String),
}

/// How regeneration touches the machine: the CLI's own commands, the hook,
/// and git.
trait Host {
    fn cli(&self, args: &[String]) -> i32;
    fn hook(&self, script: &str) -> i32;
    fn latest_tag(&self) -> Option<String>;
    fn changed(&self, paths: &[String]) -> bool;
    /// Puts `paths` back as they are committed.
    fn restore(&self, paths: &[String]);
    /// The accept files the work tree only removed from, as a baseline save
    /// absorbing accepts leaves them; `None` when it does more than remove.
    fn removed_accepts(&self) -> Option<Vec<String>>;
    /// Whether `path` matches a file that is not an accept file.
    fn stageable(&self, path: &str) -> bool;
    fn warn(&self, message: &str);
}

/// Entry point for `ci regen`: `[--paths-out FILE] [--baseline NAME]
/// [--no-changelog] [--probe]`.
pub fn run(env: &CiEnv, args: &[String]) -> i32 {
    let flags = match parse(args) {
        Ok(flags) => flags,
        Err(e) => return crate::arg_err(&e),
    };
    let vars: BTreeMap<String, String> = std::env::vars().collect();
    if flags.probe {
        return probe(env, &vars);
    }
    let inputs = match discover(&flags, &vars, &Process) {
        Ok(inputs) => inputs,
        Err(e) => return crate::arg_err(&e),
    };
    let report = match answers_itself(env, inputs.hook.as_ref()) {
        true => {
            eprintln!("regen: this push changed only regenerated files, nothing to regenerate");
            UNCHANGED.to_string()
        }
        false => match regenerate(&inputs, &Process) {
            Some(report) => report,
            None => return 1,
        },
    };
    print!("{report}");
    match flags.paths_out {
        Some(file) => match std::fs::write(&file, &report) {
            Ok(()) => 0,
            Err(e) => crate::arg_err(&format!("{}: {e}", file.display())),
        },
        None => 0,
    }
}

/// Whether the push being built is regeneration's own output landing.
/// Regenerating again could differ by a measured digit and land again,
/// without end.
fn answers_itself(env: &CiEnv, hook: Option<&Hook>) -> bool {
    let (Event::Push, Some(base)) = (env.event, &env.base) else {
        return false;
    };
    let Ok(root) = invoke::workspace_root() else {
        return false;
    };
    landing::generated_push(&root, base, hook.map_or(&[][..], |h| &h.paths))
}

/// `--probe`: prints whether this push only landed regenerated files, and the
/// bot's slug, without regenerating anything.
fn probe(env: &CiEnv, vars: &BTreeMap<String, String>) -> i32 {
    let Ok(root) = invoke::workspace_root() else {
        print!("generated=false\nbot=\n");
        return 0;
    };
    let hook = hook(vars).ok().flatten();
    let paths = hook.as_ref().map_or(&[][..], |h| &h.paths);
    let base = env.base.as_deref().filter(|_| env.event == Event::Push);
    print!("{}", landing::probe(&root, base, paths));
    0
}

#[derive(Debug, PartialEq)]
struct Flags {
    paths_out: Option<PathBuf>,
    baseline: String,
    changelog: bool,
    probe: bool,
}

fn parse(args: &[String]) -> Result<Flags, String> {
    let mut flags = Flags {
        paths_out: None,
        baseline: DEFAULT_BASELINE.to_string(),
        changelog: true,
        probe: false,
    };
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let mut value = || {
            it.next()
                .cloned()
                .ok_or_else(|| format!("{a} needs a value"))
        };
        match a.as_str() {
            "--paths-out" => flags.paths_out = Some(PathBuf::from(value()?)),
            "--baseline" => flags.baseline = value()?,
            "--no-changelog" => flags.changelog = false,
            "--probe" => flags.probe = true,
            other => return Err(format!("unknown regen argument {other:?}")),
        }
    }
    Ok(flags)
}

fn discover(
    flags: &Flags,
    vars: &BTreeMap<String, String>,
    host: &impl Host,
) -> Result<Inputs, String> {
    let root = invoke::workspace_root().map_err(|e| e.to_string())?;
    let config = Config::load(&root)?;
    let changelog_packages = config.changelog()?.packages;
    let gated = workspace::bench_crates("soothfast", Some(&root))?;
    let (_, specs) = spec_config::configured(&root)?;
    let mut sdks = Vec::new();
    for (package, dir) in workspace::member_dirs(Some(&root)).map_err(|e| e.to_string())? {
        let paths = sdk_paths(&root, &dir, &sdk_config::load(&dir)?);
        if !paths.is_empty() {
            sdks.push(Sdk { package, paths });
        }
    }
    let captures = capture::regenerated(&root, &config).unwrap_or_else(|e| {
        host.warn(&format!("no captured output regenerated: {e}"));
        Vec::new()
    });
    let hook = hook(vars)?;
    Ok(Inputs {
        baseline: flags.baseline.clone(),
        changelog: flags.changelog,
        gated,
        changelog_packages,
        specs,
        sdks,
        captures,
        hook,
    })
}

fn sdk_paths(root: &Path, dir: &Path, cfg: &sdk_config::SdkConfig) -> Vec<String> {
    let rel = dir.strip_prefix(root).unwrap_or(dir);
    cfg.entries
        .iter()
        .map(|e| rel.join(&e.out).display().to_string())
        .collect()
}

fn hook(vars: &BTreeMap<String, String>) -> Result<Option<Hook>, String> {
    let var = |k: &str| vars.get(k).filter(|v| !v.is_empty());
    let Some(run) = var("REGEN_RUN") else {
        return Ok(None);
    };
    let paths =
        var("REGEN_PATHS").ok_or("REGEN_RUN needs REGEN_PATHS, or nothing it changes can land")?;
    Ok(Some(Hook {
        run: run.clone(),
        paths: paths.split_whitespace().map(String::from).collect(),
    }))
}

/// The packages the changelog lists: `[changelog] packages`, else the gated
/// ones. With none, regeneration writes no changelog.
pub(crate) fn changelog_listed<'a>(packages: &'a [String], gated: &'a [String]) -> &'a [String] {
    match packages.is_empty() {
        true => gated,
        false => packages,
    }
}

/// The steps in order, each with the pathspecs it may change.
fn plan(inputs: &Inputs) -> Vec<(Step, Vec<String>)> {
    let mut steps = Vec::new();
    let listed = changelog_listed(&inputs.changelog_packages, &inputs.gated);
    if inputs.changelog && !listed.is_empty() {
        let measures = inputs.gated.iter().cloned().map(Step::Measure);
        steps.extend(measures.map(|step| (step, Vec::new())));
        let changelog = Step::Changelog(listed.to_vec());
        steps.push((changelog, vec!["CHANGELOG.md".to_string()]));
    }
    let mut spec_paths = SPEC_PATHS.map(String::from).to_vec();
    for spec in &inputs.specs {
        steps.push((Step::SpecGen(spec.clone()), std::mem::take(&mut spec_paths)));
    }
    for sdk in &inputs.sdks {
        steps.push((Step::SdkGen(sdk.package.clone()), sdk.paths.clone()));
    }
    for capture in &inputs.captures {
        let step = Step::Capture {
            package: capture.package.clone(),
            paths: capture.paths.clone(),
        };
        steps.push((step, capture.pages.clone()));
    }
    if let Some(hook) = &inputs.hook {
        steps.push((Step::Hook(hook.run.clone()), hook.paths.clone()));
    }
    steps
}

/// `path` as a git pathspec without whitespace, which the landing step splits
/// `paths=` on. `?` matches the character it stands in for.
fn pathspec(path: &str) -> String {
    path.replace(char::is_whitespace, "?")
}

/// Runs the plan and returns the `paths=` and `changed=` lines the landing
/// step reads, or `None` when a step failed. A failed capture only warns:
/// its pages are restored and left out, and the rest still lands.
fn regenerate(inputs: &Inputs, host: &impl Host) -> Option<String> {
    let mut paths = Vec::new();
    for (step, writes) in plan(inputs) {
        match (execute(&step, &inputs.baseline, host), &step) {
            (0, _) => paths.extend(writes.iter().map(|path| pathspec(path))),
            (_, Step::Capture { package, .. }) => {
                host.restore(&writes);
                host.warn(&format!(
                    "docs capture -p {package} failed, so its captured output stays as committed"
                ));
            }
            _ => return None,
        }
    }
    match host.removed_accepts() {
        Some(removed) => paths.extend(removed.iter().map(|path| pathspec(path))),
        None => leave_out_accepts(&mut paths, host),
    }
    let changed = !paths.is_empty() && host.changed(&paths);
    Some(format!("paths={}\nchanged={changed}\n", paths.join(" ")))
}

/// Excludes the accept files from `paths`, whose pathspecs may match them too.
fn leave_out_accepts(paths: &mut Vec<String>, host: &impl Host) {
    host.warn("the accepts changed by more than a removal, so none of them lands");
    // git add rejects a pathspec whose every match is excluded.
    paths.retain(|path| host.stageable(path));
    if !paths.is_empty() {
        paths.extend(exclude_accepts());
    }
}

fn exclude_accepts() -> [String; 2] {
    [gate_lock::DIR, gate_lock::LOCKFILE].map(|path| format!(":(exclude){path}"))
}

fn removed_accepts(root: &Path) -> Option<Vec<String>> {
    gate_lock::removals(root, "HEAD", None).ok().flatten()
}

fn stageable(root: &Path, path: &str) -> bool {
    let [records, lock] = exclude_accepts();
    let listed = [
        "ls-files",
        "--cached",
        "--others",
        "--exclude-standard",
        "--",
        path,
        &records,
        &lock,
    ];
    invoke::git_in(root, &listed).is_ok_and(|files| !files.is_empty())
}

fn execute(step: &Step, baseline: &str, host: &impl Host) -> i32 {
    let words = |list: &[&str]| -> Vec<String> { list.iter().map(|s| s.to_string()).collect() };
    match step {
        Step::Measure(pkg) => {
            host.cli(&words(&["measure", "-p", pkg, "--save-baseline", baseline]))
        }
        Step::Changelog(pkgs) => {
            let mut args = words(&["report", "changelog"]);
            for pkg in pkgs {
                args.extend(words(&["-p", pkg]));
            }
            if let Some(tag) = host.latest_tag() {
                args.extend(words(&["--against-ref", &tag]));
            }
            args.extend(words(&["--baseline", baseline]));
            host.cli(&args)
        }
        Step::SpecGen(pkg) => host.cli(&words(&["spec", "gen", "-p", pkg])),
        Step::SdkGen(pkg) => host.cli(&words(&["sdk", "gen", "-p", pkg])),
        Step::Capture { package, paths } => host.cli(&capture::args(package, paths)),
        Step::Hook(script) => host.hook(script),
    }
}

struct Process;

impl Host for Process {
    fn cli(&self, args: &[String]) -> i32 {
        match std::env::current_exe() {
            Ok(exe) => status(Command::new(exe).args(args)),
            Err(e) => {
                eprintln!("soothfast: {e}");
                2
            }
        }
    }

    fn hook(&self, script: &str) -> i32 {
        let Ok(exe) = std::env::current_exe() else {
            return 2;
        };
        let mut cmd = Command::new("bash");
        cmd.args(["-euo", "pipefail", "-c", script])
            .env("SOOTHFAST", exe);
        status(&mut cmd)
    }

    fn latest_tag(&self) -> Option<String> {
        let out = Command::new("git")
            .args(["describe", "--tags", "--abbrev=0"])
            .output()
            .ok()?;
        let tag = String::from_utf8(out.stdout).ok()?;
        Some(tag.trim().to_string()).filter(|t| out.status.success() && !t.is_empty())
    }

    fn changed(&self, paths: &[String]) -> bool {
        Command::new("git")
            .args(["status", "--porcelain", "--"])
            .args(paths)
            .output()
            .is_ok_and(|o| !o.stdout.is_empty())
    }

    fn restore(&self, paths: &[String]) {
        status(Command::new("git").args(["checkout", "--"]).args(paths));
    }

    fn removed_accepts(&self) -> Option<Vec<String>> {
        removed_accepts(Path::new("."))
    }

    fn stageable(&self, path: &str) -> bool {
        stageable(Path::new("."), path)
    }

    fn warn(&self, message: &str) {
        println!("::warning::{message}");
    }
}

fn status(cmd: &mut Command) -> i32 {
    match cmd.status() {
        Ok(s) => s.code().unwrap_or(1),
        Err(e) => {
            eprintln!("soothfast: {e}");
            2
        }
    }
}

#[cfg(test)]
mod tests;
