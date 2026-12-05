#!/usr/bin/env bash
# Resolves the placement of each job class. A class whose PLACEMENT_WANT
# labels are set runs on them when some pool heartbeat in RUNNERS is younger
# than the class's ttl (180 seconds unless it says otherwise, and no more
# than a minute ahead) and advertises a label set holding them all; any other
# class runs on RUNS_ON in its image. RUNNERS is one heartbeat or an object
# of variables, of which those named SOOTHFAST_RUNNERS* hold a heartbeat or a
# JSON string of one. A bad or missing heartbeat or want is a fallback,
# never a failure.
# Inputs: PLACEMENT_WANT RUNNERS RUNS_ON, and NOW to override the clock.
# Output: placement, `{class: {runs_on, container}}` for each class.
set -uo pipefail

out=${GITHUB_OUTPUT:-/dev/stdout}
now=${NOW:-$(date +%s)}
classes='["bench","test","check","docs","site","regen"]'

beats=$(jq -c '
  def parsed: if type == "string" then (try fromjson catch null) else . end;
  def clean: select(type == "object") | {t: .t, labels: [.labels[]? | select(type == "array")]};
  (if type == "object" and (has("t") or has("labels")) then [.]
   elif type == "object" then [to_entries[] | select(.key | startswith("SOOTHFAST_RUNNERS")) | .value]
   else [] end)
  | [.[] | parsed | try clean catch empty]
' <<<"${RUNNERS:-}" 2>/dev/null) || beats=
[ -n "$beats" ] || beats='[]'

placement=$(jq -c --argjson beats "$beats" --argjson now "$now" --argjson runs "$RUNS_ON" '
  map_values(
    . as $c |
    if $c.want != null
      and any($beats[];
        (.t | type == "number" and . > 0 and $now - . < ($c.ttl // 180) and . <= $now + 60)
        and any(.labels[]; . as $set | all($c.want[]; . as $l | any($set[]; . == $l))))
    then {runs_on: $c.want, container: ""}
    else {runs_on: $runs, container: ($c.image // "")}
    end)
' <<<"${PLACEMENT_WANT:-}" 2>/dev/null) || placement=
[ -n "$placement" ] ||
  placement=$(jq -c --argjson runs "$RUNS_ON" 'map({key: ., value: {runs_on: $runs, container: ""}}) | from_entries' <<<"$classes")
echo "placement=$placement" >>"$out"
