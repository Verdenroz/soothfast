# Self-hosted runner kit

An image and scripts that run ephemeral, sandboxed GitHub Actions runners for
soothfast's heavy CI jobs. One container takes one job and is destroyed.

Each runner has a mode, which decides its labels, its cache mount and what its
job-started hook accepts:

| Mode | Default labels | Runs |
|---|---|---|
| `pr` | `self-hosted, soothfast` | pull requests from the same repository, and pushes, manual runs, scheduled runs and merge-queue runs |
| `trusted` | `self-hosted, soothfast-trusted` | pushes to the default branch |

A pool is a named set of runners with its own labels and resources (see Named
pools); a host runs the `default` pool unless it names others.

Fork pull requests must never run here. The workflow's plan job keeps them off
the labels, but a fork's workflow file can name any label itself, so the
job-started hook is the enforcement: in `pr` mode it fails any job that is not a
same-repository `pull_request` (checked against the event payload) or a
`push`, `workflow_dispatch`, `schedule` or `merge_group`, and it fails closed when the payload
is missing. A `merge_group` run can carry an approved fork pull request's
commits, so list `merge_group` in `[runner] events` only when the merge queue
takes reviewed changes. Also turn on the repository setting "Require approval for
all external contributors".

## How it connects to `soothfast.toml`

`[runner.pools.NAME]` in `soothfast.toml` places job classes on a pool while
that pool's heartbeat is fresh, and on hosted runners otherwise (the keys are in
[docs/importing.md](../docs/importing.md); the self-hosted runner requirements
are in [docs/ci.md](../docs/ci.md)). The labels on the host and in the file are
two copies of one fact: `labels` must equal the pool's
`SOOTHFAST_RUNNER_LABELS_PR` and `trusted` must equal its
`SOOTHFAST_RUNNER_LABELS_TRUSTED`. Without `trusted`, a push to the default
branch runs on the `pr` runners, whose cache is read-only, so the compile cache
is never written. With the kit's default labels:

```toml
[runner.pools.default]
labels = ["self-hosted", "soothfast"]
trusted = ["self-hosted", "soothfast-trusted"]

[runner.jobs]
bench = "default"
test = "default"
```

The host publishes a heartbeat (see Heartbeat and cleanup) as a repository
variable, and the generated caller passes every variable to the reusable workflow
as `runners: ${{ toJSON(vars) }}`. After adding pools to `soothfast.toml`, run
`cargo soothfast init` again so the caller passes it; without it every class
falls back to hosted runners without a message. A class uses its pool only while
a heartbeat is within the class's `heartbeat_ttl` (default 180 seconds, 60 to
3600).

`[runner] image` takes a digest. After building or pulling the image, read it
with `podman image inspect --format '{{.Digest}}' IMAGE` and write
`IMAGE@sha256:...`.

## Prerequisites

- Linux with rootless Podman (cgroup v2 with the systemd manager, overlay
  storage), `curl`, `jq`, `flock` and `systemd --user` for the example units.
  Tested with Podman 6.2.1; older releases are not tested.
- `x86_64`: the pinned Actions runner tarball is the linux-x64 build.
- Linger for the user that runs the units: `loginctl enable-linger $USER`.
  Without it the user units stop at logout and do not start at boot.
- A fine-grained personal access token limited to the selected repositories
  that use these runners, with **Administration: read and write** (to mint
  just-in-time runner configs) and **Variables: read and write** (for the
  heartbeat). Administration is a powerful permission: it can change the
  repository's settings and runners, which is why the token stays on the host
  in a file with mode `0600` (scripts read the path from
  `SOOTHFAST_RUNNER_TOKEN_FILE`), is never passed into a container, and should
  not cover repositories that do not use the runners. The pull request cache
  also needs read access to **Actions**, **Pull requests** and **Contents**;
  public repositories answer those calls without them, private ones do not.
  The token expires: when it does, launches fail, the heartbeat stops and every
  class falls back to hosted runners without an error in any workflow.
- The pull request cache needs a reflink filesystem (btrfs or XFS) under the
  Podman volume root.
- Jobs cannot use `container:`, `services:` or Docker actions: the image has no
  container engine.
- `SOOTHFAST_RUNNER_CPUSET`, `_CPU_WEIGHT` and `_IO_WEIGHT` need cgroup
  controllers delegated to the user session (see Delegating cgroup controllers).

## Quick start, one repository

1. Build the image and check it. The release workflow also publishes
   `ghcr.io/<lowercased owner>/soothfast-runner:<version>`.

   ```bash
   podman build -t soothfast-runner:latest runner/
   runner/smoke.sh soothfast-runner:latest      # both modes; or add pr / trusted, then a pool name
   # it uses its own network, proxy and cache volume (soothfast-smoke-*), so it can run next to live runners
   ```

   `smoke.sh <image> [pr|trusted] [pool]` runs the image with the same flags as
   `launch.sh` and checks the glibc, libc digest and valgrind version against
   `versions.env`, callgrind, the denied `perf_event_open`, the read-only root,
   the cache mount mode, the cgroup limits, and egress (reachable through the
   proxy, nothing else). When the image is rebuilt on a new base, update
   `versions.env` together with the pins in the `Dockerfile`: the perf gate keys
   stored measurements on these values, and the same image is used as a job
   `container:` on GitHub-hosted runners.

2. Write the token to a file and set its mode to `0600`. No script checks the
   mode.

3. Create the shared settings file and set at least the repository, the token
   file and the image you built:

   ```bash
   mkdir -p ~/.config/soothfast-runner
   cp runner/env.example ~/.config/soothfast-runner/env   # then edit
   chmod 600 ~/.config/soothfast-runner/token
   # SOOTHFAST_RUNNER_REPO=owner/repo
   # SOOTHFAST_RUNNER_TOKEN_FILE=/home/you/.config/soothfast-runner/token
   # SOOTHFAST_RUNNER_IMAGE=soothfast-runner:latest
   ```

