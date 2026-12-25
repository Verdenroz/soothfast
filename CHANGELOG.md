# Changelog

## Unreleased (draft vs v0.17.1)

<!-- soothfast:notes -->
<!-- ### Overview -->
<!-- What this release means for someone using it. One paragraph. -->

<!-- ### Upgrade notes -->
<!-- What a consumer has to do. "Nothing" is a useful answer. -->
<!-- /soothfast:notes -->



## 0.17.1 - 2026-12-25

<!-- soothfast:notes -->
### Overview
A release for teams whose gate fails on walltime although the benched work did
not grow. A walltime fail is now a SOFT warning when the counters show the same
or less work: instructions and Ir each went down or rose by at most 1% (or by at
most 150 on small benches), and allocation counts and bytes did not go up. At
least one of instructions and Ir has to be measured on both sides. In 0.17.0
they had to sit within 0.5% (or 150) either way and allocations had to match
exactly, so a bench that got cheaper, or an async bench whose Ir drifts about
0.7% on identical code, could still fail on a slow clock.

### Upgrade notes
- Nothing beyond raising the version. No accept, lock file or config key
  changes. Coming from 0.16.0 or older, follow the 0.17.0 upgrade notes too.
- A real slowdown that adds at most 1% instructions and no allocations now only
  warns on walltime. The thresholds themselves are unchanged: instructions, Ir
  and allocations still fail past +5%.
- A perfcnt run is now stored for reuse when two readings of its instruction
  counts agree within 1%, up from 0.5%. The noise floor of `gate accept
  --headroom` stays at 1.5%.
<!-- /soothfast:notes -->

### 🐛 Fixes

