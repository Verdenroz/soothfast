#!/usr/bin/env bash
# Publish which runner pools are online in the SOOTHFAST_RUNNERS repository variable.
# Usage: heartbeat.sh [stop]   (stop writes t as 0 so consumers fall back at once)
# Inputs: the settings in README.md.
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

pools=$(jq -cn --argjson pr "$(labels_json pr)" --argjson trusted "$(labels_json trusted)" '[$pr, $trusted]')
labels=$(
  api GET "/actions/runners?per_page=100" |
    jq -c --arg prefix "$NAME_PREFIX-" --argjson pools "$pools" '
      [.runners[] | select(.status == "online" and (.name | startswith($prefix))) | [.labels[].name]] as $online
      | $pools | map(select(. as $pool | any($online[]; . as $have | ($pool - $have) == [])))'
)

if [ "$labels" = '[]' ]; then
  echo "no runner of this host is online" >&2
  exit 1
fi

write "$(jq -cn --argjson t "$(date +%s)" --argjson labels "$labels" '{t: $t, labels: $labels}')"
