# Testing

`cargo soothfast test` is a drop-in for `cargo test` that does only the work
a change needs. It builds and runs the test targets of the packages a change
can affect, and skips any test binary whose code and inputs match a run that
already passed.

```console
$ cargo soothfast test --all-features                  # vs the default branch's merge-base
$ cargo soothfast test -p mylib                         # exactly this package, changed or not
$ cargo soothfast test --all                            # no selection, cache still applies
$ cargo soothfast test --no-cache -- --include-ignored  # re-run everything selected
```

Flags before `--` that soothfast does not own go to `cargo test`: features,
`--release`, `--profile`, `--target`. Everything after `--` goes to each test
binary. `--no-doc` skips doc tests. `--no-run` builds the selected packages'
test binaries and runs nothing: no doc tests, and no pass is read or stored.

`--features` (and `-F`) is narrowed to the selected packages the way cargo
reads it, so a change that selects only some packages does not fail on
features meant for the others. A `pkg/feature` spec stays when `pkg` is
selected or a direct dependency of a selected package; a bare feature stays
when at least one selected package declares it. Every spec dropped is named
in one line. `--all-features` is passed through as given.

`-p`/`--package` replaces the change-based selection: it tests exactly the
named packages, and a name that is not a workspace member is an error.
`--exclude` subtracts from whatever was selected.

## Choosing packages

The changed files are the union of `git diff --name-only BASE...HEAD`, the
uncommitted changes and the untracked files. `BASE` is `--base`, else the
merge-base with the default branch (`origin/HEAD`, falling back to
`origin/master`, `origin/main`, `master`, `main`). When `BASE` shares no
history with HEAD, every package is selected and the summary says so.

Each changed file belongs to the workspace package whose manifest directory
contains it, taking the longest match. That package is selected, and so is
every workspace package that depends on it, transitively. A package that
reaches it only as a dev-dependency is selected, since its tests link the
change, but the walk stops there: its library is unchanged, so its own
dependents are not selected through it. A package at the workspace root
owns every file no nested member owns, so with a root package a change to
`docs/` or `.github/` selects it and everything that depends on it unless
`ignore` covers those paths.

These select every package:

- a change to `rust-toolchain(.toml)`, `.cargo/config(.toml)` or the root
  `Cargo.toml`;
- a change to any file outside every package directory;
- a change to a file an `inputs` glob matches (below).

A change to `Cargo.lock` selects only the packages it reaches, and their
dependents. The lock is cargo's resolve over every feature, target and
dependency kind, so the entries a member's own entry reaches, through
build-dependencies and proc-macros too, are every dependency any build of
it resolves. A build script or test that reads the lock as a file, such as
one using `shadow-rs`, `vergen` or `include_str!("../Cargo.lock")`, reads
all of it: list the lock in that package's `[test.packages.NAME] files`
(`../Cargo.lock` from a nested member), and any change to the lock selects
it and its dependents. Otherwise a package is selected when one of those entries changed, at the merge-base or
at head, so a dependency the change dropped still counts. Every package is
still selected, with the reason printed, when either side's lock does not
parse or is missing, when its `version` or a table outside its packages
changed, or when a package has no entry on one side, as a new member does.
An entry that moved to another source, such as a git dependency's new
commit, counts as changed for the packages that read it. Listing `Cargo.lock` under `inputs` makes
any change to it select every package.

The `[test]` section of `soothfast.toml` tunes this:

```toml
[test]
ignore = ["docs/**", "*.md"]        # changes here select nothing
inputs = ["fixtures/shared/**"]     # files tests read from outside a package
env    = ["DATABASE_URL"]           # variables whose values change the result
retries = 2                         # reruns of a failed test binary
```

`inputs` wins over `ignore`. Ignore only files no test reads.

A file the owning package lists in its `[test.packages.NAME] files` claim
(below) wins over `ignore`: it selects that package and its dependents even
where `ignore` matches it, and every package when it is a build-wide file.
The claim beats only `ignore`. Otherwise `inputs` wins first, then `ignore`,
then the build-wide files, then the owning package's list.

