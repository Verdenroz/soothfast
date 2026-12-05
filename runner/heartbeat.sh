#!/usr/bin/env bash
# Publish which runner label sets are online on this host, one repository variable per repository.
# Usage: heartbeat.sh [stop]   (stop writes t as 0 so consumers fall back at once)
# Inputs: the settings in README.md.
set -euo pipefail

# shellcheck source=runner/lib.sh
source "$(dirname "$0")/lib.sh"

# online RUNNERS_JSON: the loaded pool's label sets that have an online runner of this host. A
# runner matches a set when its labels are that set plus the ones GitHub adds itself.
online() {
  local sets
  sets=$(jq -cn --argjson pr "$(labels_json pr)" --argjson trusted "$(labels_json trusted)" '[$pr, $trusted]')
  jq -c --arg prefix "$NAME_PREFIX-$POOL-" --argjson sets "$sets" '
    [.runners[] | select(.status == "online" and (.name | startswith($prefix))) | [.labels[].name]] as $have
    | $sets | map(select(. as $set | any($have[]; . as $labels
        | ($set - $labels) == [] and (($labels - $set) - ["self-hosted", "Linux", "X64", "ARM64"]) == [])))' <<<"$1"
}

# heartbeat_repo MODE REPO POOL...: one repository's heartbeat; the caller treats a non-zero exit as that repository failing.
heartbeat_repo() {
  local mode=$1 repo=$2 variable runners labels reason
  shift 2
  (
    load_pool "$1" || exit 1
    : "${SOOTHFAST_RUNNER_TOKEN_FILE:?path to the token file}"
    variable=${SOOTHFAST_RUNNER_HEARTBEAT_VAR:-SOOTHFAST_RUNNERS}
    if ! [[ $variable =~ ^SOOTHFAST_RUNNERS[A-Z0-9_]*$ ]]; then
      echo "SOOTHFAST_RUNNER_HEARTBEAT_VAR must start with SOOTHFAST_RUNNERS, got $variable" >&2
      exit 1
    fi
    write() {
      local body
      body=$(jq -cn --arg name "$variable" --arg value "$1" '{name: $name, value: $value}') || return 1
      api PATCH "/actions/variables/$variable" -H 'Content-Type: application/json' -d "$body" >/dev/null 2>&1 ||
        api POST /actions/variables -H 'Content-Type: application/json' -d "$body" >/dev/null
    }
    if [ "$mode" = stop ]; then
      write '{"t":0,"labels":[]}' || exit 1
      echo "heartbeat: $repo $variable stopped"
      exit 0
    fi
    runners=$(api GET "/actions/runners?per_page=100") || exit 1
    labels=$(
      for pool in "$@"; do
        (
          load_pool "$pool"
          online "$runners"
        )
      done | jq -sc 'add | unique'
    ) || exit 1
    if [ "$labels" = '[]' ]; then
      if [ "$(cut -d. -f1 /proc/uptime)" -lt "$START_GRACE" ]; then
        echo "heartbeat: no runner of this host is online for $repo yet; the host booted less than ${START_GRACE}s ago, so nothing is published"
        exit 0
      fi
      echo "no runner of this host is online for $repo" >&2
      exit 1
    fi
    if ! reason=$(proxy_healthy 2>&1); then
      echo "heartbeat: $repo: $reason; not advertising its pools" >&2
      write '{"t":0,"labels":[]}' || true
      exit 1
    fi
    write "$(jq -cn --argjson t "$(date +%s)" --argjson labels "$labels" '{t: $t, labels: $labels}')" || exit 1
    echo "heartbeat: $repo $variable $labels"
  )
}

START_GRACE=${SOOTHFAST_RUNNER_HEARTBEAT_START_GRACE:-300}
[[ $START_GRACE =~ ^[0-9]{1,9}$ ]] || { echo "SOOTHFAST_RUNNER_HEARTBEAT_START_GRACE must be seconds, got $START_GRACE" >&2; exit 1; }

mode=publish
if [ "${1:-}" = stop ]; then
  mode=stop
fi

check_labels

failed=()
declare -A pools_of
for pool in $(pool_names); do
  repo=$( (load_pool "$pool"; echo "$REPO") )
  if [ -n "$repo" ]; then
    pools_of[$repo]+=" $pool"
  elif [ "$pool" != default ] || [ -f "$(config_dir)/pools/default.env" ]; then
    echo "pool $pool: SOOTHFAST_RUNNER_REPO is not set" >&2
    failed+=("pool $pool")
  fi
done

if [ ${#pools_of[@]} -eq 0 ] && [ ${#failed[@]} -eq 0 ]; then
  echo "SOOTHFAST_RUNNER_REPO is not set for any pool" >&2
  exit 1
fi

for repo in $(printf '%s\n' "${!pools_of[@]}" | sort); do
  # shellcheck disable=SC2086
  if ! heartbeat_repo "$mode" "$repo" ${pools_of[$repo]}; then
    failed+=("$repo")
  fi
done

if [ ${#failed[@]} -gt 0 ]; then
  echo "heartbeat failed for: ${failed[*]}" >&2
  exit 1
fi
