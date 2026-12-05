#!/usr/bin/env bash
# Check an image against the sandbox contract, with the flags launch.sh uses.
# Usage: smoke.sh <image> [pr|trusted] [pool]   (both modes when omitted; pool defaults to default)
# shellcheck disable=SC2016,SC2030,SC2031,SC2317,SC2329
set -euo pipefail

# shellcheck source=runner/lib.sh
source "$(dirname "$0")/lib.sh"
# shellcheck source=runner/versions.env
source "$RUNNER_DIR/versions.env"
# shellcheck source=action/guard.sh
source "$RUNNER_DIR/../action/guard.sh"
guard_limit=${SMOKE_CASE_TIMEOUT:-300}

[ $# -ge 1 ] || { echo "usage: $0 <image> [pr|trusted]" >&2; exit 2; }
IMAGE=$1
modes=(pr trusted)
[ $# -ge 2 ] && modes=("$2")
pool=${3:-default}

failed=0
box_label=${SOOTHFAST_SMOKE_PREFIX:-soothfast-smoke}.box
reap_boxes() {
  podman ps -aq --filter "label=$box_label" | xargs -r podman rm -f --time 0 >/dev/null 2>&1 || true
}
check() {
  local name=$1 rc=0
  shift
  guard_run "$name" "$@" || rc=$?
  if [ "$rc" = 0 ]; then
    echo "ok   $name"
  else
    echo "FAIL $name$([ "$rc" != 124 ] || echo " (hung, killed after ${guard_limit}s)")"
    reap_boxes
    failed=1
  fi
}

# shellcheck disable=SC2329,SC2317,SC2030,SC2031
box() {
  local mode=$1 script=$2
  local flags flag_lines
  flag_lines=$(
    load_pool "${box_pool:-$pool}"
    smoke_names
    PR_CACHE_ACTIVE=${cache_active:-}
    VOLUME_PREFIX=${cache_active:+$smoke_prefix-job}
    PR_CACHE_OVERLAY=${cache_active:+$smoke_prefix-job-overlay}
    sandbox_args "$mode" "${slot:-}"
  )
  mapfile -t flags <<<"$flag_lines"
  podman run --label "$box_label" "${flags[@]}" --entrypoint bash "$IMAGE" -c "$script"
}

# Test-only names, so the smoke test can run next to live runners and never touches their network, proxy or cache.
smoke_prefix=${SOOTHFAST_SMOKE_PREFIX:-soothfast-smoke}
smoke_network=$smoke_prefix-net
smoke_proxy=$smoke_prefix-proxy
smoke_cache=$smoke_prefix-cache
shipped_conf=$RUNNER_DIR/proxy/squid.conf
smoke_names() {
  NETWORK=$smoke_network
  PROXY=$smoke_proxy
  PROXY_URL=http://$PROXY:3128
  PROXY_CONF=$shipped_conf
  PROXY_LOG=0
  CACHE_VOLUME=$smoke_cache
}

fake_jit=$(printf '{".runner":"e30=",".credentials":"e30=",".credentials_rsaparams":"e30="}' | base64 -w0)

load_pool "$pool"
smoke_names

volumes_before=$(podman volume ls -q | sort)
created_net=
podman network exists "$NETWORK" || created_net=1
ensure_proxy
gateway=$(podman network inspect "$NETWORK" --format '{{(index .Subnets 0).Gateway}}')
lan=$(ip -4 route show default | awk '{print $3; exit}')
created_cache=
podman volume exists "$CACHE_VOLUME" || { podman volume create "$CACHE_VOLUME" >/dev/null; created_cache=1; }

limits() {
  local mode=$1 cpus memory pids cpus_set
  read -r cpus memory pids cpus_set < <(
    load_pool "${box_pool:-$pool}"
    echo "$CPUS $MEMORY $PIDS $(cpuset "${slot:-}")"
  )
  check "cpu limit is $cpus" box "$mode" "[ \"\$(cut -d' ' -f1 /sys/fs/cgroup/cpu.max)\" = $((cpus * 100000)) ]"
  check "memory limit is $memory" box "$mode" "[ \"\$(cat /sys/fs/cgroup/memory.max)\" = $(numfmt --from=iec "${memory^^}") ]"
  check "pids limit is $pids" box "$mode" "[ \"\$(cat /sys/fs/cgroup/pids.max)\" = $pids ]"
  if [ -n "$cpus_set" ]; then
    check "cpuset is $cpus_set" box "$mode" "[ \"\$(cat /sys/fs/cgroup/cpuset.cpus.effective)\" = $cpus_set ]"
  fi
}

for mode in "${modes[@]}"; do
  echo "== $mode"
  check "glibc is $GLIBC" box "$mode" "[ \"\$(ldd --version | awk 'NR==1 {print \$NF}')\" = $GLIBC ]"
  check "libc digest matches" box "$mode" "[ \"\$(sha256sum /lib/x86_64-linux-gnu/libc.so.6 | cut -d' ' -f1)\" = $LIBC_SHA256 ]"
  check "valgrind is $VALGRIND" box "$mode" "[ \"\$(valgrind --version)\" = $VALGRIND ]"
  check "callgrind runs" box "$mode" "valgrind --tool=callgrind --callgrind-out-file=/tmp/cg.out /bin/true"
  check "perf_event_open is denied" box "$mode" \
    "python3 -c 'import ctypes,sys; sys.exit(0 if ctypes.CDLL(None, use_errno=True).syscall(298, 0, 0, -1, -1, 0) == -1 else 1)'"
  check "root filesystem is read-only" box "$mode" "! touch /rootfs-probe"
  if [ "$mode" = trusted ]; then
    check "cache is writable" box "$mode" "touch /cache/.smoke && rm /cache/.smoke"
  else
    check "cache is read-only" box "$mode" "! touch /cache/.smoke"
  fi
  check "runner directory and home are disk-backed and writable by the runner user" box "$mode" \
    "for d in /opt/runner /home/runner; do [ \"\$(stat -f -c %T \$d)\" != tmpfs ] && [ \"\$(stat -c %U \$d)\" = runner ] && touch \$d/.smoke && rm \$d/.smoke || exit 1; done"
  check "entrypoint and hook cannot be rewritten by the runner user" box "$mode" \
    "for p in /usr/local/libexec/soothfast-runner /usr/local/libexec/soothfast-runner/entrypoint.sh /usr/local/libexec/soothfast-runner/job-started.sh; do [ ! -w \$p ] || exit 1; done"
  check "the listener starts under the sandbox and does not hit a read-only filesystem" box "$mode" \
    "out=\$(JITCONFIG=$fake_jit DEFAULT_BRANCH=master timeout 60 /usr/local/libexec/soothfast-runner/entrypoint.sh 2>&1 || true); [ -n \"\$out\" ] && ! grep -qi 'read-only file system' <<<\"\$out\""
  check "tmp is tmpfs" box "$mode" "[ \"\$(stat -f -c %T /tmp)\" = tmpfs ]"
  check "cache path is exported" box "$mode" "[ \"\$SOOTHFAST_LOCAL_CACHE\" = /cache ]"
  limits "$mode"
  check "github.com reachable through the proxy" box "$mode" "curl -fsSI -o /dev/null https://github.com"
  check "index.crates.io reachable through the proxy" box "$mode" "curl -fsSI -o /dev/null https://index.crates.io/config.json"
  check "direct egress fails" box "$mode" "! curl -sS --noproxy '*' -m 5 -o /dev/null https://github.com"
  check "network gateway unreachable directly" box "$mode" "! curl -sS --noproxy '*' -m 5 -o /dev/null http://$gateway"
  check "network gateway refused by the proxy" box "$mode" "[ \"\$(curl -s -o /dev/null -w '%{http_code}' -m 10 http://$gateway)\" = 403 ]"
  if [ -n "$lan" ]; then
    check "LAN address unreachable directly" box "$mode" "! curl -sS --noproxy '*' -m 5 -o /dev/null http://$lan"
    check "LAN address refused by the proxy" box "$mode" "[ \"\$(curl -s -o /dev/null -w '%{http_code}' -m 10 http://$lan)\" = 403 ]"
  fi
  check "a listener on 127.0.0.1 is reachable with the proxy variables set" box "$mode" \
    "python3 -m http.server 8765 --bind 127.0.0.1 >/dev/null 2>&1 & sleep 1; curl -fsS -o /dev/null http://127.0.0.1:8765/"
  check "a listener is reachable as localhost" box "$mode" \
    "python3 -m http.server 8766 --bind 127.0.0.1 >/dev/null 2>&1 & sleep 1; curl -fsS -o /dev/null http://localhost:8766/"
  check "loopback-resolving name refused by the proxy" box "$mode" "[ \"\$(curl -s -o /dev/null -w '%{http_code}' -m 10 http://localtest.me)\" = 403 ]"
done

config=$(mktemp -d)
trap 'rm -rf -- "$config"' EXIT
mkdir "$config/pools"
cat >"$config/pools/small.env" <<POOL
SOOTHFAST_RUNNER_REPO=o/small
SOOTHFAST_RUNNER_CACHE=$smoke_prefix-cache-small
SOOTHFAST_RUNNER_LABELS_PR=self-hosted,smoke-small
SOOTHFAST_RUNNER_LABELS_TRUSTED=self-hosted,smoke-small-trusted
SOOTHFAST_RUNNER_CPUS=2
SOOTHFAST_RUNNER_MEMORY=2g
SOOTHFAST_RUNNER_PIDS=512
SOOTHFAST_RUNNER_CPUSET_smoke=0-1
SOOTHFAST_RUNNER_NO_PROXY=github.com,$gateway,${lan:-192.0.2.1}
POOL
cat >"$config/pools/twin.env" <<'POOL'
SOOTHFAST_RUNNER_REPO=o/twin
SOOTHFAST_RUNNER_LABELS_PR=self-hosted,smoke-small
SOOTHFAST_RUNNER_LABELS_TRUSTED=self-hosted,smoke-small-trusted
POOL
mkdir -p "$config/clash/pools" "$config/shared/pools"
printf 'SOOTHFAST_RUNNER_REPO=o/x\nSOOTHFAST_RUNNER_CACHE=%s-cache-shared\n' "$smoke_prefix" >"$config/shared/pools/x.env"
printf 'SOOTHFAST_RUNNER_REPO=o/y\nSOOTHFAST_RUNNER_CACHE=%s-cache-shared\n' "$smoke_prefix" >"$config/shared/pools/y.env"
cat >"$config/clash/pools/clash.env" <<'POOL'
SOOTHFAST_RUNNER_LABELS_PR=self-hosted,soothfast
SOOTHFAST_RUNNER_LABELS_TRUSTED=self-hosted,clash-trusted
POOL

# shellcheck disable=SC2329,SC2317
reclaims_leftovers() {
  local slot_name=$smoke_prefix-small-pr-7 gone
  podman volume create --label soothfast-runner=1 --label "soothfast-runner.container=$slot_name" "$slot_name-runner" >/dev/null
  podman volume create --label soothfast-runner=1 --label "soothfast-runner.container=$smoke_prefix-other-pr-7" "$smoke_prefix-other-pr-7-runner" >/dev/null
  podman volume create --label soothfast-runner=1 --label "soothfast-runner.container=$slot_name" "$slot_name-overlay" >/dev/null
  podman volume create "$slot_name-unlabelled" >/dev/null
  launch_dry "$config" 7 pr small >/dev/null
  gone=$(podman volume exists "$slot_name-runner" || echo gone)
  [ "$gone" = gone ] &&
    ! podman volume exists "$slot_name-overlay" &&
    podman volume exists "$smoke_prefix-other-pr-7-runner" &&
    podman volume exists "$slot_name-unlabelled" &&
    ! podman volume exists "$slot_name-home"
  local status=$?
  podman volume rm "$smoke_prefix-other-pr-7-runner" "$slot_name-unlabelled" >/dev/null
  return "$status"
}

launch_env=(SOOTHFAST_RUNNER_DRY_RUN=1)
launch_dry() {
  local dir=$1
  shift
  env -i HOME="$HOME" PATH="$PATH" XDG_RUNTIME_DIR="${XDG_RUNTIME_DIR:-/run/user/$UID}" XDG_STATE_HOME="$config/state" \
    SOOTHFAST_RUNNER_CONFIG_DIR="$dir" SOOTHFAST_RUNNER_IMAGE="$IMAGE" \
    SOOTHFAST_RUNNER_NAME_PREFIX="$smoke_prefix" SOOTHFAST_RUNNER_NETWORK="$smoke_network" SOOTHFAST_RUNNER_PROXY="$smoke_proxy" \
    SOOTHFAST_RUNNER_PROXY_CONF="$shipped_conf" \
    "${launch_env[@]}" "$RUNNER_DIR/launch.sh" "$@" 2>&1
}

mkdir "$config/bin"
cat >"$config/bin/curl" <<'STUB'
#!/usr/bin/env bash
case "$*" in
  *generate-jitconfig*) echo '{"message":"Validation Failed"}'; exit 22 ;;
  *) echo '{"default_branch":"main"}' ;;