- gate: Soften walltime on less or near-flat work (#673)


## 0.17.0 - 2026-12-24

<!-- soothfast:notes -->
### Overview
A release for teams whose pull requests keep conflicting in the soothfast lock
files. `gate accept` and `docs accept` now write one small file per bench and
per bind under `soothfast.lock.d/`, so two branches that accept different
things merge with plain git, on GitHub's merge button too. Accepts of the same
bench from two branches are judged one at a time and never added up. An accept
stops applying once its reference has become cheaper than the one it was
reviewed against. A writer can now also accept from the pull request itself:
with `[bot] accept = true` the verdict comment offers a `/soothfast accept`
command, and soothfast-bot commits the files once the command is posted with a
reason. `cargo soothfast init` turns it on in a repository it sets up, and it
stays off everywhere else until the key is added. Merge and update labels now
work on a fork that is behind on workflow files, and the bot comments with
GitHub's reason when a merge is refused. Bench executables that a run is still
using are no longer evicted from the binary store, and feature unification
works when cargo is told to colour its output.

### Upgrade notes
- Raise the version everywhere before accepting anything with this CLI: the
  installed `cargo-soothfast`, the crates, and the `uses:` pins with
  `soothfast_ref`. An older CLI does not read `soothfast.lock.d/gate/`, so it
  fails a regression accepted there. For docs binds it fails `docs check` and
  asks for an upgrade.
- Existing `soothfast-gate.lock` and `soothfast.lock` entries keep working and
  nothing has to move. `cargo soothfast gate migrate` and `cargo soothfast docs
  migrate` move them into the folder in one go. Commit `soothfast.lock.d/`, and
  keep the `soothfast.lock` stub that `docs migrate` leaves. A
  `soothfast.lock` in format v1 needs `docs accept` instead.
- To accept from a comment, set `accept = true` under `[bot]` last, after the
  pins are raised. `cargo soothfast init` writes it with a new `[bot]` table.
  It leaves an existing table alone and prints a reminder, so add the key there
  by hand.
- The hosted bot is ready for that key. A self-hosted broker has to run this
  release first, because an older one refuses the unknown key and stops acting
  on labels too. Until it is updated, remove the line `init` writes. Its App
  needs the Issue comment event with Issues: Read-only, and Actions: Read-only.
  Docs binds can be accepted from a comment only after `docs migrate`.
- The offer comes from the reusable `run.yml`. `soothfast-gate.yml` and a plain
  `action.yml` setup do not show it.
- A self-hosted App needs Workflows: Read and write for labels to land a fork
  that is behind on workflow files.
- `soothfast-docs` changed its `lockfile` API to read and write the folder.
<!-- /soothfast:notes -->

### ✨ Features

- Turn comment accepts on in init (#684)
- Accept regressions from a pull request comment (#680)
- Record each gate accept in its own file (#678)
- Lock each docs bind in its own file (#677)

### 🐛 Fixes

- Let labels land forks behind on workflow files (#675)
- Keep bench executables a run is using (#674)
- invoke: Read cargo tree output uncoloured (#670)

### 🔧 Internal

- Count instructions when measuring baselines (#676)

---

### 🔍 API surface

```
# soothfast-docs
ADDED    soothfast_docs::lockfile::Accepted
ADDED    soothfast_docs::lockfile::Entry
ADDED    soothfast_docs::lockfile::FOLDER
ADDED    soothfast_docs::lockfile::accept
ADDED    soothfast_docs::lockfile::file_name
ADDED    soothfast_docs::lockfile::folder::Entry
ADDED    soothfast_docs::lockfile::folder::FOLDER
ADDED    soothfast_docs::lockfile::folder::file_name
ADDED    soothfast_docs::lockfile::format_advice
ADDED    soothfast_docs::lockfile::migrate
ADDED    soothfast_docs::lockfile::present
REMOVED  soothfast_docs::lockfile::comparable
REMOVED  soothfast_docs::lockfile::merge
REMOVED  soothfast_docs::lockfile::write
CHANGED  soothfast_docs::lockfile::Lock (signature)
CHANGED  soothfast_docs::lockfile::read (body)
```


## 0.16.0 - 2026-12-20

<!-- soothfast:notes -->
### Overview
A release for repositories that stack pull requests, raise their MSRV past
1.99, page through generated SDK clients or gate on a busy self-hosted pool.
soothfast-bot now recognises a stack layer. A merge label on an upper layer is
held in one comment and takes effect when GitHub retargets the layer onto the
default branch, as long as the head has not moved. The bottom layer of a GitHub
stack merges through the stack merge endpoint, since GitHub offers no
auto-merge there. The pinned rustdoc nightly moves from rustc 1.99 to 1.102, so
a crate that declares `rust-version = "1.100"` builds its rustdoc JSON again.
Both nightlies emit the same JSON format, and bind fingerprints, API surfaces,
reference pages and generated specs come out identical. The Python and
TypeScript SDK runtimes now find a page envelope (`items` with `pageInfo`)
nested one level inside a response, so an `iter_*` pager on such an endpoint
yields its items instead of an empty iterator. A walltime overrun on an item
whose instructions, Ir and allocations stayed flat is now SOFT even when the
item's code changed, with a reason that says so. The verdict comment keeps the
summary line and the failing and advisory sections in view and folds the
coverage table and the passing sections into collapsed blocks, so a large
workspace that passed reads as one line. Each section leads with its `FAIL`
rows, toolchain installs on consumer runners no longer try to update rustup, `docs` rejects a PATH that names nothing, and every
command answers `--help`. `serde_json` in the lockfile moves past
RUSTSEC-2026-0649, RUSTSEC-2026-0650 and RUSTSEC-2026-0659.

### Upgrade notes
- Bump the `uses:` pins and `soothfast_ref` together as usual.
- A repository that sets `SOOTHFAST_RUSTDOC_TOOLCHAIN` or the
  `rustdoc-toolchain` input itself keeps its own pin. Move it to
  `nightly-2026-12-12` to match the default. Existing `soothfast.lock` binds
  stay valid.
- Regenerate SDKs with this CLI to pick up the pager fix. Generated runtime
  files change; nothing in a client's API does.
- A walltime regression with flat counters on changed code no longer fails the
  gate. Time outside the counted instructions, such as a lock wait or a syscall
  a change adds, now shows as SOFT, so read SOFT walltime lines on code you
  changed.
- `docs check|accept|capture` with a PATH that does not exist now exits 2
  instead of scanning nothing. Pass the file, not the `FILE:LINE` that
  `docs check` prints.
- The stack support is in the hosted bot and needs no configuration.
- A script that reads the verdict comment finds passing sections and the
  coverage table inside `<details>` blocks now.
<!-- /soothfast:notes -->

### ✨ Features

- verdict: Fold passing sections and the coverage table (#666)
- Stacked pull request support in the bot (#648)
- verdict: Fold passing sections and the coverage table (#666)

### 🐛 Fixes

- verdict: Lead a section's tail with its FAIL rows (#662)
- gate: Soften walltime when counters are flat on changed code (#663)
- cli: Print a command's usage for --help and -h (#661)
- action: Install toolchains without self-updating rustup (#659)
- docs: Reject a PATH that names no file or directory (#660)
- sdk: Read page envelopes nested in a response (#653)
- Update serde_json past three advisories (#649)

### 🔧 Internal

- Pin rustdoc JSON to nightly-2026-12-12 (#647)


## 0.15.1 - 2026-12-05

<!-- soothfast:notes -->
### Overview
A fix for repositories that place some job classes on a self-hosted pool and
leave others on hosted runners. Both kinds of runner shared one cache entry for
the released `cargo-soothfast`. An entry saved on one restored to a different
path on the other, the cache reported a hit, and the job failed with
`cargo-soothfast is missing or not executable after setup`. The cache key now
names the runner environment, and the action downloads the CLI whenever the
restored binary is not at the path it expects.

### Upgrade notes
Bump the `uses:` pins and `soothfast_ref` together as usual. Nothing else
changes. A repository with pools on 0.15.0 should move to this release.
<!-- /soothfast:notes -->

### 🐛 Fixes

- Keep a hosted CLI cache entry off pool runners (#643)


## 0.15.0 - 2026-12-05

<!-- soothfast:notes -->
### Overview
A release about where CI jobs run. `[runner.pools.NAME]` and `[runner.jobs]` in
`soothfast.toml` place a job class (`bench`, `test`, `check`, `docs`, `site`) on
a named self-hosted pool while that pool's heartbeat is fresh, and on the hosted
`labels` otherwise. Fork pull requests never use a pool. `runner/` is a kit for
such a host: one rootless Podman container per job, registered just in time,
with no route out except an egress proxy, a compile cache that only
default-branch jobs write, and an opt-in cache per pull request that the host
keys from the GitHub API. The kit bounds its own disk use and can keep a proxy
access log, the runner's diagnostics and a failed job's volumes for debugging.
On any runner, `[gate] ignore` names paths that never reach a bench, per-item
measurement reuse now stores items for benches that leave a registry section
empty, and a wall-time measurement is bounded when an item's later calls run far
slower than its first.

### Upgrade notes
Bump the `uses:` pins and `soothfast_ref` together as usual. Nothing else is
required: pools, `[gate] ignore`, the kit and every kit feature are opt-in. To
use a pool, pass `runners: ${{ toJSON(vars) }}` to the reusable workflow and
give `[runner] image`, when set, by digest. A wall-time measurement now stops
at 30 seconds per item once it has three samples, and re-derives its iteration
count when samples land far over target; the runner names any item it cut back.
Set `walltime-budget = 0` under `[gate]`, or `--walltime-budget 0`, to remove
the cut-off; an item whose samples run far over target is still re-derived, up
to three times. Items whose code key could not be computed before are
measured once more and then reused. `soothfast_measure::walltime::WallMeasurement`
gained two public fields, so code that builds one with a struct literal needs
them. A `[runner.NAME]` table other than `[runner.pools.NAME]` and
`[runner.jobs]` is now a configuration error; 0.14.3 skipped it. On a private
repository the plan job cannot read the run's start time, so a pool's heartbeat
is aged from the clock at placement and a class can fall back to hosted runners
sooner than its `heartbeat_ttl`. The runner image is published as
`ghcr.io/verdenroz/soothfast-runner:0.15.0`; `[runner] image` takes a digest, so
read it with `podman image inspect --format '{{.Digest}}'` after pulling.
<!-- /soothfast:notes -->

### ✨ Features

- runner: Keep proxy access, diagnostics and failed-job volumes (#634)
- runner: Opt-in per-pull-request compile cache (#629)
- Add a local cache overlay root (#625)
- runner: Bound disk use on long-lived hosts (#623)
- runner: Serve several repositories from one host (#620)
- Let [gate] ignore name paths that never reach a bench (#618)
- runner: Add sandboxed self-hosted runner kit (#615)
- Place job classes on named self-hosted pools (#614)
- Use a local dir for compile caches (#613)

### 🐛 Fixes

- runner: Run the shared proxy outside any runner unit and check that it answers (#638)
- runner: Shared volume race, stale runner cleanup, duplicate journal lines, start-up heartbeat (#636)
- Bound a wall-time measurement past its pilot (#632)
- Resolve a stop marker beside empty sections (#631)
- runner: Stop the runner tests hanging and bound every test case (#633)
- Age pool heartbeats from the run start (#622)
- runner: Bypass the proxy for loopback (#626)

### 📝 Documentation

- runner: Connect the adopter path and restructure the kit README (#641)

---

### 🔍 API surface

```
# soothfast-measure
ADDED    soothfast_measure::walltime::DEFAULT_BUDGET_SECS
ADDED    soothfast_measure::walltime::set_budget_secs
CHANGED  soothfast_measure::main (body)
CHANGED  soothfast_measure::runner::main (body)
CHANGED  soothfast_measure::walltime::WallMeasurement (signature)
CHANGED  soothfast_measure::walltime::measure (body)
```


## 0.14.3 - 2026-12-03

<!-- soothfast:notes -->
### Overview
A patch release that stops the gate building and measuring work a pull request
cannot have changed. Per-item reuse stored no items whenever a bench ran from
its stored copy, so every run measured every item again; it now
records them, and logs a reason whenever a run stores nothing. Whether a changed
file can reach a bench binary is now read from the HEAD build's dep-info, so a
docs, config or workflow change no longer builds the merge-base, `[test] inputs`
no longer count as bench inputs, and a package file no bench reads no longer
keeps that package in a `pull_requests = "own"` gate. A bench executable built
on the default branch can now stand in for the merge-base build, because the
checkout path in its debug info no longer binds it.

### Upgrade notes
Nothing for most repos. Bump the `uses:` pins and `soothfast_ref` together as
usual. A bench that reads files at run time, rather than embedding them with
`include_str!` or `include_bytes!`, must list them in `[ci] inputs`, or a change
to them can skip the merge-base build. Stores recorded by earlier versions hold
no reusable items; the first default-branch run after the upgrade records them.
<!-- /soothfast:notes -->

### 🐛 Fixes

- Restore per-item reuse and serve master bins to the merge-base (#607)

### ⚡ Performance

- Skip the merge-base build when dep-info shows no reach (#608)


## 0.14.2 - 2026-12-03

<!-- soothfast:notes -->
### Overview
A patch release that takes the site build off a pull request's critical path.
On a pull request the `site` job no longer waits for the gate and the claims
check: a PR-only `site` job starts once the plan and the rustdoc build finish,
builds the whole site from the default branch's last stored baseline and bench
build, and still fails the run if the site does not build. Default-branch
pushes keep the old order and deploy with the run's own measurements. The
release also updates a yanked `pin-project-lite` and the pinned GitHub Actions.

### Upgrade notes
Nothing. Bump the `uses:` pins and `soothfast_ref` together as usual. A pull
request's site pages show the default branch's measurements; until the first
default-branch push after the upgrade saves a baseline, they render without
measurements (`SOOTHFAST_ALLOW_MISSING_BASELINE`, set only by that job).
<!-- /soothfast:notes -->

### ⚡ Performance

- Build the site beside the gate on pull requests (#601)

### 📦 Dependencies

- Bump step-security/harden-runner from 2.21.1 to 2.23.0 (#587)
- Update yanked pin-project-lite (#602)
- Bump github/codeql-action/upload-sarif from 4.39.1 to 4.39.4 (#586)
- Bump astral-sh/setup-uv from 10.3.2 to 10.4.0 (#585)
- Bump actions/upload-artifact from 4.6.2 to 7.0.2 (#584)
- Bump ossf/scorecard-action from 2.4.4 to 2.6.0 (#583)
- Bump @cloudflare/workers-types from 5.20261025.1 to 5.20261124.1 in /bot (#588)


## 0.14.1 - 2026-12-02

<!-- soothfast:notes -->
### Overview
A patch release for stacked pull requests. With bot regeneration on, the spec,
SDK and captured-output checks already skipped pull requests into the default
branch, since the bot regenerates those files after the merge. A pull request
based on another branch, such as an upper layer of a stack, still ran them and
failed on files the bot would regenerate once the stack landed. Those checks now
skip any pull request when regeneration is on, and say why in the log.

### Upgrade notes
Nothing. Bump the `uses:` pins and `soothfast_ref` together as usual.
<!-- /soothfast:notes -->

### 🐛 Fixes

- Skip generated-file checks on stacked PRs (#598)


## 0.14.0 - 2026-12-02

<!-- soothfast:notes -->
### Overview
A release about how long the perf gate takes on a pull request. The bench
prebuild now skips the merge-base build when a package's bench inputs are
unchanged, and when the merge-base has no stored run it takes the run of its
nearest first-parent ancestor if nothing the bench reads changed in between.
Packages that resolve alike build their benches in one cargo call per side. The
reusable workflow restores source mtimes from git and caches the bench target
across runs, so a pull request recompiles only the workspace members it changed
instead of every member. A new `[package.NAME.gate] pull_requests = "own"`
setting leaves a package out of the pull-request gate unless its own files (or
build-wide files) changed; default-branch pushes still gate it.

### Upgrade notes
Bump the `uses:` pins and `soothfast_ref` together as usual. The bench target
cache is saved by the first default-branch push after the upgrade, so pull
requests see the cross-run reuse only after that push. Each cache entry is about
the size of the compressed bench `target/release`; check the repository's
Actions cache budget. `pull_requests = "own"` is opt-in.
<!-- /soothfast:notes -->

### ✨ Features

- Gate a package on pull requests by own files (#594)

### ⚡ Performance

- Reuse compiled workspace members across CI runs (#593)
- One prebuild build per side, skip unchanged bases (#592)


## 0.13.2 - 2026-12-01

<!-- soothfast:notes -->
### Overview
A patch release that makes the perf gate skip the merge-base build when a pull
request cannot change the bench binary. A pull request that only touched, say, a
GitHub Action still built the head bench profile and then the merge-base's,
about 20 minutes together, before the gate found the binaries identical. The
gate now decides from the changed files whether the merge-base would build the
same binary, and if so measures HEAD alone and reaches the same verdict, claims
check and stored run that the identical-binaries path produces. The list of
files that count as harmless is deliberately narrow: workflows the calling
workflow does not run, other `.github/` files, scratch output, and files of
packages outside the gated package. The skip only fires in Actions. The release
also stops a run whose `soothfast_ref` names a different version from the
workflow that called it.

### Upgrade notes
Nothing. Bump the `uses:` pins and `soothfast_ref` together as usual; no config
changes.
<!-- /soothfast:notes -->

### ⚡ Performance

- gate: Skip the merge-base build when inputs match (#589)

### 🐛 Fixes

- ci: Stop a run whose soothfast_ref is another version (#581)

### ⚡ Performance

- Skip the merge-base build when inputs match (#589)


## 0.13.1 - 2026-11-30

<!-- soothfast:notes -->
### Overview
A patch release that makes a workflow's `uses:` ref alone decide which
soothfast it runs. A caller of `run.yml`, `comment.yml` or `soothfast-gate.yml`
pinned soothfast twice, as the `uses:` ref and as a `soothfast_ref` input, and
the action scripts and the installed CLI came from the input. A bump that moved
one pin but not the other ran the new workflow with the old CLI, which either
failed with jobs that recorded no result or ran on the old CLI without saying
so. The three reusable workflows now check their scripts out from the commit
GitHub read them from, `github.job_workflow_sha`, and use `soothfast_ref` only
when GitHub names none.

### Upgrade notes
- Nothing is required. `soothfast_ref` is now optional in `run.yml` and
  `comment.yml`, as it was in `soothfast-gate.yml`, and a caller that keeps it
  should keep it in step with the `uses:` ref; a full commit SHA there that
  differs from the workflow's own commit draws a warning and is not used.
<!-- /soothfast:notes -->

### 🐛 Fixes

- ci: Run scripts from the workflow's own commit (#576)

### 🔧 Internal

- Let actionlint accept job_workflow_sha in run and comment (#577)


## 0.13.0 - 2026-11-30

<!-- soothfast:notes -->
### Overview
A minor release that shortens an adopter's pull request run in three places.
Spec and SDK generation document the workspace crates a spec reads types from
in one nightly `cargo doc` instead of one `cargo rustdoc` each, and `ci
coverage` does the same for the packages it reports on, so the dependencies
those crates share are checked once rather than once per crate. A crate is
stored from that build only when its own features, and those of every crate it
re-exports from, match a build of that crate alone, so the JSON each command
reads is the one it read before. The reusable workflow's docs job no longer
waits for the perf gate: binds, doc tests and examples run as soon as the
rustdoc build is done, and a new `Claims check` job evaluates the claims after
the gate and builds the site with that run's numbers. The job graph change is
why this is a minor release.

### Upgrade notes
- A workflow that calls `run.yml` gains a `Claims check` job beside `Docs
  check`. A ruleset that requires `soothfast / verdict` needs no change. One
  that requires `Docs check` by name no longer covers claims until it also
  requires `Claims check`.
- A spec's workspace crates are documented with the features the spec package
  enables in them rather than their own defaults, so a type gated behind one of
  those features now resolves instead of being reported as a gap.
- `docs check` takes `--claims-only` and `--no-claims`, and `ci docs` takes the
  same pair. Bare `ci docs` runs the whole check as before.
<!-- /soothfast:notes -->

### ⚡ Performance

- coverage: Document coverage packages in one cargo doc (#571)
- spec: Document workspace crates in one cargo doc (#569)

### 🔧 Internal

- Split claims from the docs job (#573)


## 0.12.1 - 2026-11-29

<!-- soothfast:notes -->
### Overview
A patch release with one fix to test selection. `cargo soothfast test` used
to walk dev-dependency edges transitively, so in a workspace where a shared
crate dev-depends on a facade, an edit to any crate under that facade
selected nearly every package. A package that reaches the change only as a
dev-dependency is still selected, since its tests link the change, but the
walk stops there: its library is unchanged, so its own dependents are not
selected through it.

### Upgrade notes
- Nothing. A run may now select fewer packages than before. Every package
  whose build or tests can link the change is still selected.
<!-- /soothfast:notes -->

### 🐛 Fixes

- test: Stop the selection walk at dev-dependents (#566)


## 0.12.0 - 2026-11-28

<!-- soothfast:notes -->
### Overview
A minor release with three fixes to how soothfast fits a workspace and one
API change that makes the next such fix cheaper. `cargo soothfast test` now
narrows `--features` to the packages a change selects, so a run that selects
only some packages no longer fails on a feature meant for another. `[site]
exclude` lists files under `docs_dir` the site build neither renders nor
copies, so a docs directory that is also a cargo package keeps its
`Cargo.toml` and tests out of the published site. The default branch's
regeneration now lands `soothfast-gate.lock` when a baseline save drops
accepts it has absorbed, instead of reporting the same dead entries on every
push. The site config structs are now `#[non_exhaustive]`, which is why this
is a minor release.

### Upgrade notes
- `soothfast_site::config::SiteConfig`, `ThemeConfig` and `NavGroup` are
  `#[non_exhaustive]`, and `SiteConfig` has a new `exclude` field. Code
  outside the crate builds them with `SiteConfig::default()` or
  `config::parse` and sets fields, instead of a struct literal.
- A feature spec no selected package can take is dropped from a test run
  with a line naming it, following cargo's rules: `pkg/feature` stays when
  `pkg` is selected or a direct dependency of one, and a bare feature stays
  when a selected package declares it.
- An accept the default branch has absorbed leaves `soothfast-gate.lock`
  through a bot landing. It can no longer match a gate on any pull request
  whose merge-base holds the accepted change; a pull request on an older
  merge-base keeps its own copy until it takes the default branch. An accept
  added or changed is never landed by the bot.
<!-- /soothfast:notes -->

### ✨ Features

- Land a gate lock that only lost absorbed accepts (#561)
- Add a site exclude list (#558)

### 🐛 Fixes

- Narrow test features to the selected packages (#557)

### 🔧 Internal

- Mark the site config structs non_exhaustive (#563)

---

### 🔍 API surface

```
# soothfast-docs
ADDED    soothfast_docs::glob
ADDED    soothfast_docs::glob::matches

# soothfast-site
CHANGED  soothfast_site::SiteConfig (signature)
CHANGED  soothfast_site::config::SiteConfig (signature)
```


## 0.11.0 - 2026-11-28

<!-- soothfast:notes -->
### Overview
A minor release that makes pull-request CI skip more work it can prove
unchanged. A gate lane now carries on its own key while the docs job runs:
its stored pass keeps the baseline it measured, and the docs check merges
that carried baseline with the fresh legs, as long as the baseline answers
every claim on the gate's items. A gate whose items carry a walltime claim,
a claim tying it to a lane that runs, or an item another package lists stays
measured fresh. A `Cargo.lock` change now reaches only the packages whose
resolved closure, at the base or at head, holds a changed entry, in both
test selection and the Rust lanes' fingerprints, instead of every package.
The docs check no longer waits for spec generation: when a `site_run` hook
reads the spec builds, the site builds in a `site` job of its own after the
spec checks. A package's `[test.packages.NAME] files` claim now beats
`[test] ignore` in lanes as well as in test selection, and `init` warns
about an `ignore` entry a claim makes a no-op.

### Upgrade notes
- A package whose build script or tests read `Cargo.lock` as a file (a
  version stamp, `include_str!`) should list it in its
  `[test.packages.NAME] files` claim (`../Cargo.lock` from a nested member)
  so any lock change still selects it. `[test] inputs = ["Cargo.lock"]`
  makes every lock change select every package, as before.
- A file a package claims is selected even where `[test] ignore` matches it;
  narrow the claim to keep a generated directory out. `init --check` names
  any `ignore` entry this leaves with no effect.
- Callers of the reusable `run.yml` get the `site` job and the carried
  baselines with no change to their workflow; rerun `cargo soothfast init`
  only if `init --check` reports drift.
<!-- /soothfast:notes -->

### ✨ Features

- Warn when a files claim shadows an ignore (#553)

### 🐛 Fixes

- Let a package files claim beat test ignore (#545)

### ⚡ Performance

- Narrow Cargo.lock to each package's closure (#550)
- ci: Carry a gate on its own key under docs (#549)
- ci: Stop the docs check waiting on spec (#546)

### 📝 Documentation

- Fix broken intra-doc links and check them (#552)


## 0.10.0 - 2026-11-27

<!-- soothfast:notes -->
### Overview
A minor release with three additions. An `async fn` bench can now run on a
runtime you supply: `#[bench(executor = f)]` names a `fn() -> E` where `E`
implements the new `soothfast::Executor`, `setup` and `setup_sized` may be
`async`, and both are built outside the measured region. The `tokio` feature
of `soothfast`, off by default, implements `Executor` for
`tokio::runtime::Runtime`. `perfcnt` counts only the calling thread; `alloc`
and `callgrind` also count other threads, such as a stand-in server's.
`docs check` over several packages builds each package's surface with its own
`[package.X.docs]` features and target in one check, and a multi-package
coverage check only needs the packages' minimums to agree. The Python and
TypeScript SDKs emit discriminated unions for a `oneOf` whose arms each carry
a distinct string `const` on one shared property, whether the arm is inline,
an `allOf` of the tag and a `$ref`, or a `$ref` to a component carrying the
tag, with an OpenAPI `discriminator` naming the property when present.
TypeScript intersects each arm with its literal tag; Python decodes by the
tag value and raises `ValueError` on one it has no arm for.

### Upgrade notes
- A string `const` now lowers to a literal type in generated SDKs, where it
  was untyped before, so regenerating an SDK shows diffs for those fields.
- A `[docs] package` list whose packages set different `features` now works;
  `paths`, `baseline` and `cpu` must still agree.
- Executor benches on tokio need the `tokio` feature of `soothfast` in the
  bench dev-dependency. Nothing else is required.
<!-- /soothfast:notes -->

### ✨ Features

- Discriminated unions in the Python and TypeScript SDKs (#542)
- Run async benches on a caller-supplied executor (#540)

### 🐛 Fixes

- Resolve docs settings per package in one check (#541)

### ⚡ Performance

- ci: Hand the bench build to the docs job (#538)
- ci: Save lane passes beside the verdict (#536)

---

### 🔍 API surface

```
# soothfast
ADDED    soothfast::Executor
ADDED    soothfast::registry::Executor

# soothfast-macros
CHANGED  soothfast_macros::bench (body)
CHANGED  soothfast_macros::measured (body)

# soothfast-registry
ADDED    soothfast_registry::Executor

# soothfast-measure
ADDED    soothfast_measure::Executor

# soothfast-sdk
CHANGED  soothfast_sdk::lower::lower (body)
CHANGED  soothfast_sdk::model::Ty (signature)
```


## 0.9.1 - 2026-11-26

<!-- soothfast:notes -->
### Overview
A patch that makes the reusable CI workflow faster on a pull request. Proto,
coverage and capture checks share one job, and spec packages keep parallel
jobs of their own, with `[ci] group = ["spec"]` to put packages that share
workspace crates in one job instead. rust-cache saves only from a
default-branch push, and a push whose target came back empty rebuilds before
saving, so a pull request no longer restores an empty target and compiles
cold. The gate reuses the default branch's stored bench executable for the
merge-base instead of building it again, when the executable does not embed
the checkout path.

### Upgrade notes
- Nothing is required. Bench executable and check job caches are keyed anew,
  so the first run after upgrading builds them once, and a pull request's
  check jobs warm up after the next default-branch push.
- A lane pass is stored only under a well-formed key; a `lanes.json` with any
  other key is rejected whole.
<!-- /soothfast:notes -->

### ✨ Features

- ci: Consolidate check jobs into shared lanes (#529)

### 🐛 Fixes

- ci: Run spec packages in parallel jobs by default (#533)
- Reuse stored bench executables for the merge-base (#530)


## 0.9.0 - 2026-11-26

<!-- soothfast:notes -->
### Overview
Coverage now says what a gate actually checks. `cargo soothfast coverage
report` gives one row per public item, counting functions, types and
inherent methods once each across `pub use` paths, with separate
dimensions: documented, documented with an example or marker, tested and
measured from instrumented test and bench runs, measured as declared by
`covers`, gated, and specified for routes and tools. `ci coverage` reports
every library crate, fails only on minimums a repository sets, and puts the
figures in the verdict and the badges. `cargo soothfast test` answers an
unchanged tree without running cargo, caches doc-test passes per package and
shares passes across linked worktrees. A crate can bench its private code
from inside itself behind a `soothfast` feature, any package can take a
measured lane through its gate target, and `spec check` notes router routes
a generated spec is missing. `measure` gains `-j`, `--no-cache` and
alternation in `--filter`; gate triage names a change in the resolved
feature set or the locked dependencies; `docs check` warns about loose and
contradictory claims.

### Upgrade notes
- `coverage docs` counts inherent methods. A crate with a documentation
  minimum can drop below it until those methods have `///` docs.
- `ci coverage` runs `coverage report --check` for every workspace member
  with a library target, not only packages with a minimum. Every dimension
  is advisory unless `coverage_min.<dimension>` (or the existing `coverage`
  key) sets a minimum, and a report that cannot be built fails only a
  package that sets one.
- The coverage badge `report render` writes is the mean of the dimensions
  that were computed, with one badge per dimension beside it, so it usually
  reads lower than the old documented-only figure.
- `tested` and `measured` need the `llvm-tools` rustup component and run
  only for `coverage report --executed`, `coverage executed`, or a `tested`
  or `measured` minimum.
- Setup-time exclusion in `measured` needs a bench harness of 0.9.0 or
  later. With an older `soothfast` dependency the figure is marked partial
  and counts code that runs only in bench setup.
- `--filter` treats `|`, `^` and `$` as alternation and anchors. An empty
  alternative is an error.
- `soothfast_docs::surface::ItemInfo` gains public fields, so code that
  builds it with a struct literal needs the new fields.
<!-- /soothfast:notes -->

### ✨ Features

- Credit coverage to measured regions, doc-test execution, unused fixtures (#511)
- Gate and measure usability fixes (#509)
- Measure pub(crate) code with in-crate benches (#513)
- Fold every coverage dimension into coverage report (#517)
- Report every coverage dimension in CI and badges (#504)
- Report router drift for generated specs (#508)
- Plan measured lanes by each package's gate target (#510)
- Warn on loose and contradictory claims (#506)
- Report items behind features no gate compiles (#500)
- Add a gated column to coverage report (#503)
- Per-item coverage report with a shared denominator (#499)
- Report whether routes and tools are specified (#498)
- Suggest a lighter dev debuginfo profile (#494)
- Share test passes across linked worktrees (#493)
- Certify unchanged test runs, cache doc tests (#492)

### 🐛 Fixes

- Mark measured partial for harnesses predating setup exclusion (#524)
- Coverage features, member tests and shared columns (#521)

### 📝 Documentation

- Tighten the claim parse tail bound to 2µs (#526)

### 🔧 Internal

- Write the fake launcher from a child process (#512)

---

### 🔍 API surface

```
# soothfast
ADDED    soothfast::registry::filter
ADDED    soothfast::registry::filter::has_unsupported_syntax
ADDED    soothfast::registry::filter::matches
ADDED    soothfast::registry::filter::validate

# soothfast-registry
ADDED    soothfast_registry::filter
ADDED    soothfast_registry::filter::has_unsupported_syntax
ADDED    soothfast_registry::filter::matches
ADDED    soothfast_registry::filter::validate

# soothfast-measure
CHANGED  soothfast_measure::main (body)
CHANGED  soothfast_measure::runner::main (body)

# soothfast-docs
ADDED    soothfast_docs::claims::HEADROOM_FACTOR
ADDED    soothfast_docs::claims::contradicts
ADDED    soothfast_docs::claims::loose_by
ADDED    soothfast_docs::gentests::PageCounts
ADDED    soothfast_docs::gentests::page_counts
ADDED    soothfast_docs::surface::Counted
ADDED    soothfast_docs::surface::Span
ADDED    soothfast_docs::surface::Surface::counted
ADDED    soothfast_docs::surface::counted::Counted
CHANGED  soothfast_docs::surface::ItemInfo (signature)
CHANGED  soothfast_docs::surface::Surface (body)
CHANGED  soothfast_docs::surface::from_rustdoc_with (body)

# soothfast-spec
ADDED    soothfast_spec::router
ADDED    soothfast_spec::router::RouterDrift
ADDED    soothfast_spec::router::RouterRoute
ADDED    soothfast_spec::router::compare
ADDED    soothfast_spec::router::scan_routes
ADDED    soothfast_spec::specified
ADDED    soothfast_spec::specified::Specified
ADDED    soothfast_spec::specified::specified
```


## 0.8.0 - 2026-11-22

<!-- soothfast:notes -->
### Overview

A crate can move items into a sibling workspace crate and re-export them at
the same paths without its surface changing. A `pub use` of another
workspace member's item, module or glob now resolves in that member's
rustdoc JSON, built with the features the re-exporting crate enables in it,
so the item keeps its key, fingerprint, docs and inherent members under the
re-exporting path. Coverage, `docs diff`, `docs check` binds, bench
`covers` resolution, the API reference, reports and the MCP surface all
read the merged surface. Re-exports of crates outside the workspace are
unchanged.

### Upgrade notes

- Nothing is required. Expect new keys the first time `docs diff` runs
  against a pre-0.8.0 base: items a crate re-exports from other workspace
  members, and a named `pub use` inside a glob-imported module, now appear
  in the surface. Coverage counts do not move for the second case.
- Binds and `covers` tags keyed on a definition path inside a private
  module still break when that definition moves to another crate. Key them
  on the public re-export path instead.
<!-- /soothfast:notes -->

### 🐛 Fixes

- Resolve pub use re-exports from workspace member crates (#488)

---

### 🔍 API surface

```
# soothfast-docs
ADDED    soothfast_docs::surface::from_rustdoc_with
ADDED    soothfast_docs::surface::reexported_crates
CHANGED  soothfast_docs::surface::from_rustdoc (body)
```


## 0.7.0 - 2026-11-21

<!-- soothfast:notes -->
### Overview

Regeneration is cheaper and blocks less. A push to the default branch
regenerates in a `Regenerate` job of its own, in one concurrency group per
branch, so a burst of merges runs one regeneration to completion. The job
reuses the run's rustdoc and spec builds, looks up the last release's
measurement and API surface instead of rebuilding them, and finds a stored
build again when only files it never read changed. It also regenerates
captured example output. A failing capture or a release that cannot be
measured is reported as a warning while the rest lands. With the bot on, a
pull request into the default branch and a push to it no longer fail for
stale generated specs, SDKs or captured output, and the findings of
`spec gate` and `spec check` are advisory unless `[ci] enforce = ["spec"]`.
The verdict of a fork's pull request is rendered by trusted code from the
run's result files and posted as the bot through the broker, which can
verify the run it came from. The callgrind backend takes a `cpu` setting
with a `portable` preset that makes instruction counts independent of the
runner's CPU model. A changelog row keeps its text when only noise moved,
and the release is measured under the gate's settings.

### Upgrade notes

- Run `cargo soothfast init`. It writes `soothfast-comment.yml`, the caller
  that posts a fork's verdict. Its job needs `contents: read` and
  `id-token: write`; a caller written by an earlier release does not grant
  them and the job fails to start.
- The `soothfast-bot` environment must have no required reviewers. With
  them, every comment on a fork's pull request waits for an approval.
- `[ci] skip = ["capture"]` now turns off the regeneration of captured
  output as well as the check.
- Findings of `spec gate` and `spec check` are advisory in `ci spec`: the
  job passes and the verdict comment shows the section as `advisory`. Set
  `[ci] enforce = ["spec"]` to make a finding fail again.
- `spec gate`, `spec check` and `sdk gate` exit 2 when they cannot run
  (the routes target does not build, a spec file does not parse, the base
  cannot be read). Exit 1 means a finding. A script that treated any
  nonzero exit alike needs no change; one that tells them apart does.
- The changelog's perf delta now measures the release under the gate's
  features, bench target and codegen-units. Each repository measures its
  release once more, and printed deltas can move.
- Optional: give the soothfast-bot App the permission Actions: Read-only
  and accept it on each installation. The broker then verifies that a
  fork's verdict came from a `pull_request` run for the same pull request.
  Without it the comment is posted unverified, with a notice.
- `cpu = "portable"` in `[gate]`, `[package.X]` or `[package.X.gate]`, or
  `--cpu portable` on `measure` and `gate`, is opt-in. Switching changes
  every callgrind count once, so read "Switching the CPU mask" in
  `docs/gating.md` first. The setting needs this release of the `soothfast`
  harness crate.
- Section headings in the verdict comment show the name in a code span.
<!-- /soothfast:notes -->

### ✨ Features

- Make the callgrind cpu mask configurable (#485)
- Make spec findings advisory in CI (#483)
- Verify the run behind a fork's verdict in the broker (#481)
- Accept workflow_run in broker comment mode (#477)
- Render and post a fork's verdict from trusted code (#478)
- Regenerate captured example output (#464)
- Comment a fork's verdict from workflow_run (#462)

### 🐛 Fixes

- Skip bot-regenerated checks on pulls and pushes (#465)
- Keep changelog rows whose delta is unchanged (#463)

### ⚡ Performance

- Reuse the run's builds when regenerating (#471)
- Look the release up when regenerating a changelog (#473)
- Hit stored builds when unread files change (#472)
- Regenerate in a job of its own (#461)

---

### 🔍 API surface

```
# soothfast-measure
ADDED    soothfast_measure::callgrind::hide_cpu
CHANGED  soothfast_measure::callgrind::guest (body)
CHANGED  soothfast_measure::callgrind::probe (body)
CHANGED  soothfast_measure::main (body)
CHANGED  soothfast_measure::runner::main (body)

# soothfast-report
ADDED    soothfast_report::changelog::keep_stable_rows
```


## 0.6.0 - 2026-11-18

<!-- soothfast:notes -->
### Overview

CI now runs from `soothfast.toml`. Every job is a `cargo soothfast ci <kind>`
call, `plan` adds a check job for each spec, proto, coverage, capture and
site check the file configures, and `[ci] pages = true` deploys the docs
site to GitHub Pages. Pull requests do less repeated work: a lane whose
inputs did not change carries its pass from the default branch or from the
pull request's earlier head, and soothfast-bot updates a labelled pull
request only when the default branch requires it or the incoming commits
touch the same files. Regenerated files from the jobs of one commit land
in a single signed bot pull request, which skips the lanes. A landing no
longer starts another regeneration, a push that a newer one has overtaken
skips its own, and the bot closes a landing that conflicts. New commands:
`cargo soothfast status` and `cargo soothfast bump`. `llms.txt` is gone;
`cargo soothfast mcp` serves the same surface live.

### Upgrade notes

- The action inputs `features`, `spec`, `changelog-features`,
  `changelog-packages`, `prebuild-docs-paths`, `prebuild-docs-features` and
  `prebuild-spec` are retired. A workflow that sets one fails with the
  `soothfast.toml` key to move the value to; `docs/ci.md` has the table.
- `soothfast_report::llms` is now `soothfast_report::surface`, keeping
  `SurfaceEntry`. `ProjectEntry`, `ProjectSurface`, `render` and
  `render_projects` are removed, and so is the `llms.txt` release asset.
  Delete a committed `llms.txt` and any step that gates it.
- `soothfast_docs::lockfile::merge` changed signature.
- The trend series lives at the root of the Pages branch. A local
  `.soothfast/trend.jsonl` is still read when present.
- soothfast-bot's `[bot] update` defaults to `"needed"`. Set
  `update = "always"` to keep every labelled pull request current after
  each merge. A self-run broker must be deployed before the key is set.
- A bench binary's first stored run now stands until the binary changes,
  so a changelog's perf figures no longer move between pushes of the same
  code.
- Run `cargo soothfast init --check` after upgrading to see workflow drift,
  and `cargo soothfast bump` to move every soothfast pin to this release.
<!-- /soothfast:notes -->

### ✨ Features

- Carry a lane's pass from the pull request's earlier head (#444)
- Carry a lane's pass when a pull request leaves its inputs alone (#443)
- Update a labelled pull request only when it is needed (#439)
- Keep a trend from the generated workflow (#423)
- Deploy the docs site to Pages from run.yml (#401)
- Plan and run the check jobs soothfast.toml configures (#394)
- Run per-package commands once per package (#392)
- Add ci spec, proto, coverage, capture and site kinds (#393)
- Report init drift and the last test run in status (#391)
- Run each CI job as cargo soothfast ci <kind> (#384)
- Add cargo soothfast bump (#380)
- Add cargo soothfast status (#377)
- Per-package defaults in soothfast.toml (#379)

### 🐛 Fixes

- Close a landing that conflicts (#452)
- Keep a binary's first stored run (#455)
- Stop a landing from regenerating itself (#451)
- Read a missing landing branch as absent (#445)
- Share one landing between the jobs of a commit (#441)
- Skip the lanes on a soothfast-bot landing pull request (#438)
- Reuse a report's callgrind run on another host (#431)
- Render macro-generated items from rustdoc JSON (#421)
- Fail claims on an id no listing package registers (#424)
- Report and drop orphaned locked binds (#419)
- Store a CI run under its commit despite the action checkout (#415)
- Accept .soothfast/* as the init ignore line (#409)
- Land bot commits signed, on the default branch tip (#405)
- Three gaps the first single-gate run found (#403)

### ⚡ Performance

- Skip a push's regeneration when it is not needed (#453)
- Gate an unsharded pull request in its build job (#430)
- Measure a changelog's last release once (#422)
- Store an identical binary's run under the merge-base (#418)
- Build the site from the spec jobs' routes builds (#416)
- Read the spec gate's base from the committed spec in CI (#413)

### 📦 Dependencies

- Bump the all-dependencies group with 2 updates (#434)

### 🔧 Internal

- Seed tests pass under cargo's per-package layout (#410)
- Split init/mod.rs into modules (#395)
- Split gate.rs into modules (#397)
- Split invoke.rs into modules (#396)
- Retire action inputs that soothfast.toml carries (#388)
- Run workflow jobs as cargo soothfast ci kinds (#387)
- Drop llms.txt, keep the trend series on the Pages branch (#378)

---

### 🔍 API surface

```
# soothfast-docs
ADDED    soothfast_docs::lockfile::orphans
CHANGED  soothfast_docs::lockfile::merge (signature)
CHANGED  soothfast_docs::surface::from_rustdoc (body)

# soothfast-report
ADDED    soothfast_report::surface
ADDED    soothfast_report::surface::SurfaceEntry
REMOVED  soothfast_report::llms
REMOVED  soothfast_report::llms::ProjectEntry
REMOVED  soothfast_report::llms::ProjectSurface
REMOVED  soothfast_report::llms::SurfaceEntry
REMOVED  soothfast_report::llms::render
REMOVED  soothfast_report::llms::render_projects
```


## 0.5.6 - 2026-11-08

<!-- soothfast:notes -->
### Overview

Generated specs now describe async-graphql unions the way GraphQL sends
them. A `#[derive(Union)]` enum becomes a `oneOf` of its member object
types, each with an optional `__typename` const set to the member's GraphQL
name, where it used to come out externally tagged by SCREAMING_SNAKE variant
names that no response ever has. Regenerating a spec corrects those schemas
and the SDKs built from them. soothfast-bot's `update_all` now reaches every
open pull request: a sweep spends a Workers subrequest budget instead of
stopping at six, oldest-updated first.

### Upgrade notes

- Regenerate specs and SDKs. Schemas for GraphQL union types change shape;
  nothing else in a generated spec moves.
- `soothfast_spec::schema::graphql_attrs::ContainerAttrs` gains a public
  `name` field. Code that builds it with a struct literal needs to add it.
- The bot changes are already live in the broker; no workflow edits needed.
<!-- /soothfast:notes -->

### ✨ Features

- Keep every open PR up to date with update_all (#369)

### 🐛 Fixes

- Model GraphQL unions by __typename in specs (#372)
- Budget the bot's sweep by subrequests (#371)

### 📝 Documentation

- Leave the perf gate to CI in CLAUDE.md (#365)

### 🔧 Internal

- Skip bot runs by author, not actor (#374)

---

### 🔍 API surface

```
# soothfast-spec
CHANGED  soothfast_spec::schema::graphql_attrs::ContainerAttrs (signature)
CHANGED  soothfast_spec::schema::graphql_attrs::container (body)
```


## 0.5.5 - 2026-11-07

<!-- soothfast:notes -->
### Overview

A `spec probe` entry can name a `skip_status`: when the endpoint answers with
that status, the probe is reported as skipped instead of failed. This is for
upstreams that throttle by client address, where a shared CI runner gets a
429 before it has sent anything of its own. A skipped probe prints a `SKIP`
line, the run's summary lists every skipped probe, and the lock is left as it
was. Any other unexpected status still fails.

### Upgrade notes

- Nothing. `skip_status` is opt-in, one status per `[[probe]]`, and must
  differ from the probe's `status`. Earlier versions reject the key as
  unknown, so bump before adding it.
<!-- /soothfast:notes -->

### ✨ Features

- Skip a probe on a named throttle status (#366)


## 0.5.4 - 2026-11-06

<!-- soothfast:notes -->
### Overview

soothfast-bot now acts on pull request labels the moment they change. GitHub
delivers the App's webhooks to the broker, which reads a `[bot]` table from
`soothfast.toml` on the default branch and acts on `soothfast:merge`,
`soothfast:update` and `do-not-merge` within seconds instead of on the next
push or schedule. A merge label counts only when someone with write access
applies it, and only for the commit it was applied to: GitHub drops
auto-merge when someone without write access pushes, and the bot never turns
it back on. A pull request whose required checks have already passed is
merged at once. `cargo soothfast init` turns the bot and its labels on by
default, sets them up next to workflows of your own that already call
soothfast, and every label name, including the gate's waiver, is configurable
in `[bot]`.

### Upgrade notes

- Upgrade any workflow on v0.5.3 or earlier that sets `labels: "true"`. That
  version's sweep turns auto-merge back on after GitHub drops it; this one
  never does.
- The bot acts only on repositories with `[bot] labels = true` in
  `soothfast.toml` on the default branch. `cargo soothfast init` writes it;
  `--no-labels` and `--no-bot` opt out.
- The action's `labels` input now defaults to `"true"`, and the sweep never
  fails a job. A job without `id-token: write` and the `soothfast-bot`
  environment gets a notice; set `labels: "false"` there to silence it. With
  `bot-token` the sweep does nothing.
- To queue a merge again after GitHub drops auto-merge, remove
  `soothfast:merge` and add it back.
- `perf_accepted_labels` in `[bot]` renames the gate's waiver label. It is
  read from the base branch, never from the pull request. `verdict merge
  --accepted` now takes the matched label name as its value.
- `init --check` reports drift on workflows `init` wrote before this
  release.
<!-- /soothfast:notes -->

### ✨ Features

- Configure every soothfast label in soothfast.toml (#356)
- Turn the bot and labels on by default in init (#355)
- Act on soothfast labels from App webhooks (#354)

### 🐛 Fixes

- Merge green PRs, cache config, set up labels beside caller workflows (#359)

### 📦 Dependencies

- Bump actions and workers-types together (#352)

### 🔧 Internal

- Turn on the soothfast label bot here (#361)


## 0.5.3 - 2026-11-01

<!-- soothfast:notes -->
### Overview

Docs claims are now checked against numbers this pull request's own run
measured. That holds for a crate the pull request starts measuring, for a
sharded gate and for imported items. When a metric was not measured, an
unchanged claim reads "not evaluated" with a reason instead of reading an
older run's number, and a new or edited claim still fails. A crate with no
bench target at the merge-base is now measured, and its claims decide the
gate. The rustdoc prebuild runs only when `docs check` would build rustdoc
JSON, so a docs package with only a binary target no longer fails the Build
(rustdoc) job. The gate no longer seeds the merge-base's target dir with
units built against another copy of a dependency it already holds, which
failed with E0463 on a warm target dir when the merge-base used an older
soothfast.

### Upgrade notes

- The action has two new inputs, `prebuild-docs-paths` (one path per line)
  and `prebuild-docs-features`. They are the PATHS and `--features` your
  `docs check` gets. Both default to empty, which means the `[docs] paths`
  scope and no features. `run.yml` leaves them empty.
- The Plan job in `run.yml` has a new `docs_binds_rust` output. When it is
  `false`, `run.yml` skips the Build (rustdoc) job and the docs job's
  nightly install.
- `--save-baseline` on `gate` or `measure` needs `-p` in a workspace with
  more than one bench package, and fails before measuring without it. A
  buildcost save needs `-p` too.
- Claims from a sharded gate and from imported items are now evaluated
  instead of reported as not evaluated. A claim whose metric went unmeasured
  names one of the new reasons: `identical-binaries`, `reused-walltime`,
  `shard-missing`, `gate-failed`, `no-parent`, `no-measurement`,
  `claims-skipped`, `not-gated-on-event` or `stored-run`. Baselines saved
  before this release are read without their old unmeasured entries, and
  the check says to re-save them.
- The Build (bench) job in `run.yml` uploads a `soothfast-plan` artifact,
  written by `cargo soothfast baseline plan`. The docs job passes it to the
  merge, so a gate leg that uploaded nothing still names its items.
- `cargo soothfast baseline merge` merges shard and import files into one
  baseline, and `--plan FILE` reads a `soothfast-plan` file. `baseline mark`
  records a package that never reached a save, and `import --failed`
  records an import gate that errored, naming its items with no numbers.
- `import`, `gate --import` and a `baseline merge` that reads import config
  fail on a prefix equal to a cargo workspace package name, with `-` read as
  `_`.
- A gate that failed only on regressions now saves HEAD's numbers under
  `--save-baseline`. A gate whose claims failed, or that errored, saves no
  numbers and lists the package's items as `gate-failed`.
- A crate with no bench target at the merge-base is now measured on HEAD,
  and its claims decide the gate. A passing run is saved. A HEAD run with
  failing claims is no longer cached, so a CI rerun measures it again.
<!-- /soothfast:notes -->

### ✨ Features

- Check docs claims against the PR's own run (#346)

### 🐛 Fixes

- Measure and save a newly measured crate (#345)
- Keep seeds off the base's own dependencies (#336)
- Prebuild docs rustdoc only when docs check would (#334)


## 0.5.2 - 2026-10-31

<!-- soothfast:notes -->
### Overview

CI now compiles once. `cargo soothfast prebuild` builds the bench
executables, the routes executables and the rustdoc JSON into the stores the
gate, `spec check` and `docs check` read, and the reusable `run.yml` runs it
in two build jobs whose stores the gate and the docs check download instead
of compiling. The Rust gate can be split into shards. The action downloads
the release binary straight from the GitHub release and checks it against
`SHA256SUMS`, using `cargo binstall` only when that fails. Item reuse no
longer misses on functions that read a table of offsets to strings when only
the layout around them moved. `docs build` accepts a `soothfast.toml` that
holds tables other commands own, such as `[[project]]`.

### Upgrade notes

- The action has five new inputs, `prebuild`, `prebuild-docs`,
  `prebuild-spec`, `prebuild-stage` and `prebuild-shards`. All default to
  empty, which runs the gate as before. `docs/ci.md` describes them.
- `run.yml` takes a `shard` input, default 1. With `shard` above 1, a pull
  request's docs check reports its claims as not evaluated for now, because
  the shards save no baseline. Binds are still checked. A push runs one leg and
  measures as before.
- `soothfast-gate.yml` takes an optional `soothfast_ref` for the action
  scripts. Left empty, it uses `job_workflow_sha`, which is the ref your
  `uses:` line pins, and only then the default branch, with a warning.
- The docs job in `run.yml` now installs the rustdoc nightly pinned in
  `action.yml` instead of the latest nightly. A self-hosted runner needs
  `rustup` and network access to install it, or that toolchain already
  installed.
- `docs build` no longer fails on tables outside `[site]`. Unknown keys and
  tables under `[site]` are still rejected.
- `docs check`, `accept`, `capture`, `gen-tests`, `reference`, `diff` and
  `routes` use `[docs] package` when no `-p` is given. An explicit `-p` still
  wins.
- `init` treats `.soothfast`, `.soothfast/`, `/.soothfast` and `/.soothfast/`
  in `.gitignore` as the same line, so `init --check` no longer reports
  drift for a root-anchored entry.
<!-- /soothfast:notes -->

### ✨ Features

- Build once and fan out the stores in CI (#325)

### 🐛 Fixes

- Config readers skip foreign tables (#328)
- Hash offset tables by the data they name (#327)
- Download the release binary directly in the action (#324)

---

### 🔍 API surface

```
# soothfast-site
CHANGED  soothfast_site::config::parse (body)
```


## 0.5.1 - 2026-10-31

<!-- soothfast:notes -->
### Overview

A gate whose head and merge-base bench binaries are identical now measures
that binary once under callgrind for the items no stored measurement covers,
and stores them, so the next push that changes code starts warm instead of
measuring every item on both sides. A repeat of such a gate measures nothing.
`init --check` prints a diff of what it would write for each file that has
drifted. The reusable workflow caches Gradle and Maven dependencies.

### Upgrade notes

- The first gate on identical binaries after upgrading runs one callgrind
  pass over the items nothing has stored yet. `--no-item-cache` keeps the
  cheap walltime pass.
- `init` now reports an unreadable or non-UTF-8 file it manages and leaves it
  alone, where it used to treat it as empty and overwrite it.
<!-- /soothfast:notes -->

### ✨ Features

- Print a diff for init --check drift (#318)

### 🐛 Fixes

- Store the items of identical bench binaries (#317)

### 🔧 Internal

- Cache Gradle and Maven dependencies (#319)


## 0.5.0 - 2026-10-30

<!-- soothfast:notes -->
### Overview

soothfast now sets up and gates repositories that are not only Rust.
`cargo soothfast init` finds Gradle, Maven, Python and Node projects next to
a cargo workspace, records them as `[[project]]` tables, and writes a short
caller for a reusable workflow that plans, tests, gates and checks docs for
every project and posts one verdict comment and one required check per pull
request. Docs bind to Java, Kotlin, Python, JavaScript and TypeScript
symbols, and JMH, pyperf, pytest-benchmark and vitest results gate next to
Rust benches. Gates also do much less repeated work: per-item reuse now
holds across small code changes, sweep items are stored, callgrind measures
each item in one process with a window sized to it, and rustdoc JSON and
built bench executables can be kept between runs.

### Upgrade notes

- The first gate after upgrading compares against a merge-base measured the
  old way. Callgrind now counts in one process, so that gate reports
  `HARNESS MISMATCH` and is marked inconclusive rather than compared. The
  next gate compares normally.
- Stored runs and items are keyed on the callgrind method, so the first run
  after upgrading measures every item in full once.
- Under callgrind, a `complexity` claim is fitted on instruction counts per
  size instead of walltime medians. A verdict near its bound may flip once.
- `init --check` reports the generated workflows as out of date until you
  rerun `init`. Moving to the reusable workflow is opt-in: rerun `init`
  with `--force` to replace an existing generated workflow.
- `soothfast.toml` rejects unknown keys in `[[project]]` and `[docs]`.
- The composite action's new `bin-cache` and `rustdoc-cache` inputs default
  to off. `docs/ci.md` lists what a self-hosted runner has to provide.
<!-- /soothfast:notes -->

### ✨ Features

- Select, cache and retry tests of other languages (#290)
- One verdict comment and check per pull request (#288)
- Init mixed-ecosystem repos via a project manifest (#286)
- Hybrid-repo binds, claims, reports and doc coverage (#289)
- Store sweep items under callgrind (#295)
- Init Gradle, Maven, Python and Node repos (#281)
- Bind docs to Java, Kotlin, Python, JS and TS symbols (#280)
- Import JMH, pyperf, pytest-benchmark and vitest results (#279)
- Tree-sitter symbols for Java, Kotlin, Python, JS, TS (#277)
- Act on soothfast labels as the bot (#274)
- Add cargo soothfast init (#273)
- Cache gate runs and add gate --shard I/N (#272)
- Skip timing-only gate rounds under advisory walltime (#268)
- Seed the gate's base build, advisory walltime, save-baseline input (#266)

### 🐛 Fixes

- Pin the seed test to the workspace's locked deps (#313)
- Polish the verdict comment and cache docs rustdoc (#308)
- Keep jump-table proofs across tail calls and end pointers (#307)
- Method binds, multi-package docs, doc scope, import noise (#287)
- Hash code that names a section boundary (#293)

### ⚡ Performance

- Reuse built bench executables across runs (#294)
- Store rustdoc JSON by its inputs (#291)
- Measure callgrind items in one process (#292)
- Reuse items per side, say why one missed (#271)

### 📝 Documentation

- JSON Schemas for runner records, baselines, lockfile (#278)

### 📦 Dependencies

- Bump libc from 0.2.190 to 0.2.191 in the all-dependencies group (#270)

---

### 🔍 API surface

```
# soothfast-registry
CHANGED  soothfast_registry::Bencher (body)
CHANGED  soothfast_registry::Bencher::iter (body)
CHANGED  soothfast_registry::Bencher::iter_async (body)

# soothfast-measure
ADDED    soothfast_measure::callgrind::Method
ADDED    soothfast_measure::callgrind::negotiate_window
CHANGED  soothfast_measure::callgrind::Measurement (signature)
CHANGED  soothfast_measure::callgrind::annotate (body)
CHANGED  soothfast_measure::callgrind::measure (signature)
CHANGED  soothfast_measure::callgrind::measure_all (signature)
CHANGED  soothfast_measure::main (body)
CHANGED  soothfast_measure::runner::main (body)

# soothfast-docs
ADDED    soothfast_docs::claims::Operand
ADDED    soothfast_docs::claims::values
CHANGED  soothfast_docs::claims::Claim (signature)
CHANGED  soothfast_docs::claims::evaluate (body)
CHANGED  soothfast_docs::claims::parse (body)
CHANGED  soothfast_docs::surface::Surface (signature)
CHANGED  soothfast_docs::surface::from_rustdoc (body)

# soothfast-report
ADDED    soothfast_report::llms::ProjectEntry
ADDED    soothfast_report::llms::ProjectSurface
ADDED    soothfast_report::llms::render_projects
ADDED    soothfast_report::perf_table::markdown_at
CHANGED  soothfast_report::llms::render (body)
CHANGED  soothfast_report::perf_table::Row (signature)
CHANGED  soothfast_report::perf_table::html (body)
CHANGED  soothfast_report::perf_table::markdown (body)
CHANGED  soothfast_report::perf_table::rows (body)
CHANGED  soothfast_report::trend_chart::render (body)
```

### 📊 Gate movement

| item | metric | was | now | delta |
|---|---|---:|---:|---:|
| `soothfast_docs::bench_claim_parse` | allocs | 6.0 | 3.0 | -50.0% |


## 0.4.4 - 2026-10-21

<!-- soothfast:notes -->
### Overview

`cargo soothfast test --no-run` failed in 0.4.3 whenever a change selected
any package, because the flag reached cargo twice. It now builds the
selected packages' test binaries and stops: nothing runs, and no pass is
read or stored.

### Upgrade notes

Nothing is required.
<!-- /soothfast:notes -->

### 🐛 Fixes

- Honor --no-run in cargo soothfast test (#263)


## 0.4.3 - 2026-10-20

<!-- soothfast:notes -->
### Overview

`cargo soothfast test` can now be told which files a package's tests depend
on, instead of only which to ignore. A `[test.packages.NAME]` table in
`soothfast.toml` lists globs relative to the package's directory, and a
file the package owns that matches none of them neither selects the package
nor enters its key. A package at the workspace root, which owns every file
outside its members, no longer re-runs its tests each time a file is added
at the root. `inputs`, `ignore` and the build-wide files keep their
precedence, a package's own `Cargo.toml` always counts, and a nested
member's files stay the member's.

### Upgrade notes

Nothing is required. A package without a `[test.packages.NAME]` table
behaves as before. When adding one, list everything its tests read from
inside the package directory, including the generated `tests/soothfast_docs/`
and `examples/soothfast_capture/` targets; see `docs/testing.md`.
<!-- /soothfast:notes -->

### ✨ Features

- Per-package file allow-lists for cargo soothfast test (#260)

### 🔧 Internal

- Pin dtolnay/rust-toolchain to a master commit (#258)


## 0.4.2 - 2026-10-20

<!-- soothfast:notes -->
### Overview

`docs gen-tests` now compiles a package's doc tests into one test target,
`tests/soothfast_docs/`, and its `capture-output` blocks into one example,
`examples/soothfast_capture/`, instead of one binary per page and one per
block. On a package with 44 tested pages and 113 capture blocks, that
replaced 113 examples taking 114 GB with one of 1.39 GB. `docs capture` no
longer erases a feature-gated block's recorded output when the feature is
off. `cargo soothfast test` now runs every test binary in the build's own
`cargo` invocation and digests each executable once per run, so a run whose
tests had all passed no longer hangs re-reading every example in a large
package. `cargo soothfast --version` prints the CLI's version.

### Upgrade notes

- Run `cargo soothfast docs gen-tests -p PKG` once for each package. It
  deletes the per-page `tests/soothfast_doc_*.rs` and per-block
  `examples/soothfast_capture_*.rs` files, and `docs check` fails until you
  run it.
- The first `cargo soothfast test` run after upgrading re-runs every binary,
  since the generated targets changed.
- A capture block that needs a feature without a `feature=` tag now breaks
  the whole package's capture when that feature is off, because every block
  compiles into one example. Tag it with `feature=`.
- A package's pages share one test crate and its capture blocks share one
  example crate, so `#[macro_export]` macros, `linkme` registrations and
  global allocators reach across blocks. gen-tests rejects two blocks that
  each install a global allocator.
- Library API change: `soothfast_docs::gentests::capture_examples` is
  removed. Use `capture_ids` for a page's block ids and `capture_set` for
  the generated files.
<!-- /soothfast:notes -->

### ✨ Features

- One doc-test target and one capture example per package (#253)

### 🐛 Fixes

- Digest each test executable once, reading only loaded sections (#252)
- Run the test shim from a copy taken before the build (#250)
- Run tests in the build's own cargo invocation (#248)

---

### 🔍 API surface

```
# soothfast-docs
ADDED    soothfast_docs::gentests::CAPTURE_DIR
ADDED    soothfast_docs::gentests::CAPTURE_DISABLED
ADDED    soothfast_docs::gentests::CAPTURE_EXAMPLE
ADDED    soothfast_docs::gentests::CAPTURE_UNKNOWN
ADDED    soothfast_docs::gentests::DOC_TESTS_DIR
ADDED    soothfast_docs::gentests::Generated
ADDED    soothfast_docs::gentests::OWNED
ADDED    soothfast_docs::gentests::capture_ids
ADDED    soothfast_docs::gentests::capture_set
ADDED    soothfast_docs::gentests::doc_test_set
ADDED    soothfast_docs::gentests::owning_target
ADDED    soothfast_docs::gentests::recorded_source
REMOVED  soothfast_docs::gentests::capture_examples
CHANGED  soothfast_docs::gentests::test_file (body)
```


## 0.4.1 - 2026-10-20

<!-- soothfast:notes -->
### Overview

`cargo soothfast test` now keys a test binary on the files its package owns,
the same set selection assigns to it. In 0.4.0 a package at the workspace
root hashed every file in the repository, nested members and `ignore`d paths
included, so any edit anywhere, a docs-only commit among them, invalidated
the root package's stored passes and it re-ran on every push.

### Upgrade notes

Nothing is required. The first run after upgrading misses the cache once,
since keys change. A test that reads a nested member's file or an `ignore`d
file at runtime is no longer re-run when that file changes; declare such
files in `[test] inputs`.
<!-- /soothfast:notes -->

### 🐛 Fixes

- Key a test on the files its package owns (#245)


## 0.4.0 - 2026-10-20

<!-- soothfast:notes -->
### Overview

Under callgrind, `gate` and `measure` now reuse a single item's measurement
when the machine code it executed is unchanged, so an edit re-measures only
the items that run what changed. A dependency upgrade that changes inlined
code is caught the same way. `cargo soothfast test` is a new replacement for
`cargo test` that builds only the packages a change can affect and skips test
binaries that already passed with the same code and inputs. The reusable
`soothfast-gate.yml` workflow now fails its job when the gate fails; before
this release, piping the gate through `tee` hid its exit code, so a
regression never failed the job.

### Upgrade notes

A job calling `soothfast-gate.yml` starts failing on real regressions, which
it never did before. Per-item reuse needs the CLI and the bench harness both
at 0.4.0; with an older harness the gate prints that reuse is off and
measures in full. To reuse items across CI runs, add `.soothfast/items` and
`.soothfast/maps` to the cache step that already holds `.soothfast/runs` (see
`docs/gating.md`). Code that called `soothfast_measure::callgrind::measure`
or `measure_all` directly now gets a `Measurement` with `ir` and the executed
functions instead of a bare `u64`. `cargo soothfast test` and the `[test]`
table in `soothfast.toml` are opt-in.
<!-- /soothfast:notes -->

### ✨ Features

- Cargo soothfast test, run only affected tests in CI (#237)
- Reuse unchanged items under callgrind, record on master (#236)

### 🐛 Fixes

- Unblock deploy-docs, one gate comment per crate (#241)

### 📦 Dependencies

- Bump the all-dependencies group across 1 directory with 3 updates (#235)
- Bump zizmorcore/zizmor-action from 0.6.3 to 0.6.4 (#232)
- Bump taiki-e/install-action from 2.87.2 to 2.87.20 (#231)
- Bump github/codeql-action/upload-sarif from 4.37.9 to 4.38.2 (#230)
- Bump @cloudflare/workers-types from 5.20260905.1 to 5.20260924.1 in /bot (#229)
- Bump cloudflare/wrangler-action from 4.0.0 to 4.1.3 (#228)
- Bump astral-sh/setup-uv from 10.0.1 to 10.2.0 (#227)

---

### 🔍 API surface

```
# soothfast-measure
ADDED    soothfast_measure::callgrind::Measurement
CHANGED  soothfast_measure::callgrind::annotate (body)
CHANGED  soothfast_measure::callgrind::measure (signature)
CHANGED  soothfast_measure::callgrind::measure_all (signature)
CHANGED  soothfast_measure::main (body)
CHANGED  soothfast_measure::runner::main (body)
```


## 0.3.4 - 2026-09-27

<!-- soothfast:notes -->
### Overview

A `measure` that reuses a stored callgrind run now keeps every counter that
run recorded, not only `ir`, `allocs` and `bytes`. In 0.3.3 a reuse hit
dropped the perfcnt and asyncexec counters from the saved baseline, so any
`soothfast:claim` on `perfcnt.instructions` failed `docs check` with no
measurement. `report changelog` without `--against-ref` now refuses to run
when `CHANGELOG.md` already records a release, instead of silently replacing
a populated Unreleased section with an empty initial-surface one.

### Upgrade notes

Nothing is required. A job that caches a baseline saved by 0.3.3's `measure`
should drop that cache entry once, since the saved file is missing counters
and a restored copy keeps failing claims until it is measured again. A
`report changelog` call that omitted `--against-ref` on a repository with a
released section now exits nonzero and names the ref to pass.
<!-- /soothfast:notes -->

### 🐛 Fixes

- Refuse to empty a populated changelog without --against-ref (#223)
- Carry every counter on a reused callgrind baseline (#221)


## 0.3.3 - 2026-09-26

<!-- soothfast:notes -->
### Overview

A pull request's gate no longer measures its merge-base from scratch when the
default branch already has. With `gate: true`, the action now gates every
push to the default branch against its parent, which stores that commit's run
for the next pull request to reuse. Stored runs are keyed on the backend that
actually measured and, for callgrind, on the CPU valgrind presents to the
program, the libc it loads and the valgrind version, rather than the host's
model name, so hosted runners of different CPU models share them. `measure`
reuses a stored callgrind run of the same bench binary and measures only
timing again. A perfcnt run is stored only when a second reading of its
counters agrees with the first, so one bad reading can no longer fail every
later gate that reuses it.

### Upgrade notes

A workflow that already calls the action on pushes to its default branch
starts recording with no change; that is one extra gate per push. For pull
requests to benefit, cache `.soothfast/runs` in the same job on pushes and
pull requests alike, and add `.soothfast/` to `.gitignore`, since a run is
stored under its commit only from a clean tree (see `docs/gating.md`,
"Reusing a measured reference"). Runs stored by 0.3.2 and earlier are not
reused: their keys named neither the backend nor the callgrind guest, so the
first gate after upgrading measures in full. A bench binary built with an
older harness than the CLI cannot answer the new `--env` probe, and the gate
then runs without its cache and says so; bump `soothfast` in `Cargo.lock`
along with the CLI. `measure --no-reuse` measures in full when a stored run
should not be trusted.
<!-- /soothfast:notes -->

### ✨ Features

- Measure reuses a stored callgrind run of its binary (#212)
- Record a reference run on default-branch pushes (#208)

### 🐛 Fixes

- Store perfcnt runs only when readings agree (#213)
- Key stored runs on the backend and guest that measured (#211)

### 📦 Dependencies

- Bump syn from 3.0.4 to 3.0.5 in the all-dependencies group (#203)

---

### 🔍 API surface

```
# soothfast-measure
ADDED    soothfast_measure::callgrind::Guest
ADDED    soothfast_measure::callgrind::guest
ADDED    soothfast_measure::callgrind::print_guest_view
CHANGED  soothfast_measure::main (body)
CHANGED  soothfast_measure::runner::main (body)
```


## 0.3.2 - 2026-09-11

<!-- soothfast:notes -->
### Overview

Settings that had to be repeated on every command line move into
`soothfast.toml`: the Cargo features a gate, a measurement or spec generation
builds under, and the features and packages the changelog reads its API
surface from. The gate stops letting a reference it could not pin decide a
verdict quietly. When a pull request moves soothfast across a requirement the
merge-base excludes, the gate rewrites that requirement in its throwaway
worktree and retries, and when the pin still cannot land it says so in the
banner, the verdict line and the triage artifact rather than reporting the
harness delta as the code's. The changelog draft now drops the bot's own
regeneration commits by author, so a release stops listing the paperwork that
produced it.

### Upgrade notes

Nothing changes for a repository running 0.3.1 today. Every key and flag here
is opt-in, and an absent or unchanged `soothfast.toml` behaves exactly as
before. Three things are worth knowing. A repository that renamed the action's
`bot-slug` sets `[changelog] bot-author` to match, or its bot's commits keep
appearing in its changelog. A gate run whose reference harness could not be
pinned now fails a regression instead of reporting it as the measured code's;
read the deltas first, and pass `--allow-harness-change` only once they are
the shape of a harness bump rather than a change. And an unknown key under
`[gate]` or `[changelog]` is an error, where a `[changelog]` table was
previously skipped whole.
<!-- /soothfast:notes -->

### ✨ Features

- Read gate and changelog features from soothfast.toml (#195)

### 🐛 Fixes

- Drop the soothfast bot's own commits from the changelog (#199)
- Pin the gate harness across an incompatible requirement (#196)


## 0.3.1 - 2026-09-06

<!-- soothfast:notes -->
### Overview

A follow-up to 0.3.0 for repositories whose layout the one-step action could
not yet run as declared. The action now passes Cargo features through to the
gate, the baseline measurement, and spec generation, with a separate feature
set for the changelog's API surface; it can diff the changelog over crates
that have no bench target; and `regen-run` lands any other derived file (an
SDK, a rendered report) through the same bot pull request. The broker now
judges an annotated tag by the commit under it, so a release from such a tag
cannot fail on the tag object.

### Upgrade notes

Nothing changes for a job that already runs 0.3.0. A bench target that
declares `required-features` needs `features:` on the step; a crate with an
API but no bench needs `changelog-packages:`; a repository whose derived
files come from `sdk gen` or a custom command moves that command into
`regen-run:` with its output paths in `regen-paths:`, both required
together. See `docs/ci.md` for the input table.
<!-- /soothfast:notes -->

### ✨ Features

- Feature, package, and custom regeneration inputs (#187)

### 🐛 Fixes

- Peel annotated tags in the broker's tag rule (#188)


## 0.3.0 - 2026-09-06

<!-- soothfast:notes -->
### Overview

soothfast now installs into another repository with one
`uses: Verdenroz/soothfast@v0.3.0` step in an existing workflow, the
Soothfast Bot GitHub App installed once, and no secrets. On pull requests the
step gates every bench-carrying package against the base branch and posts the
result as soothfast-bot; on pushes to the default branch it regenerates
`CHANGELOG.md` and any generate-mode specs and lands them as a pull request
that soothfast-bot opens and merges itself. The credential behind that is a
one-hour installation token minted by a small broker from the job's own
GitHub Actions OIDC identity, only for a job in a `soothfast-bot` environment
on the repository's default branch; a pull request job never holds a token at
all, the broker posts the comment for it. Release notes now keep scoped and
breaking conventional-commit subjects, and the API surface block reports a
public field or variant change as a signature change.

### Upgrade notes

The action now gates pull requests and regenerates on default-branch pushes
by default. A job that only bumps the tag on the 0.2 `Setup cargo-soothfast`
step gets a second gate run on pull requests and, on its default branch, a
regeneration that fails at the token step. To keep the install-only
behaviour, pass `gate: false` and `changelog: false`. To use the bot, install
the App, create an environment called `soothfast-bot` with no branch policy,
give the job `contents: read`, `pull-requests: write`, and `id-token: write`,
and turn on auto-merge if the default branch has required checks. Callers of
the reusable `soothfast-gate.yml` no longer need to pass any secret; the
`CHANGELOG_APP_PRIVATE_KEY` secret is still declared, optional and ignored,
for this release. `soothfast_report::changelog::Change` gained the public
fields `scope` and `breaking`; a struct literal built outside the crate needs
both. See `docs/ci.md`.
<!-- /soothfast:notes -->

### ✨ Features

- Soothfast-bot identity for comments, pages, releases (#165)
- One-step soothfast action with bot landing (#164)
- Soothfast-bot OIDC token broker (#160)

### 🐛 Fixes

- Count struct and enum members as signature (#178)
- Keep scoped and breaking subjects in the changelog (#176)

### ⚡ Performance

- Reuse the gate's worktree, binaries, and rustdoc output (#156)

### 📦 Dependencies

- Bump github/codeql-action/upload-sarif from 4.37.8 to 4.37.9 (#170)
- Bump zizmorcore/zizmor-action from 0.6.2 to 0.6.3 (#168)
- Bump taiki-e/install-action from 2.86.7 to 2.87.2 (#171)
- Bump step-security/harden-runner from 2.21.0 to 2.21.1 (#169)
- Bump dtolnay/rust-toolchain to current stable (#166)
- Bump taiki-e/install-action from 2.86.6 to 2.86.7 (#152)
- Bump astral-sh/setup-uv from 6.4.3 to 10.0.1 (#151)
- Bump step-security/harden-runner from 2.20.0 to 2.21.0 (#153)
- Bump syn from 3.0.3 to 3.0.4 in the all-dependencies group (#150)

### 🔧 Internal

- Check release binaries against the target list (#177)
- Author the gh-pages commit as soothfast-bot (#174)
- Move every workflow off the App private key (#163)
- Land the changelog as soothfast-bot via the broker (#161)

---

### 🔍 API surface

```
# soothfast-docs
CHANGED  soothfast_docs::diff::SurfaceDiff (body)
CHANGED  soothfast_docs::surface::ItemInfo (body)
CHANGED  soothfast_docs::surface::from_rustdoc (body)

# soothfast-report
ADDED    soothfast_report::changelog::unparsed_subjects
CHANGED  soothfast_report::changelog::Change (signature)
CHANGED  soothfast_report::changelog::changes_from_subjects (body)
```


## 0.2.0 - 2026-08-30

<!-- soothfast:notes -->
### Overview

Four gaps a consumer hit in practice, closed. Bind fingerprints no longer
go stale when someone edits a comment, `spec probe` can reach a `POST`
route and lock what passed when an upstream flakes, and release notes lead
with what merged, grouped by type and carrying their pull requests, with
section icons a repo can override in its own `soothfast.toml`.

Intel macOS gets a prebuilt binary again. v0.1.19 shipped four of five:
that job was pinned to a retired runner image, so it was never scheduled
and timed out a day later as cancelled, failing nothing and uploading
nothing. It now cross-compiles on the arm64 runner, and a check counts
what actually attached.

The minor bump is deliberate: two public items changed incompatibly, and
under `0.x` cargo treats a patch bump as compatible, so shipping this as
`0.1.20` would have handed a direct dependent a compile error on a routine
`cargo update`.

### Upgrade notes

**If you commit a `soothfast.lock`, it needs a one-time re-accept.** A
bind fingerprint used to hash every byte of an item's source span,
comments included, so rewording a `//` inside a bound function reported
the prose as STALE saying "code changed under this prose" when no code
had. Ordinary comments are now stripped before hashing. `///` and `//!`
still count, because a doc comment on a field is part of the contract the
prose is bound to.

Changing the hash input invalidates every existing lock. You do not have
to work out which pages are affected: run `docs check` and it names the
command for each one. First it reports the format itself, once per
invocation, until your first accept rewrites the lock at v2:

```
FAIL  soothfast.lock is format v1, this build derives v2: fingerprints
      are not comparable across formats, so re-verify each bind, then
      `docs accept`
```

After that first accept the format line is gone for good, and each page
you have not reached yet reports `not locked` and names the package that
owns it. **Re-verify the prose, then accept once per package, with
explicit paths.** A full-scope accept (no paths) errors on the first bind
outside the named package, so a repo whose binds span several crates
cannot migrate in one command. This repo's nine binds
took five invocations; yours will differ:

```console
$ cargo soothfast docs accept -p soothfast         README.md docs/index.md
$ cargo soothfast docs accept -p soothfast-measure docs/measuring.md docs/gating.md
$ cargo soothfast docs accept -p soothfast-docs    docs/living-docs.md
$ cargo soothfast docs accept -p soothfast-spec    docs/spec.md
$ cargo soothfast docs accept -p soothfast-sdk     docs/sdk.md
```

Order does not matter. Only fingerprints move: no prose is rewritten. A
lock written by a *newer* build is refused rather than overwritten, so an
older CLI cannot silently delete a teammate's accepted binds.

**Library API.** Two items changed incompatibly. Neither affects the CLI
or `soothfast` itself, only code depending on the engine crates directly:

- `soothfast_docs::lockfile::read` now returns `Lock` (the binds plus the
  format version they were written under) instead of `Binds`. Reach for
  `.binds` where you had the map, and `lockfile::comparable` where you
  want entries a fresh accept may merge over.
- `soothfast_report::changelog::DraftInputs` gains two required fields.
  Pass `changes: &[]` and `icons: &Icons::default()` to keep the previous
  behavior; both work inline in the struct literal.

Nothing else needs action. Measurement baselines and `soothfast-gate.lock`
are unaffected: they key on the macro-side fingerprint, which never saw
comments in the first place, so `soothfast.lock` is the only file that
moved.
<!-- /soothfast:notes -->

### ✨ Features

- Give dependency updates their own section (#135)
- Let a repo configure its changelog section icons (#132)
- Lead release notes with what merged (#128)
- Probe non-GET routes and lock what passed (#125)
- Gate accept headroom, partial --only, walltime downgrade (#116)

### 🐛 Fixes

- Build the Intel macOS binary on a live runner (#134)
- Stop hashing comments in bind fingerprints (#124)
- Resume changelog regen on bracketed headings (#121)
- Gate accept cache reuse and swallowed cargo stderr (#114)
- Sync untracked .cargo/config.toml into gate worktrees (#113)

### 📝 Documentation

- Size --headroom to real jitter, not one run (#117)

### 📦 Dependencies

- Bump step-security/harden-runner from 2.20.0 to 2.21.0 (#138)
- Bump github/codeql-action/upload-sarif from 4.37.0 to 4.37.8 (#140)
- Bump Swatinem/rust-cache from 2.9.1 to 2.9.2 (#141)
- Bump ossf/scorecard-action from 2.4.3 to 2.4.4 (#139)
- Bump taiki-e/install-action from 2.85.13 to 2.86.6 (#137)

---

### 🔍 API surface

```
# soothfast-docs
ADDED    soothfast_docs::lockfile::Lock
ADDED    soothfast_docs::lockfile::VERSION
ADDED    soothfast_docs::lockfile::comparable
CHANGED  soothfast_docs::lockfile::read (signature)
CHANGED  soothfast_docs::lockfile::write (body)
CHANGED  soothfast_docs::surface::ItemInfo (body)

# soothfast-spec
ADDED    soothfast_spec::probe::shape::template_matches

# soothfast-report
ADDED    soothfast_report::changelog::Change
ADDED    soothfast_report::changelog::Icons
ADDED    soothfast_report::changelog::changes_from_subjects
CHANGED  soothfast_report::changelog::DraftInputs (body)
CHANGED  soothfast_report::changelog::draft (body)
```


## 0.1.19 - 2026-08-27

<!-- soothfast:notes -->
### Overview

A feature release adding `cargo soothfast gate accept`, a `docs
accept`-style mechanism for a benchmark whose cost genuinely changed as
the reviewed result of a bug fix.

### Notes

Currently-failing metrics are recorded into a committed
`soothfast-gate.lock` with a required justification. `gate` reports a
covered metric as `ACPT` instead of `FAIL` as long as the reference side
hasn't moved past the reviewed commit, treating the accepted value as a
one-sided ceiling rather than widening the bench's tolerance permanently.
The entry is pruned automatically once a real baseline captures the
accepted cost as the new normal.
<!-- /soothfast:notes -->

### API surface

No public API changes.

### Performance

| item | metric | was | now | delta |
|---|---|---:|---:|---:|
| _no movement past gate thresholds_ | | | | |


## 0.1.18 - 2026-08-25

<!-- soothfast:notes -->
### Overview

A patch release making registry dumps build under the dev profile:
route discovery in `spec check`, `spec gen`, and `sdk gen`, and the
item listing in `coverage measure`. No public API changes to the
library crates; `measure`/`gate` numbers are unaffected.

### Notes

A registry dump only executes the bench binary to print its linkme
registrations, but it was built exactly like a measurement: bench
profile at opt-level 3 with `codegen-units` pinned to 1. For
downstream workspaces that pinned, optimized compile dominated `spec
check` wall clock in CI. Discovery runs now pass `--profile dev` and
skip the pin; measurement commands (`measure`, `gate`, `trend`,
`report`) still build the bench profile pinned to `codegen-units = 1`.

Discovery artifacts also land in `target/debug` instead of sharing
the bench profile's directory, so jobs that mix discovery and
measurement no longer invalidate each other's build caches.
<!-- /soothfast:notes -->

### API surface

No public API changes.

### Performance

| item | metric | was | now | delta |
|---|---|---:|---:|---:|
| _no movement past gate thresholds_ | | | | |


## 0.1.17 - 2026-08-24

<!-- soothfast:notes -->
CI-only release, no runtime behavior change. `cargo-soothfast`'s own CI
now builds itself once per run and shares that binary across the docs,
gate, and deploy jobs instead of rebuilding from source in each;
release binaries are now published for five platforms instead of just
`x86_64-unknown-linux-gnu`.

A new composite action (`action.yml` at the repo root) installs the
CLI in a consumer's own CI with the version pinned from its
`Cargo.lock`, cached across workflow runs.

`SOOTHFAST_BENCH_TOOLCHAIN` lets a job pin `cargo bench`'s toolchain
independently of the active one, set alongside
`SOOTHFAST_RUSTDOC_TOOLCHAIN` so a job running both `spec`/`docs` and
rustdoc-JSON commands compiles its dependency graph once instead of
twice. `measure`/`gate` are unaffected unless a caller sets it.
<!-- /soothfast:notes -->

### API surface

No public API changes.

### Performance

| item | metric | was | now | delta |
|---|---|---:|---:|---:|
| _no movement past gate thresholds_ | | | | |


## 0.1.16 - 2026-08-22

<!-- soothfast:notes -->
### Overview

A patch release fixing a gate false positive on short,
allocator/dynamic-linker-heavy benchmarks, and unifying the workspace
onto one `syn` major version after a dependency update pulled in a
second. No public API changes.

### Issues fixed

- `walltime` gate false-fails on short benchmarks whose
  instruction-counter jitter lands just past the flat 0.5% cutoff,
  even with an unchanged fingerprint and identical allocs/bytes
  (#93, #94)

### Notes

Short benchmarks whose instruction count is dominated by allocator or
dynamic-linker overhead could fail the walltime gate on ordinary
counting jitter: a roughly 20K-instruction bench moving by 106
instructions is a larger share of its own count than the same jitter
is for a benchmark with millions, so the flat 0.5% cutoff that
corroborates a genuine regression missed it by a fraction of a
percentage point even with fingerprint, allocs, and bytes unchanged.
`counters_flat_on_unchanged_code()` now also accepts a fixed
150-instruction floor alongside that percentage, wide enough to
absorb the jitter on small benchmarks while staying negligible above
roughly 30K instructions, where the percentage still governs.

linkme 0.3.37 moved its proc-macro implementation onto syn 3.
soothfast-macros now targets syn 3 as well, so the workspace's two
proc-macro crates share one major version instead of leaving
`cargo-deny`'s duplicate-version check to reject the split.

### Dependencies

- `linkme` 0.3.36 to 0.3.37 (#85)
- `syn` 2 to 3 for `soothfast-macros`, to keep `cargo-deny`'s
  duplicate-version check passing after that bump (#96)
<!-- /soothfast:notes -->

### API surface

No public API changes.

### Performance

| item | metric | was | now | delta |
|---|---|---:|---:|---:|
| _no movement past gate thresholds_ | | | | |


## 0.1.15 - 2026-08-20

<!-- soothfast:notes -->
Instruction counts only compare across builds that made the same codegen
decisions. Every measurement build now pins `codegen-units = 1` on both
sides of a comparison, so a bench nobody touched stops reporting the
repartitioning of unrelated code as a regression. What pinning cannot
reach, a build stamp records: the `rustc` version, the profile tables
cargo honours, and the flags reaching rustc. When two runs disagree the
gate names the field that differs and softens the deterministic counters,
which is what lets a profile change land through the gate that measures
it. A bench too small to survive a tight threshold can widen its own with
`#[bench(tolerance = "8%")]`.

That stamp also makes reuse checkable, so `--against-ref` no longer
re-measures a merge-base it has already measured. Runs are kept under
`.soothfast/runs/`, keyed by the commit and by the bench binary's machine
code, so a merge-base that was never gated still hits whenever an earlier
commit built the same binary. Counters carry across runs and the clock
does not, so `walltime` softens against a reused reference.
<!-- /soothfast:notes -->

### API surface

```
# soothfast-macros
CHANGED  soothfast_macros::bench (body)

# soothfast-registry
CHANGED  soothfast_registry::MeasuredItem (body)

# soothfast-site
CHANGED  soothfast_site::config::parse (body)
```

### Performance

| item | metric | was | now | delta |
|---|---|---:|---:|---:|
| _no movement past gate thresholds_ | | | | |


## 0.1.14 - 2026-08-15

<!-- soothfast:notes -->
`spec gate` acknowledges deliberate breaks by the spec's own version:
breaking findings pass on a semver-major bump of `info.version` in the
same diff and fail otherwise, so the acknowledgment is priced where
consumers already look. `--allow-breaking` stays as the blanket override
for coordinated releases and versionless dialects.
<!-- /soothfast:notes -->

### API surface

No public API changes.

### Performance

| item | metric | was | now | delta |
|---|---|---:|---:|---:|
| _no movement past gate thresholds_ | | | | |


## 0.1.13 - 2026-08-15

<!-- soothfast:notes -->
Spec reconciliation proves every operation exists; nothing proved an
endpoint still populates what it answers. `cargo soothfast spec probe`
launches the package's embedded server, fires the requests declared in
`probes.toml`, and holds each response to four checks: field population
against a committed `probes.lock`, spec-declared coverage of fields never
populated, structure against the response schema, and per-probe sanity
assertions. Accepting folds observations back into the lock with the same
no-delete-to-go-green discipline as the perf baseline.
<!-- /soothfast:notes -->

### API surface

```
# soothfast-spec
ADDED    soothfast_spec::probe
ADDED    soothfast_spec::probe::assert
ADDED    soothfast_spec::probe::assert::Assertion
ADDED    soothfast_spec::probe::baseline
ADDED    soothfast_spec::probe::baseline::Baseline
ADDED    soothfast_spec::probe::baseline::Class
ADDED    soothfast_spec::probe::baseline::Findings
ADDED    soothfast_spec::probe::baseline::ProbeLock
ADDED    soothfast_spec::probe::coverage
ADDED    soothfast_spec::probe::coverage::declared_paths
ADDED    soothfast_spec::probe::population
ADDED    soothfast_spec::probe::population::populate
ADDED    soothfast_spec::probe::shape
ADDED    soothfast_spec::probe::shape::Violation
ADDED    soothfast_spec::probe::shape::response_schema
ADDED    soothfast_spec::probe::shape::validate
```

### Performance

| item | metric | was | now | delta |
|---|---|---:|---:|---:|
| _no movement past gate thresholds_ | | | | |


## 0.1.12 - 2026-08-15

<!-- soothfast:notes -->
Trend charts are readable at fleet scale. The fleet renders as a
p10-p90 band with a median line, and only items whose final point
drifted past the metric's threshold get a labeled line, capped at a
colorblind-validated palette with the overflow counted in the footer.
Walltime is fleet-relative, so a runner-speed shift that moves every
item together no longer reads as a fleet of regressions.
<!-- /soothfast:notes -->

### API surface

```
# soothfast-report
CHANGED  soothfast_report::trend_chart::METRICS (body)
CHANGED  soothfast_report::trend_chart::render (signature)
```

### Performance

| item | metric | was | now | delta |
|---|---|---:|---:|---:|
| _no movement past gate thresholds_ | | | | |


## 0.1.11 - 2026-08-15

<!-- soothfast:notes -->
`spec gate --from-committed` reads the committed spec files at the
merge-base instead of rebuilding it in a worktree, which cuts the base
side of the gate to seconds for repos that already require the freshness
check. Every parsed file must re-render byte-identically, so a stale or
hand-edited base fails loudly rather than diffing wrong. The walltime
gate also now requires both round pairs to fail before reporting a
regression.
<!-- /soothfast:notes -->

### API surface

```
# soothfast-spec
ADDED    soothfast_spec::SpecKind::render
ADDED    soothfast_spec::graphql::from_sdl
ADDED    soothfast_spec::graphql::sdl::from_sdl
ADDED    soothfast_spec::serialize::from_text
CHANGED  soothfast_spec::providers::parse (body)
```

### Performance

| item | metric | was | now | delta |
|---|---|---:|---:|---:|
| _no movement past gate thresholds_ | | | | |


## 0.1.10 - 2026-08-15

<!-- soothfast:notes -->
Sites published with `docs gh-deploy` now include a `.nojekyll` marker.
GitHub Pages otherwise runs branch-published sites through Jekyll, which
strips underscore-prefixed paths like `_soothfast/` and served the site
without its stylesheets.
<!-- /soothfast:notes -->

### API surface

```
# soothfast-site
CHANGED  soothfast_site::build::build (body)
```

### Performance

| item | metric | was | now | delta |
|---|---|---:|---:|---:|
| _no movement past gate thresholds_ | | | | |


## 0.1.9 - 2026-08-14

<!-- soothfast:notes -->
The gate got cheap. Callgrind measurements run four-wide, deterministic
counters are collected once per side instead of every round, and two sides
with byte-identical `.text` sections skip measurement entirely. A passing
gate saves its run as a baseline that `trend append --from-baseline` reuses
instead of re-measuring, the merge-base worktree keeps a persistent target
dir so dependencies compile once per machine, and releases ship a prebuilt
x86_64-linux `cargo-soothfast` that cargo-binstall resolves. finance-query's
deploy gate drops from ~1400 sequential valgrind launches to ~176 spawn
slots.

Walltime overruns with flat deterministic counters on unchanged code now
downgrade to a SOFT warning: identical work on a different clock is the
machine, not a regression. And `report changelog` no longer lets one
unchanged crate's "no changes" sentinel hide other crates' findings — the
bug that would have shipped these notes claiming no API changes.
<!-- /soothfast:notes -->

### API surface

```
# soothfast-measure
ADDED    soothfast_measure::callgrind::measure_all
CHANGED  soothfast_measure::main (body)
CHANGED  soothfast_measure::runner::main (body)
```

### Performance

| item | metric | was | now | delta |
|---|---|---:|---:|---:|
| _no movement past gate thresholds_ | | | | |


## 0.1.8 - 2026-08-12

<!-- soothfast:notes -->
`gate --against-ref` now pins the reference worktree's locked `soothfast*`
crates to the versions in HEAD's `Cargo.lock` before measuring. The harness
compiles into both bench binaries, so a harness bump riding along in a
lockfile change made the gate compare two measurement protocols and report
the difference as a regression in the measured project — finance-query's
deploy gate failed at +8.2% Ir on a commit that touched no benchmarked code,
because its base side still measured one unaveraged callgrind iteration
under the 0.1.5 protocol. Other dependencies are deliberately left as the
reference locked them; a slow `serde` bump is exactly what the gate exists
to catch.

The walltime threshold now scales with the measured A/A noise floor:
`max(+10%, 3x noise)`. A fixed +10% sits at ~2 sigma on the 4.75% noise
floors shared runners produce — an A/A control with matched runners and a
comment-only change failed five of 176 items on walltime alone — while the
previous rule (and the interim 3x off-switch this release replaces, which
briefly existed on master as an unreleased fix) stopped gating walltime
entirely on such runners. Scaling keeps every run gated at 3 sigma or wider.
<!-- /soothfast:notes -->

### API surface

No public API changes.

### Performance

| item | metric | was | now | delta |
|---|---|---:|---:|---:|
| _no movement past gate thresholds_ | | | | |


## 0.1.7 - 2026-08-11

<!-- soothfast:notes -->
The callgrind backend reported a single unaveraged iteration. `measure` pinned
K to 1 while the module doc described `(2K − K)/K`, and `run_ir` had accepted
an arbitrary iteration count all along — only the caller was fixed at one.

Individual callgrind iterations vary more than the gate's own threshold
tolerates. Measured across twelve iteration counts on a real workload,
consecutive iterations ranged from 5,156,616 to 5,641,041 instructions, a 9.4%
spread with no trend. The per-iteration estimate settles within 0.05% of its
final value from K=6 onward, while K=2, K=4 and K=5 still deviate by up to
1.4%. K is now 10.

Found on finance-query, where `gate` failed at +7.6% on a serde bench between
two commits whose only difference was workflow YAML. A CI job built both sides
the way `gate` does — head at the workspace root, base in a
`.soothfast/worktrees/<sha>` worktree — and hashed the machine code: byte
identical, so nothing about the binaries explained the delta. The failing
measurement matched that workload's second iteration to within 43 instructions.

This averages the noise rather than removing its cause. The two sides still run
from working directories about 60 characters apart in length, which is worth
about 0.08% on its own; the same binary run from a 42- and a 115-character path
measures 4,858,401 against 4,862,212 instructions. Running both sides from
paths of equal length is the durable fix and remains to be done.
<!-- /soothfast:notes -->

### API surface

No public API changes.

### Performance

| item | metric | was | now | delta |
|---|---|---:|---:|---:|
| _no movement past gate thresholds_ | | | | |


## 0.1.6 - 2026-08-11

<!-- soothfast:notes -->
The `asyncexec` backend was measured but never gated. Poll and wake counts
flowed all the way through — macro, runner, `collect`, the saved baseline,
and the perf table's `polls` column — and `gate` compared none of them. An
async regression that added an await point was invisible to every metric
that can actually fail a build.

`polls` and `wakes` now gate at +5%, through the same integer-ceiling
comparator allocations use. Validated against finance-query's quote
dispatch, where one extra pending await moved instructions +0.4% — well
inside their threshold — while polls went 1 to 2 and wakes 0 to 1.
Instructions, allocations, and walltime all passed that change; only the
async counters caught it.

`bench_yield_chain` joins the registry's self-benches as the workspace's
first async bench, and both metrics are documented in `docs/gating.md`.
<!-- /soothfast:notes -->

### API surface

No public API changes.

### Performance

| item | metric | was | now | delta |
|---|---|---:|---:|---:|
| _no movement past gate thresholds_ | | | | |


## 0.1.5 - 2026-08-10

<!-- soothfast:notes -->
A `feature=NAME` fence tag accepted exactly one cargo feature, so a doc
block needing two to compile could not be gated correctly. Tagging it with
either feature alone leaves the generated test enabled — and failing to
build — under any feature set that turns that one on without the other.
Found on finance-query, where four `feature=risk` blocks each construct a
provider-routed handle: workspace feature unification turns `risk` on while
`polygon`/`fmp`/`alphavantage` stay off, so `cargo test --workspace` died
building the generated tests. `feature=` now takes a comma-separated list
and gates on `all` of them, the same convention `covers=` already uses, and
`scan` rejects a `feature=` tag that names no feature rather than silently
generating an ungated block.

Also pins `linkme` to `=0.3.36`. Its 0.3.37 release moved `linkme-impl` to
syn 3 while `serde_derive` is still on syn 2, which puts two `syn` versions
in the tree and fails cargo-deny's `bans` check. The pin comes off once
serde moves to syn 3.

The Unreleased section's Performance table now reports what moved against
the reference instead of a fresh snapshot of every item. A merge that
changed nothing still rewrote every row of that snapshot and opened a
changelog PR for it. `report changelog --against-ref` measures the ref side
too and reports only deterministic movement — instructions and allocations
— past the gate's own thresholds, so a no-op merge produces byte-identical
output. Walltime is deliberately absent: it swings 15-20% between two runs
of identical code on a shared CI runner, which is a verdict for `gate` to
deliver against a live noise floor, not a number to write into a permanent
record.
<!-- /soothfast:notes -->

### API surface

```
ADDED    soothfast_docs::markdown::CodeBlock::feature_list
ADDED    soothfast_report::changelog::PerfThresholds
CHANGED  soothfast_docs::gentests::capture_examples (body)
CHANGED  soothfast_docs::gentests::test_file (body)
CHANGED  soothfast_docs::markdown::scan (body)
CHANGED  soothfast_report::changelog::DraftInputs (field added)
```

### Performance

| item | instructions | median | p99 | allocs | polls |
|---|---:|---:|---:|---:|---:|
| `soothfast_docs::bench_claim_parse` | 2691 | 314.3ns | 316.4ns | 6 | n/a |
| `soothfast_docs::bench_markdown_scan` | 4716579 | 467.69µs | 509.62µs | 4114 | n/a |
| `soothfast_measure::bench_summarize` | 4163365 | 579.15µs | 671.79µs | 4 | n/a |
| `soothfast_measure::bench_sweep_evaluate` | 236 | 26.2ns | 26.5ns | 0 | n/a |
| `soothfast_registry::bench_fnv1a` | 245782 | 131.00µs | 133.83µs | 0 | n/a |
| `soothfast_report::bench_llms_render` | 3466251 | 425.24µs | 459.91µs | 7191 | n/a |
| `soothfast_report::bench_perf_table` | 8493595 | 1.21ms | 1.33ms | 8204 | n/a |
| `soothfast_sdk::bench_emit_typescript` | 19932078 | 2.88ms | 2.96ms | 42930 | n/a |
| `soothfast_sdk::bench_lower` | 11217252 | 1.71ms | 1.78ms | 23907 | n/a |
| `soothfast_site::bench_highlight` | 26477142 | 4.02ms | 4.09ms | 88069 | n/a |
| `soothfast_site::bench_md_render` | 29464163 | 4.40ms | 4.51ms | 68118 | n/a |
| `soothfast_spec::bench_openapi_diff` | 38441986 | 7.76ms | 10.23ms | 77722 | n/a |
| `soothfast_spec::bench_openapi_document` | 14309454 | 2.40ms | 2.49ms | 30152 | n/a |
| `soothfast_spec::bench_serialize_yaml` | 55380496 | 7.67ms | 10.50ms | 74277 | n/a |


## 0.1.4 - 2026-08-09

<!-- soothfast:notes -->
`Backend::Auto`/`Backend::All` were documented to fall back to callgrind
when a host has no PMU access, but never actually did: they only tried
perfcnt, so a PMU-less CI runner silently measured nothing and any
`X.perfcnt.instructions` claim had no data to evaluate. Found on
finance-query's own CI, where GitHub Actions runners have no PMU access.
The runner now falls back to callgrind and records its instruction count
under a synthetic `perfcnt` entry too, so existing claims stay satisfiable
regardless of which backend produced the number.

Separately, the 0.1.3 changelog guard fix had its own bug: it compared
only the CHANGELOG's top heading, which stays a released version for
every PR after a release, not just during the release PR's own run. That
made every PR since 0.1.3 skip changelog regeneration entirely instead of
starting the next Unreleased section. It now also checks the tag it's
diffing against, so it can tell "still mid-release" from "release already
tagged, new cycle starting" apart.
<!-- /soothfast:notes -->

### API surface

No public API changes.

### Performance

| item | instructions | median | p99 | allocs | polls |
|---|---:|---:|---:|---:|---:|
| `soothfast_docs::bench_claim_parse` | n/a | 236.5ns | 253.0ns | 6 | n/a |
| `soothfast_docs::bench_markdown_scan` | n/a | 416.18µs | 428.70µs | 4114 | n/a |
| `soothfast_measure::bench_summarize` | n/a | 667.48µs | 675.82µs | 4 | n/a |
| `soothfast_measure::bench_sweep_evaluate` | n/a | 25.2ns | 26.6ns | 0 | n/a |
| `soothfast_registry::bench_fnv1a` | n/a | 81.47µs | 81.85µs | 0 | n/a |
| `soothfast_report::bench_llms_render` | n/a | 298.46µs | 329.95µs | 7191 | n/a |
| `soothfast_report::bench_perf_table` | n/a | 816.88µs | 1.41ms | 8204 | n/a |
| `soothfast_sdk::bench_emit_typescript` | n/a | 2.25ms | 2.34ms | 42930 | n/a |
| `soothfast_sdk::bench_lower` | n/a | 1.48ms | 1.54ms | 23907 | n/a |
| `soothfast_site::bench_highlight` | n/a | 3.16ms | 3.24ms | 88069 | n/a |
| `soothfast_site::bench_md_render` | n/a | 3.08ms | 3.22ms | 68118 | n/a |
| `soothfast_spec::bench_openapi_diff` | n/a | 5.32ms | 6.11ms | 77722 | n/a |
| `soothfast_spec::bench_openapi_document` | n/a | 2.01ms | 2.18ms | 30152 | n/a |
| `soothfast_spec::bench_serialize_yaml` | n/a | 6.10ms | 6.70ms | 74277 | n/a |


## 0.1.3 - 2026-08-09

<!-- soothfast:notes -->
Every release cut so far had needed a manual follow-up PR to delete a
duplicate Unreleased section: the release PR renames the heading, but
`changelog.yml`'s own run fires before the new tag exists, so it diffs
against the still-current tag and injects a fresh Unreleased section right
on top of the one being retired. `report changelog` now checks the
CHANGELOG's top heading first and is a no-op once it's already been
renamed away from Unreleased, so future releases won't need one.
<!-- /soothfast:notes -->

### API surface

No public API changes.

### Performance

| item | instructions | median | p99 | allocs | polls |
|---|---:|---:|---:|---:|---:|
| `soothfast_docs::bench_claim_parse` | n/a | 237.5ns | 259.8ns | 6 | n/a |
| `soothfast_docs::bench_markdown_scan` | n/a | 442.97µs | 474.14µs | 4114 | n/a |
| `soothfast_measure::bench_summarize` | n/a | 656.93µs | 681.39µs | 4 | n/a |
| `soothfast_measure::bench_sweep_evaluate` | n/a | 25.1ns | 26.6ns | 0 | n/a |
| `soothfast_registry::bench_fnv1a` | n/a | 81.50µs | 81.83µs | 0 | n/a |
| `soothfast_report::bench_llms_render` | n/a | 300.81µs | 317.57µs | 7191 | n/a |
| `soothfast_report::bench_perf_table` | n/a | 830.78µs | 897.35µs | 8204 | n/a |
| `soothfast_sdk::bench_emit_typescript` | n/a | 2.23ms | 2.27ms | 42930 | n/a |
| `soothfast_sdk::bench_lower` | n/a | 1.47ms | 1.52ms | 23907 | n/a |
| `soothfast_site::bench_highlight` | n/a | 3.15ms | 3.22ms | 88069 | n/a |
| `soothfast_site::bench_md_render` | n/a | 3.12ms | 5.99ms | 68118 | n/a |
| `soothfast_spec::bench_openapi_diff` | n/a | 5.45ms | 6.22ms | 77722 | n/a |
| `soothfast_spec::bench_openapi_document` | n/a | 2.00ms | 2.17ms | 30152 | n/a |
| `soothfast_spec::bench_serialize_yaml` | n/a | 6.65ms | 7.07ms | 74277 | n/a |


## 0.1.2 - 2026-08-09

<!-- soothfast:notes -->
`changelog.yml` regenerates the Unreleased section on every PR now, which
used to be an all-or-nothing replacement: any hand-written context a
maintainer added ("why this matters", not just "what changed") got
silently deleted the next time the bot ran, sometimes minutes later. A
`<!-- soothfast:notes -->` block anywhere in the Unreleased section now
rides along untouched through every regeneration, spliced back in ahead of
the mechanical API-surface and performance data, until the section is
renamed to a real version and frozen like the rest of the release history.
This paragraph is that feature testing itself: written by hand, expected
to still be here after the bot's own runs on this PR regenerate everything
around it.
<!-- /soothfast:notes -->

### API surface

No public API changes.

### Performance

| item | instructions | median | p99 | allocs | polls |
|---|---:|---:|---:|---:|---:|
| `soothfast_docs::bench_claim_parse` | 2691 | 318.9ns | 324.1ns | 6 | n/a |
| `soothfast_docs::bench_markdown_scan` | 4717100 | 472.72µs | 498.68µs | 4114 | n/a |
| `soothfast_measure::bench_summarize` | 4163365 | 630.90µs | 1.61ms | 4 | n/a |
| `soothfast_measure::bench_sweep_evaluate` | 236 | 26.5ns | 30.4ns | 0 | n/a |
| `soothfast_registry::bench_fnv1a` | 245782 | 131.22µs | 158.49µs | 0 | n/a |
| `soothfast_report::bench_llms_render` | 3466252 | 422.74µs | 428.25µs | 7191 | n/a |
| `soothfast_report::bench_perf_table` | 8493592 | 1.16ms | 1.47ms | 8204 | n/a |
| `soothfast_sdk::bench_emit_typescript` | 19932078 | 2.94ms | 3.32ms | 42930 | n/a |
| `soothfast_sdk::bench_lower` | 11217251 | 1.73ms | 1.86ms | 23907 | n/a |
| `soothfast_site::bench_highlight` | 26477138 | 4.20ms | 4.62ms | 88069 | n/a |
| `soothfast_site::bench_md_render` | 29464161 | 4.41ms | 4.60ms | 68118 | n/a |
| `soothfast_spec::bench_openapi_diff` | 38441983 | 7.60ms | 8.63ms | 77722 | n/a |
| `soothfast_spec::bench_openapi_document` | 14309449 | 2.43ms | 5.11ms | 30152 | n/a |
| `soothfast_spec::bench_serialize_yaml` | 55380004 | 8.11ms | 10.19ms | 74277 | n/a |


## 0.1.1 - 2026-08-09

<!-- soothfast:notes -->
The changelog and spec bots now authenticate as the `soothfast-bot` GitHub
App instead of the default token. GitHub gates every subsequent workflow
run on a PR behind manual approval once a `github-actions[bot]`-authored
commit lands on it, which was blocking normal review on PRs the bots had
touched.

The Python SDK generator also gained a mypy fix: `server_env` now
casts to `Mapping[str, str]` before reaching `embedded_base_url`, since
`mypy --strict` rejects a `TypedDict` there even when every field is
`str`-typed. This was found on finance-query's own generated SDK, which
failed exactly this check.
<!-- /soothfast:notes -->

### API surface

No public API changes.

### Performance

| item | instructions | median | p99 | allocs | polls |
|---|---:|---:|---:|---:|---:|
| `soothfast_docs::bench_claim_parse` | n/a | 375.4ns | 390.7ns | 6 | n/a |
| `soothfast_docs::bench_markdown_scan` | n/a | 442.71µs | 474.80µs | 4114 | n/a |
| `soothfast_measure::bench_summarize` | n/a | 661.03µs | 676.83µs | 4 | n/a |
| `soothfast_measure::bench_sweep_evaluate` | n/a | 25.1ns | 25.9ns | 0 | n/a |
| `soothfast_registry::bench_fnv1a` | n/a | 81.50µs | 84.32µs | 0 | n/a |
| `soothfast_report::bench_llms_render` | n/a | 301.82µs | 311.20µs | 7191 | n/a |
| `soothfast_report::bench_perf_table` | n/a | 822.16µs | 868.62µs | 8204 | n/a |
| `soothfast_sdk::bench_emit_typescript` | n/a | 2.29ms | 2.40ms | 42930 | n/a |
| `soothfast_sdk::bench_lower` | n/a | 1.49ms | 1.62ms | 23907 | n/a |
| `soothfast_site::bench_highlight` | n/a | 3.14ms | 3.20ms | 88069 | n/a |
| `soothfast_site::bench_md_render` | n/a | 3.18ms | 3.24ms | 68118 | n/a |
| `soothfast_spec::bench_openapi_diff` | n/a | 5.50ms | 6.27ms | 77722 | n/a |
| `soothfast_spec::bench_openapi_document` | n/a | 2.00ms | 2.15ms | 30152 | n/a |
| `soothfast_spec::bench_serialize_yaml` | n/a | 6.50ms | 7.01ms | 74277 | n/a |


## 0.1.0 - 2026-08-09

### API surface

Initial release: 309 public items across 9 crates.

#### `soothfast` (7)

- `soothfast` (module): Soothfast: measured and documented Rust.
- `soothfast::embed` (module): The embedded-server handshake.
- `soothfast::embed::READY_PREFIX` (constant): The prefix identifying a readiness line. Everything after it is a JSON
- `soothfast::embed::announce` (function): Tell a waiting SDK launcher which base URL this server is serving.
- `soothfast::keep` (function): Optimizer barrier for measured code, the `black_box` equivalent.
- `soothfast::mock` (module): Mock-backend seams for `capture-output`/test examples: activate a
- `soothfast::mock::activate` (function): Resolve and start the named `#[soothfast::mock_seam]`, passing `arg`

#### `soothfast-docs` (36)

- `soothfast_docs` (module): Soothfast docs engine.
- `soothfast_docs::claims` (module): Quantitative-claims ledger: `item.backend.metric <op> value[unit]`
- `soothfast_docs::claims::Claim` (struct): One parsed `soothfast:claim` expression: a measured metric of an item,
- `soothfast_docs::claims::Op` (enum): Comparison operator of a claim expression (`<`, `<=`, `>`, `>=`).
- `soothfast_docs::claims::evaluate` (function): Evaluate against a baseline document; returns (holds, actual value).
- `soothfast_docs::claims::parse` (function): Parse `demo::lcg_checksum.perfcnt.instructions < 25000` (units on the
- `soothfast_docs::diff` (module): Public-surface diff between two builds: what a reviewer needs to see
- `soothfast_docs::diff::SurfaceDiff` (struct): Public-API delta between two [`Surface`] snapshots, by item path.
- `soothfast_docs::diff::compare` (function): Diff two surfaces: added/removed items by path, changed items by span
- `soothfast_docs::diff::render` (function): One `ADDED`/`REMOVED`/`CHANGED` line per item, ready for terminals and
- `soothfast_docs::gentests` (module): Generated artifacts from markdown code blocks: a test file per markdown
- `soothfast_docs::gentests::GENERATED_HEADER` (constant): First line of every generated file; `docs check` uses it to tell
- `soothfast_docs::gentests::capture_examples` (function): Example-file contents for the capture blocks of one markdown doc, in
- `soothfast_docs::gentests::sanitized_stem` (function): `docs/measuring.md` → `soothfast_doc_docs_measuring`.
- `soothfast_docs::gentests::test_file` (function): Test-file content for one markdown doc, or None when it has no testable
- `soothfast_docs::lockfile` (module): `soothfast.lock`: committed fingerprints for every bound item. A bind is
- `soothfast_docs::lockfile::Binds` (type_alias): item path → fingerprint (hex).
- `soothfast_docs::lockfile::LOCKFILE` (constant): Lockfile name, resolved relative to the workspace root.
- `soothfast_docs::lockfile::merge` (function): Merge freshly accepted binds over `existing`. A full-scope accept replaces
- `soothfast_docs::lockfile::read` (function): Read accepted binds from `root`'s lockfile; a missing file is an empty
- `soothfast_docs::lockfile::write` (function): Persist `binds` to `root`'s lockfile as stable, pretty-printed JSON.
- `soothfast_docs::markdown` (module): Line-based markdown scanning: fenced code blocks with info tags, and
- `soothfast_docs::markdown::Bind` (struct): `<!-- soothfast:bind path::to::item -->`
- `soothfast_docs::markdown::ClaimMarker` (struct): `<!-- soothfast:claim item.backend.metric < value -->`
- `soothfast_docs::markdown::CodeBlock` (struct): One fenced code block.
- `soothfast_docs::markdown::Doc` (struct): Everything [`scan`] extracts from one markdown file: fenced code blocks
- `soothfast_docs::markdown::scan` (function): Scan one markdown text. Closing markers (`<!-- /soothfast:... -->`) are
- `soothfast_docs::markdown::splice_output` (function): Replace (or insert) the `text soothfast-output` fence that follows the
- `soothfast_docs::reference` (module): API reference fragments: per-crate markdown generated from the surface —
- `soothfast_docs::reference::render` (function): Render one crate's surface as a markdown fragment (module-grouped).
- `soothfast_docs::reference::resolve_reference_links` (function): Rustdoc comments often disambiguate intra-doc links with a reference-style
- `soothfast_docs::surface` (module): Public API surface from rustdoc JSON: item paths, span-derived
- `soothfast_docs::surface::ItemGroup` (struct): One distinct item, grouped by (kind, fingerprint) to collapse the extra
- `soothfast_docs::surface::ItemInfo` (struct): What the surface records about one public item — enough to detect any
- `soothfast_docs::surface::Surface` (struct): Public items keyed by full path (`crate::module::item`).
- `soothfast_docs::surface::from_rustdoc` (function): Build a surface from a rustdoc JSON document. `source_root` resolves the

#### `soothfast-macros` (6)

- `soothfast_macros` (module): Proc-macros for soothfast.
- `soothfast_macros::bench` (proc_macro): Register a bench harness function, optionally fed by a setup fn.
- `soothfast_macros::fixture` (proc_macro): Mark a deterministic input-builder. Registers metadata only; the function
- `soothfast_macros::measured` (proc_macro): Register a zero-argument function as a directly measured item.
- `soothfast_macros::mock_seam` (proc_macro): Mark a mock-backend setup fn, resolved at runtime by name via
- `soothfast_macros::route` (proc_macro): Declare the spec operation a handler implements — the code-side half of

#### `soothfast-measure` (34)

- `soothfast_measure` (module): Soothfast measurement engine.
- `soothfast_measure::CountingAllocator` (struct)
- `soothfast_measure::alloc` (module): Allocation-counting backend: a `GlobalAlloc` wrapper over `System` that
- `soothfast_measure::alloc::AllocMeasurement` (struct): Per-iteration allocation counts for one item.
- `soothfast_measure::alloc::CountingAllocator` (struct): Counting global allocator; installed by `soothfast::bench_main!`.
- `soothfast_measure::alloc::measure` (function): Measure one workload iteration's allocations: warm once (lazy statics,
- `soothfast_measure::asyncexec` (module): Async-behavior backend: polls and wakes per iteration, measured on the
- `soothfast_measure::asyncexec::AsyncMeasurement` (struct): Per-iteration async behavior for one item.
- `soothfast_measure::asyncexec::measure` (function): Warm once, then min-of-3 single iterations (same shape as the alloc
- `soothfast_measure::callgrind` (module): Callgrind backend: fully deterministic Ir counts for PMU-less
- `soothfast_measure::callgrind::annotate` (function): Human triage report: top self-cost functions for one item's workload.
- `soothfast_measure::callgrind::measure` (function): Per-iteration Ir for one item.
- `soothfast_measure::callgrind::probe` (function): Can valgrind actually run THIS binary? `valgrind --version` is not
- `soothfast_measure::main` (function)
- `soothfast_measure::perfcnt` (module): Deterministic backend: user-space CPU counters via a hand-rolled
- `soothfast_measure::perfcnt::PerfMeasurement` (struct): Per-iteration counter values for one item.
- `soothfast_measure::perfcnt::measure` (function): Measure per-iteration instructions/cycles/cache-refs (min of 3 rounds).
- `soothfast_measure::perfcnt::measure_instructions` (function): Instructions-only measurement, for complexity sweeps.
- `soothfast_measure::perfcnt::probe` (function): Can this environment open an instructions counter on itself?
- `soothfast_measure::runner` (module): In-bench-binary runner: parses argv, measures every registered item with
- `soothfast_measure::runner::main` (function): Entry point installed by `soothfast::bench_main!`.
- `soothfast_measure::stats` (module): Hand-rolled summary statistics (dependency policy: no stats crates).
- `soothfast_measure::stats::Summary` (struct): Robust summary of one sample set.
- `soothfast_measure::stats::summarize` (function): Summarize a non-empty sample set. Sorts in place.
- `soothfast_measure::sweep` (module): Complexity-claim evaluation over a size sweep.
- `soothfast_measure::sweep::DRIFT_LIMIT` (constant): Growth beyond the claim must stay under this factor across the sweep.
- `soothfast_measure::sweep::SweepOutcome` (struct): Verdict of one complexity sweep: how far measured growth strayed from
- `soothfast_measure::sweep::class_value` (function): Cost model for a claimed class at size n.
- `soothfast_measure::sweep::evaluate` (function): Evaluate measured values (one per size, same order) against a claim.
- `soothfast_measure::walltime` (module): Wall-clock backend: adaptive iteration count, warmup, median+MAD summary,
- `soothfast_measure::walltime::DEFAULT_SAMPLES` (constant): Default sample count; odd so the median is a real observation.
- `soothfast_measure::walltime::WallMeasurement` (struct): Wall-clock summary for one item, in ns per iteration.
- `soothfast_measure::walltime::calibrate` (function): A/A noise calibration: measure an identical reference workload against
- `soothfast_measure::walltime::measure` (function): Measure one item: pilot run to pick `iters`, then `samples` timed loops.

#### `soothfast-registry` (25)

- `soothfast_registry` (module): Distributed registry of measured/documented items.
- `soothfast_registry::Assertions` (struct): Checked performance claims attached to a measured item.
- `soothfast_registry::Bencher` (struct): Single-use measurement context handed to registered runner glue.
- `soothfast_registry::Bencher::iter` (function): Hand the workload to the active backend. Call exactly once per glue call.
- `soothfast_registry::Bencher::iter_async` (function): Async workloads: each iteration drives the future to completion on the
- `soothfast_registry::FIXTURES` (static): All fixtures registered with `#[soothfast::fixture]`.
- `soothfast_registry::FixtureItem` (struct): A deterministic input-builder registered via `#[soothfast::fixture]`.
- `soothfast_registry::MEASURED` (static): All items registered with `#[soothfast::measured]` / `#[soothfast::bench]`.
- `soothfast_registry::MOCKS` (static): All mock seams registered with `#[soothfast::mock_seam]`.
- `soothfast_registry::MeasuredItem` (struct): A benchmarked item registered via `#[soothfast::measured]` or `#[soothfast::bench]`.
- `soothfast_registry::MeasuredItem::full_id` (function): Package-qualified stable ID; survives file moves. In a lib target
- `soothfast_registry::MockSeam` (trait): A mocked backend a capture-output/test example can stand up by name.
- `soothfast_registry::MockSeamItem` (struct): A mock-backend setup fn registered via `#[soothfast::mock_seam]`.
- `soothfast_registry::ROUTES` (static): All routes registered with `#[soothfast::route]`.
- `soothfast_registry::RouteItem` (struct): A declared route/operation registered via `#[soothfast::route]` — the
- `soothfast_registry::RouteItem::new` (function): Const constructor for macro expansions.
- `soothfast_registry::RouteItem::with_shape` (function): Attach the shape overrides. Separate from [`RouteItem::new`] so that
- `soothfast_registry::async_counters` (function): (polls, wakes) since process start — backends diff snapshots around a body.
- `soothfast_registry::block_on_counting` (function): Minimal std-only executor with poll/wake counting: enough to measure how
- `soothfast_registry::fixture_items` (function): Read-only view of every registered fixture.
- `soothfast_registry::fnv1a` (function): FNV-1a 64-bit hash.
- `soothfast_registry::measured_items` (function): Read-only view of every registered measured item.
- `soothfast_registry::mock_seam_items` (function): Read-only view of every registered mock seam.
- `soothfast_registry::resolve_mock_seam` (function): Resolve a mock seam by name: an exact `id` match wins; otherwise exactly
- `soothfast_registry::route_items` (function): Read-only view of every registered route.

#### `soothfast-report` (21)

- `soothfast_report` (module): Soothfast report engine: renders measurement baselines
- `soothfast_report::badges` (module): Shields.io endpoint-badge JSON (`https://img.shields.io/endpoint?url=...`)
- `soothfast_report::badges::badge` (function): Raw shields.io endpoint JSON: `{schemaVersion, label, message, color}`.
- `soothfast_report::badges::coverage_badge` (function): Green ≥ 90, yellow ≥ 70, red below.
- `soothfast_report::badges::gate_badge` (function): `None` means no recorded gate verdict — say so rather than guess green.
- `soothfast_report::badges::svg_from` (function): Render endpoint JSON (as produced by the builders above) as a flat SVG
- `soothfast_report::changelog` (module): Changelog drafting: API-surface diff + perf deltas rendered as a draft
- `soothfast_report::changelog::ApiSection` (enum): What the API section has to report.
- `soothfast_report::changelog::DraftInputs` (struct): Inputs already computed by the CLI (API section, two baselines).
- `soothfast_report::changelog::draft` (function): Render the "Unreleased" draft section: API surface + perf table.
- `soothfast_report::llms` (module): `llms.txt`: a compact machine-readable digest of the public surface and
- `soothfast_report::llms::SurfaceEntry` (struct): One public item as fed by the CLI (from the docs-engine surface).
- `soothfast_report::llms::render` (function): Render `llms.txt`: every public item grouped by crate, with its full
- `soothfast_report::perf_table` (module): Perf tables from a baseline document: one row per item, the deterministic
- `soothfast_report::perf_table::Row` (struct): One measured item's metrics, each `None` when that backend didn't run.
- `soothfast_report::perf_table::html` (function): `rows` rendered as a plain `<table>` for embedding in the docs site.
- `soothfast_report::perf_table::markdown` (function): `rows` rendered as a GitHub-flavored markdown table.
- `soothfast_report::perf_table::rows` (function): One `Row` per measured item in the baseline, in baseline (map) order.
- `soothfast_report::trend_chart` (module): Hand-emitted SVG trend charts from the `.soothfast/trend.jsonl` series:
- `soothfast_report::trend_chart::METRICS` (constant): (metric key path in baseline items, display name)
- `soothfast_report::trend_chart::render` (function): Render one metric's chart; None when fewer than 2 points exist.

#### `soothfast-sdk` (20)

- `soothfast_sdk` (module): Soothfast SDK engine: native client emitters over the spec IR.
- `soothfast_sdk::SdkFileSet` (struct): Rendered SDK files, keyed by path relative to the output directory.
- `soothfast_sdk::SdkKind` (enum): A language the SDK engine can emit.
- `soothfast_sdk::SdkOptions` (struct): Everything an emitter needs that the operations don't carry.
- `soothfast_sdk::envtemplate` (module): Reading a server's dotenv template as its configuration surface.
- `soothfast_sdk::envtemplate::EnvVar` (struct): One environment variable the embedded server reads.
- `soothfast_sdk::envtemplate::markdown_table` (function): Render the knobs as a README table. Same text in both languages: the
- `soothfast_sdk::envtemplate::parse` (function): Parse a dotenv-style template into the knobs it documents.
- `soothfast_sdk::lower` (module): JSON Schema IR → the language-neutral SDK model.
- `soothfast_sdk::lower::lower` (function): Lower operations into the SDK model.
- `soothfast_sdk::model` (module): The language-neutral SDK model every emitter renders from.
- `soothfast_sdk::model::Field` (struct): One field of a [`Model`].
- `soothfast_sdk::model::Method` (struct): One client method, lowered from an operation.
- `soothfast_sdk::model::Model` (struct): A named object schema, emitted as a class/interface.
- `soothfast_sdk::model::Param` (struct): One parameter of a [`Method`].
- `soothfast_sdk::model::ParamLoc` (enum): Where a request parameter travels.
- `soothfast_sdk::model::Sdk` (struct): The whole lowered SDK.
- `soothfast_sdk::model::Ty` (enum): A wire type, lowered from JSON Schema.
- `soothfast_sdk::target` (module): Rust target triples → the platform metadata each packaging format needs.
- `soothfast_sdk::target::Target` (struct): One cross-compilation target and how each ecosystem names it.

#### `soothfast-site` (62)

- `soothfast_site` (module): soothfast-site — the native docs-site engine: markdown in, a themed,
- `soothfast_site::BuildInput` (struct)
- `soothfast_site::BuildReport` (struct)
- `soothfast_site::SiteConfig` (struct)
- `soothfast_site::SitePlugin` (trait)
- `soothfast_site::build` (module): The build pipeline: discover pages → plugin markdown pass → render →
- `soothfast_site::build::BuildInput` (struct): Everything a build needs; the CLI assembles this.
- `soothfast_site::build::BuildReport` (struct): What happened, for the CLI to report.
- `soothfast_site::build::build` (function): Build the whole site. Any page failing to render fails the build —
- `soothfast_site::color` (module): Hand-rolled color math for deriving a full Material-Design-3-shaped role
- `soothfast_site::color::Role` (struct): A role's light and dark tones together, as derived from one seed color.
- `soothfast_site::color::RoleTones` (struct): One Material-style color role, resolved to concrete hex values for a
- `soothfast_site::color::contrast` (function): WCAG contrast ratio between two colors, >= 1.0.
- `soothfast_site::color::generate_theme_css` (function): Generate a `theme-vars.css` override for whichever `[site.theme]` seeds
- `soothfast_site::color::parse_hex` (function): Parse a `#rgb`, `#rrggbb`, or bare `rrggbb`/`rgb` hex string into `(r, g, b)` bytes.
- `soothfast_site::color::relative_luminance` (function): WCAG relative luminance, 0.0 (black) .. 1.0 (white).
- `soothfast_site::color::role_from_seed` (function): Derive a full light+dark Material role from one seed hex color, given the
- `soothfast_site::color::to_hex` (function): Render a channel triple as `#RRGGBB`, the form CSS custom properties
- `soothfast_site::config` (module): `soothfast.toml` — site configuration. Hand-rolled TOML subset (tables,
- `soothfast_site::config::NavGroup` (struct): One nav group in the sidebar: a titled list of markdown pages.
- `soothfast_site::config::SiteConfig` (struct): The `[site]` section of `soothfast.toml`, with defaults for every field.
- `soothfast_site::config::ThemeConfig` (struct): The `[site.theme]` section: seed hex colors for the brand roles. Any
- `soothfast_site::config::parse` (function): Parse `soothfast.toml` text into a config. Unknown keys under `[site]` are
- `soothfast_site::evidence` (module): Built-in plugin: measured evidence. Rewrites `soothfast:claim` /
- `soothfast_site::evidence::Evidence` (struct): Evidence renderer over one baseline + the bind lockfile.
- `soothfast_site::highlight` (module): Build-time syntax highlighting: small lexers emitting `<span class=
- `soothfast_site::highlight::highlight` (function): Highlight `code` for `lang`. Always returns escaped HTML.
- `soothfast_site::md` (module): Strict markdown → HTML for the site: the subset soothfast docs actually
- `soothfast_site::md::CodeHook` (type_alias): Custom renderer for one fenced block: (lang, tags, code) → HTML, or
- `soothfast_site::md::Heading` (struct): One collected heading, for the on-page table of contents.
- `soothfast_site::md::Options` (struct): Render hooks: link rewriting and custom code-block rendering, so the
- `soothfast_site::md::Rendered` (struct): A rendered page body.
- `soothfast_site::md::code_html` (function): Default fenced-block rendering: instrument-panel `<figure>` with a
- `soothfast_site::md::render` (function): Render one markdown document.
- `soothfast_site::nav` (module): Sidebar navigation: explicit groups from `[[site.nav]]`, or
- `soothfast_site::nav::Missing` (enum): What to do about a nav entry naming a page the build did not find.
- `soothfast_site::nav::PageMeta` (struct): Minimal facts about a discovered page, gathered before rendering.
- `soothfast_site::nav::build` (function): Resolve nav groups to template data, plus any warnings raised.
- `soothfast_site::nav::href` (function): `base` + `route`, with the empty result mapped to `./` (a valid link to
- `soothfast_site::nav::route_for` (function): Route for a docs-relative markdown path: pretty directory URLs.
- `soothfast_site::nav::with_current` (function): Copy of the nav with `current: true` stamped on the active page and a
- `soothfast_site::plugin` (module): The extension seam. Every feature that is not core rendering — evidence
- `soothfast_site::plugin::PageRecord` (struct): A fully rendered page, as seen by end-of-build events.
- `soothfast_site::plugin::PageRef` (struct): Identity of the page an event concerns.
- `soothfast_site::plugin::SitePlugin` (trait): Pipeline events, in firing order. Default implementations are no-ops so
- `soothfast_site::plugin::page_html` (function): Run one HTML-rewrite pass through all plugins, in order.
- `soothfast_site::plugin::page_markdown` (function): Run one markdown-rewrite pass through all plugins, in order.
- `soothfast_site::search` (module): Built-in plugin: client-side search. Emits `search_index.json` — one
- `soothfast_site::search::Search` (struct): Search index builder.
- `soothfast_site::serve` (module): `cargo soothfast docs serve` — the dev server: serve the built site over
- `soothfast_site::serve::Server` (struct): A bound dev server, not yet running (split from `run` so callers and
- `soothfast_site::template` (module): Minimal template engine for theme files. Supports `{{ path }}` (HTML-
- `soothfast_site::template::Includes` (trait): Resolves `{% include %}` names to template text (backed by the theme).
- `soothfast_site::template::escape` (function): Escape text for HTML element and attribute contexts.
- `soothfast_site::template::render` (function): Render `source` against `ctx`. Values are looked up by dot path
- `soothfast_site::theme` (module): Theme = a named set of files (templates, partials, assets, icons). The
- `soothfast_site::theme::Theme` (struct): A resolved theme: defaults plus user overrides.
- `soothfast_site::toml` (module): The workspace's shared TOML subset: tables, array-of-tables, strings,
- `soothfast_site::toml::TomlValue` (enum): A parsed TOML scalar, string array, or inline table.
- `soothfast_site::toml::logical_lines` (function): Comment-stripped, non-empty logical lines with their 1-based numbers.
- `soothfast_site::toml::parse_string` (function): Parse a leading double-quoted string; returns (content, bytes consumed).
- `soothfast_site::toml::parse_value` (function): Parse a scalar value: string, bool, or string array.

#### `soothfast-spec` (98)

- `soothfast_spec` (module): Soothfast spec engine, working in both directions.
- `soothfast_spec::DeclaredOp` (struct): One operation a spec declares.
- `soothfast_spec::RouteDecl` (struct): One `#[soothfast::route]` annotation from the code.
- `soothfast_spec::SpecKind` (enum): Spec dialects soothfast reads and writes.
- `soothfast_spec::asyncapi` (module): AsyncAPI 3.0 documents assembled from inferred route shapes.
- `soothfast_spec::asyncapi::diff` (module): Compatibility diffing between two generated AsyncAPI documents.
- `soothfast_spec::asyncapi::diff::diff` (function): Compare two generated documents, oldest first.
- `soothfast_spec::asyncapi::document` (function): Assemble an AsyncAPI 3.0 document.
- `soothfast_spec::compat` (module): Consumer compatibility: what changed, and whether it breaks anyone.
- `soothfast_spec::compat::Change` (struct): One difference between two versions of a spec.
- `soothfast_spec::compat::Direction` (enum): Which way the data flows, which decides what "required" costs.
- `soothfast_spec::compat::SchemaDiff` (struct): Compares schemas belonging to two revisions of a document.
- `soothfast_spec::compat::Severity` (enum): Whether a change can break an existing consumer.
- `soothfast_spec::compat::compare_keys` (function): Compare two maps of named entries, reporting bare presence changes and
- `soothfast_spec::compat::deref` (function): Follow a local `$ref` to the schema it names, once.
- `soothfast_spec::compat::is_compatible` (function): True when nothing in the diff would break an existing consumer.
- `soothfast_spec::compat::render` (function): A JSON value as it should read inside a diff message.
- `soothfast_spec::compat::required_set` (function): The `required` names of an object schema.
- `soothfast_spec::compat::sort` (function): Order a diff for reporting: breaking first, then by location, so output is
- `soothfast_spec::dialect` (module): What every generated dialect has in common, and how one is chosen.
- `soothfast_spec::dialect::Document` (struct): A rendered document plus anything that had to be reconciled to build it.
- `soothfast_spec::dialect::Info` (struct): Document metadata that no amount of code reading can derive.
- `soothfast_spec::dialect::Operation` (struct): One operation to emit, pairing spec identity with the inferred shape.
- `soothfast_spec::graphql` (module): GraphQL SDL generated from inferred route shapes.
- `soothfast_spec::graphql::diff` (module): Compatibility diffing between two generated GraphQL type graphs.
- `soothfast_spec::graphql::diff::diff` (function): Compare two generated type graphs, oldest first.
- `soothfast_spec::graphql::document` (function): Assemble a GraphQL type graph.
- `soothfast_spec::graphql::sdl::to_sdl` (function): Render a generated type graph as GraphQL SDL.
- `soothfast_spec::graphql::to_sdl` (function)
- `soothfast_spec::mcp` (module): MCP tool manifests generated from `#[route(method = "TOOL")]` handlers.
- `soothfast_spec::mcp::diff` (function): Compare two generated tool manifests, oldest first.
- `soothfast_spec::mcp::document` (function): Assemble an MCP tool manifest.
- `soothfast_spec::openapi` (module): OpenAPI 3.1 documents assembled from inferred route shapes.
- `soothfast_spec::openapi::diff` (module): Compatibility diffing between two generated OpenAPI documents.
- `soothfast_spec::openapi::diff::diff` (function): Compare two generated documents, oldest first.
- `soothfast_spec::openapi::document` (function): Assemble an OpenAPI 3.1 document.
- `soothfast_spec::proto` (module): `.proto` message field reconciliation, parallel to [`crate::reconcile`]:
- `soothfast_spec::proto::ProtoField` (struct): One field, from either a `.proto` message or a struct's `#[prost(..)]`
- `soothfast_spec::proto::ProtoReconciliation` (struct): Outcome of matching struct fields to a `.proto` message by tag number.
- `soothfast_spec::proto::parse_proto_message` (function): Parse the scalar fields of one `message NAME { ... }` block from `.proto`
- `soothfast_spec::proto::parse_struct_prost_fields` (function): Extract `#[prost(..)]` field declarations from one struct in Rust source
- `soothfast_spec::proto::reconcile_proto` (function): Match struct fields to declared `.proto` fields by tag number, then
- `soothfast_spec::providers` (module): Declared-surface providers: parse each spec dialect into [`DeclaredOp`]s.
- `soothfast_spec::providers::parse` (function): Parse one spec document into the operations it declares, dispatching on
- `soothfast_spec::reconcile` (module): One reconciler for every provider: spec operations ↔ code routes,
- `soothfast_spec::reconcile::Reconciliation` (struct): Outcome of matching `#[route]` declarations against a spec's operations:
- `soothfast_spec::reconcile::reconcile` (function): Match routes to declared operations by operation id, then check that
- `soothfast_spec::schema` (module): Rustdoc JSON → JSON Schema.
- `soothfast_spec::schema::Docs` (struct)
- `soothfast_spec::schema::Extraction` (struct): A schema plus everything it referenced and everything it could not see.
- `soothfast_spec::schema::Extractors` (struct)
- `soothfast_spec::schema::Gap` (enum): A place the extractor could not derive a shape, and why.
- `soothfast_spec::schema::Overrides` (struct)
- `soothfast_spec::schema::Resolver` (struct)
- `soothfast_spec::schema::RouteShape` (struct)
- `soothfast_spec::schema::TypeMapping` (enum)
- `soothfast_spec::schema::TypeTable` (struct)
- `soothfast_spec::schema::docs` (module): The rustdoc documents one resolution runs against.
- `soothfast_spec::schema::docs::Docs` (struct): The rustdoc documents a resolution may walk: the package's own, plus zero
- `soothfast_spec::schema::extract_named` (function): Extract the schema for a named type from a rustdoc JSON document.
- `soothfast_spec::schema::foreign` (module): Canonical-path → JSON Schema mappings for types outside this crate.
- `soothfast_spec::schema::foreign::TypeMapping` (enum): What a table entry says about a type it cannot walk.
- `soothfast_spec::schema::foreign::TypeTable` (struct): Built-in and user-supplied mappings from canonical type path to schema.
- `soothfast_spec::schema::graphql_attrs` (module): async-graphql helper attributes, recovered from rustdoc JSON `attrs`.
- `soothfast_spec::schema::graphql_attrs::ContainerAttrs` (struct): Container-level `#[graphql(...)]` options that change wire names.
- `soothfast_spec::schema::graphql_attrs::FieldAttrs` (struct): Field-level `#[graphql(...)]` options.
- `soothfast_spec::schema::graphql_attrs::Rename` (enum): How a container renames every field or enum item beneath it.
- `soothfast_spec::schema::graphql_attrs::container` (function): Parse container-level `#[graphql(...)]` attributes.
- `soothfast_spec::schema::graphql_attrs::field` (function): Parse field-level `#[graphql(...)]` attributes.
- `soothfast_spec::schema::graphql_attrs::variant` (function): Parse variant-level `#[graphql(...)]` attributes. Enum items take `name`
- `soothfast_spec::schema::graphql_attrs::wire_name_field` (function): The wire name of a field: `name` if given, else the container's rule.
- `soothfast_spec::schema::graphql_attrs::wire_name_variant` (function): The wire name of an enum item: `name` if given, else the container's rule.
- `soothfast_spec::schema::route_sig` (module): Handler signatures → the wire contract they implement.
- `soothfast_spec::schema::route_sig::Extractors` (struct): Maps extractor wrapper types to the role they play.
- `soothfast_spec::schema::route_sig::Overrides` (struct): Attribute overrides for what inference cannot see.
- `soothfast_spec::schema::route_sig::Parameter` (struct): One query, path or header parameter.
- `soothfast_spec::schema::route_sig::RequestBody` (struct): A request body and the content type it arrives as.
- `soothfast_spec::schema::route_sig::Response` (struct): One response, keyed by status code in [`RouteShape`].
- `soothfast_spec::schema::route_sig::Role` (enum): What a handler parameter contributes to the wire contract.
- `soothfast_spec::schema::route_sig::RouteShape` (struct): Everything a handler signature says about its wire contract.
- `soothfast_spec::schema::route_sig::infer` (function): Infer the wire contract of one handler.
- `soothfast_spec::schema::serde_attrs` (module): serde helper attributes, recovered from rustdoc JSON `attrs` strings.
- `soothfast_spec::schema::serde_attrs::ContainerAttrs` (struct): Container-level serde options that change the emitted schema.
- `soothfast_spec::schema::serde_attrs::FieldAttrs` (struct): Field-level serde options that change the emitted schema.
- `soothfast_spec::schema::serde_attrs::Rename` (enum): How a container renames every field or variant beneath it.
- `soothfast_spec::schema::serde_attrs::container` (function): Parse container-level `#[serde(...)]` attributes.
- `soothfast_spec::schema::serde_attrs::field` (function): Parse field-level `#[serde(...)]` attributes.
- `soothfast_spec::schema::serde_attrs::serde_args` (function): Pull the `serde(...)` argument text out of rustdoc's attribute entries.
- `soothfast_spec::schema::serde_attrs::wire_name_field` (function): The wire name of a field, applying `rename` then the container rule.
- `soothfast_spec::schema::serde_attrs::wire_name_variant` (function): The wire name of a variant, applying `rename` then the container rule.
- `soothfast_spec::schema::types` (module): Rustdoc type nodes → JSON Schema.
- `soothfast_spec::schema::types::Resolver` (struct): Walks rustdoc JSON, emitting JSON Schema and collecting [`Gap`]s.
- `soothfast_spec::schema::types::Resolver::resolve` (function): Resolve one rustdoc type node into a JSON Schema.
- `soothfast_spec::schema::types::Subst` (type_alias): Generic parameter bindings captured at a concrete use site: parameter name
- `soothfast_spec::serialize` (module): YAML and JSON rendering for generated documents.
- `soothfast_spec::serialize::to_json` (function): Render a document as pretty JSON, for `.json` spec files.
- `soothfast_spec::serialize::to_yaml` (function): Render a document as YAML, with well-known keys in conventional order.
- `soothfast_spec::sniff_kind` (function): Sniff the dialect from filename + content.

### Performance

| item | instructions | median | p99 | allocs | polls |
|---|---:|---:|---:|---:|---:|
| `soothfast_docs::bench_claim_parse` | n/a | 241.3ns | 261.8ns | 6 | n/a |
| `soothfast_docs::bench_markdown_scan` | n/a | 442.46µs | 486.53µs | 4114 | n/a |
| `soothfast_measure::bench_summarize` | n/a | 661.27µs | 675.30µs | 4 | n/a |
| `soothfast_measure::bench_sweep_evaluate` | n/a | 25.1ns | 28.6ns | 0 | n/a |
| `soothfast_registry::bench_fnv1a` | n/a | 81.49µs | 82.08µs | 0 | n/a |
| `soothfast_report::bench_llms_render` | n/a | 303.41µs | 309.59µs | 7191 | n/a |
| `soothfast_report::bench_perf_table` | n/a | 851.96µs | 864.72µs | 8204 | n/a |
| `soothfast_sdk::bench_emit_typescript` | n/a | 2.29ms | 2.55ms | 42930 | n/a |
| `soothfast_sdk::bench_lower` | n/a | 1.48ms | 1.60ms | 23907 | n/a |
| `soothfast_site::bench_highlight` | n/a | 3.16ms | 3.19ms | 88069 | n/a |
| `soothfast_site::bench_md_render` | n/a | 3.15ms | 3.21ms | 68118 | n/a |
| `soothfast_spec::bench_openapi_diff` | n/a | 5.62ms | 7.30ms | 77722 | n/a |
| `soothfast_spec::bench_openapi_document` | n/a | 2.03ms | 2.39ms | 30152 | n/a |
| `soothfast_spec::bench_serialize_yaml` | n/a | 6.57ms | 8.49ms | 74277 | n/a |
