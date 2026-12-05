#!/usr/bin/env bash
# Resolves the placement of each job class. A class whose PLACEMENT_WANT
# labels are set runs on them when the pool's heartbeat in RUNNERS is younger
# than the class's ttl (180 seconds unless it says otherwise, and no more
# than a minute ahead) and one advertised label set holds them all; any other
# class runs on RUNS_ON in its image. A bad or missing heartbeat or want is a
# fallback, never a failure.
# Inputs: PLACEMENT_WANT RUNNERS RUNS_ON, and NOW to override the clock.
# Output: placement, `{class: {runs_on, container}}` for each class.
set -uo pipefail

out=${GITHUB_OUTPUT:-/dev/stdout}
now=${NOW:-$(date +%s)}
classes='["bench","test","check","docs","site","regen"]'

beat=$(jq -c '{t: .t, labels: [.labels[]? | select(type == "array")]}' <<<"${RUNNERS:-}" 2>/dev/null) || beat=
[ -n "$beat" ] || beat='{"t":0,"labels":[]}'

placement=$(jq -c --argjson beat "$beat" --argjson now "$now" --argjson runs "$RUNS_ON" '
  map_values(
    . as $c |
    if $c.want != null
      and ($beat.t | type == "number" and . > 0 and $now - . < ($c.ttl // 180) and . <= $now + 60)
      and any($beat.labels[]; . as $set | all($c.want[]; . as $l | any($set[]; . == $l)))
    then {runs_on: $c.want, container: ""}
    else {runs_on: $runs, container: ($c.image // "")}
    end)
' <<<"${PLACEMENT_WANT:-}" 2>/dev/null) || placement=
[ -n "$placement" ] ||
  placement=$(jq -c --argjson runs "$RUNS_ON" 'map({key: ., value: {runs_on: $runs, container: ""}}) | from_entries' <<<"$classes")
echo "placement=$placement" >>"$out"
