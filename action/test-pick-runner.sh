#!/usr/bin/env bash
# Proves pick-runner.sh moves a class to the pool only on a fresh heartbeat
# that advertises its labels, and falls back quietly on anything else.
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
# shellcheck source=action/guard.sh
source "$here/guard.sh"
guard_start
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

all_hosted=$(jq -cn --argjson h "$host" '["bench","test","check","docs","site","regen"] | map({key: ., value: {runs_on: $h, container: ""}}) | from_entries')

# pick NAME RUNNERS PLACEMENT_WANT EXPECTED: the expected classes over an all-hosted map
pick() {
  guard_mark "$1"
  : >"$work/out"
  NOW=$now SNAPSHOT_AT=${SNAP:-} RUNNERS=$2 PLACEMENT_WANT=$3 RUNS_ON=$host GITHUB_OUTPUT=$work/out "$here/pick-runner.sh" >"$work/log"
  local got expected
  got=$(jq -cS . <<<"$(sed 's/^placement=//' "$work/out")")
  expected=$(jq -cS --argjson e "$4" '. * $e' <<<"$all_hosted")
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

# The map form: each SOOTHFAST_RUNNERS* variable is a heartbeat on its own.
other='[["self-hosted","other"]]'
beat() { printf '{"t":%s,"labels":%s}' "$1" "$2"; }
vars() { printf '{"SOOTHFAST_RUNNERS":%s,"SOOTHFAST_RUNNERS_B":%s,"UNRELATED":"x"}' "$1" "$2"; }
fresh_beat=$(beat $((now - 10)) "$sets")
stale_beat=$(beat $((now - 500)) "$sets")
pick "map: one fresh host is enough" "$(vars "$fresh_beat" "$stale_beat")" "$(want "$soth")" "$(placed "$soth" '')"
pick "map: the fresh host is the second" "$(vars "$stale_beat" "$fresh_beat")" "$(want "$soth")" "$(placed "$soth" '')"
pick "map: both hosts stale" "$(vars "$stale_beat" "$stale_beat")" "$(want "$soth")" "$(placed "$host" img:1)"
pick "map: fresh host lacks the labels" "$(vars "$(beat $((now - 10)) "$other")" "$stale_beat")" "$(want "$soth")" "$(placed "$host" img:1)"
pick "map: json string values" "$(vars "$(jq -Rs . <<<"$fresh_beat")" '""')" "$(want "$soth")" "$(placed "$soth" '')"
pick "map: malformed entries are skipped" "$(vars '"{oops"' "$fresh_beat")" "$(want "$soth")" "$(placed "$soth" '')"
pick "map: other variables are ignored" "{\"UNRELATED\":$fresh_beat,\"OTHER_SOOTHFAST_RUNNERS\":$fresh_beat}" "$(want "$soth")" "$(placed "$host" img:1)"
pick "map: no heartbeat variable" '{"A":"1"}' "$(want "$soth")" "$(placed "$host" img:1)"
two=$(jq -cn --argjson f "$fresh_beat" --argjson o "$(beat $((now - 10)) '[["self-hosted","small"]]')" '{SOOTHFAST_RUNNERS_BIG: $f, SOOTHFAST_RUNNERS_SMALL: $o}')
split='{"bench":{"want":["self-hosted","soothfast"],"image":"img:1","ttl":180},"docs":{"want":["self-hosted","small"],"image":"img:2","ttl":180},"test":{"want":["self-hosted","gone"],"image":"img:3","ttl":180}}'
split_out='{"bench":{"runs_on":["self-hosted","soothfast"],"container":""},"docs":{"runs_on":["self-hosted","small"],"container":""},"test":{"runs_on":"ubuntu-latest","container":"img:3"}}'
pick "classes resolve to different pools in one run" "$two" "$split" "$split_out"

pick "malformed want" "$fresh" "{oops" "$all_hosted"
pick "empty want" "$fresh" "" "$all_hosted"
pick "an empty object want" "$fresh" '{}' "$all_hosted"
pick "an array want" "$fresh" '[]' "$all_hosted"
pick "a want that is not a list" "$fresh" '{"bench":{"want":"self-hosted","image":"img:1"}}' '{"bench":{"runs_on":"ubuntu-latest","container":"img:1"}}'
pick "an empty want list" "$fresh" '{"bench":{"want":[],"image":"img:1"}}' '{"bench":{"runs_on":"ubuntu-latest","container":"img:1"}}'
pick "a want list of non-strings" "$fresh" '{"bench":{"want":[1],"image":"img:1"}}' '{"bench":{"runs_on":"ubuntu-latest","container":"img:1"}}'
pick "a ttl that is not a number falls back to 180" "{\"t\":$((now - 100)),\"labels\":$sets}" "$(want "$soth" '"x"')" "$(placed "$soth" '')"
pick "a ttl of zero falls back to 180" "{\"t\":$((now - 200)),\"labels\":$sets}" "$(want "$soth" 0)" "$(placed "$host" img:1)"
pick "a vars map with a key named t is a map" "{\"t\":\"x\",\"SOOTHFAST_RUNNERS\":$fresh_beat}" "$(want "$soth")" "$(placed "$soth" '')"
pick "a classless image that is not a string" "$fresh" '{"bench":{"want":null,"image":5}}' '{"bench":{"runs_on":"ubuntu-latest","container":""}}'

# The window is measured against the run's start, not the pick step's clock.
late=$(beat $((now - 230)) "$sets")
SNAP=$((now - 100)) pick "stale against now, fresh against the run start" "$late" "$(want "$soth")" "$(placed "$soth" '')"
SNAP=$((now - 100)) pick "a heartbeat older than the window at the run start" "$(beat $((now - 400)) "$sets")" "$(want "$soth")" "$(placed "$host" img:1)"
pick "the same beat against the current clock" "$late" "$(want "$soth")" "$(placed "$host" img:1)"
if ! grep -q "no run start time" "$work/log" || [ "$(grep -c "no run start time" "$work/log")" != 1 ]; then
  echo "FAIL a missing run start did not print one notice: $(cat "$work/log")"
  failed=1
fi
SNAP=$((now - 100)) pick "a run start is no notice" "$late" "$(want "$soth")" "$(placed "$soth" '')"
if grep -q "no run start time" "$work/log"; then
  echo "FAIL a given run start printed the notice"
  failed=1
fi
SNAP=$((now - 100)) pick "a heartbeat 60s after the run start" "$(beat $((now - 40)) "$sets")" "$(want "$soth")" "$(placed "$soth" '')"
SNAP=$((now - 100)) pick "a heartbeat 61s after the run start" "$(beat $((now - 39)) "$sets")" "$(want "$soth")" "$(placed "$host" img:1)"
SNAP=notanumber pick "a bad run start falls back to the clock" "$late" "$(want "$soth")" "$(placed "$host" img:1)"
pick "no notice when no pool is wanted" "$late" "$(want null)" "$(placed "$host" img:1)"
if grep -q "no run start time" "$work/log"; then
  echo "FAIL the notice printed with no pool wanted"
  failed=1
fi

# One line per class says why a pool was or was not used.
logs() { # NAME RUNNERS WANT SNAP EXPECTED_LINE
  guard_mark "$1"
  : >"$work/out"
  NOW=$now SNAPSHOT_AT=$4 RUNNERS=$2 PLACEMENT_WANT=$3 RUNS_ON=$host GITHUB_OUTPUT=$work/out "$here/pick-runner.sh" >"$work/log"
  if ! grep -qxF -- "$5" "$work/log"; then
    echo "FAIL $1: wanted the line '$5' in:"
    cat "$work/log"
    failed=1
  fi
}
snap=$((now - 100))
logs "a pool in use" "$(beat $((now - 243)) "$sets")" "$(want "$soth")" "$snap" 'bench: pool [self-hosted, soothfast], heartbeat 143s old, window 180s, using the pool'
logs "a stale heartbeat" "$(beat $((now - 330)) "$sets")" "$(want "$soth")" "$snap" 'bench: pool [self-hosted, soothfast], heartbeat 230s old, window 180s, falling back to "ubuntu-latest"'
logs "no heartbeat holds the labels" "$(beat $((now - 110)) "$other")" "$(want "$soth")" "$snap" 'bench: pool [self-hosted, soothfast], no heartbeat advertises these labels, falling back to "ubuntu-latest"'
logs "no heartbeat at all" "" "$(want "$soth")" "$snap" 'bench: pool [self-hosted, soothfast], no heartbeat found, falling back to "ubuntu-latest"'
logs "a heartbeat from the future" "$(beat $((now - 39)) "$sets")" "$(want "$soth")" "$snap" 'bench: pool [self-hosted, soothfast], heartbeat dated 61s after the run started, falling back to "ubuntu-latest"'
logs "no pool wanted" "$fresh" "$(want "$soth")" "$snap" 'test: no pool wanted for this run, using "ubuntu-latest"'
logs "the window of the class" "$(beat $((now - 190)) "$sets")" "$(want "$soth" 300)" "$snap" 'bench: pool [self-hosted, soothfast], heartbeat 90s old, window 300s, using the pool'

# Without jq the script still writes the all-hosted map.
mkdir "$work/bin"
ln -s "$(command -v date)" "$work/bin/date"
: >"$work/out"
PATH=$work/bin NOW=$now RUNNERS=$fresh PLACEMENT_WANT=$(want "$soth") RUNS_ON=$host GITHUB_OUTPUT=$work/out "$(command -v bash)" "$here/pick-runner.sh" >"$work/log"
if [ "$(sed 's/^placement=//' "$work/out" | jq -cS .)" != "$(jq -cS . <<<"$all_hosted")" ]; then
  echo "FAIL without jq: $(cat "$work/out")"
  failed=1
fi
: >"$work/out"
if PATH=$work/bin NOW=$now RUNS_ON='' GITHUB_OUTPUT=$work/out "$(command -v bash)" "$here/pick-runner.sh" 2>"$work/err"; then
  echo "FAIL an empty RUNS_ON exited 0"
  failed=1
fi
if [ -s "$work/out" ] || ! grep -q RUNS_ON "$work/err"; then
  echo "FAIL an empty RUNS_ON wrote an output or no message"
  failed=1
fi

guard_finish || failed=1
exit "$failed"
