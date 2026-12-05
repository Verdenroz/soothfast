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
`push`, `workflow_dispatch`, `schedule` or `merge_group`, and it fails closed when the payload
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
mkdir -p ~/.config/soothfast-runner
cp runner/env.example ~/.config/soothfast-runner/env   # then edit
runner/launch.sh 1 pr          # blocks until the job ends
runner/launch.sh 1 trusted
SOOTHFAST_RUNNER_DRY_RUN=1 runner/launch.sh 1 pr   # no GitHub call; runs `true`
```

`launch.sh` creates the internal network and the proxy if missing, mints a
JIT config for the repository, and runs one container. Keep a loop around it
(systemd `Restart=always`) to keep a pool populated.

## Settings

`launch.sh`, `heartbeat.sh` and `smoke.sh` read one optional env file,
`$SOOTHFAST_RUNNER_ENV` or `~/.config/soothfast-runner/env`; the example units
read the same path with `EnvironmentFile=-`. Use plain `KEY=value` lines
(no quotes, no expansion). `env.example` lists every setting. Values in the file
override the process environment.

| Variable | Default | Meaning |
|---|---|---|
| `SOOTHFAST_RUNNER_TOKEN_FILE` | none, required | File holding the token; never passed to a container |
| `SOOTHFAST_RUNNER_REPO` | `Verdenroz/soothfast` | `owner/repo` the runners register to; repository level is the only supported scope, organisation-level runners are not supported yet |
| `SOOTHFAST_RUNNER_API_URL` | `https://api.github.com` | API base, for GitHub Enterprise Server |
| `SOOTHFAST_RUNNER_GROUP_ID` | `1` | Runner group the JIT runners join |
| `SOOTHFAST_RUNNER_LABELS_PR` | `self-hosted,soothfast` | Comma-separated labels of the `pr` pool; registered and advertised by the heartbeat. Match `[runner] heavy` |
| `SOOTHFAST_RUNNER_LABELS_TRUSTED` | `self-hosted,soothfast-trusted` | Same for the `trusted` pool; match `heavy_trusted`. The two sets must differ |
| `SOOTHFAST_RUNNER_NAME_PREFIX` | `sf-<short hostname>` | Runner names are `<prefix>-<slot>-<pool>-<random>`; the heartbeat counts runners with this prefix as this host's |
| `SOOTHFAST_RUNNER_IMAGE` | `soothfast-runner:latest` | Image to run |
| `SOOTHFAST_RUNNER_CPUS` | `8` | Container CPU limit |
| `SOOTHFAST_RUNNER_MEMORY` | `13g` | Memory limit; swap equals memory, so none |
| `SOOTHFAST_RUNNER_PIDS` | `4096` | Pids limit |
| `SOOTHFAST_RUNNER_TMP_SIZE` | `4g` | `/tmp` tmpfs size (counts against memory) |
| `SOOTHFAST_RUNNER_DIAG_SIZE` | `256m` | Runner diagnostics tmpfs size (counts against memory) |
| `CARGO_BUILD_JOBS` | the CPU count | Passed to the job |
| `SOOTHFAST_RUNNER_CACHE` | `soothfast-cache` | Podman volume mounted at `/cache`, exported to the job as `SOOTHFAST_LOCAL_CACHE` |
| `SOOTHFAST_LOCAL_CACHE_KEEP` | unset | Passed to the job when set (generations the local cache keeps) |
| `SOOTHFAST_RUNNER_NETWORK` | `soothfast-runner-net` | Internal Podman network the jobs attach to |
| `SOOTHFAST_RUNNER_PROXY` | `soothfast-runner-proxy` | Proxy container name, also the proxy host jobs use |
| `SOOTHFAST_RUNNER_PROXY_IMAGE` | Squid image pinned by digest | Proxy image |
| `SOOTHFAST_RUNNER_PROXY_CONF` | `runner/proxy/squid.conf` | Squid config. The shipped file's private-range denial is what keeps jobs off the LAN, so a replacement must keep it. Its `dns_nameservers` line may need changing on networks that block public resolvers. `smoke.sh` always tests the shipped file |
| `SOOTHFAST_RUNNER_DRY_RUN` | unset | Skip the GitHub API and run `true` in the container |
| `SOOTHFAST_RUNNER_ENV` | `~/.config/soothfast-runner/env` | Env file path |

Four default containers fit a 32-thread, 60 GB machine. `/tmp` and the runner's
diagnostics are tmpfs and count against the memory limit; the job's work
directory and home are anonymous volumes on disk, removed with the container.

Deliberately fixed:

- The sandbox flags (`--read-only`, `--cap-drop=all`, `no-new-privileges`, no host
  mounts, the internal network): they are the security model, so a setting would
  only be a way to switch it off.
- The fork refusal and the trusted-pool rule in `job-started.sh`, for the same
  reason.
- The cache mounted read-only for `pr`, so a pull request cannot poison what
  default-branch runs trust.
- The cache path `/cache`, the `runner` user and the `_work` folder: the image and
  the workflow side depend on them.
- The `SOOTHFAST_RUNNERS` variable name and its format: the workflow reads them.
- The proxy port (3128) and the allowed ports (80, 443), which live in `squid.conf`.
- The x86_64 runner build and the base image, pinned for measurement
  comparability.

## Heartbeat and systemd

`heartbeat.sh` checks the runners API for online runners of this host (names
starting with `SOOTHFAST_RUNNER_NAME_PREFIX`), then writes the repository Actions variable
`SOOTHFAST_RUNNERS`:

```json
{"t":1760000000,"labels":[["self-hosted","soothfast"],["self-hosted","soothfast-trusted"]]}
```

Only pools with an online runner are listed, each as its configured label set. Consumers treat it as valid for 180
seconds, so run it every 60. `heartbeat.sh stop` writes `t` as `0`.

`systemd/` holds example user units: `soothfast-runner@.service` (instance
`<slot>-<pool>`, for example `soothfast-runner@1-pr`), the heartbeat service
and timer, and a stop unit whose `ExecStop` writes the `stop` heartbeat on
shutdown. Replace `/path/to/soothfast` with the checkout path and create the env file
(at least `SOOTHFAST_RUNNER_TOKEN_FILE` and `SOOTHFAST_RUNNER_IMAGE`).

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
