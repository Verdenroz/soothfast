//! `cargo soothfast` — CLI entry point.
//!
//! Subcommands: `measure` (bench or buildcost backends, baseline save),
//! `import` (other harnesses' results as runs and baselines),
//! `gate` (baseline / merge-base worktree / ratchet comparison with
//! thresholds + triage artifacts), `trend append|render`, `coverage`,
//! `docs`, `spec`, `sdk`, `report`, `site`, `bump`, and `mcp`.
//! Fully synchronous; everything is subprocess + file I/O.

mod agreement;
mod baseline_merge;
mod benchexe;
mod binstore;
mod buildcost;
mod buildstamp;
mod bump;
mod cache;
mod ci;
mod codekey;
mod config;
mod coverage;
mod coverage_executed;
mod coverage_features;
mod coverage_fixtures;
mod coverage_lang;
mod coverage_report;
mod coverage_spec;
mod cpu;
mod docs;
mod docs_binds;
mod docs_claims;
mod docs_generated;
mod docs_stats;
mod docs_support;
mod every_package;
mod gate;
mod gate_lock;
mod gate_save;
mod glob;
mod headrun;
mod import;
mod init;
mod invoke;
mod itemcache;
mod itemreuse;
mod jumptable;
mod labels;
mod landing;
mod lanes;
mod linkmap;
mod mcp;
mod plan;
mod prebuild;
mod project_surface;
mod proposal;
mod refrun;
mod refsurface;
mod report;
mod runcache;
mod rustdoc_inputs;
mod rustdocstore;
#[cfg(test)]
mod schema_check;
#[cfg(test)]
mod schema_drift;
mod sdk;
mod sdk_build;
mod sdk_config;
mod seed;
mod site;
mod spec;
mod spec_config;
mod spec_gate;
mod spec_gen;
mod spec_html;
mod spec_probe;
mod spec_router;
mod status;
mod store;
mod tagref;
mod test;
mod trend;
mod unitgraph;
mod unmeasured;
mod verdict;
mod workspace;

use invoke::CommonArgs;

const USAGE: &str = "\
usage: cargo soothfast <command>
       cargo soothfast --version

