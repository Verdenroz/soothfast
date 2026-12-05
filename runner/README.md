# Self-hosted runner kit

An image and scripts that run ephemeral, sandboxed GitHub Actions runners for
soothfast's heavy CI jobs. One container takes one job and is destroyed.

Two pools:

| Pool | Labels | Runs |
|---|---|---|
| `pr` | `self-hosted, soothfast` | same-repo pull requests |
| `trusted` | `self-hosted, soothfast-trusted` | pushes to the default branch |

Fork pull requests must never run here. The workflow's plan job keeps them off
the labels, but a fork's workflow file can name any label itself, so the
job-started hook is the enforcement: on `pr` it fails any job that is not a
same-repository `pull_request` (checked against the event payload) or a
`push`, `workflow_dispatch` or `schedule`, and it fails closed when the payload
is missing. Also turn on the repository setting "Require approval for all
external contributors".

## Host prerequisites

- Linux with rootless Podman (cgroup v2 with the systemd manager, overlay
  storage), `curl`, `jq`, `flock` and `systemd --user` for the example units.
- `x86_64`: the pinned Actions runner tarball is the linux-x64 build.
- A fine-grained personal access token for the repository with
  **Administration: read and write** (to mint just-in-time runner configs) and
  **Variables: read and write** (for the heartbeat). Store it in a file with
  mode `0600`; scripts read the path from `SOOTHFAST_RUNNER_TOKEN_FILE`. It is
  never passed to a container.

## Build and check

```bash
podman build -t soothfast-runner:dev runner/
runner/smoke.sh soothfast-runner:dev          # both pools; or add pr / trusted
```

`smoke.sh` runs the image with the same flags as `launch.sh` and checks the
glibc, libc digest and valgrind version against `versions.env`, callgrind,
the denied `perf_event_open`, the read-only root, the cache mount mode, the
cgroup limits, and egress (reachable through the proxy, nothing else). When the
image is rebuilt on a new base, update `versions.env` together with the pins in
the `Dockerfile`: the perf gate keys stored measurements on these values, and
the same image is used as a job `container:` on GitHub-hosted runners.

## Run

```bash
export SOOTHFAST_RUNNER_TOKEN_FILE=$HOME/.config/soothfast-runner.token
export SOOTHFAST_RUNNER_IMAGE=soothfast-runner:dev
runner/launch.sh 1 pr          # blocks until the job ends
runner/launch.sh 1 trusted
SOOTHFAST_RUNNER_DRY_RUN=1 runner/launch.sh 1 pr   # no GitHub call; runs `true`
```

`launch.sh` creates the internal network and the proxy if missing, mints a
JIT config for the repository, and runs one container. Keep a loop around it
(systemd `Restart=always`) to keep a pool populated.

Settings, all optional:

| Variable | Default |
|---|---|
| `SOOTHFAST_RUNNER_REPO` | `Verdenroz/soothfast` |
| `SOOTHFAST_RUNNER_IMAGE` | `soothfast-runner:latest` |
| `SOOTHFAST_RUNNER_CACHE` | `soothfast-cache` (Podman volume) |
| `SOOTHFAST_RUNNER_CPUS` | `8` |
| `SOOTHFAST_RUNNER_MEMORY` | `13g` (swap equals memory, so none) |
| `SOOTHFAST_RUNNER_PIDS` | `4096` |
| `CARGO_BUILD_JOBS` | the CPU count |

Four default containers fit a 32-thread, 60 GB machine. `/tmp` and the runner's
diagnostics are tmpfs and count against the memory limit; the job's work
directory and home are anonymous volumes on disk, removed with the container.

## Heartbeat and systemd

`heartbeat.sh` checks the runners API for online runners of this host (names
starting `sf-<hostname>-`), then writes the repository Actions variable
`SOOTHFAST_RUNNERS`:

```json
{"t":1760000000,"labels":[["self-hosted","soothfast"],["self-hosted","soothfast-trusted"]]}
```

Only pools that are online are listed. Consumers treat it as valid for 180
seconds, so run it every 60. `heartbeat.sh stop` writes `t` as `0`.

`systemd/` holds example user units: `soothfast-runner@.service` (instance
`<slot>-<pool>`, for example `soothfast-runner@1-pr`), the heartbeat service
and timer, and a stop unit whose `ExecStop` writes the `stop` heartbeat on
shutdown. Replace `/path/to/soothfast` with the checkout path and create
`~/.config/soothfast-runner.env` holding the variables above (at least
`SOOTHFAST_RUNNER_TOKEN_FILE` and `SOOTHFAST_RUNNER_IMAGE`).

## Security model

- A job runs in a rootless container: `--rm --read-only`, all capabilities
  dropped, `no-new-privileges`, no host mounts, CPU, memory and pid limits.
  Writable paths are tmpfs or per-container volumes. The only mount is the cache volume, read-only for
  `pr` and read-write for `trusted`, so a pull request cannot poison the cache
  that default-branch runs trust.
- There is no LAN access. Runner containers sit on an `--internal` Podman
  network with no route out. Their only way out is a Squid proxy attached to
  that network and the default one. The proxy refuses private, loopback,
  link-local, CGNAT and ULA destinations (after its own DNS lookup), allows
  only ports 80 and 443, and keeps no cache or access log. After editing
  `proxy/squid.conf`, run `podman rm -f soothfast-runner-proxy` so the next
  launch recreates it.
- The token lives on the host only. The launcher exchanges it for a
  single-use JIT config, and only that config enters the container. A leaked
  config registers one runner for one job.
- The job-started hook is the pool gate: `pr` refuses fork pull requests and
  unexpected events, `trusted` refuses anything but a push to the default branch.
- Not covered: the container shares the host kernel, so a kernel escape
  defeats the sandbox. Jobs can reach any public host on ports 80 and 443.
