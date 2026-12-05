#!/usr/bin/env bash
# Run one ephemeral runner container for a single job, then return.
# Usage: launch.sh <slot> <pr|trusted>
# Inputs: the settings in README.md; SOOTHFAST_RUNNER_DRY_RUN skips the GitHub API
# and runs `true` in the container.
set -euo pipefail

# shellcheck source=runner/lib.sh
source "$(dirname "$0")/lib.sh"

[ $# -eq 2 ] || { echo "usage: $0 <slot> <pr|trusted>" >&2; exit 2; }
slot=$1
mode=$2

case $mode in
  pr | trusted) labels=$(labels_json "$mode") ;;
  *) echo "pool must be pr or trusted, got $mode" >&2; exit 2 ;;
esac

ensure_proxy
podman volume exists "$CACHE_VOLUME" || podman volume create "$CACHE_VOLUME" >/dev/null

IMAGE=${SOOTHFAST_RUNNER_IMAGE:-soothfast-runner:latest}
name=$NAME_PREFIX-$slot-$mode
command=()
if [ -n "${SOOTHFAST_RUNNER_DRY_RUN:-}" ]; then
  jitconfig=dry-run
  echo "dry run: would register $name in group $GROUP_ID with labels $labels" >&2
  default_branch=${DEFAULT_BRANCH:-master}
  command=(--entrypoint true)
else
  : "${SOOTHFAST_RUNNER_TOKEN_FILE:?path to the token file}"
  default_branch=$(api GET "" | jq -r .default_branch)
  jitconfig=$(
    jq -n --arg name "$name-$(od -An -N3 -tx1 /dev/urandom | tr -d ' \n')" --argjson labels "$labels" --argjson group "$GROUP_ID" \
      '{name: $name, runner_group_id: $group, labels: $labels, work_folder: "_work"}' |
      api POST /actions/runners/generate-jitconfig -H 'Content-Type: application/json' -d @- |
      jq -r .encoded_jit_config
  )
fi

export JITCONFIG=$jitconfig
mapfile -t flags < <(sandbox_args "$mode")
exec podman run --name "$name" "${flags[@]}" \
  -e JITCONFIG -e "DEFAULT_BRANCH=$default_branch" \
  "${command[@]}" "$IMAGE"
