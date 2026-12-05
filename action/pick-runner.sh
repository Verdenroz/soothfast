#!/usr/bin/env bash
# Resolves the placement of each job class. A class whose PLACEMENT_WANT
# labels are set runs on them when the pool's heartbeat in RUNNERS is under
# three minutes old (and no more than a minute ahead) and one advertised
# label set holds them all; any other class runs on RUNS_ON in its image. A
# bad or missing heartbeat or want is a fallback, never a failure.
# Inputs: PLACEMENT_WANT RUNNERS RUNS_ON, and NOW to override the clock.
# Output: placement, `{class: {runs_on, container}}` for each class.
set -uo pipefail

out=${GITHUB_OUTPUT:-/dev/stdout}
now=${NOW:-$(date +%s)}
classes='["bench","test","check","docs","site","regen"]'

sets=$(jq -c --argjson now "$now" '
  if (.t | type == "number" and . > 0 and $now - . < 180 and . <= $now + 60)
  then [.labels[]? | select(type == "array")] else [] end
' <<<"${RUNNERS:-}" 2>/dev/null) || sets='[]'
[ -n "$sets" ] || sets='[]'

placement=$(jq -c --argjson sets "$sets" --argjson runs "$RUNS_ON" '
  map_values(
    . as $c |
    if $c.want != null and any($sets[]; . as $set | all($c.want[]; . as $l | any($set[]; . == $l)))
    then {runs_on: $c.want, container: ""}
    else {runs_on: $runs, container: ($c.image // "")}
    end)
' <<<"${PLACEMENT_WANT:-}" 2>/dev/null) || placement=
[ -n "$placement" ] ||
  placement=$(jq -c --argjson runs "$RUNS_ON" 'map({key: ., value: {runs_on: $runs, container: ""}}) | from_entries' <<<"$classes")
echo "placement=$placement" >>"$out"
