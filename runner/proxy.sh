#!/usr/bin/env bash
# The shared egress proxy as a service of its own, so that no runner unit's lifetime decides it.
# Usage: proxy.sh up | wait | down [POOL]
#   up    creates the network and the proxy and stays in the foreground while it runs (the unit's ExecStart)
#   wait  returns once the proxy answers (the unit's ExecStartPost), or fails after SOOTHFAST_RUNNER_PROXY_START_WAIT seconds
#   down  stops and removes it (the unit's ExecStop)
set -euo pipefail

# shellcheck source=runner/lib.sh
source "$(dirname "$0")/lib.sh"

command=${1:-}
load_pool "${2:-default}"

case $command in
  up)
    proxy_args=()
    proxy_run_args
    (
      flock 9
      podman network exists "$NETWORK" || podman network create --internal "$NETWORK" >/dev/null
    ) 9>"$(proxy_lock_file)"
    # the client's own stdout would repeat the access log into the unit journal; podman logs has it
    exec podman run --replace "${proxy_args[@]}" >/dev/null 9>&-
    ;;
  wait) proxy_wait "$PROXY_START_WAIT" ;;
  down) podman rm -f --time 10 "$PROXY" >/dev/null 2>&1 || true ;;
  *)
    echo "usage: $0 up|wait|down [POOL]" >&2
    exit 2
    ;;
esac