An `ignore` does not carve a path out of a matching `files` claim: a claim
of `src/**` selects an ignored `src/generated/x.rs`. To exclude a generated
directory, narrow the claim: move the directory out of the claimed glob, or
list its sibling subdirectories instead. `cargo soothfast init` and
`init --check` warn about an `ignore` entry every file of which a package's
claim lists, since that entry then removes nothing.

`retries` (default 0) reruns each failed test binary alone, through its own
`cargo test -p PKG --lib` (or `--bin`, `--test`, `--bench NAME`), up to that
many times. A binary that passes a rerun is flaky: the summary lists it on a
`test: FLAKY:` line, the command exits 0 for it, and no pass is stored, so the
next run executes it again. Doc tests are not rerun. `--result FILE` writes
the outcome as JSON, with the verdict `flaky` when any binary was.

Every run that gets as far as running tests also records its outcome in
`.soothfast/test-status.json`: whether it passed, the number of failures, and
a snapshot of the tree it ran on, which is `HEAD`'s tree plus a digest of the
uncommitted and untracked changes. `cargo soothfast status` reads it: a pass
whose snapshot matches the current tree is `ok`, a pass on another tree is
`stale`, and a failed run is `failed`. A run that stops on a build error
records nothing, and `--no-run` records nothing.

### Allow-lists

A package that owns many files no test reads, most often a package at the
workspace root, can list the files that matter instead of ignoring the rest:

```toml
[test.packages.mylib]
files = ["src/**", "tests/**", "benches/**", "examples/**", "build.rs", "docs/**"]
```

The globs are relative to the package's manifest directory. A file the
package owns that matches none of them selects nothing and is left out of
the package's key, so a new file at the workspace root no longer re-runs the
root package's tests. `inputs` still wins over the list, `ignore` still
subtracts what it does not list, and the files that select every package
(`Cargo.toml`, `Cargo.lock`, the toolchain and cargo config) select every
package whatever it lists, and a package's own `Cargo.toml` always counts
for it. A nested member's files belong to the member, not to the root's
list. A package without a table keeps every file it owns.

List everything the package's tests read from inside its directory:
fixtures, goldens, data files, and the generated `tests/soothfast_docs/`
and `examples/soothfast_capture/` targets (`tests/**` and `examples/**`
cover them). Files pulled in with `include_str!` or `include_bytes!` are in
the key through the executable even when the list leaves them out. The list
is about what tests read, not what `cargo package` ships: a test may read a
file the manifest's `exclude` drops, and that file still needs listing.

A table naming a package the workspace does not have is an error, and so
is a table with no `files`.

## The pass cache

After building, each test executable gets a key. A stored pass under
`.soothfast/tests/<key>` means the executable is skipped, with a line naming
it. Only passes are stored, never failures, and the store keeps the 2048 most
recently used entries.

Linked git worktrees share the main worktree's `.soothfast/tests` rather
than each keeping its own, so a fresh `git worktree add` starts with every
pass the main worktree has. A pass is written to a temporary file and renamed
into place, so worktrees running at once never read a partial entry.

The key hashes:

- the executable's loaded sections, so source changes, features, profile and
  target are all covered by the code itself. Files pulled in with
  `include_str!` or `include_bytes!` are compiled in, so they count even when
  they live outside the package;
- every file the package owns, `.rs` included, by content, plus modified and
  untracked ones (sources, fixtures, goldens, data files). That is the same
  set selection assigns to it: a nested member's files belong to the member,
  and an ignored file belongs to no package;
- the files matched by `[test] inputs`, and every file whose change selects
  every package, so a run those files select cannot be served from a pass
  stored before they changed;
- the plain `bin` and `example` executables of the package, which its
  integration tests may spawn without embedding;
- the arguments after `--`;
- the values of the `[test] env` variables;
- `rustc -vV`.

`RUST_TEST_THREADS` and `RUST_BACKTRACE` are not inputs.

### What the key does not see

A test that reads anything else can pass from the cache after that thing
changed. Declare what you can with `inputs` and `env`; the rest is a known
limit:

- files outside the package that are not declared, including ones a test
  reaches by a relative path such as `../fixtures/x` or
  `concat!(env!("CARGO_MANIFEST_DIR"), "/../x")`;
- files inside the package that its allow-list leaves out;
- external programs a test spawns, such as `cargo`, `objdump`, `valgrind`,
  `node` or `uv`;
- shared libraries such as libc, and the toolchain beyond `rustc -vV`;
- binaries of other packages, including a bundled example another package's
  test starts;
- the network and the clock.

In this workspace no Rust test spawns a binary or example of a package it
does not own. `soothfast-sdk`'s `embed_server` example is started by the
Python and Node suites, which `cargo soothfast test` does not run.

## Running

Every binary runs in one `cargo test`: the build's own invocation, with the
same packages and flags, without `--no-run`, and with `--no-fail-fast`. The
build is already fresh and resolves the same features, so cargo compiles
nothing and only runs. The test environment (`[env]` config, library paths,
the working directory, `CARGO_*` variables) is cargo's own, and output
streams as it is produced.

soothfast sets itself as cargo's target runner for that invocation, so cargo
hands it each test executable. One with a stored pass is skipped with a
`test: skip ... (cached pass)` line and never starts. The rest run, and each
one's exit status is recorded for the summary. A failing binary does not
stop the others.

A pass is stored only if the test leaves its inputs as it found them. A test
that rewrites its own package files (regenerating goldens, say) prints that
it changed its inputs and stores nothing, so the next run executes it again.
A binary cargo never got to counts as a failure. When cargo exits non-zero,
the summary names `doc tests` only if cargo's output reports a failed doc
test. Otherwise, if every binary passed, it reports `cargo test (exit N)`
and prints the end of cargo's output.

Doc tests run at the end of the same invocation for each selected package
whose library has doc tests enabled, unless the package has a stored doc-test
pass (see below). Pass `--no-doc` to skip them all: cargo then runs a rustdoc
wrapper that skips the selected packages' doc tests, so the build and the run
keep the same targets and the same keys. Any other rustdoc call, such as a
test that builds a generated crate's doc tests, passes through to the real
rustdoc. A target flag such as `--lib` or `--test NAME` skips doc tests too.
`--doc` itself is refused, since doc tests always run.

### Doc-test passes

Each package's doc tests have their own stored pass, so rustdoc does not
recompile every doctest on each run. The key covers:

- the files of the package and of every workspace package it depends on,
  transitively;
- the files that select every package, `Cargo.lock` and the other inputs
  listed under the run certificate below;
- the cargo flags, including the package defaults' features, and the
  arguments after `--`;
- the values of the `[test] env` variables.

A pass is stored when the doc tests passed and the package's inputs are
unchanged after the run. Packages with a pass are skipped through the same
rustdoc wrapper as `--no-doc`, and the summary counts them as
`(N cached)`. The key has the same blind spots as the binaries' key.

### The run certificate

Before building, `cargo soothfast test` looks for a certificate: proof that a
run with these exact inputs finished with every binary and every doc test
passing. A match prints `answered from a stored pass`, records the run for
`status`, writes the verdict `reused` for `--result` and exits 0 without
building or running anything. Only the `cargo metadata` and version queries
that compute the key still run.

A certificate is stored only after a run with no failures and no flaky
binaries. A `--no-run` run stores none, and `--no-cache` neither reads nor
stores one. A run that changed its own inputs stores none either. The key
covers:

- the tree snapshot: `HEAD`'s tree plus a digest of the uncommitted changes
  and of the contents of untracked files;
- `Cargo.lock`;
- every `.cargo/config` and `.cargo/config.toml` from the workspace root up to
  `/`, `$CARGO_HOME/config.toml` and `rust-toolchain(.toml)`;
- `rustc -vV`, `cargo -V` and `rustdoc -vV`;
- every environment variable whose name starts with `CARGO_`, `RUSTFLAGS`,
  `RUSTC` or `RUSTDOC`, except `CARGO_MAKEFLAGS`, which differs on every
  invocation under make;