4. Try a launch. `launch.sh` creates the internal network, checks that the proxy
   answers (and replaces it when it does not), mints a JIT config for the
   repository, and runs one container:

   ```bash
   SOOTHFAST_RUNNER_DRY_RUN=1 runner/launch.sh 1 pr   # no GitHub call; runs `true`
   runner/launch.sh 1 pr          # blocks until the job ends
   runner/launch.sh 1 trusted
   ```

   A slot is letters, digits or underscores. `launch.sh <slot> <pr|trusted>
   [pool]` runs one slot; the number of slots is the number of units you enable.

5. Install the units, replacing `/path/to/soothfast` with the checkout path, then
   enable them. The proxy comes first; the runner units start after it:

   ```bash
   mkdir -p ~/.config/systemd/user
   for f in runner/systemd/*.service runner/systemd/*.timer; do
     sed "s#/path/to/soothfast#$PWD#" "$f" > ~/.config/systemd/user/"$(basename "$f")"
   done
   systemctl --user daemon-reload
   systemctl --user enable --now soothfast-proxy.service
   systemctl --user enable --now soothfast-runner@default-pr-1 soothfast-runner@default-trusted-1
   systemctl --user enable --now soothfast-heartbeat.timer soothfast-heartbeat-stop.service
   ```

   The heartbeat timer publishes liveness every minute. The stop unit writes the
   `stop` heartbeat on shutdown; without it a shut-down host keeps a live
   heartbeat for up to the ttl, and jobs queue on a dead host.

6. Verify. `runner/logs.sh [pool]` prints the journal command for each unit, and
   the repository variable `SOOTHFAST_RUNNERS` (Settings, Secrets and variables,
   Actions, Variables) holds a fresh `t` with the label sets.

## Named pools

A pool is a name plus its own labels and resources, so one host can serve
workflow pools of different sizes. Names are lowercase letters, digits and
hyphens. A pool named `default` with no file takes the settings reference's
defaults. Any other pool, or a customised `default`, has a file
`$SOOTHFAST_RUNNER_CONFIG_DIR/pools/<name>.env` that is read after the shared
`env` and overrides the per-pool settings (`pool.env.example` shows one). The
settings marked host-wide in the reference belong only in the shared `env`: the
proxy, network and lock are shared by every pool, and the proxy unit loads only
the `default` pool, so a pool file that sets one makes launches and the proxy unit
disagree. The pool picks labels and resources; the mode (`pr` or `trusted`) still
decides the cache mount mode and the job-started rule.

The systemd instance name is `<pool>-<mode>-<slot>`, for example
`soothfast-runner@default-pr-1`. Runner names are
`<prefix>-<pool>-<mode>-<slot>-<6 hex digits>`.

Example: on a 32-thread, 60 GB host, a `big` pool (`CPUS=16`, `MEMORY=26g`, one
slot) and a default pool whose `pools/default.env` sets `CPUS=4` and `MEMORY=8g`
(two slots) use 16 + 2 x 4 = 24 threads and 26 + 2 x 8 = 42 GB, leaving the rest
for the host:

```bash
systemctl --user enable --now soothfast-runner@big-pr-1 \
  soothfast-runner@default-pr-1 soothfast-runner@default-pr-2
```

The number of slots is the number of enabled systemd template instances
(`soothfast-runner@default-pr-1`, `soothfast-runner@big-pr-1`, and so on);
nothing else sets it. Size it so slots times CPUs stays within the host's
threads and slots times memory within its RAM, leaving headroom for the host
itself. For example, on a 32-thread, 60 GB machine, four slots at the default 8
CPUs and 13g use 32 threads and 52 GB; three slots leave 8 threads for the host.

## Serving several repositories

Runners register per repository, so each pool belongs to one repository: set
`SOOTHFAST_RUNNER_REPO` in the pool file (the shared `env` gives the default).
One checkout, one config directory and one set of units serve all of them.
Pool names must be unique on the host: they are part of every runner and
container name, which is how names stay readable and unique per repository
(`sf-<host>-<pool>-<mode>-<slot>-<random>`). Label sets only have to differ within
a repository, so the same labels can be used in every repository.

Worked example: repositories `acme/api` and `acme/web` on a 32-thread, 60 GB host.
The shared `env` holds the token file; each pool file names its repository. Each
repository gets its own cache volume by default (`soothfast-cache-acme-api`,
`soothfast-cache-acme-web`), because a shared cache would let the trusted runs of
one repository influence the other's jobs:

```bash
# ~/.config/soothfast-runner/env
SOOTHFAST_RUNNER_TOKEN_FILE=/home/you/.config/soothfast-runner/token
SOOTHFAST_RUNNER_IMAGE=ghcr.io/acme/soothfast-runner:1.2.3
SOOTHFAST_RUNNER_CPUS=8
SOOTHFAST_RUNNER_MEMORY=13g
# pools/api.env
SOOTHFAST_RUNNER_REPO=acme/api
# pools/web.env
SOOTHFAST_RUNNER_REPO=acme/web
```

Both pools keep the default labels, which is allowed across repositories. Enable
one instance per slot, then the heartbeat timer, which publishes one variable per
repository:

```bash
systemctl --user enable --now soothfast-runner@api-pr-1 soothfast-runner@api-trusted-1 \
  soothfast-runner@web-pr-1 soothfast-runner@web-trusted-1 soothfast-heartbeat.timer
```

Four slots at 8 CPUs and 13g use 32 threads and 52 GB, so every repository's
slots count against the same host: size the total, not each repository.
`SOOTHFAST_RUNNER_HEARTBEAT_VAR` (and the name prefix) only has to differ between
hosts serving the same repository.

## Optional features

Each feature is off by default and has its own settings, which are per-pool
unless marked host-wide.

### Pull request cache

Opt in with `SOOTHFAST_RUNNER_PR_CACHE=1`. A `pr` job then gets a private
`/overlay` volume and, when the host agrees, `SOOTHFAST_LOCAL_CACHE_OVERLAY=/overlay`:
the job's local cache restores from, and saves to, that pull request's own earlier
build (the overlay semantics are in `docs/ci.md`). `trusted` mode and the shared
`/cache` are unchanged, and `/cache` stays read-only for `pr`. Whenever anything
below cannot be established, the job simply runs without a pull request cache.
Enable `soothfast-prcache-sweep.timer` with it.

