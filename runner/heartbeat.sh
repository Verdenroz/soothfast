#!/usr/bin/env bash
# Publish which runner label sets are online on this host in a repository variable.
# Usage: heartbeat.sh [stop]   (stop writes t as 0 so consumers fall back at once)
# Inputs: the settings in README.md.
set -euo pipefail

# shellcheck source=runner/lib.sh
source "$(dirname "$0")/lib.sh"
load_pool default
: "${REPO:?SOOTHFAST_RUNNER_REPO is required}"
: "${SOOTHFAST_RUNNER_TOKEN_FILE:?path to the token file}"

variable=${SOOTHFAST_RUNNER_HEARTBEAT_VAR:-SOOTHFAST_RUNNERS}
[[ $variable =~ ^SOOTHFAST_RUNNERS[A-Z0-9_]*$ ]] || { echo "SOOTHFAST_RUNNER_HEARTBEAT_VAR must start with SOOTHFAST_RUNNERS, got $variable" >&2; exit 2; }

write() {
  local body
  body=$(jq -cn --arg name "$variable" --arg value "$1" '{name: $name, value: $value}')
  api PATCH "/actions/variables/$variable" -H 'Content-Type: application/json' -d "$body" >/dev/null ||
    api POST /actions/variables -H 'Content-Type: application/json' -d "$body" >/dev/null
}

if [ "${1:-}" = stop ]; then
  write '{"t":0,"labels":[]}'
  exit 0
fi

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

check_labels
runners=$(api GET "/actions/runners?per_page=100")
labels=$(
  for pool in $(pool_names); do
    (
      load_pool "$pool"
      online "$runners"
    )
  done | jq -sc 'add | unique'
)

if [ "$labels" = '[]' ]; then
  echo "no runner of this host is online" >&2
  exit 1
fi

write "$(jq -cn --argjson t "$(date +%s)" --argjson labels "$labels" '{t: $t, labels: $labels}')"