- the values of the `[test] env` variables;
- the cargo flags and the arguments after `--`, including `--no-doc`;
- the selected packages.

It does not cover files git ignores, anything a test reads outside the repo,
the network and the clock. A path dependency or `[patch]` that resolves
outside the repo root is not in the snapshot, so the command says so once and
uses neither a certificate nor a doc-test pass for that run. Certificates and
doc-test passes live in `.soothfast/tests` next to the binaries' passes and
are pruned with them.

### A runner you configured

A runner in `CARGO_TARGET_<TRIPLE>_RUNNER` (`valgrind`, `qemu-aarch64`) is
kept: soothfast runs each uncached binary through it. A runner, or a default
`build.target`, set in a cargo config file or a `--config` argument cannot be
chained that way, so each binary instead runs through its own
`cargo test -p PKG --lib` (or `--bin`, `--test`, `--bench NAME`), followed by
`cargo test --doc`. The command prints which setting caused it. Per-package
runs can resolve features apart from the build, so expect them to recompile
some crates.

The command ends with a summary and exits non-zero if anything failed:

```text
test: 3 of 10 packages selected, 9 binaries run, 4 skipped (cached), doc tests in 3 packages
```

## A lighter debug profile

Test builds carry full debuginfo, which most of the time is spent writing
and most of `target/debug` is spent holding. `cargo soothfast init` suggests
this profile when the workspace root `Cargo.toml` sets no `debug` under
`[profile.dev]`, and `init --dev-profile` writes it:

```toml
[profile.dev]
debug = "line-tables-only"

[profile.dev.package."*"]
debug = false
```

On soothfast itself, `cargo test --no-run -p cargo-soothfast` at 8 jobs went
from 11.3 s to 10.0 s cold (median of three), and `target/debug` from 1376 MB
to 828 MB. An incremental rebuild after editing one function body took about
1.3 s (default) and 1.5 s (proposed), within noise, so the gain is in cold
builds and disk, not the edit loop.
A panicking test still prints `file:line` for every frame in the workspace
under `RUST_BACKTRACE=1`. Frames inside dependencies lose their line numbers,
and a debugger loses local variables, so leave `debug` alone for either need.

`test` inherits `dev`, so it follows. `release` and `bench` are never touched:
`bench` inherits `release`, and that is the profile the perf gate measures, so
the profile cannot move a gate number. `init --check` does not report a
missing profile, since it is advice and not something the gate needs.

## In CI

The selection needs history to find a merge-base, and the pass cache needs to
outlive the run. This is the shape the workspace's own `check` job uses:

```yaml
- uses: actions/checkout@v6
  with:
    fetch-depth: 0
    persist-credentials: false
- uses: actions/cache/restore@v5
  with:
    path: .soothfast/tests
    key: soothfast-tests-${{ github.ref_name }}-${{ github.sha }}
    restore-keys: |
      soothfast-tests-${{ github.ref_name }}-
      soothfast-tests-${{ github.event.repository.default_branch }}-
- run: |
    selection="--all"
    if [ "$EVENT" = pull_request ]; then
      selection="--base origin/$BASE_REF"
    fi
    cargo soothfast test $selection --all-features
  env:
    EVENT: ${{ github.event_name }}
    BASE_REF: ${{ github.base_ref }}
- if: always()
  uses: actions/cache/save@v5
  with:
    path: .soothfast/tests
    key: soothfast-tests-${{ github.ref_name }}-${{ github.sha }}
```

A pull request compares against its base branch. A push to the default
branch selects every package: a push cannot know which earlier push left a
package red, and a failed binary has no stored pass, so it re-runs until it
is fixed while unchanged passing binaries are skipped. A base with no
merge-base selects every package, so the step never falls back to testing
nothing. The cache key follows the one used for measured runs in
[Gating](gating.md): a branch restores its own earlier passes, then the
default branch's. The cache saves even when a test failed, since only passes
are stored: the next run re-runs the failures and skips what already passed.

## Other languages