| Variable | Default | Meaning |
|---|---|---|
| `SOOTHFAST_RUNNER_PR_CACHE` | unset (off) | `1` turns on the pull request cache for the pool's `pr` runners; anything else leaves it off |
| `SOOTHFAST_RUNNER_PR_CACHE_VOLUME` | `soothfast-prcache-<owner>-<repo>` | Podman volume holding the per-pull-request stores. Never mounted in a job container; must not be a cache volume, and `launch.sh` refuses when it is or when two repositories share it. Created by the kit and not adopted when it already exists unlabelled |
| `SOOTHFAST_RUNNER_PR_CACHE_ON_REWRITE` | `discard` | `discard` or `keep`; anything else is a launch error |
| `SOOTHFAST_RUNNER_PR_CACHE_WAIT` | `60` | Seconds the job-started hook waits for the host to answer, at least 10. The host's whole answer (lookups, lock wait, seed) is cut off 5 seconds earlier. A job that is not answered runs without the cache |
| `SOOTHFAST_RUNNER_PR_CACHE_MAX_STORE` | `8g` | Largest store of one pull request, counting each hard link; a bigger save is rejected and the previous store stays |
| `SOOTHFAST_RUNNER_PR_CACHE_MAX_TOTAL` | `40g` | Largest total of all stores in the volume; the least recently used pull requests are dropped past it |
| `SOOTHFAST_RUNNER_PR_CACHE_MAX_FILES` | `500000` | Most files in one cache name; a bigger save is rejected |
| `SOOTHFAST_RUNNER_PR_CACHE_MAX_NAMES` | `8` | Most cache names kept per pull request |
| `SOOTHFAST_RUNNER_PR_CACHE_MAX_AGE_DAYS` | `14` | A store not used for this long is dropped by the sweep |
| `SOOTHFAST_RUNNER_PR_CACHE_HELPER_TIMEOUT` | `900` | Seconds one helper container (seed, save, delete, list) may run; the container is killed at the limit and the step counts as failed |
| `SOOTHFAST_RUNNER_PR_CACHE_PHASE_TIMEOUT` | `2400` | Seconds the save after a job, or one store's sweep or drop, may take in all; at least twice the helper timeout plus the wait plus 60, or the launch fails |
| `SOOTHFAST_RUNNER_STATE_DIR` | `${XDG_STATE_HOME:-~/.local/state}/soothfast-runner` | Where the host keeps pull request cache metadata and locks |

How it works:

1. `launch.sh` probes once per launch that a reflink copy works between two
   volumes. If not (for example on ext4), the cache is off for that launch with one
   log line; the store never falls back to full copies.
2. When the job starts, the hook writes `/overlay/.handoff/request.<run id>` and
   waits up to `SOOTHFAST_RUNNER_PR_CACHE_WAIT` seconds for `ready`. Only after
   `ready` does it export the overlay path through `GITHUB_ENV`. It exits 0 either
   way.
3. The host never trusts the job. It knows the runner id from the JIT registration
   and asks the GitHub API: the run must have exactly one job in progress on this
   runner, be a `pull_request` run of this repository from a branch of this
   repository, started and triggered by a user (not a bot), name exactly one pull
   request, and that pull request must be open with the run's head commit. Only
   then does it seed the overlay from the store of that pull request.
4. Seeding, saving, measuring and deleting job-written trees happen in a helper
   container (`prcache-helper.sh`: no network, read-only root, no capabilities,
   `nosuid,nodev` mounts, only the volumes the step needs, killed at its time
   limit). A step refuses a volume that is missing or lacks the kit's label, and
   `sweep`, `drop` and `report` refuse a store volume that is not labelled for the
   cache or that clashes with a trusted cache. The host
   reads only its output, and accepts only lines matching fixed patterns. The helper
   copies with reflinks, never follows or keeps links, refuses special files,
   `registry`, names outside the pattern, a `current` that is not digits naming a real
   directory, and anything over `MAX_STORE`, `MAX_FILES` or `MAX_NAMES`.
5. After the container exits normally the host asks the API again. If the pull
   request is closed, its store is dropped; if its head moved or the API fails,
   nothing is saved; otherwise the overlay replaces the pull request's store.
6. `prcache.sh sweep` (hourly with the example timer) drops stores of closed or
   merged pull requests, then stores unused for `MAX_AGE_DAYS`, then the least
   recently used until the volume fits `MAX_TOTAL`, and removes orphans. An API
   error removes nothing for that pull request. `prcache.sh drop <pr>` removes one
   pull request's store by hand, `prcache.sh report` lists sizes (also shown by
   `usage.sh`). The sweep and `drop` touch only the store volume.

`SOOTHFAST_RUNNER_PR_CACHE_ON_REWRITE` decides what happens to a store when its
pull request is force-pushed. `discard` (default) compares the stored head and the
stored tip of the base branch with the current ones (two compare calls, skipped
when unchanged) and drops the store unless both only moved forward; a failing
compare drops it too. `keep` skips the calls and keeps the store whatever happened
to the history. That gives up the protection against a build that a pull request
removed from its history: after `keep`, a cache produced from a commit that was
force-pushed away (a bad build script, a planted file) still seeds later runs of
that pull request. In both modes a store keeps whatever earlier commits of the pull request
built: output from an earlier commit that is still in the history keeps seeding
later runs of that pull request, so a build step that a later commit removes can
leave its artifacts behind. `discard` only catches history that was rewritten.
Whoever can push to the branch influences their own pull request's cache, and
nobody else's: a store only ever seeds the pull request it came from.

What a pull request cache does not give you: the store is not a trust boundary
against the pull request's own authors, the overlay can grow until the host
filesystem is full while a job runs (as `/opt/runner` can; the kit cannot cap a
volume here), and seeding from another pull request's or the default branch's
build is not done. One generation per name is kept.