esac
STUB
chmod +x "$config/bin/curl"
echo token-smoke >"$config/token"

launch_stubbed() {
  launch_env=(PATH="$config/bin:$PATH" SOOTHFAST_RUNNER_TOKEN_FILE="$config/token")
  launch_dry "$@"
}

(
  export SOOTHFAST_RUNNER_CONFIG_DIR=$config
  echo "== second pool"
  check "dry run registers the pool's labels" test "$(launch_dry "$config" 1 pr small | grep -c 'small-pr-1 .* labels \["self-hosted","smoke-small"\]')" = 1
  check "dry run registers the pool's trusted labels" test "$(launch_dry "$config" 1 trusted small | grep -c 'small-trusted-1 .* labels \["self-hosted","smoke-small-trusted"\]')" = 1
  check "dry run registers a pool to its own repository" test "$(launch_dry "$config" 1 pr small | grep -c 'small-pr-1 in o/small, ')" = 1
  check "a pool of another repository may reuse the labels" test "$(launch_dry "$config" 1 pr twin | grep -c 'twin-pr-1 in o/twin, group 1, labels \["self-hosted","smoke-small"\]')" = 1
  check "a failed registration reports the API's message" test "$(launch_stubbed "$config" 1 pr small | grep -c 'GitHub API error for o/small: Validation Failed')" = 1
  check "the cache volume defaults to one per repository" test "$(launch_dry "$config" 1 pr twin | grep -c 'cache soothfast-cache-o-twin$')" = 1
  check "pools of different repositories sharing a cache volume are refused" test "$(launch_dry "$config/shared" 1 pr x | grep -c 'use the cache volume')" = 1
  check "a launch reclaims only its own slot's leftover volumes" reclaims_leftovers
  check "two pools sharing labels are refused" test "$(launch_dry "$config/clash" 1 pr clash | grep -c 'share the labels')" = 1
  box_pool=small
  for mode in "${modes[@]}"; do
    echo "== small $mode"
    limits "$mode"
    check "bypassed outside host has no direct route" box "$mode" "[ \"\$(curl -s -o /dev/null -w '%{http_code}' -m 5 https://github.com)\" = 000 ]"
    check "bypassed gateway has no direct route" box "$mode" "[ \"\$(curl -s -o /dev/null -w '%{http_code}' -m 5 http://$gateway)\" = 000 ]"
    check "bypassed LAN address has no direct route" box "$mode" "[ \"\$(curl -s -o /dev/null -w '%{http_code}' -m 5 http://${lan:-192.0.2.1})\" = 000 ]"
  done
  if grep -qw cpuset "/sys/fs/cgroup/user.slice/user-$UID.slice/user@$UID.service/cgroup.controllers" 2>/dev/null; then
    slot=smoke
    limits "${modes[0]}"
  else
    echo "skip cpuset: controller not delegated"
  fi
  exit "$failed"
) || failed=1

