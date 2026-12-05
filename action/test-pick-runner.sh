#!/usr/bin/env bash
# Proves pick-runner.sh takes the pool only on a fresh heartbeat that
# advertises the wanted labels, and falls back quietly on anything else.
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
now=1000000
want='["self-hosted","soothfast"]'
sets='[["self-hosted","soothfast"],["self-hosted","soothfast-trusted"]]'
failed=0
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

# pick NAME RUNNERS WANT EXPECTED_RUNS_ON EXPECTED_CONTAINER
pick() {
  local got
  : >"$work/out"
  NOW=$now RUNNERS=$2 HEAVY_WANT=$3 RUNS_ON='"ubuntu-latest"' HEAVY_IMAGE=img:1 GITHUB_OUTPUT=$work/out "$here/pick-runner.sh"
  got=$(<"$work/out")
  if [ "$got" != "runs_on_heavy=$4"$'\n'"heavy_container=$5" ]; then
    echo "FAIL $1: $got"
    failed=1
  fi
}

fallback='"ubuntu-latest"'
pick "fresh match" "{\"t\":$((now - 10)),\"labels\":$sets}" "$want" "$want" ""
pick "subset of one set" "{\"t\":$((now - 10)),\"labels\":$sets}" '["soothfast"]' '["soothfast"]' ""
pick "trusted set" "{\"t\":$((now - 10)),\"labels\":$sets}" '["self-hosted","soothfast-trusted"]' '["self-hosted","soothfast-trusted"]' ""
pick "slightly in the future" "{\"t\":$((now + 60)),\"labels\":$sets}" "$want" "$want" ""
pick "far in the future" "{\"t\":$((now + 61)),\"labels\":$sets}" "$want" "$fallback" "img:1"
pick "stale" "{\"t\":$((now - 180)),\"labels\":$sets}" "$want" "$fallback" "img:1"
pick "t of zero" "{\"t\":0,\"labels\":$sets}" "$want" "$fallback" "img:1"
pick "t as a string" "{\"t\":\"$now\",\"labels\":$sets}" "$want" "$fallback" "img:1"
pick "label mismatch" "{\"t\":$now,\"labels\":[[\"self-hosted\",\"other\"]]}" "$want" "$fallback" "img:1"
pick "labels split across sets" "{\"t\":$now,\"labels\":[[\"self-hosted\"],[\"soothfast\"]]}" "$want" "$fallback" "img:1"
pick "malformed json" "{not json" "$want" "$fallback" "img:1"
pick "labels missing" "{\"t\":$now}" "$want" "$fallback" "img:1"
pick "labels not lists" "{\"t\":$now,\"labels\":[\"self-hosted\"]}" "$want" "$fallback" "img:1"
pick "empty" "" "$want" "$fallback" "img:1"
pick "nothing wanted" "{\"t\":$now,\"labels\":$sets}" "" "$fallback" "img:1"

exit "$failed"