A host compromise exposes the token, which can change the repository's settings
and runners. The permissions the pull request cache adds only read. The token
never enters a container.

Three behaviours can only be confirmed on a live runner, and the cache stays off
(the job runs without it) if any is wrong: the job's `runner_id` appears in the API
within the wait after the hook starts, a `GITHUB_ENV` write from the job-started
hook reaches later steps, and `pull_requests` of a run holds the pull request for a
branch that heads one (a branch heading two is refused on purpose).

### Proxy access log

Set `SOOTHFAST_RUNNER_PROXY_LOG=1`. Read it with `podman logs -f
soothfast-runner-proxy`; the container's log is size-bounded by
`PROXY_LOG_MAX_SIZE`. One line per request:

```
2026-12-05T13:41:57Z 10.89.0.5 CONNECT github.com 443 allow TCP_TUNNEL/200
2026-12-05T13:41:57Z 10.89.0.5 GET 192.168.1.9 80 deny TCP_DENIED/403
```

| Variable | Default | Meaning |
|---|---|---|
| `SOOTHFAST_RUNNER_PROXY_LOG` | `0` | Host-wide. `1` makes the proxy print one access line per request. The proxy is shared by every pool on the host; the setting takes effect when the proxy container is created, and a running proxy of the other kind is left alone with a warning until you `systemctl --user restart soothfast-proxy.service` |
| `SOOTHFAST_RUNNER_PROXY_LOG_MAX_SIZE` | `20m` | Host-wide. Size at which the proxy container's log rotates; the log never exceeds about this on disk |

The shipped `squid.conf` rules carry `annotate_transaction` verdict markers and
end with an explicit allow instead of `allow all`, log on or off. The markers
do not change what is allowed or denied, and `smoke.sh` checks the decisions
match with the log off and on.

The fields are time, client container address, method, destination host, port,
`allow` or `deny`, and squid's result and status. The format has no URL path,
query, header, body or credential field, so none can be logged; an HTTPS
`CONNECT` carries only host and port. A custom `SOOTHFAST_RUNNER_PROXY_CONF` is
used as is unless it has an `access_log none` line, which the kit swaps for the
log; with the log on and no such line the launch fails.

### Kept diagnostics

Set `SOOTHFAST_RUNNER_DIAG_DIR`. The runner's `_diag` directory is a
tmpfs by default; with the setting on it is a per-job volume instead, and when
the container ends its contents plus the tail of the listener's output are
copied to `<dir>/<container>-<UTC time>/`. Diagnostics are a debugging aid, not an audit trail: the job
controls what the runner writes into `_diag` and what the container prints, so it can suppress,
truncate or forge them. The directory must be dedicated to the feature. The copy runs in a helper container
(`diag-helper.sh`) with no network, a read-only root, no capabilities and the
volume mounted read-only, because the job controls that directory. The helper
copies regular files only, never follows a link, accepts only plain names
(letters, digits, `.`, `_`, `-`, not starting with a dot or dash) at most three
levels deep, and stops at the per-file, per-job and file-count limits. The host
never walks the tree. Entries are owned by the host user, mode 700 for
directories and 600 for files, with no execute or setuid bits.

The runner's trace writer takes the job's secret masker, but the worker logs are
job detail: they can name repositories, branches, actions, paths and
environment keys, and anything a step prints that the masker does not recognize.
Only the presence of the masker in the runner binaries' trace path is checked;
masked and unmasked worker logs have not been compared. Treat the directory as
sensitive. It belongs to the host owner alone, which is why the kit creates it
as 700 and `clean` keeps it so.

| Variable | Default | Meaning |
|---|---|---|
| `SOOTHFAST_RUNNER_DIAG_DIR` | unset (off) | Absolute host directory (no spaces) where each job's runner diagnostics and listener output are copied when its container ends. It must be a dedicated directory: the kit sets it to mode 700, removes entries in it that match its own naming, and refuses to start when it is the home directory or holds anything else |
| `SOOTHFAST_RUNNER_DIAG_MAX_AGE_DAYS` | `14` | Entries older than this are removed at launch and by `keep.sh clean` |
| `SOOTHFAST_RUNNER_DIAG_MAX_TOTAL` | `1g` | Oldest entries are removed while the directory is larger than this |
| `SOOTHFAST_RUNNER_DIAG_MAX_FILE` | `16m` | Largest file copied from one job; a bigger file keeps its last bytes |
| `SOOTHFAST_RUNNER_DIAG_MAX_JOB` | `128m` | Most bytes copied from one job |
| `SOOTHFAST_RUNNER_DIAG_MAX_FILES` | `500` | Most files copied from one job |
| `SOOTHFAST_RUNNER_DIAG_TIMEOUT` | `120` | Seconds one helper container (the diagnostics copy, or measuring a volume to hold) may run; it is killed at the limit and the entry is dropped or the volume not held |
| `SOOTHFAST_RUNNER_LISTENER_MAX` | `1m` | Tail of the listener's output kept per job (with diagnostics or held volumes on) |

### Held volumes

Set `SOOTHFAST_RUNNER_HOLD=failed|always`. A kept job's runner and home volumes
are renamed `soothfast-held-<UTC time>-<container>-<runner|home>` (labels survive a
rename, so they still carry the pool); its other volumes are removed. A held
volume holds whatever the job wrote, including checked-out sources and any
secret a step put on disk. The kit finds the job's result in the listener's
`Job ... completed with result: ...` line. The job controls what the runner
process prints, so it can forge that line, which only changes whether its own
volumes are kept. Inspect one without a network and read-only:

```bash
podman run --rm -it --network none --read-only --cap-drop=all --security-opt no-new-privileges \
  --user 1000:1000 \
  --mount type=volume,source=soothfast-held-<time>-<container>-runner,destination=/v,ro,nosuid,nodev,noexec \
  --entrypoint bash <image>
```