mkdir -p "$config/prc"
prc_job=$smoke_prefix-job
prc_store=$smoke_prefix-prcache
cat >"$config/prc/env" <<ENV
SOOTHFAST_RUNNER_REPO=o/prc
SOOTHFAST_RUNNER_PR_CACHE=1
SOOTHFAST_RUNNER_PR_CACHE_VOLUME=$prc_store
SOOTHFAST_RUNNER_PR_CACHE_WAIT=10
SOOTHFAST_RUNNER_STATE_DIR=$config/state
SOOTHFAST_RUNNER_CACHE=$smoke_cache
SOOTHFAST_RUNNER_IMAGE=$IMAGE
ENV
cat >"$config/pools/prc.env" <<ENV
SOOTHFAST_RUNNER_REPO=o/prc
SOOTHFAST_RUNNER_LABELS_PR=self-hosted,smoke-prc
SOOTHFAST_RUNNER_LABELS_TRUSTED=self-hosted,smoke-prc-trusted
SOOTHFAST_RUNNER_PR_CACHE=1
SOOTHFAST_RUNNER_PR_CACHE_VOLUME=$prc_store
ENV

prc() {
  env -i HOME="$HOME" PATH="$PATH" XDG_RUNTIME_DIR="${XDG_RUNTIME_DIR:-/run/user/$UID}" \
    SOOTHFAST_RUNNER_CONFIG_DIR="$config/prc" "$RUNNER_DIR/prcache.sh" "$@"
}

