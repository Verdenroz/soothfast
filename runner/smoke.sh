#!/usr/bin/env bash
# Check an image against the sandbox contract, with the flags launch.sh uses.
# Usage: smoke.sh <image> [pr|trusted]   (both pools when the mode is omitted)
set -euo pipefail

# shellcheck source=runner/lib.sh
source "$(dirname "$0")/lib.sh"
# shellcheck source=runner/versions.env
source "$RUNNER_DIR/versions.env"

[ $# -ge 1 ] || { echo "usage: $0 <image> [pr|trusted]" >&2; exit 2; }
IMAGE=$1
modes=("${2:-pr}")
[ $# -eq 1 ] && modes=(pr trusted)

failed=0
check() {
  local name=$1
  shift
  if "$@" >/dev/null 2>&1; then
    echo "ok   $name"
  else
    echo "FAIL $name"
    failed=1
  fi
}

# shellcheck disable=SC2329
box() {
  local mode=$1 script=$2
  local flags
  mapfile -t flags < <(sandbox_args "$mode")
  podman run "${flags[@]}" --entrypoint bash "$IMAGE" -c "$script"
}

PROXY=$PROXY-smoke
PROXY_URL=http://$PROXY:3128
PROXY_CONF=$RUNNER_DIR/proxy/squid.conf

ensure_proxy
gateway=$(podman network inspect "$NETWORK" --format '{{(index .Subnets 0).Gateway}}')
lan=$(ip -4 route show default | awk '{print $3; exit}')
created_cache=
podman volume exists "$CACHE_VOLUME" || { podman volume create "$CACHE_VOLUME" >/dev/null; created_cache=1; }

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
  check "work and home are disk-backed and owned by the runner user" box "$mode" \
    "for d in /opt/runner/_work /home/runner; do [ \"\$(stat -f -c %T \$d)\" != tmpfs ] && [ \"\$(stat -c %U \$d)\" = runner ] && touch \$d/.smoke && rm \$d/.smoke || exit 1; done"
  check "tmp is tmpfs" box "$mode" "[ \"\$(stat -f -c %T /tmp)\" = tmpfs ]"
  check "cache path is exported" box "$mode" "[ \"\$SOOTHFAST_LOCAL_CACHE\" = /cache ]"
  check "cpu limit is $CPUS" box "$mode" "[ \"\$(cut -d' ' -f1 /sys/fs/cgroup/cpu.max)\" = $((CPUS * 100000)) ]"
  check "memory limit is $MEMORY" box "$mode" "[ \"\$(cat /sys/fs/cgroup/memory.max)\" = $(numfmt --from=iec "${MEMORY^^}") ]"
  check "pids limit is $PIDS" box "$mode" "[ \"\$(cat /sys/fs/cgroup/pids.max)\" = $PIDS ]"
  check "github.com reachable through the proxy" box "$mode" "curl -fsSI -o /dev/null https://github.com"
  check "index.crates.io reachable through the proxy" box "$mode" "curl -fsSI -o /dev/null https://index.crates.io/config.json"
  check "direct egress fails" box "$mode" "! curl -sS --noproxy '*' -m 5 -o /dev/null https://github.com"
  check "network gateway unreachable directly" box "$mode" "! curl -sS --noproxy '*' -m 5 -o /dev/null http://$gateway"
  check "network gateway refused by the proxy" box "$mode" "[ \"\$(curl -s -o /dev/null -w '%{http_code}' -m 10 http://$gateway)\" = 403 ]"
  if [ -n "$lan" ]; then
    check "LAN address unreachable directly" box "$mode" "! curl -sS --noproxy '*' -m 5 -o /dev/null http://$lan"
    check "LAN address refused by the proxy" box "$mode" "[ \"\$(curl -s -o /dev/null -w '%{http_code}' -m 10 http://$lan)\" = 403 ]"
  fi
  check "loopback-resolving name refused by the proxy" box "$mode" "[ \"\$(curl -s -o /dev/null -w '%{http_code}' -m 10 http://localtest.me)\" = 403 ]"
done

check "no anonymous volumes left behind" test -z "$(podman volume ls -q --filter dangling=true | grep -E '^[0-9a-f]{64}$' || true)"
podman rm -f "$PROXY" >/dev/null
[ -z "$created_cache" ] || podman volume rm "$CACHE_VOLUME" >/dev/null
exit "$failed"
