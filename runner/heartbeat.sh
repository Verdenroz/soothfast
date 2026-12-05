#!/usr/bin/env bash
# Publish which runner pools are online in the SOOTHFAST_RUNNERS repository variable.
# Usage: heartbeat.sh [stop]   (stop writes t as 0 so consumers fall back at once)
# Inputs: SOOTHFAST_RUNNER_TOKEN_FILE, SOOTHFAST_RUNNER_REPO.
set -euo pipefail

# shellcheck source=runner/lib.sh
source "$(dirname "$0")/lib.sh"
: "${SOOTHFAST_RUNNER_TOKEN_FILE:?path to the token file}"

write() {
  local body
  body=$(jq -cn --arg value "$1" '{name: "SOOTHFAST_RUNNERS", value: $value}')
  api PATCH /actions/variables/SOOTHFAST_RUNNERS -H 'Content-Type: application/json' -d "$body" >/dev/null ||
    api POST /actions/variables -H 'Content-Type: application/json' -d "$body" >/dev/null
}

if [ "${1:-}" = stop ]; then
  write '{"t":0,"labels":[]}'
  exit 0
fi

labels=$(
  api GET "/actions/runners?per_page=100" |
    jq -c --arg prefix "sf-$(hostname -s)-" '
      [.runners[] | select(.status == "online" and (.name | startswith($prefix))) | [.labels[].name]]
      | map(select(index("soothfast") or index("soothfast-trusted")))
      | map(if index("soothfast-trusted") then ["self-hosted", "soothfast-trusted"] else ["self-hosted", "soothfast"] end)
      | unique'
)

if [ "$labels" = '[]' ]; then
  echo "no runner of this host is online" >&2
  exit 1
fi

write "$(jq -cn --argjson t "$(date +%s)" --argjson labels "$labels" '{t: $t, labels: $labels}')"
