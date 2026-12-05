#!/usr/bin/env bash
# Resolves the placement of each job class. A class whose PLACEMENT_WANT
# labels are set runs on them when some pool heartbeat in RUNNERS is younger
# than the class's ttl (180 seconds unless it says otherwise, and no more
# than a minute ahead) and advertises a label set holding them all; any other
# class runs on RUNS_ON in its image. Ages are measured at SNAPSHOT_AT, the
# epoch second the run attempt started, which is when RUNNERS was read; without
# it the clock now stands in, which only ever errs towards falling back.
# RUNNERS is one heartbeat or an object of variables, of which those named
# SOOTHFAST_RUNNERS* hold a heartbeat or a JSON string of one. A bad or
# missing heartbeat or want is a fallback, never a failure; without jq every
# class falls back. One line per class says why.
# Inputs: PLACEMENT_WANT RUNNERS RUNS_ON SNAPSHOT_AT, and NOW to override the clock.
# Output: placement, `{class: {runs_on, container}}` for each class.
set -uo pipefail

out=${GITHUB_OUTPUT:-/dev/stdout}
now=${NOW:-$(date +%s)}
ref=$now
case "${SNAPSHOT_AT:-}" in
'' | *[!0-9]*)
  [[ ${PLACEMENT_WANT:-} == *'"want":['* ]] &&
    echo "pick-runner: no run start time, measuring heartbeats against the current clock"
  ;;
*) ref=$SNAPSHOT_AT ;;
esac
classes=(bench test check docs site regen)
printf -v classes_json '"%s",' "${classes[@]}"
classes_json="[${classes_json%,}]"

if [ -z "${RUNS_ON:-}" ]; then
  echo "pick-runner: RUNS_ON is empty, so no class has a runner to fall back to" >&2
  exit 1
fi

beats=$(jq -c '
  def parsed: if type == "string" then (try fromjson catch null) else . end;
  def clean: select(type == "object") | {t: .t, labels: [.labels[]? | select(type == "array")]};
  (if type == "object" and (.t | type == "number") then [.]
   elif type == "object" then [to_entries[] | select(.key | startswith("SOOTHFAST_RUNNERS")) | .value]
   else [] end)
  | [.[] | parsed | try clean catch empty]
' <<<"${RUNNERS:-}" 2>/dev/null) || beats=
[ -n "$beats" ] || beats='[]'

# Every class, whatever PLACEMENT_WANT holds: a want is a non-empty list of
# strings or null, a ttl a positive number, an image a string. Each entry
# carries `why`, the line for the log.
resolve() {
  jq -c --argjson beats "$1" --argjson ref "$ref" --argjson runs "$RUNS_ON" \
    --argjson classes "$classes_json" '
    def holds($want): any(.labels[]; . as $set | all($want[]; . as $l | any($set[]; . == $l)));
    ($runs | tojson) as $host
    | (if type == "object" then . else {} end) as $w
    | $classes | map(. as $name | ($w[$name] | if type == "object" then . else {} end) as $c
      | ($c.want | if type == "array" and length > 0 and all(type == "string") then . else null end) as $want
      | ($c.ttl | if type == "number" and . > 0 then . else 180 end) as $ttl
      | ($c.image | if type == "string" then . else "" end) as $image
      | (if $want == null then []
         else [$beats[] | select((.t | type == "number" and . > 0) and holds($want))] end) as $cands
      | ([$cands[] | $ref - .t | floor] | min) as $age
      | ($cands | map(select($ref - .t < $ttl and .t <= $ref + 60)) | length > 0) as $fresh
      | ("pool [" + ($want // [] | join(", ")) + "]") as $pool
      | {key: $name, value:
          if $fresh then
            {runs_on: $want, container: "",
             why: "\($pool), heartbeat \([$cands[] | select($ref - .t < $ttl and .t <= $ref + 60) | $ref - .t | floor] | min)s old, window \($ttl)s, using the pool"}
          else
            {runs_on: $runs, container: $image,
             why: (if $want == null then "no pool wanted for this run, using \($host)"
                   elif ($cands | length) > 0 and $age < -60
                     then "\($pool), heartbeat dated \(-$age)s after the run started, falling back to \($host)"
                   elif ($cands | length) > 0
                     then "\($pool), heartbeat \($age)s old, window \($ttl)s, falling back to \($host)"
                   elif ($beats | length) > 0
                     then "\($pool), no heartbeat advertises these labels, falling back to \($host)"
                   else "\($pool), no heartbeat found, falling back to \($host)" end)}
          end})
    | from_entries' <<<"${PLACEMENT_WANT:-}" 2>/dev/null
}

resolved=$(resolve "$beats") || resolved=
[ -n "$resolved" ] || resolved=$(resolve '[]') || resolved=
if [ -n "$resolved" ]; then
  jq -r 'to_entries[] | select(.key != "regen") | "\(.key): \(.value.why)"' <<<"$resolved"
  placement=$(jq -c 'map_values(del(.why))' <<<"$resolved")
else
  echo "pick-runner: could not resolve the placements, every class falls back to $RUNS_ON"
  placement='{'
  for class in "${classes[@]}"; do
    placement+="\"$class\":{\"runs_on\":$RUNS_ON,\"container\":\"\"},"
  done
  placement="${placement%,}}"
fi
echo "placement=$placement" >>"$out"