# prc_helper OVERLAY STORE ARGS...: one helper command, run as prcache.sh runs it.
prc_helper() {
  prc helper default "$prc_job" "$prc_job-overlay" "$@"
}

# peek VOLUME SCRIPT: runs a script in a throwaway container that sees only that volume, read-only, at /v.
peek() {
  podman run --rm --network none --read-only --cap-drop=all --user 1000:1000 --entrypoint bash \
    --mount "type=volume,source=$1,destination=/v,ro" "$IMAGE" -c "$2"
}

# plant SCRIPT: runs as the job would, with the overlay mounted and the cache read-only.
plant() {
  cache_active=1 box pr "$1"
}

# shellcheck disable=SC2329,SC2317
prc_symlinks_are_not_followed() {
  local gen=1700000000000000000
  podman run --rm --network none --read-only --cap-drop=all --user 1000:1000 --entrypoint bash \
    --mount "type=volume,source=$prc_store,destination=/store" "$IMAGE" \
    -c 'mkdir -p /store/data/99/canary && echo canary >/store/data/99/canary/secret'
  podman run --rm --network none --read-only --cap-drop=all --user 1000:1000 --entrypoint bash \
    --mount "type=volume,source=$smoke_cache,destination=/cache" "$IMAGE" -c 'echo trusted >/cache/canary-trusted' 2>/dev/null || true
  plant "mkdir -p /overlay/o/prc/bench/$gen /overlay/o/prc/evil /overlay/o/prc/linked &&
    echo built >/overlay/o/prc/bench/$gen/artifact &&
    ln -s /store/data/99/canary/secret /overlay/o/prc/bench/$gen/to-store &&
    ln -s /cache/canary-trusted /overlay/o/prc/bench/$gen/to-cache &&
    ln -s $gen /overlay/o/prc/bench/current &&
    ln -s /store/data/99/canary /overlay/o/prc/evil/current &&
    rm -rf /overlay/o/prc/linked && ln -s /cache /overlay/o/prc/linked" &&
    [[ "$(prc_helper ro rw harvest o/prc 5 1000000 1000 8 | tr '\n' ' ')" =~ ^saved\ bench\ [0-9]+\ 4\ done\ $ ]] || return 1
  [ "$(peek "$prc_store" 'cat /v/data/99/canary/secret; ls /v/data/5; readlink /v/data/5/bench/to-store /v/data/5/bench/to-cache | tr "\n" " "')" = $'canary\nbench\n/store/data/99/canary/secret /cache/canary-trusted ' ]
}