commands:
  init     [-p PKG]... [--check] [--force] [--no-bot] [--labels] [--no-labels]
           [--dev-profile] [--internals] [--dir D]
           [--runner-labels A,B] [--no-test] [--pin REF]
           [--ecosystem rust|gradle|maven|python|node] [--bench-cmd CMD]
           [--bench-out PATH] [--from FORMAT]
           (writes the soothfast CI workflow, soothfast.toml and .gitignore
           entry; --dir D makes the other-language flags apply to the
           project in D, which a repo with several ecosystems saves as
           [[project]] tables; --runner-labels A,B saves
           [runner] labels, --no-test saves [test] ci = false, and --pin REF
           makes the workflow use that soothfast commit; -p gives PKG a soothfast bench target, and --internals also
           gives it the optional soothfast dependency that in-crate benches
           need; --check reports
           drift and writes nothing; the bot, on unless --no-bot, lands
           regenerated files and acts on pull request labels as
           soothfast-bot, and implies --labels, which saves [bot] labels = true
           and accept = true, adds the labels job
           and creates the soothfast labels with gh, named as [bot]
           configures them; --no-labels skips all three; a cargo workspace
           with no [profile.dev] debug setting gets advice for a faster dev
           and test debuginfo profile, which --dev-profile writes)
  bump     [--to VERSION] [--check]
           (moves every soothfast pin in the repository to one release, the
           running CLI's unless --to names another: soothfast* requirements
           in Cargo.toml and their Cargo.lock entries, workflow uses: refs of
           any <owner>/soothfast with their # vX.Y.Z comments, soothfast_ref
           inputs and literal cargo-soothfast install versions; prints a line
           per file changed. --check changes nothing, works offline, prints
           file:line  found X, want Y per stale pin and exits 1 when any)
  labels   [--ref REF] [--role merge|update|ignore|perf-accepted]
           (prints the label names [bot] in soothfast.toml configures, as
           role<TAB>name lines or, with --role, one name per line; --ref
           reads soothfast.toml as committed at REF, which is how the gate
           takes the waiver names from the base branch)
  cache    merge --from DIR
           (folds a restored .soothfast cache layout in DIR into this
           project's: items keep the entries of both, runs and link maps are
           copied when absent)
  ci       [KIND [ARGS]] [--event pull_request|push|other] [--base REF]
           [--results DIR]
           (runs one CI job the way the workflow does and records its verdict
           in DIR, read from the runner's environment unless a flag says
           otherwise; with no KIND, every kind that applies to the event, in
           order, stopping at the first failure)
  ci       test [--all] [--project DIR [--suite S] [--toolchain T] [--name N]]
           [cargo test args...]
           (the workflow's test job: --base from the event, else every
           package; --project tests one project outside the workspace)
  ci       gate [-p PKG]... [--shard I/N] [--save-baseline NAME]
           [--accepted LABEL] [--features F] [--against REF]
           (the workflow's gate job, one package at a time, every package
           with a soothfast bench target without -p: a pull request gates
           against its base, a default-branch push records HEAD against its
           parent; --accepted waives regressions, never errors, and the
           comment lands in DIR/gate-comment.md)
  ci       docs [-p PKG]... [--no-claims | --claims-only] [--baselines DIR [--expect-shards N] [--plan FILE]]
           (the workflow's docs job: merges the gate legs' baselines in DIR,
           then runs docs check against the pull request's base or the
           previous commit; with no --baselines it checks against whatever
           baseline exists locally)
  ci       gate-import [--project DIR [--name N]] [--accepted LABEL]
           (the perf gate of a [[project]] with a benchmark command: benches
           the head and, on a pull request, its merge base, and gates the
           imported results; every project when none is named, exiting with
           the worst; --accepted waives a regression, never an error)
  ci       spec [-p PKG]...
           (the workflow's spec checks, one record per package, spec-PKG:
           spec gen --check for a generated spec, spec gate against the
           pull request's base or --base, spec check for a hand-written
           spec and sdk gen --check for an SDK; every step runs and the
           exit code is the worst, but a finding of spec gate or spec
           check is advisory and exits 0 unless [ci] enforce names spec;
           with no -p, every package with a [[spec]] entry)
  ci       proto [-p PKG]...
           (spec check-proto for each package, recorded as proto-PKG; with
           no -p, every package with a [[proto]] entry)
  ci       coverage [-p PKG]...
           (coverage report --check for each package, recorded as coverage-PKG;
           with no -p, every workspace library; fails only on a minimum the
           package sets)
  ci       capture [-p PKG]...
           (docs capture --check for each package, recorded as capture-PKG;
           with no -p, every docs package)
  ci       site [--out DIR]
           (docs build into DIR, default target/soothfast-site, against the
           head baseline when one exists; only when soothfast.toml has a
           [site] table; recorded as site)
  ci       verdict [--expect NAME:KIND]... [--accepted LABEL] [--out FILE]
           (merges the records under the results directory into the pull
           request comment body, written to FILE or <results>/verdict-comment.md;
           exits 1 on an error, a missing expected record, or a regression
           no --accepted label waives)
  ci       regen [--paths-out FILE] [--baseline NAME] [--no-changelog] [--probe]
           (regenerates the changelog (--no-changelog skips it), generate-mode specs and SDKs the
           project configures, then REGEN_RUN with REGEN_PATHS; prints
           paths= and changed= lines for the landing step, and writes them
           to FILE; never commits; --probe regenerates nothing and prints
           generated= (this push only landed regenerated files) and bot=
           (the bot's App slug))
  ci       build LANE [-p PKG]... [--docs PKG]... [--spec PKG[:TARGET]]...
           [--changelog PKG]... [--shards N] [--stage DIR] [--plan-out FILE]
           [--listing-out FILE]
           (the workflow's build-once job: `prebuild --only LANE` for the
           packages named, -p for bench, --spec for routes, --docs and
           --spec for rustdoc; with none named, bench builds the gated
           packages, routes every package with a [[spec]] entry, and rustdoc
           the docs packages and those that generate a spec; on a push the
           bot regenerates, rustdoc also builds the changelog's packages,
           or those --changelog names; --shards
           counts only on a pull request; --plan-out adds each package's
           items to a plan file; --listing-out writes the checksum of
           .soothfast/bins before and after)
  plan     [--github]
           (prints the jobs the reusable workflow runs, read from the
           [[project]] tables of soothfast.toml and the cargo workspace;
           --github prints $GITHUB_OUTPUT lines)
  prebuild [-p PKG]... [--features F] [--against-ref REF] [--no-reuse-base]
           [--docs PKG]... [--docs-features F] [--docs-paths PATH...]
           [--changelog PKG]... [--spec PKG[:TARGET]]...
           [--only bench|routes|rustdoc]...
           (builds into the stores what a later job reads and nothing else:
           HEAD's bench executables and link maps for the -p packages, the
           merge-base's too unless the run cache holds its run, the routes
           executables of the --spec packages and rustdoc JSON for --docs
           when the docs `docs check` scans (--docs-paths, else the [docs]
           paths) bind a Rust item, and for the --spec packages that
           generate a spec; a --spec package's target and features and a
           --docs package's features come from its [package.NAME] tables
           unless :TARGET, --features or --docs-features names them; prints
           what it built against what was already stored)
  import   --from jmh|pyperf|pytest-benchmark|vitest FILE [--prefix P]
           (--save-baseline NAME | --out FILE)
           [--failed [--save-failed] [--base-results FILE] [--prior-baseline NAME]]
           (turns another harness's benchmark results into walltime items
           named PREFIX::NAME; the prefix defaults to the format; --failed
           writes no numbers, only a gate-failed entry naming FILE's items,
           else the merge-base results', else the prefix's ids in the prior
           baseline; with none, claims on the prefix's items fail;
           --save-failed lists them as save-failed instead, for a passing
           gate whose numbers could not be saved; the flags need --failed)
  measure  [-p PKG] [--filter S] [--backend auto|all|walltime|alloc|perfcnt|callgrind|buildcost]
           [--samples N] [--walltime-budget SECS] [--features F] [--features-matrix \"default;full\"]
           [--target NAME] [--save-baseline NAME] [--no-reuse]
           [--no-item-cache] [--no-cache] [-j N] [--cpu default|portable|NAMES]
           (--filter takes substrings, `|` alternatives and `^`/`$` anchors;
           --no-cache is --no-reuse plus --no-item-cache; -j N goes to cargo)
           (under callgrind, reuses the counts stored for this bench binary
           and measures only timing again; --no-reuse measures in full;
           --no-item-cache measures every item rather than reusing those
           whose executed code a stored measurement already covers)
  gate     [-p PKG] [--filter S] [--backend B] [--samples N] [--walltime-budget SECS] [--features F]
           [--baseline NAME] [--ratchet NAME] [--against-ref REF] [--deps]
           [--features-matrix M] [--target NAME] [--save-baseline NAME]
           [--codegen-units N|inherit] [--no-reuse-base] [--allow-gone]
           [--allow-harness-change] [--no-item-cache] [-j N] [--cpu default|portable|NAMES]
           (--save-baseline persists the head run after a pass, listing
           walltime another run measured as unmeasured; a failed or errored
           gate lists its items as gate-failed; with --shard the file holds
           that shard's items only)
           (--allow-harness-change passes a run whose reference could not be
           pinned to HEAD's soothfast, where the delta may be the harness)
           (--codegen-units pins both sides' partitioning; default 1)
           (--cpu names the CPU features callgrind hides beyond AVX-512:
           default, portable, or comma-separated glibc feature names)
           (--no-reuse-base re-measures the reference instead of reusing it)
  gate     --import FORMAT FILE [--prefix P] [--walltime hard|advisory] [--allow-gone]
           (--baseline NAME | --reference-import FORMAT FILE)
           (gates an imported run without building or measuring, so it works
           outside a cargo workspace; walltime is the only metric)
  gate     accept -p PKG --against-ref REF --justification \"...\"
           [--only ID]... [--headroom PCT]
           (records currently-failing benches under soothfast.lock.d/gate/, one
           new file per bench, as a reviewed one-time ceiling; gate reports
           them ACPT, not FAIL, until a real baseline absorbs the new cost
           and the record is deleted)
           (--headroom PCT also records passing metrics within PCT points of
           the threshold, past measurement noise, on the same reviewed
           change; --only names outside the recordable set are skipped, not
           fatal, and the command still exits 3, not 0, if any were)
  gate     migrate
           (moves every soothfast-gate.lock entry into a record under
           soothfast.lock.d/gate/ and deletes the file)
  baseline merge --into NAME [--expect N] [--packages \"A B\"] [--not-gated EVENT]
           [--plan FILE]... FILE...
           (one baseline from exactly these files: the shard baselines of
           one gate split N ways, plus imported ones; a shard that saved
           nothing leaves its items unmeasured, named from the --plan files;
           --not-gated EVENT lists each package no file accounts for as
           not-gated-on-event; exits 2 on a corrupt file or a plan file
           passed as a baseline, 3 on a file from another split)
  baseline mark --into NAME -p PKG --reason REASON [--detail TEXT] [--features F]
           (marks PKG unmeasured for REASON, naming the items its bench binary
           lists when it builds; fails when it cannot list them)
  baseline plan --out FILE -p PKG [--features F]
           (adds PKG's bench listing to plan FILE, which `baseline merge
           --plan FILE` reads to name the items of a leg that saved nothing;
           lists the stored executable, or, without --features, one already
           built when the store cannot hold it, and never builds)
  trend    append [-p PKG] [--from-baseline NAME] | render
           (--from-baseline reads a saved baseline instead of re-measuring)
  verdict  record --name N --kind rust|import|docs|test|check --exit CODE --output FILE
           [--seconds S] [--out FILE]
  verdict  merge DIR --out FILE [--accepted LABEL] [--expect NAME:KIND]..
           (one job's result, then the pull request's single comment;
           exits 1 on a regression or error)
  docs     check|accept|gen-tests -p PKG [--baseline NAME] [--skip-claims | --binds-only | --claims-only | --no-claims] [--allow-gone] [--features F] [PATHS...]
           (--allow-gone: accept drops locked binds no page binds; no PATHS)
           (check --against-ref REF: a claim the merge-base made unchanged,
           on an item the baseline lists as unmeasured, is reported not
           evaluated; any other claim with no measurement fails)
  docs     migrate
           (moves every soothfast.lock entry into soothfast.lock.d/docs)
  docs     capture -p PKG [--check] [PATHS...]
  docs     diff -p PKG --against-ref REF [--features F]
  docs     reference -p PKG [--baseline NAME] [--features F] [--out DIR]
  docs     routes -p PKG [--baseline NAME] [--features F] [--target NAME] [--out DIR]
  docs     build [--baseline NAME] [--out DIR]   (static site from soothfast.toml [site])
  docs     serve [--baseline NAME] [--addr HOST:PORT]   (dev server + live reload)
  docs     gh-deploy [--baseline NAME] [--branch NAME] [--remote NAME] [--message MSG]
           (build + publish to a gh-pages-style branch, replaces `mkdocs gh-deploy`)
  coverage measure|docs [-p PKG] [--min PCT] [--features F]
  coverage features -p PKG [--json] [--max-outside N]   (public items behind features the
           gate never builds)
  coverage report -p PKG [-p PKG]... [--features F] [--json]   (per-item documented,
           documented+ and declared-measured; --dir D --lang L reports documented only)
  coverage spec -p PKG [--min PCT] [--json]   (each route and tool: in the committed spec, probed)
  coverage docs --dir D --lang L [--min PCT]   (Kotlin, Java, Python, TS/JS symbols; reads
           [[project]] dir/ecosystem from soothfast.toml when no -p or --dir is given)
  spec     gen [-p PKG] [--features F] [--check]
  spec     gate [-p PKG] [--base REF] [--allow-breaking]
  spec     check [-p PKG] [--features F] [--target NAME]
  spec     check-proto -p PKG [--proto FILE --message NAME --source FILE --struct NAME]
           (reconciles a .proto message's fields against a Rust struct's
           #[prost(..)] fields by tag — for consumed, not served, wire formats)
  spec     html -p PKG [--features F] [--target NAME] [--out DIR]
           (renders every generate-mode spec file — OpenAPI/AsyncAPI/MCP —
           as a themed docs-site page; default --out is docs/api)
  sdk      gen [-p PKG] [--features F] [--target NAME] [--check]
  sdk      build -p PKG [--target TRIPLE].. [--bench NAME] [--debug]
           (cross-compiles the embedded server and stages it per ecosystem;
           note --target is a Rust triple here, so name the bench --bench)
  sdk      gate [-p PKG] [--base REF] [--allow-breaking]   (alias of spec gate:
           the SDK surface is the linked generate-mode spec surface)
  sdk      publish -p PKG [--only LANG] [--dry-run]   (refuses stale output;
           python publishes via `uv build` + `uv publish`)
  report   render [--out DIR] [--baseline NAME]
  report   changelog -p PKG [-p PKG ...] [--against-ref REF] [--features F]
           [--bot-author NAME]
           (no --against-ref: first release, lists the surface it ships)
  test     [--base REF | --all] [--no-cache] [--no-doc] [cargo test args...] [-- test args...]
           (drop-in for `cargo test`: builds and runs only the packages a change
           can affect, and skips test binaries whose code and inputs match a
           stored pass; doc tests always run)
  status   [--all] [--json]
           (reads what is already on disk and in git, runs nothing, and prints
           one line per subject: ok, stale, failed or missing, with the command
           that addresses it; ok lines collapse into a count unless --all;
           --json prints the rows as an array of state, subject, detail, fix;
           exits 1 when any row needs action)
  mcp      -p PKG [--baseline NAME] [--features F]   (agent-facing server on stdio)

With no -p and a [package.NAME] table in soothfast.toml, measure, gate,
coverage measure, spec gen|gate|check and sdk gen|gate run once for every
workspace member that qualifies (a bench target, or a [[spec]] / [[sdk]]
entry in the package's own soothfast.toml), in name order, each under a
`soothfast: package NAME` line, exiting with the worst code. Without such tables, -p is as before.

`--features F` builds the bench binary / rustdoc surface with those cargo
features enabled (feature-gated items are otherwise invisible).

`--bench NAME` (also spelled `--target NAME` everywhere except `sdk build`,
where cargo's meaning of `--target` wins) picks the `[[bench]]` target to
link the registry from (default \"soothfast\"). Lets `spec check` read
`#[route]` markers from a target separate from the one `measure`/`gate` use
for perf benches, e.g. `benches/soothfast-routes.rs` (target
\"soothfast-routes\") instead of overloading a single `benches/soothfast.rs`.
";

fn main() {
    std::process::exit(run());
}

fn run() -> i32 {
    let mut args = std::env::args();
    let argv0 = args.next().unwrap_or_default();
    if test::rustdoc::invoked_as(&argv0) {
        return test::rustdoc::run(&argv0, &args.collect::<Vec<_>>());
    }
    dispatch(args.collect())
}

fn dispatch(mut argv: Vec<String>) -> i32 {
    // Invoked as `cargo soothfast ...` cargo passes "soothfast" as argv[1].
    if argv.first().map(String::as_str) == Some("soothfast") {
        argv.remove(0);
    }
    let Some(cmd) = argv.first().cloned() else {
        eprint!("{USAGE}");
        return 2;
    };
    if cmd != "init"
        && wants_help(&argv[1..])
        && let Some(usage) = command_usage(&cmd)
    {
        print!("{usage}");
        return 0;
    }
    if let Some(rc) = every_package::dispatch(&argv) {
        return rc;
    }
    let rest = &argv[1..];
    match cmd.as_str() {
        "measure" => cmd_measure(rest),
        "init" => init::run(rest),
        "bump" => bump::run(rest),
        "labels" => labels::run(rest),
        "plan" => plan::run(rest),
        "prebuild" => prebuild::run(rest),
        "cache" => cache::run(rest),
        "ci" => ci::run(rest),
        "import" => import::run(rest),
        "gate" => gate::run(rest),
        "baseline" => baseline_merge::run(rest),
        "trend" => trend::run(rest),
        "verdict" => verdict::run(rest),
        "docs" => docs::run(rest),
        "coverage" => coverage::run(rest),
        "spec" => spec::run(rest),
        "sdk" => sdk::run(rest),
        "report" => report::run(rest),
        "mcp" => mcp::run(rest),
        "status" => status::run(rest),
        "test" => test::run(rest),
        test::shim::SUBCOMMAND => test::shim::run(rest),
        "help" | "--help" | "-h" => {
            print!("{USAGE}");
            0
        }
        "version" | "--version" | "-V" => {
            println!("{}", version_line());
            0
        }
        other => {
            eprintln!("unknown command {other:?}\n{USAGE}");
            2
        }
    }
}

/// `--help` or `-h` among a command's own arguments, before any `--` that
/// hands the rest to cargo or the test binary.
fn wants_help(args: &[String]) -> bool {
    args.iter()
        .take_while(|a| *a != "--")
        .any(|a| a == "--help" || a == "-h")
}

/// The lines of [`USAGE`] that describe `cmd`, under the usage header.
fn command_usage(cmd: &str) -> Option<String> {
    let mut lines = Vec::new();
    let mut inside = false;
    for line in USAGE.lines() {
        if let Some(entry) = line.strip_prefix("  ").filter(|l| !l.starts_with(' ')) {
            inside = entry.split_whitespace().next() == Some(cmd);
        } else if !line.starts_with("   ") {
            inside = false;
        }
        if inside {
            lines.push(line);
        }
    }
    (!lines.is_empty())
        .then(|| format!("usage: cargo soothfast {cmd} ...\n\n{}\n", lines.join("\n")))
}

struct MeasureArgs {
    common: CommonArgs,
    save: Option<String>,
    matrix: String,
    reuse: bool,
}

fn parse_measure(args: &[String]) -> Result<MeasureArgs, String> {
    let mut out = MeasureArgs {
        common: CommonArgs::default(),
        save: None,
        matrix: String::from("default"),
        reuse: true,
    };
    let mut it = args.iter();
    while let Some(a) = it.next() {
        if out.common.try_parse(a, &mut it) {
            continue;
        }
        match a.as_str() {
            "--save-baseline" => match it.next() {
                Some(n) => out.save = Some(n.clone()),
                None => return Err("--save-baseline needs a name".into()),
            },
            "--no-reuse" => out.reuse = false,
            "--no-cache" => {
                out.reuse = false;
                out.common.no_item_cache = true;
            }
            "--features-matrix" => match it.next() {
                Some(m) => out.matrix = m.clone(),
                None => return Err("--features-matrix needs combos like \"default;full\"".into()),
            },
            other => return Err(format!("unknown measure arg {other:?}")),
        }
    }
    if let Some(f) = &out.common.filter {
        soothfast_registry::filter::validate(f)?;
    }
    Ok(out)
}

fn cmd_measure(args: &[String]) -> i32 {
    let MeasureArgs {
        mut common,
        save,
        matrix,
        reuse,
    } = match parse_measure(args) {
        Ok(a) => a,
        Err(e) => return arg_err(&e),
    };

    if let Err(e) = config::apply(&mut common, config::Group::Gate) {
        return arg_err(&e);
    }
    if save.is_some() && common.backend.as_deref() != Some("buildcost") {
        match gate_save::save_package(&common, || gate_save::bench_packages(&common)) {
            Ok(pkg) => common.pkg = Some(pkg),
            Err(e) => return arg_err(&e),
        }
    }

    // buildcost is CLI-side (no bench binary); everything else runs the runner.
    let run = if common.backend.as_deref() == Some("buildcost") {
        let Some(pkg) = common.pkg.clone() else {
            return arg_err("--backend buildcost requires -p PKG");
        };
        let target_dir = match invoke::buildcost_target_dir() {
            Ok(d) => d,
            Err(e) => return arg_err(&e.to_string()),
        };
        match buildcost::measure(&pkg, &matrix, Some(&target_dir)) {
            Ok(r) => r,
            Err(e) => {
                eprintln!("soothfast: {e}");
                return 1;
            }
        }
    } else {
        let run = match headrun::measure(&common, reuse) {
            Ok(r) => r,
            Err(e) => {
                eprintln!("soothfast: {e}");
                return 1;
            }
        };
        if let Some(b) = &run.gating_backend {
            println!("env: gating backend = {b}");
        }
        if let Some(noise) = run.noise_pct {
            println!("calibration: walltime A/A noise floor {noise:.2}%");
        }
        for (id, item) in &run.items {
            if let Some(i) = item.instructions {
                println!(
                    "{id:<44} perfcnt   instructions={i} cycles={} cache_refs={}",
                    item.cycles.unwrap_or(0),
                    item.cache_refs.unwrap_or(0)
                );
            }
            if let Some(ir) = item.ir {
                println!("{id:<44} callgrind ir={ir}");
            }
            if let Some(m) = item.median_ns {
                println!(
                    "{id:<44} walltime  median={m:>12.1}ns  mad={:>8.1}  p99={:.1}ns",
                    item.mad_ns.unwrap_or(0.0),
                    item.p99_ns.unwrap_or(0.0)
                );
            }
            if let (Some(a), Some(b)) = (item.allocs, item.bytes) {
                println!("{id:<44} alloc     allocs={a} bytes={b}");
            }
            if let (Some(p), Some(w)) = (item.polls, item.wakes) {
                println!("{id:<44} asyncexec polls={p} wakes={w}");
            }
        }
        run
    };

    let mut assertion_failures = 0;
    for a in &run.assertions {
        let verdict = if a.ok { "assert ok  " } else { "assert FAIL" };
        if !a.ok {
            assertion_failures += 1;
        }
        println!("{verdict} {} {}: {}", a.id, a.kind, a.detail);
    }
    println!("measured {} item(s)", run.items.len());

    if assertion_failures > 0 {
        // Never persist a run that violates its own claims: a saved baseline
        // would ratify the regression and the next gate would pass on it.
        if save.is_some() {
            eprintln!(
                "soothfast: refusing to save baseline: {assertion_failures} assertion failure(s)"
            );
        }
        println!("measure: {assertion_failures} assertion failure(s)");
        return 1;
    }
    if let Some(name) = save {
        match invoke::save_baseline(&name, &run, invoke::SaveScope::of(&common)) {
            Ok(path) => println!("baseline saved: {}", path.display()),
            Err(e) => {
                eprintln!("soothfast: failed to save baseline: {e}");
                return 1;
            }
        }
    }
    0
}

fn version_line() -> String {
    format!("cargo-soothfast {}", env!("CARGO_PKG_VERSION"))
}

fn arg_err(msg: &str) -> i32 {
    eprintln!("soothfast: {msg}\n{USAGE}");
    2
}

#[cfg(test)]
mod tests {
    use super::*;

    fn argv(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn help_prints_only_the_commands_own_usage() {
        let gate = command_usage("gate").unwrap();
        assert!(gate.contains("  gate     accept -p PKG"), "{gate}");
        assert!(!gate.contains("  docs "), "{gate}");
        let docs = command_usage("docs").unwrap();
        assert!(docs.contains("  docs     check|accept|gen-tests"), "{docs}");
        assert!(!docs.contains("  gate "), "{docs}");
        assert!(command_usage("nope").is_none());
    }

    #[test]
    fn help_after_a_double_dash_belongs_to_the_test_binary() {
        assert!(wants_help(&argv(&["accept", "--help"])));
        assert!(wants_help(&argv(&["-p", "x", "-h"])));
        assert!(!wants_help(&argv(&["-p", "x", "--", "--help"])));
        assert_eq!(dispatch(argv(&["soothfast", "gate", "--help"])), 0);
    }

    #[test]
    fn measure_accepts_no_cache_and_jobs() {
        let a = parse_measure(&argv(&["--no-cache", "-j", "4", "--filter", "a|b"])).unwrap();
        assert!(!a.reuse);
        assert!(a.common.no_item_cache);
        assert_eq!(a.common.jobs.as_deref(), Some("4"));
        assert_eq!(a.common.filter.as_deref(), Some("a|b"));
        assert!(parse_measure(&argv(&["--bogus"])).is_err());
    }

    #[test]
    fn version_is_accepted_directly_and_after_cargos_subcommand() {
        for args in [
            argv(&["--version"]),
            argv(&["-V"]),
            argv(&["version"]),
            argv(&["soothfast", "--version"]),
        ] {
            assert_eq!(dispatch(args), 0);
        }
        let line = version_line();
        let version = line.strip_prefix("cargo-soothfast ").unwrap();
        let version = version
            .split_once('-')
            .map_or(version, |(release, _)| release);
        let parts: Vec<&str> = version.split('.').collect();
        assert_eq!(parts.len(), 3, "{line}");
        assert!(parts.iter().all(|p| p.parse::<u32>().is_ok()), "{line}");
    }
}