Holding suits pools whose jobs are trusted: a job decides how much it writes and
whether its result line says it failed, so a hostile job could fill the disk with
held volumes. `HOLD_MAX_SIZE` and `HOLD_MAX_TOTAL` cap what it can pin (measured by a
helper container, never by the host walking the tree), together with `HOLD_MAX` and
`HOLD_MAX_AGE_DAYS`. Renaming a volume needs `podman volume rename`, which is
tested with Podman 6.2.1 only; where the rename fails the kit logs it and
removes the volume, so the job is simply not held.
Held volumes are removed oldest first past `HOLD_MAX` (per pool) or
`HOLD_MAX_AGE_DAYS`, at every launch of a pool with a keep setting on and by
`keep.sh clean [pool]`. Reclaiming a slot's leftovers never removes a held
volume. `usage.sh` lists them as `held since <time>`.

| Variable | Default | Meaning |
|---|---|---|
| `SOOTHFAST_RUNNER_HOLD` | `never` | `failed` keeps the volumes of a job that failed, was cancelled or was abandoned, or whose container exited non-zero; `always` keeps every job's; `never` removes them. A stopped container (unit stop) and a job that never started are never kept |
| `SOOTHFAST_RUNNER_HOLD_MAX` | `3` | Most held jobs per pool; the oldest are removed first, at launch and by `keep.sh clean` |
| `SOOTHFAST_RUNNER_HOLD_MAX_AGE_DAYS` | `3` | Held volumes older than this are removed |
| `SOOTHFAST_RUNNER_HOLD_MAX_SIZE` | `8g` | Most disk one job's held volumes may use together, measured in a helper container when the job ends; a job over it, or one that cannot be measured in `DIAG_TIMEOUT` seconds or read in full, is removed and not held |
| `SOOTHFAST_RUNNER_HOLD_MAX_TOTAL` | `20g` | Most disk all of a pool's held sets may use together (sizes recorded when each was held); the oldest are removed past it |

With the diagnostics and hold settings off, a launch uses the `_diag` tmpfs and
removes the volumes at exit. `runner/logs.sh [pool]` prints where each of these
lives for a pool: the unit journal command, the proxy log, the diagnostics
directory with its newest entries, and the held volumes with a command to inspect
one. `systemd/soothfast-keep-clean.timer` runs `keep.sh clean` hourly; enable it
with either keep setting so retention holds while no job launches.

The capture of the listener's output reads at most 64k at a time, so a job that
prints without newlines cannot grow the host process, and a failed write to the
capture file never stops the output reaching the journal.

## Operations

### Heartbeat and cleanup

`heartbeat.sh` groups the default pool and every pool with a file by repository.
For each repository it checks the runners API for online runners of this host
(names starting with `SOOTHFAST_RUNNER_NAME_PREFIX`), then writes that
repository's Actions variable `SOOTHFAST_RUNNER_HEARTBEAT_VAR` (default
`SOOTHFAST_RUNNERS`) with only that repository's label sets:

```json
{"t":1760000000,"labels":[["self-hosted","soothfast"],["self-hosted","soothfast-trusted"]]}
```

Only label sets with an online runner are listed, each as configured. Consumers
treat it as valid for the class's `heartbeat_ttl` (default 180 seconds), so run
it every 60; the example timer sets `AccuracySec=1s` so beats land a minute
apart, which a `heartbeat_ttl` below about two minutes needs. `heartbeat.sh
stop` writes `t` as `0` to every repository. A failure for one
repository (API error, no runner online) does not stop the others; the script
exits non-zero at the end and names the repositories that failed.

A stopped just-in-time runner stays listed as offline until GitHub removes it. GitHub's documentation
says an ephemeral self-hosted runner is removed when it has not connected for more than a day, and that a
just-in-time runner that never runs a job is removed automatically; it gives no shorter time. So each
launch calls `tidy.sh <pool> <mode> <slot>`, which deletes the runners that GitHub reports offline and not
busy and whose names are exactly this host's name prefix, the pool, the mode, the slot and six hex digits
(at most 20 per call, bounded by `SOOTHFAST_RUNNER_API_TIMEOUT`; a failure never stops the launch).
`tidy.sh <pool>` does the same for every slot of a pool, for a stop hook or a cron job; right after a
stop GitHub may still list the runner as online, so the next launch is what reliably cleans up.
`SOOTHFAST_RUNNER_TIDY=0` turns it off. The job container's output goes to the unit's journal once: it
runs with `--log-driver none`, because the default journald driver would print each line a second time.

### The proxy

The proxy is shared by every slot, so no runner unit may own it. A container's conmon (the process
that supervises it and holds its log pipe) lives in the cgroup of whatever started it, and systemd
kills that cgroup when the unit stops, restarts or crashes. A proxy started from a runner unit stays
listed as `Up` while its conmon is gone, and with the access log on it dies on its next log
write: every runner then logs `Connection refused (soothfast-runner-proxy:3128)` and goes offline.

- `systemd/soothfast-proxy.service` runs `proxy.sh up` (a foreground `podman run`), restarts always,
  and `proxy.sh wait` holds the unit in "starting" until the proxy answers. The runner unit has
  `Wants=` and `After=` it, not `Requires=`, so restarting the proxy never stops a runner. Runners
  that stay up while the proxy is replaced lose their connection for a few seconds and reconnect.
- Without that unit (no systemd, or before you install it), `launch.sh` still creates the proxy, but
  inside `systemd-run --user --scope` when that works, which gives the container's conmon a cgroup
  of its own. Tested with Podman 6.2.1 and cgroup v2: the scope survives the unit stopping, and
  `--cgroup-parent` does not.
- Every launch sends the proxy a real request from inside it, bounded, and replaces the container
  under the lock when it is missing, stopped, orphaned or silent. The heartbeat makes the same check
  and, when the proxy fails it, writes `t` as 0 for its repository (so no workflow is sent here),
  logs why and exits non-zero.
- Nothing else a launch starts is shared: job containers, helper containers, the capture and the
  attach watcher belong to one launch and are reaped by the next launch of the slot; volumes and the
  network are objects, not processes.