# shellcheck disable=SC2329,SC2317
prc_hard_links_fail() {
  plant "! ln /cache/canary-trusted /overlay/hl && ! ln /overlay/o/prc/bench/1700000000000000000/artifact /cache/hl"
}

# shellcheck disable=SC2329,SC2317
prc_seed_after_harvest() {
  plant "rm -rf /overlay/o && touch -d '2001-02-03 04:05:06' /nonexistent 2>/dev/null; true" &&
    prc_helper rw ro seed o/prc 5 bench | grep -qx 'seeded bench' &&
    plant 'gen=$(readlink /overlay/o/prc/bench/current) && [ "$(cat /overlay/o/prc/bench/$gen/artifact)" = built ]'
}

# shellcheck disable=SC2329,SC2317
prc_oversize_is_rejected() {
  plant 'head -c 200000 /dev/zero >/overlay/o/prc/bench/$(readlink /overlay/o/prc/bench/current)/big' &&
    [ "$(prc_helper ro rw harvest o/prc 5 100000 1000 8)" = rejected ] &&
    [ "$(peek "$prc_store" 'ls /v/data/5/bench | tr "\n" " "')" = "artifact to-cache to-store " ]
}

# shellcheck disable=SC2329,SC2317
prc_hook_times_out_cleanly() {
  plant 'echo "{\"pull_request\":{\"head\":{\"repo\":{\"full_name\":\"o/prc\"}}}}" >/tmp/event.json &&
    : >/tmp/env &&
    RUNNER_POOL=pr GITHUB_EVENT_NAME=pull_request GITHUB_REPOSITORY=o/prc GITHUB_EVENT_PATH=/tmp/event.json GITHUB_RUN_ID=5 GITHUB_ENV=/tmp/env \
      SOOTHFAST_RUNNER_PR_CACHE_WAIT=2 /usr/local/libexec/soothfast-runner/job-started.sh &&
    [ ! -s /tmp/env ] && [ -e /overlay/.handoff/request.5 ] &&
    touch /overlay/.handoff/ready &&
    RUNNER_POOL=pr GITHUB_EVENT_NAME=pull_request GITHUB_REPOSITORY=o/prc GITHUB_EVENT_PATH=/tmp/event.json GITHUB_RUN_ID=5 GITHUB_ENV=/tmp/env \
      SOOTHFAST_RUNNER_PR_CACHE_WAIT=2 /usr/local/libexec/soothfast-runner/job-started.sh &&
    [ "$(cat /tmp/env)" = SOOTHFAST_LOCAL_CACHE_OVERLAY=/overlay ]'
}

