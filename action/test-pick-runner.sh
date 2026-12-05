#!/usr/bin/env bash
# Proves pick-runner.sh moves a class to the pool only on a fresh heartbeat
# that advertises its labels, and falls back quietly on anything else.
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
now=1000000
sets='[["self-hosted","soothfast"],["self-hosted","soothfast-trusted"]]'
failed=0
host='"ubuntu-latest"'

# class WANT IMAGE [TTL]
class() { printf '{"want":%s,"image":"%s"%s}' "$1" "$2" "${3:+,\"ttl\":$3}"; }
# want LABELS_FOR_BENCH [TTL]: bench selected, test hosted, regen on its image
want() { printf '{"bench":%s,"test":%s,"regen":%s}' "$(class "$1" img:1 "${2:-}")" "$(class null '')" "$(class null img:1)"; }
# placed BENCH_RUNS_ON BENCH_CONTAINER
placed() {
  printf '{"bench":{"container":"%s","runs_on":%s},"regen":{"container":"img:1","runs_on":%s},"test":{"container":"","runs_on":%s}}' "$2" "$1" "$host" "$host"
}

# pick NAME RUNNERS PLACEMENT_WANT EXPECTED
pick() {
  : >"$work/out"
  NOW=$now RUNNERS=$2 PLACEMENT_WANT=$3 RUNS_ON=$host GITHUB_OUTPUT=$work/out "$here/pick-runner.sh"
  local got expected
  got=$(jq -cS . <<<"$(sed 's/^placement=//' "$work/out")")
  expected=$(jq -cS . <<<"$4")
  if [ "$got" != "$expected" ]; then
    echo "FAIL $1: $got"
    failed=1
  fi
}

soth='["self-hosted","soothfast"]'
fresh="{\"t\":$((now - 10)),\"labels\":$sets}"
pick "fresh match" "$fresh" "$(want "$soth")" "$(placed "$soth" '')"
pick "subset of one set" "$fresh" "$(want '["soothfast"]')" "$(placed '["soothfast"]' '')"
pick "trusted set" "$fresh" "$(want '["self-hosted","soothfast-trusted"]')" "$(placed '["self-hosted","soothfast-trusted"]' '')"
pick "slightly in the future" "{\"t\":$((now + 60)),\"labels\":$sets}" "$(want "$soth")" "$(placed "$soth" '')"
pick "far in the future" "{\"t\":$((now + 61)),\"labels\":$sets}" "$(want "$soth")" "$(placed "$host" img:1)"
pick "stale" "{\"t\":$((now - 180)),\"labels\":$sets}" "$(want "$soth")" "$(placed "$host" img:1)"
pick "t of zero" "{\"t\":0,\"labels\":$sets}" "$(want "$soth")" "$(placed "$host" img:1)"
pick "t as a string" "{\"t\":\"$now\",\"labels\":$sets}" "$(want "$soth")" "$(placed "$host" img:1)"
pick "label mismatch" "{\"t\":$now,\"labels\":[[\"self-hosted\",\"other\"]]}" "$(want "$soth")" "$(placed "$host" img:1)"
pick "labels split across sets" "{\"t\":$now,\"labels\":[[\"self-hosted\"],[\"soothfast\"]]}" "$(want "$soth")" "$(placed "$host" img:1)"
pick "malformed heartbeat" "{not json" "$(want "$soth")" "$(placed "$host" img:1)"
pick "labels missing" "{\"t\":$now}" "$(want "$soth")" "$(placed "$host" img:1)"
pick "labels not lists" "{\"t\":$now,\"labels\":[\"self-hosted\"]}" "$(want "$soth")" "$(placed "$host" img:1)"
pick "empty heartbeat" "" "$(want "$soth")" "$(placed "$host" img:1)"
pick "nothing wanted" "$fresh" "$(want null)" "$(placed "$host" img:1)"

pick "a longer ttl keeps a stale beat" "{\"t\":$((now - 200)),\"labels\":$sets}" "$(want "$soth" 300)" "$(placed "$soth" '')"
pick "a shorter ttl drops an older beat" "{\"t\":$((now - 70)),\"labels\":$sets}" "$(want "$soth" 60)" "$(placed "$host" img:1)"
pick "the default ttl holds below 180" "{\"t\":$((now - 179)),\"labels\":$sets}" "$(want "$soth")" "$(placed "$soth" '')"
mixed='{"bench":{"want":["self-hosted","soothfast"],"image":"img:1","ttl":300},"test":{"want":["self-hosted","soothfast"],"image":"img:2","ttl":60}}'
mixed_out='{"bench":{"runs_on":["self-hosted","soothfast"],"container":""},"test":{"runs_on":"ubuntu-latest","container":"img:2"}}'
pick "each class reads its own ttl" "{\"t\":$((now - 100)),\"labels\":$sets}" "$mixed" "$mixed_out"

fallback=$(jq -cn --argjson h "$host" '["bench","test","check","docs","site","regen"] | map({key: ., value: {runs_on: $h, container: ""}}) | from_entries')
pick "malformed want" "$fresh" "{oops" "$fallback"
pick "empty want" "$fresh" "" "$fallback"

exit "$failed"
