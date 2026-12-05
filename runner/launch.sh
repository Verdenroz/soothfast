#!/usr/bin/env bash
# Run one ephemeral runner container for a single job, then return.
# Usage: launch.sh <slot> <pr|trusted> [pool]   (pool defaults to default)
# Inputs: the settings in README.md; SOOTHFAST_RUNNER_DRY_RUN skips the GitHub API
# and runs `true` in the container.
set -euo pipefail

# shellcheck source=runner/lib.sh
source "$(dirname "$0")/lib.sh"

if [ $# -lt 2 ] || [ $# -gt 3 ]; then
  echo "usage: $0 <slot> <pr|trusted> [pool]" >&2
  exit 2
fi
slot=$1
mode=$2
pool=${3:-default}
[[ $slot =~ ^[0-9A-Za-z_]+$ ]] || { echo "slot must be letters, digits or underscores, got $slot" >&2; exit 2; }

case $mode in
  pr | trusted) ;;
  *) echo "mode must be pr or trusted, got $mode" >&2; exit 2 ;;
esac

load_pool "$pool"
check_labels
check_caches
check_stores
check_keep
labels=$(labels_json "$mode")
name=$NAME_PREFIX-$pool-$mode-$slot
VOLUME_PREFIX=$name

keep_active=
if [ -n "$DIAG_DIR" ] || [ "$HOLD" != never ]; then
  keep_active=1
  "$RUNNER_DIR/keep.sh" clean "$pool" || true
fi

rc=0
if [ "$mode" = pr ] && [ "$PR_CACHE" = 1 ]; then
  nonce=$(od -An -N8 -tx1 /dev/urandom | tr -d ' \n')
  rm -f "$STATE_DIR/prcache-run/$name"-????????????????.json
  "$RUNNER_DIR/prcache.sh" enable "$pool" "$name" || rc=$?
  case $rc in
    0) PR_CACHE_ACTIVE=1 PR_CACHE_OVERLAY=$name-overlay-$nonce ;;
    1) ;;
    *) exit 1 ;;
  esac
fi

flag_lines=$(sandbox_args "$mode" "$slot") || exit 1
mapfile -t flags <<<"$flag_lines"
ensure_proxy
podman volume exists "$CACHE_VOLUME" || podman volume create --label soothfast-runner.cache=1 "$CACHE_VOLUME" >/dev/null 2>&1 || podman volume exists "$CACHE_VOLUME"

# A crash or kill -9 skips --rm, so reclaim what an earlier run of this slot left; only volumes
# labelled for this container name are touched.
if podman container exists "$name"; then
  [ "$(podman inspect --format '{{.State.Running}}' "$name")" != true ] || { echo "container $name is already running" >&2; exit 1; }
  podman rm "$name" >/dev/null
fi
podman ps -aq --filter "label=soothfast-runner.helper=$name" | xargs -r podman rm -f --time 0 >/dev/null
podman volume ls -q --filter label=soothfast-runner=1 --filter "label=soothfast-runner.container=$name" |
  { grep -v '^soothfast-held-' || true; } | xargs -r podman volume rm >/dev/null

fail_api() {
  echo "GitHub API error for $REPO: $(jq -r '.message // empty' <<<"$1" 2>/dev/null || true)" >&2
  exit 1
}

IMAGE=${SOOTHFAST_RUNNER_IMAGE:-soothfast-runner:latest}
command=()
runner_id=
if [ -n "${SOOTHFAST_RUNNER_DRY_RUN:-}" ]; then
  jitconfig=dry-run
  echo "dry run: would register $name in ${REPO:-<no repository set>}, group $GROUP_ID, labels $labels, cache $CACHE_VOLUME" >&2
  default_branch=${DEFAULT_BRANCH:-master}
  command=(--entrypoint true)
else
  : "${SOOTHFAST_RUNNER_REPO:?owner/repo the runners register to}"
  : "${SOOTHFAST_RUNNER_TOKEN_FILE:?path to the token file}"
  [ "$TIDY" != 1 ] || timeout -k 2 "$API_TIMEOUT" "$RUNNER_DIR/tidy.sh" "$pool" "$mode" "$slot" || true
  repository=$(api GET "") || fail_api "$repository"
  default_branch=$(jq -r .default_branch <<<"$repository")
  registration=$(
    jq -n --arg name "$name-$(od -An -N3 -tx1 /dev/urandom | tr -d ' \n')" --argjson labels "$labels" --argjson group "$GROUP_ID" \
      '{name: $name, runner_group_id: $group, labels: $labels, work_folder: "_work"}' |
      api POST /actions/runners/generate-jitconfig -H 'Content-Type: application/json' -d @-
  ) || fail_api "$registration"
  jitconfig=$(jq -r .encoded_jit_config <<<"$registration")
  runner_id=$(jq -r '.runner.id // empty' <<<"$registration")
fi

volumes=("$name-runner" "$name-home")
[ -z "$PR_CACHE_ACTIVE" ] || volumes+=("$PR_CACHE_OVERLAY")
[ -z "$DIAG_DIR" ] || volumes+=("$name-diag")
for volume in "${volumes[@]}"; do
  podman volume create --label soothfast-runner=1 --label "soothfast-runner.container=$name" --label "soothfast-runner.pool=$pool" "$volume" >/dev/null
done

export JITCONFIG=$jitconfig
stopped=
trap 'stopped=1; podman stop --time 10 "$name" >/dev/null 2>&1 || true' TERM INT
attach_pid=
if [ -n "$PR_CACHE_ACTIVE" ]; then
  setsid "$RUNNER_DIR/prcache.sh" attach "$pool" "$name" "$runner_id" "$nonce" 9>&- &
  attach_pid=$!
fi
# the attached output already reaches the unit journal; the default journald log driver would print it again
run_args=(--name "$name" --log-driver none "${flags[@]}" -e JITCONFIG -e "DEFAULT_BRANCH=$default_branch" "${command[@]}" "$IMAGE")
listener=
if [ -n "$keep_active" ]; then
  mkdir -p "$STATE_DIR/listener"
  listener=$STATE_DIR/listener/$name
  podman run "${run_args[@]}" > >("$RUNNER_DIR/keep.sh" capture "$listener" "$LISTENER_MAX") &
else
  podman run "${run_args[@]}" &
fi
pid=$!
status=0
while kill -0 "$pid" 2>/dev/null; do
  wait "$pid" || status=$?
done
if [ -n "$attach_pid" ]; then
  kill -- "-$attach_pid" 2>/dev/null || kill "$attach_pid" 2>/dev/null || true
  wait "$attach_pid" 2>/dev/null || true
  podman ps -aq --filter "label=soothfast-runner.helper=$name" | xargs -r podman rm -f --time 0 >/dev/null
  if [ "$status" = 0 ] && [ -z "$stopped" ]; then
    "$RUNNER_DIR/prcache.sh" harvest "$pool" "$name" "$nonce" "$runner_id" || true
  fi
fi
if [ -n "$keep_active" ]; then
  "$RUNNER_DIR/keep.sh" finish "$pool" "$name" "$status" "${stopped:-0}" "$listener" "${volumes[@]}" ||
    podman volume rm "${volumes[@]}" >/dev/null 2>&1 || true
else
  podman volume rm "${volumes[@]}" >/dev/null
fi
exit "$status"
