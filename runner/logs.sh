#!/usr/bin/env bash
# Prints where to look when a runner misbehaves, for one pool or every pool: the unit journal,
# the proxy log, the kept diagnostics and the held job volumes. Changes nothing.
# Usage: logs.sh [POOL]
set -euo pipefail

# shellcheck source=runner/lib.sh
source "$(dirname "$0")/lib.sh"

for pool in ${1:-$(pool_names)}; do
  (
    load_pool "$pool"
    printf '== pool %s\n' "$pool"
    printf 'unit journal:  journalctl --user -u %s -f   (add --since today, or -n 200)\n' "'soothfast-runner@$pool-*'"
    if [ "$PROXY_LOG" = 1 ]; then
      printf 'proxy log:     on, podman logs -f %s   (kept to %s)\n' "$PROXY" "$PROXY_LOG_MAX_SIZE"
    else
      printf 'proxy log:     off (SOOTHFAST_RUNNER_PROXY_LOG=1 turns it on)\n'
    fi
    if [ -n "$DIAG_DIR" ]; then
      printf 'diagnostics:   %s (newest first)\n' "$DIAG_DIR"
      find "$DIAG_DIR" -mindepth 1 -maxdepth 1 -type d ! -name '.partial-*' -printf '%T@ %f\n' 2>/dev/null | sort -rn | head -n 5 | cut -d' ' -f2- | sed 's/^/  /'
    else
      printf 'diagnostics:   not kept (SOOTHFAST_RUNNER_DIAG_DIR sets a directory)\n'
    fi
    held=$(podman volume ls -q --filter label=soothfast-runner=1 --filter "label=soothfast-runner.pool=$pool" | grep -E '^soothfast-held-.*-runner$' || true)
    if [ -n "$held" ]; then
      printf 'held volumes:  (%s, newest last)\n' "$HOLD"
      while read -r volume; do echo "  $volume"; done <<<"$held"
      printf 'inspect one:   podman run --rm -it --network none --read-only --cap-drop=all --security-opt no-new-privileges --user 1000:1000 --mount type=volume,source=%s,destination=/v,ro,nosuid,nodev,noexec --entrypoint bash %s\n' \
        "$(tail -n 1 <<<"$held")" "${SOOTHFAST_RUNNER_IMAGE:-soothfast-runner:latest}"
    else
      printf 'held volumes:  none (SOOTHFAST_RUNNER_HOLD=failed keeps a failed job'"'"'s volumes)\n'
    fi
  )
done
