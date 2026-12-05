#!/usr/bin/env bash
# Read-only report of what the kit keeps on this host: free space, containers, job volumes,
# caches per repository with per-name sizes and ages, pull request caches, and images. Changes nothing.
# Usage: usage.sh
set -euo pipefail

# shellcheck source=runner/lib.sh
source "$(dirname "$0")/lib.sh"

human() {
  numfmt --to=iec --suffix=B "$1"
}

# size PATH: bytes; volumes hold files owned by mapped ids, so read them inside the user namespace.
size() {
  podman unshare du -sb "$1" 2>/dev/null | cut -f1
}

mountpoint() {
  podman volume inspect --format '{{.Mountpoint}}' "$1"
}

section() {
  printf '\n== %s\n' "$1"
}

section "Filesystem"
graph_root=$(podman info --format '{{.Store.GraphRoot}}')
df -h "$graph_root" | awk 'NR == 1 || NR == 2'

section "Containers"
for pool in $(pool_names); do
  ( load_pool "$pool"; podman ps -a --filter "name=^$NAME_PREFIX-" --format '{{.Names}}\t{{.Status}}\t{{.Image}}' )
done | sort -u
( load_pool default; podman ps -a --filter "name=^$PROXY" --format '{{.Names}}\t{{.Status}}\t{{.Image}}' )

section "Job volumes (anything not owned by a running container is a leftover or held; see logs.sh)"
podman volume ls --quiet --filter label=soothfast-runner=1 |
  while read -r volume; do
    owner=$(podman volume inspect --format '{{index .Labels "soothfast-runner.container"}}' "$volume")
    state=leftover
    if [ "$(podman container inspect --format '{{.State.Running}}' "$owner" 2>/dev/null || true)" = true ]; then
      state="in use"
    elif [[ $volume =~ ^soothfast-held-([0-9]{8}T[0-9]{6}Z)- ]]; then
      state="held since ${BASH_REMATCH[1]}"
    fi
    printf '%s\t%s\t%s\n' "$volume" "$(human "$(size "$(mountpoint "$volume")")")" "$state"
  done

section "Kept diagnostics"
for pool in $(pool_names); do
  ( load_pool "$pool"; [ -z "$DIAG_DIR" ] || printf '%s\n' "$DIAG_DIR" )
done | sort -u | while read -r dir; do
  [ -d "$dir" ] || continue
  printf '%s\t%s\t%s entries\n' "$dir" "$(human "$(du -sb "$dir" | cut -f1)")" "$(find "$dir" -mindepth 1 -maxdepth 1 -type d ! -name '.partial-*' | wc -l)"
done

section "Caches"
now=$(date +%s)
for pool in $(pool_names); do
  ( load_pool "$pool"; echo "$CACHE_VOLUME" )
done | sort -u | while read -r volume; do
  podman volume exists "$volume" || continue
  root=$(mountpoint "$volume")
  printf '%s\t%s\n' "$volume" "$(human "$(size "$root")")"
  for name in "$root"/*/*/*/; do
    [ -d "$name" ] || continue
    newest=$(find "$name" -mindepth 1 -maxdepth 1 -type d -name '[0-9]*' -printf '%f\n' | sort | tail -n 1)
    age=-
    [[ $newest =~ ^[0-9]{10,}$ ]] && age=$(((now - ${newest%?????????}) / 86400))d
    owner_repo=${name#"$root"/}
    printf '  %s\t%s\t%s\n' "${owner_repo%/}" "$(human "$(size "$name")")" "$age"
  done
done

section "Pull request caches (per pull request: size, names, days since use)"
"$RUNNER_DIR/prcache.sh" report || true

section "Images"
podman images --filter reference='*soothfast-runner*' --format '{{.Repository}}:{{.Tag}}\t{{.Size}}\t{{.CreatedSince}}'
podman images --format '{{.Repository}}:{{.Tag}}\t{{.Size}}\t{{.CreatedSince}}' | grep -i squid || true
echo "untagged layers left by rebuilds: $(podman images --filter dangling=true --quiet | wc -l) (see README to reclaim them)"