# shellcheck disable=SC2329,SC2317
prc_mounts_have_nosuid_nodev() {
  plant 'grep " /overlay " /proc/self/mountinfo | grep -q nosuid && grep " /overlay " /proc/self/mountinfo | grep -q nodev' &&
    podman run --rm --network none --read-only --cap-drop=all --user 1000:1000 --entrypoint bash \
      --mount "type=volume,source=$prc_store,destination=/store,nosuid,nodev" "$IMAGE" \
      -c 'grep " /store " /proc/self/mountinfo | grep nosuid | grep -q nodev'
}

# shellcheck disable=SC2329,SC2317
prc_launch_dry_mounts_and_removes_the_overlay() {
  launch_dry "$config" 4 pr prc >/dev/null && ! podman volume ls -q | grep -q "$smoke_prefix-prc-pr-4-overlay" &&
    podman volume exists "$prc_store" && [ -z "$(podman ps -aq --filter "label=soothfast-runner.helper=$smoke_prefix-prc-pr-4")" ]
}

# shellcheck disable=SC2329,SC2317
prc_sizes_over_four_gib_are_reported_whole() {
  plant 'truncate -s 5G /overlay/o/prc/bench/$(readlink /overlay/o/prc/bench/current)/sparse' &&
    prc_helper ro rw harvest o/prc 6 10000000000 1000 8 | grep -Eq '^saved bench 53687[0-9]{5} '
}

prc_helper_is_killed_at_its_limit() {
  local start=$SECONDS
  env -i HOME="$HOME" PATH="$PATH" XDG_RUNTIME_DIR="${XDG_RUNTIME_DIR:-/run/user/$UID}" HELPER_LIMIT=3 \
    SOOTHFAST_RUNNER_CONFIG_DIR="$config/prc" "$RUNNER_DIR/prcache.sh" helper default "$prc_job" "$prc_job-overlay" ro - watch || true
  [ $((SECONDS - start)) -lt 30 ] && ! podman ps -aq --filter "label=soothfast-runner.helper=$prc_job" | grep -q .
}

prc_helper_refuses_a_missing_volume() {
  ! prc helper default "$prc_job" "$smoke_prefix-nonexistent" ro - list && ! podman volume exists "$smoke_prefix-nonexistent"
}