A Gradle, Maven, Python or Node project that [`init`](importing.md) wires up
as a `[[project]]` can carry its own test command. The Rust workspace keeps
its per-package selection above; these keys select and cache a whole
project.

```toml
[[project]]
dir = "client"
ecosystem = "gradle"
bench_cmd = "./gradlew jmh -Pout={out}"
test_cmd = "./gradlew check"
watch = ["gradle/libs.versions.toml"]
retries = 2

[[project]]
dir = "api"
ecosystem = "python"
test_cmd = "uv run pytest"
retry_cmd = "uv run pytest --lf"
retries = 1

[[test.suite]]
label = "soothfast:e2e"
project = "api"
cmd = "uv run pytest -m e2e"
```

| Key | Meaning |
| --- | --- |
| `test_cmd` | Run in the project's directory through `sh -c`. Without it the project has no tests to run. |
| `watch` | Globs relative to the repository root. A change to a matching file runs the project's tests as well as a change under `dir`. |
| `retries` | Reruns after a failure. Default 0. |
| `retry_cmd` | The command for a rerun. Defaults to `test_cmd`. |
| `gate` | `false` for a project that only runs tests: no benchmark is configured or gated. Without it the project keeps its ecosystem's default benchmark, or `init` asks for one. |

A `[[test.suite]]` runs `cmd` in the directory of `project`, which must be a
`[[project]]`, only on a pull request whose `label` a writer applied. It
inherits the project's `retries` and reruns with its own `cmd`. An unknown
key in either table is an error.

```console
$ cargo soothfast test --project client            # vs the default branch's merge-base
$ cargo soothfast test --project client --all      # skip the selection, keep the cache
$ cargo soothfast test --project api --suite soothfast:e2e
```

`--project DIR` runs only when the diff against the merge-base (`--base`
works as above) touches a file under `DIR` or one `watch` matches; it prints
that the project is untouched otherwise. A base with no merge-base runs it.
`--no-cache` runs it even with a stored pass. `--result FILE` writes the
outcome as JSON: `name` (`--name`, else the directory), `project`, `kind`
(`test`), `verdict`, `output` (the last 40 lines) and `wall_s`.

The verdict is `pass`, `reused`, `flaky`, `failed` or `skipped`. A pass is
stored under `.soothfast/tests`, keyed by the content of every file
under `DIR` and every file `watch` matches, tracked, modified or untracked, the command, and the toolchain
(`java -version`, `python --version` or `node --version`; `--toolchain TEXT`
names it instead). The same key later is `reused` and runs nothing. A
failure reruns up to `retries` times; a pass on a rerun is `flaky`, exits 0
and stores nothing, so the next run executes the tests again.

In the reusable workflow, the plan job restores `.soothfast/tests`, works
out which tests the pull request reaches, and looks each one's key up. Only
a test with no stored pass becomes an entry of the `test-projects` matrix, so
a change that touches no tests, or only tests a pass covers, starts no test
job and installs no toolchain. The plan job writes a result file for each
test it settled that way (`skipped` or `reused`) and uploads them together as
the `soothfast-result-test-settled` artifact. The matrix jobs need only the
plan job and run beside the gate jobs, which do not wait for them. Each
uploads `soothfast-result-test-<name>` and, on a pass, its stored pass, and a
`test-cache` job merges those passes into the cache for the next run. The
verdict job expects a `test-<name>` result for every test the plan covers,
settled or run, and `test-rust` for the Rust workspace.

The plan job has no toolchain installed, so the key names it by the
workflow's `java` and `node` inputs and the runner labels the test jobs use (Python is keyed as `uv`)
instead of a probe of the installed binary. A patch release that a runner
picks up under the same input does not invalidate a pass.

The `soothfast:test-all` label, applied by a writer, selects every project
and the Rust workspace and ignores stored passes for that run. The plan job
reads the pull request's current labels from the API, so a re-run sees a
label added since the last run, but applying one starts no run by itself.
`[test] ci = false` drops the project tests along with the Rust test job.
The cache keeps the newest 2048 passes.