`runner/systemd-test.sh` checks this with transient user units and a real proxy (test-only names; it
skips itself without podman, the proxy image or a user systemd): a proxy started from a unit breaks
when the unit stops, and the proxy unit's survives a stop, a restart and `kill -9` of any unit and
is replaced after its conmon is killed.

Replace the proxy with `systemctl --user restart soothfast-proxy.service`, for example after editing
`proxy/squid.conf`.

Troubleshooting "runners offline on GitHub, proxy listed as Up": `podman ps` trusts the container's
state file, which a dead conmon never updates. Run `runner/proxy.sh wait` (it names the failure:
no conmon, not running, or not answering) or `podman exec soothfast-runner-proxy true`, which says
`cannot exec in a stopped container`. The next launch replaces a proxy that fails the check; to
do it now, `systemctl --user restart soothfast-proxy.service`. If the heartbeat variable reads `t: 0`,
the heartbeat saw the proxy fail and publishes again on its own once the proxy answers.

| Variable | Default | Meaning |
|---|---|---|
| `SOOTHFAST_RUNNER_NETWORK` | `soothfast-runner-net` | Host-wide. Internal Podman network the jobs attach to |
| `SOOTHFAST_RUNNER_PROXY` | `soothfast-runner-proxy` | Host-wide. Proxy container name, also the proxy host jobs use |
| `SOOTHFAST_RUNNER_PROXY_IMAGE` | Squid image pinned by digest | Host-wide. Proxy image |
| `SOOTHFAST_RUNNER_PROXY_CONF` | `runner/proxy/squid.conf` | Host-wide. Squid config. The shipped file's private-range denial is what keeps jobs off the LAN, so a replacement must keep it. Its `dns_nameservers` line may need changing on networks that block public resolvers. `smoke.sh` always tests the shipped file |
| `SOOTHFAST_RUNNER_PROXY_START_WAIT` | `30` | Host-wide. Seconds a launch, `proxy.sh wait` or the unit's start waits for a starting or just created proxy to answer a request |
| `SOOTHFAST_RUNNER_NO_PROXY` | empty | Comma-separated extra hosts added to `NO_PROXY` (`localhost`, `127.0.0.1`, `::1` and the proxy are always there). It only decides which requests skip the proxy: the container has no route except through the proxy, so a bypassed name that is not loopback fails to connect |

### Units

`systemd/` holds example user units: `soothfast-proxy.service`, `soothfast-runner@.service` (instance
`<pool>-<mode>-<slot>`, for example `soothfast-runner@default-pr-1`), the heartbeat service
and timer, and a stop unit whose `ExecStop` writes the `stop` heartbeat on
shutdown. `soothfast-prcache-sweep.timer` runs `prcache.sh sweep` hourly (enable it when
the pull request cache is on), and `soothfast-keep-clean.timer` runs `keep.sh clean` hourly (enable it
when diagnostics or held volumes are kept). All of them read the shared `env` through
`EnvironmentFile=-`.

### Updating the kit

After updating the checkout, rebuild the image: `job-started.sh`, `prcache-helper.sh` and
`diag-helper.sh` are copied into it and must match the host scripts. Copy changed unit files over
the installed ones, run `systemctl --user daemon-reload`, then restart the proxy and runner units.

### Disk use

Nothing the kit creates should grow without bound; `runner/usage.sh` reports
free space, the kit's containers, job volumes (leftovers marked), each
repository's cache with per-name sizes and ages, and images. It changes
nothing and works rootless (it reads volumes through `podman unshare`).