(
  export SOOTHFAST_RUNNER_CONFIG_DIR=$config
  echo "== pull request cache"
  check "the kernel and filesystem allow reflinks between two volumes (probe)" prc enable default "$prc_job"
  podman volume create --label soothfast-runner=1 --label "soothfast-runner.container=$prc_job" "$prc_job-overlay" >/dev/null
  check "a trusted container has no /overlay mount" box trusted '! grep -q " /overlay " /proc/self/mountinfo'
  check "a pull request container without the cache has no /overlay mount" box pr '! grep -q " /overlay " /proc/self/mountinfo'
  check "an active pull request container has a writable /overlay" plant 'touch /overlay/.smoke && rm /overlay/.smoke'
  check "no job container sees the store volume" plant '! grep -q -e " /store " -e prcache /proc/self/mountinfo && [ -z "$(ls -A /store)" ]'
  check "the overlay and the store mounts are nosuid and nodev" prc_mounts_have_nosuid_nodev
  check "harvest copies links as links and never reads or alters what they name" prc_symlinks_are_not_followed
  check "a hard link from the overlay into /cache fails, both ways" prc_hard_links_fail
  check "an oversize save is rejected and the store keeps its last content" prc_oversize_is_rejected
  check "seed then harvest round trip preserves content" prc_seed_after_harvest
  check "the hook leaves GITHUB_ENV alone on timeout and sets it after ready" prc_hook_times_out_cleanly
  check "the image's awk reports sizes over 4 GiB whole" prc_sizes_over_four_gib_are_reported_whole
  check "a helper that outlives its limit is killed, not just signalled" prc_helper_is_killed_at_its_limit
  check "a helper refuses a missing volume and does not create it" prc_helper_refuses_a_missing_volume
  check "a dry run with the cache on mounts, removes the overlay and leaves no helper behind" prc_launch_dry_mounts_and_removes_the_overlay
  exit "$failed"
) || failed=1

keep_container=$smoke_prefix-keep
keep_proxy=$smoke_prefix-logproxy
mkdir -p "$config/keep/pools"
cat >"$config/keep/env" <<ENV
SOOTHFAST_RUNNER_REPO=o/keep
SOOTHFAST_RUNNER_DIAG_DIR=$config/diag
SOOTHFAST_RUNNER_HOLD=failed
SOOTHFAST_RUNNER_STATE_DIR=$config/state
SOOTHFAST_RUNNER_IMAGE=$IMAGE
ENV

# curl_via PROXY ARGS...: curl from a container that can reach only the proxy network.
curl_via() {
  local proxy=$1
  shift
  podman run --rm --label "$box_label" --network "$smoke_network" --cap-drop=all --entrypoint curl "$IMAGE" -s -o /dev/null -m 15 -x "http://$proxy:3128" "$@"
}

proxy_log_lines_are_exact() {
  (load_pool default; smoke_names; PROXY=$keep_proxy; PROXY_LOG=1; PROXY_LOG_MAX_SIZE=1m; ensure_proxy) >/dev/null &&
    for _ in 1 2 3 4 5 6 7 8 9 10; do
      curl_via "$keep_proxy" "https://github.com/secret/path?token=abc" -H "Authorization: Bearer hunter2" && break
      sleep 1
    done
  curl_via "$keep_proxy" "http://$gateway/private/path?token=abc" -H "Authorization: Bearer hunter2" || true
  sleep 1
  local log
  log=$(podman logs "$keep_proxy" 2>&1)
  grep -Eq '^[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9:]{8}Z [0-9.]+ CONNECT github.com 443 allow ' <<<"$log" &&
    grep -Eq "^[0-9T:Z-]+ [0-9.]+ GET $gateway 80 deny " <<<"$log" &&
    ! grep -q -e hunter2 -e token -e secret -e private <<<"$log" &&
    [ "$(podman inspect --format '{{.HostConfig.LogConfig.Size}}' "$keep_proxy")" = 1MB ]
}

# code_via PROXY URL: the status the proxy answers for a request (000 when the connection fails).
code_via() {
  podman run --rm --label "$box_label" --network "$smoke_network" --cap-drop=all --entrypoint curl "$IMAGE" -gs -o /dev/null -m 15 -w '%{http_code}' -x "http://$1:3128" "$2" || true
}

proxy_decisions_match_with_the_log_on_and_off() {
  local url off on bad=0
  for url in https://github.com https://index.crates.io/config.json "http://$gateway" "http://${lan:-192.0.2.1}" http://localtest.me \
    http://169.254.169.254 http://10.0.0.1 http://172.16.0.1 "http://[::1]" "http://[fd00::1]" http://0.0.0.0 https://localhost; do
    off=$(code_via "$smoke_proxy" "$url")
    on=$(code_via "$keep_proxy" "$url")
    [ "$off" = "$on" ] || { echo "$url: $off with the log off, $on with it on" >&2; bad=1; }
  done
  return "$bad"
}

proxy_log_off_prints_nothing() {
  curl_via "$smoke_proxy" https://github.com || true
  curl_via "$smoke_proxy" "http://$gateway/" || true
  ! podman logs "$smoke_proxy" 2>&1 | grep -qE '^[0-9]{4}-'
}

# shellcheck disable=SC2329,SC2317
keep_collects_a_hostile_diag_volume_and_holds_a_failed_job() {
  local vol=$keep_container-diag
  for v in "$vol" "$keep_container-runner" "$keep_container-home"; do
    podman volume create --label soothfast-runner=1 --label "soothfast-runner.container=$keep_container" --label soothfast-runner.pool=default "$v" >/dev/null
  done
  podman run --rm --network none --cap-drop=all --user 1000:1000 --entrypoint bash --mount "type=volume,source=$vol,destination=/d" "$IMAGE" -c '
    cd /d && echo runner >Runner_1.log && echo worker >Worker_1.log && chmod 4755 Worker_1.log &&
    ln -s /etc/passwd link.log && ln -s /etc ldir && mkfifo pipe && : >./-rf && echo ok >"has space" &&
    head -c 3000000 /dev/zero | tr "\0" a >big.log' || return 1
  printf '2026-12-05 03:00:00Z: Running job: x\n2026-12-05 03:05:00Z: Job x completed with result: Failed\n' >"$config/listener"
  : >"$config/listener.done"
  env -i HOME="$HOME" PATH="$PATH" XDG_RUNTIME_DIR="${XDG_RUNTIME_DIR:-/run/user/$UID}" SOOTHFAST_RUNNER_CONFIG_DIR="$config/keep" \
    "$RUNNER_DIR/keep.sh" finish default "$keep_container" 0 0 "$config/listener" "$vol" "$keep_container-runner" "$keep_container-home" || return 1
  local entry
  entry=$(find "$config/diag" -mindepth 1 -maxdepth 1 -name "$keep_container-*")
  [ -n "$entry" ] && [ "$(stat -c %a "$config/diag")" = 700 ] && [ "$(stat -c %a "$entry")" = 700 ] &&
    [ "$(stat -c %u "$entry/Worker_1.log")" = "$UID" ] && [ "$(stat -c %a "$entry/Worker_1.log")" = 600 ] &&
    [ -f "$entry/Runner_1.log" ] && [ ! -e "$entry/link.log" ] && [ ! -e "$entry/ldir" ] && [ ! -e "$entry/pipe" ] && [ ! -e "$entry/-rf" ] && [ ! -e "$entry/has space" ] &&
    [ "$(stat -c %s "$entry/big.log")" -le 16777216 ] &&
    grep -q 'completed with result: Failed' "$entry/listener.log" &&
    ! podman volume exists "$vol" &&
    [ "$(podman volume ls -q --filter label=soothfast-runner.container="$keep_container" | grep -c '^soothfast-held-')" = 2 ]
}

(
  export SOOTHFAST_RUNNER_CONFIG_DIR=$config
  echo "== logs and kept diagnostics"
  check "the proxy log has one exact line per request and no path, query or header" proxy_log_lines_are_exact
  check "a proxy with the log off prints no access lines" proxy_log_off_prints_nothing
  check "the proxy answers every destination the same with the log off and on" proxy_decisions_match_with_the_log_on_and_off
  check "a hostile diagnostics volume is copied safely and a failed job's volumes are held" keep_collects_a_hostile_diag_volume_and_holds_a_failed_job
  exit "$failed"
) || failed=1

podman rm -f "$keep_proxy" >/dev/null 2>&1 || true
podman volume ls -q --filter "label=soothfast-runner.container=$keep_container" | xargs -r podman volume rm >/dev/null 2>&1 || true
podman volume rm "$prc_job-overlay" "$prc_job-home" "$prc_job-runner" "$prc_store" "$smoke_prefix-cache-prc" >/dev/null 2>&1 || true

for volume in "$smoke_prefix-cache-small" soothfast-cache-o-twin soothfast-cache-o-prc; do
  podman volume rm "$volume" >/dev/null 2>&1 || true
done
podman rm -f "$PROXY" >/dev/null
[ -z "$created_cache" ] || podman volume rm "$CACHE_VOLUME" >/dev/null
[ -z "$created_net" ] || podman network rm "$NETWORK" >/dev/null
check "no volumes left behind" test "$(podman volume ls -q | sort)" = "$volumes_before"
guard_finish || failed=1
exit "$failed"