`/tmp` and the runner's diagnostics are tmpfs and count against the memory
limit. The runner directory (`/opt/runner`, where the job's work folder lives)
and the home are named volumes on disk, removed when the job ends, and the cache is a named volume. None of them has a size
limit: Podman's volume `size` option needs project quotas on the storage
filesystem (XFS), so it is not enforceable on most setups (the option failed on btrfs).
The limit is the host filesystem, so watch it, for example with
`podman system df` and `df -h ~/.local/share/containers/storage`.

- Per-job volumes: each container's `/opt/runner` and `/home/runner` are named
  volumes (`<container name>-runner` and `-home`) labelled `soothfast-runner=1`
  and `soothfast-runner.container=<container name>`. `launch.sh` removes them when
  the job ends. After a crash or `kill -9` they stay, and the next `launch.sh` of the
  same slot removes exactly the volumes carrying that slot's label and name, once no
  container of that name is running. A slot that is never launched again keeps
  its leftover until you remove it by name (`usage.sh` lists them).
- Caches: a cache name keeps `SOOTHFAST_LOCAL_CACHE_KEEP` generations, and names
  untouched for `SOOTHFAST_LOCAL_CACHE_MAX_AGE_DAYS` days (30 by default) are
  removed after the next save in that repository (see `docs/ci.md`, Local compile
  cache). A name in continuous use is never aged out, so its size follows the
  toolchain's lifetime; a bump starts a new name and the old one ages out. Cargo's
  own registry cleanup (automatic since Rust 1.78) bounds the `registry` name;
  this is not measured on a long-running host.
- Pull request caches: one store per open pull request in
  `SOOTHFAST_RUNNER_PR_CACHE_VOLUME`, bounded by the caps above and swept hourly;
  a job's `<container name>-overlay` volume is labelled like the others, so the
  same cleanup removes it. `usage.sh` lists sizes.
- Images: rebuilding the image leaves untagged layers. List them with
  `podman images -f dangling=true` and reclaim them with `podman image prune`.
  Pruning is host-wide, so it also removes dangling images that belong to
  anything else on the host: that is the host owner's call, and no script here does it.
- The proxy keeps no cache, writes its diagnostic log to `/dev/null` (its access log is
  the optional one above), and runs with a memory limit and small tmpfs sizes. Runner
  containers have tmpfs limits for `/tmp` and `_diag`.
- Not bounded by the kit: the host's journal (container output goes to it) and
  the size of one job's volumes, which the storage driver cannot cap here. A registered
  runner that never receives a job is removed by GitHub.

### Delegating cgroup controllers

`SOOTHFAST_RUNNER_CPUSET`, `_CPU_WEIGHT` and `_IO_WEIGHT` need the user session to
own the matching cgroup controller. The launcher refuses to start rather than run
unpinned. Check with
`cat /sys/fs/cgroup/user.slice/user-$UID.slice/user@$UID.service/cgroup.controllers`;
if `cpuset`, `cpu` or `io` is missing, create
`/etc/systemd/system/user@.service.d/delegate.conf`:

```ini
[Service]
Delegate=cpuset cpu io memory pids
```

and log in again (or reboot).

### Troubleshooting

- Every class falls back to hosted runners: check the heartbeat variable's `t`
  and `labels` against `[runner.pools]`, that the token has not expired, and that
  the caller passes `runners`.
- Jobs placed on a pool that died stay queued; use Re-run all jobs, which takes a
  new snapshot and plans again. `run.yml` sets no `timeout-minutes`.
- Runners offline with the proxy listed as `Up`: see The proxy.

## Settings reference

Every script reads one optional env file, `env` in `$SOOTHFAST_RUNNER_CONFIG_DIR`
(default `~/.config/soothfast-runner`): `launch.sh`, `heartbeat.sh`, `smoke.sh`,
`proxy.sh`, `tidy.sh`, `prcache.sh`, `keep.sh`, `logs.sh` and `usage.sh`. The
example units read the same path with `EnvironmentFile=-`. Use plain `KEY=value`
lines (no quotes, no expansion, no `~`). `env.example` lists the settings a host
sets. Values in the file override the process environment, and a pool file
overrides the shared one.

Host-wide settings belong only in the shared `env`: `SOOTHFAST_RUNNER_NETWORK`,
`_PROXY`, `_PROXY_IMAGE`, `_PROXY_CONF`, `_PROXY_START_WAIT`, `_PROXY_LOG`,
`_PROXY_LOG_MAX_SIZE`, `_LOCK_FILE` and `_HEARTBEAT_START_GRACE`. The proxy unit
loads only the `default` pool, so a pool file that sets one makes launches and the
proxy unit disagree, and the heartbeat reads the grace from the process environment
before any file, so it takes effect through the unit's `EnvironmentFile` only.
Everything else is per-pool. The tables of the optional features and the proxy hold
their own settings; this one holds the rest.

| Variable | Default | Meaning |
|---|---|---|
| `SOOTHFAST_RUNNER_TOKEN_FILE` | none, required | File holding the token; never passed to a container. One file can serve every repository; a pool file may point at another |
| `SOOTHFAST_RUNNER_REPO` | none, required by `launch.sh` and `heartbeat.sh` | `owner/repo` the pool's runners register to; set it in the shared `env` for the default, or per pool in a pool file to serve several repositories. Repository level is the only supported scope, organisation-level runners are not supported |
| `SOOTHFAST_RUNNER_API_URL` | `https://api.github.com` | API base, for GitHub Enterprise Server |
| `SOOTHFAST_RUNNER_API_TIMEOUT` | `30` | Seconds any GitHub API call may take (the connection gets 10) |
| `SOOTHFAST_RUNNER_GROUP_ID` | `1` | Runner group the JIT runners join |
| `SOOTHFAST_RUNNER_LABELS_PR` | `self-hosted,soothfast` | Comma-separated labels of the pool's `pr` runners; registered and advertised by the heartbeat. Must equal the pool's `labels` in `soothfast.toml` |
| `SOOTHFAST_RUNNER_LABELS_TRUSTED` | `self-hosted,soothfast-trusted` | Same for the pool's `trusted` runners, and the `trusted` key in `soothfast.toml`. Every pool and mode on a host needs a label set no other one uses; `launch.sh` refuses to start otherwise |
| `SOOTHFAST_RUNNER_NAME_PREFIX` | `sf-<short hostname>` | Runner names are `<prefix>-<pool>-<mode>-<slot>-<random>`, so pool names must be unique on the host, which keeps names unique within each repository; the heartbeat counts runners with this prefix as this host's. Per-host identity: two hosts serving one repository must set different values |
| `SOOTHFAST_RUNNER_HEARTBEAT_VAR` | `SOOTHFAST_RUNNERS` | Repository variable the heartbeat writes; must start with `SOOTHFAST_RUNNERS` (the workflow reads every variable with that prefix as one host's heartbeat). Per-host identity: two hosts serving one repository must set different values, or they overwrite each other |
| `SOOTHFAST_RUNNER_HEARTBEAT_START_GRACE` | `300` | Host-wide. Seconds after the host boots during which a heartbeat that finds no runner online exits 0 with a line saying so, because the runners are still starting; after it, no runner online is an error. `0` always fails |
| `SOOTHFAST_RUNNER_TIDY` | `1` | `1` makes each launch delete this host's offline, idle runners of its own slot from GitHub before registering a new one; `0` leaves them to GitHub. See Heartbeat and cleanup |
| `SOOTHFAST_RUNNER_LOCK_FILE` | `$XDG_RUNTIME_DIR/soothfast-runner.lock` | Host-wide. The lock launches and `proxy.sh` take while they create the network or the proxy; only tests need another |
| `SOOTHFAST_RUNNER_IMAGE` | `soothfast-runner:latest` | Image to run |
| `SOOTHFAST_RUNNER_CPUS` | `8` | Container CPU limit |
| `SOOTHFAST_RUNNER_MEMORY` | `13g` | Memory limit; swap equals memory, so none |
| `SOOTHFAST_RUNNER_PIDS` | `4096` | Pids limit |
| `SOOTHFAST_RUNNER_BUILD_JOBS` | the slot's CPU count | `CARGO_BUILD_JOBS` inside the container |
| `SOOTHFAST_RUNNER_CPUSET` | unset (no pinning) | CPUs every slot is pinned to, for example `0-7`; needs the cpuset controller delegated |
| `SOOTHFAST_RUNNER_CPUSET_<slot>` | unset | Pins one slot and wins over the shared cpuset |
| `SOOTHFAST_RUNNER_CPU_WEIGHT` | unset | `--cpu-shares` (default weight is 1024): lower it so the host stays responsive while jobs run |
| `SOOTHFAST_RUNNER_IO_WEIGHT` | unset | `--blkio-weight` (10 to 1000); the kernel applies it only on disks using the BFQ I/O scheduler |
| `SOOTHFAST_RUNNER_TMP_SIZE` | `4g` | `/tmp` tmpfs size (counts against memory) |
| `SOOTHFAST_RUNNER_DIAG_SIZE` | `256m` | Runner diagnostics tmpfs size (counts against memory) |
| `SOOTHFAST_RUNNER_CACHE` | `soothfast-cache-<owner>-<repo>` (lowercase, characters other than letters, digits, `_` and `.` become `-`; `soothfast-cache` when no repository is set) | Podman volume mounted at `/cache`, exported to the job as `SOOTHFAST_LOCAL_CACHE`. Set it to keep an existing volume. Pools of different repositories must not share one: `launch.sh` refuses, naming both pools |
| `SOOTHFAST_LOCAL_CACHE_KEEP` | unset (the cache script keeps 2) | Passed to the job when set (generations the local cache keeps) |
| `SOOTHFAST_LOCAL_CACHE_MAX_AGE_DAYS` | unset (the cache script defaults to 30) | Passed to the job when set: cache names whose newest generation is older than this are removed after a save; `0` disables |
| `SOOTHFAST_RUNNER_DRY_RUN` | unset | Skip the GitHub API and run `true` in the container |
| `SOOTHFAST_RUNNER_CONFIG_DIR` | `~/.config/soothfast-runner` | Holds `env` and `pools/<name>.env` |

## Fixed by design

These have no setting, because a setting would only be a way to switch off the
security model or break a contract between the image and the workflow.

- The sandbox flags (`--read-only`, `--cap-drop=all`, `no-new-privileges`, no host
  mounts, the internal network).
- The fork refusal and the `trusted` mode rule in `job-started.sh`.
- The cache mounted read-only for `pr`, so a pull request cannot poison what
  default-branch runs trust.
- The cache path `/cache`, the `runner` user and the `_work` folder under `/opt/runner`: the image and
  the workflow side depend on them.
- The `SOOTHFAST_RUNNERS` variable name prefix and the heartbeat format: the workflow reads them.
- The proxy port (3128) and the allowed ports (80, 443), which live in `squid.conf`.
- The x86_64 runner build and the base image, pinned for measurement
  comparability.
- Pull request cache: the cache name pattern `^[A-Za-z0-9_][A-Za-z0-9._-]{0,127}$`
  (a name becomes a directory, so the pattern is the path-safety rule) and the
  exclusion of `registry` (cargo trusts extracted registry sources without
  re-checking them); one generation per name, so a stale tree cannot linger;
  the handoff file names and the `/overlay` and `/store` paths, which the hook
  and the helper agree on; the helper container's flags (no network, read-only
  root, no capabilities, `no-new-privileges`, 1 GiB memory, 256 pids) and its
  `nosuid,nodev` volume mounts; a run's jobs are looked up on the first 100 of
  the latest attempt; the three-second retry step of that lookup; one-day
  expiry of the helper's scratch directories (twice the helper limit), which no
  helper outlives; the 10 s connection limit of API calls and the 5 s the host
  keeps in hand before the hook's wait ends.
- Kept diagnostics and held volumes: the helper's resource limits
  (`--memory 512m`, `--pids-limit 64`, no network, no capabilities), the allowed
  file name pattern and depth of 3 in the copy, mode 700 and 600 on kept output,
  the 24 hours after which an abandoned `.partial-*` copy is removed, and the 5
  seconds `finish` waits for the listener capture to flush. They are security or
  bookkeeping limits with no operational reason to differ per host.

## Security model

- A job runs in a rootless container: `--rm --read-only`, all capabilities
  dropped, `no-new-privileges`, no host mounts, CPU, memory and pid limits.
  Writable paths are tmpfs or per-container volumes, and the entrypoint and hook live on the read-only root under `/usr/local/libexec/soothfast-runner`, so a job cannot rewrite them. The volumes a job sees are its own runner and home volumes, the
  cache volume (read-only for `pr` and read-write for `trusted`, so a pull request
  cannot poison the cache that default-branch runs trust), and, when the features
  are on, its own diagnostics and `/overlay` volumes.
- There is no LAN access. Runner containers sit on an `--internal` Podman
  network with no route out. Their only way out is a Squid proxy attached to
  that network and the default one. The proxy refuses private, loopback,
  link-local, CGNAT and ULA destinations (after its own DNS lookup), allows
  only ports 80 and 443, and keeps no cache; it keeps an access log only when
  `SOOTHFAST_RUNNER_PROXY_LOG=1`. After editing `proxy/squid.conf`, restart
  `soothfast-proxy.service` so the proxy is recreated.
- Loopback inside the container is the job's own, so `NO_PROXY` lists `localhost`, `127.0.0.1` and `::1` and a job can talk to a server it started itself. `NO_PROXY` (and `SOOTHFAST_RUNNER_NO_PROXY`) only changes which requests go to the proxy; it opens no route, so a bypassed outside or LAN host is unreachable.
- The token lives on the host only. The launcher exchanges it for a
  single-use JIT config, and only that config enters the container. A leaked
  config registers one runner for one job.
- The pull request cache never lets a job reach another pull request's store, the
  trusted cache or the token: the store volume is not mounted in any job
  container, the host reads no job-written tree, and every answer the host acts on
  comes from the GitHub API or from a helper whose output is pattern-matched.
- The job-started hook is the mode gate: `pr` refuses fork pull requests and
  unexpected events, `trusted` refuses anything but a push to the default branch.
- Not covered: the container shares the host kernel, so a kernel escape
  defeats the sandbox. Jobs can reach any public host on ports 80 and 443.

## Tested on

- Podman 6.2.1 with cgroup v2: `podman volume rename` (held volumes) and the
  `systemd-run --user --scope` proxy start (a scope survives its unit stopping;
  `--cgroup-parent` does not).
- btrfs: Podman's volume `size` option fails.
