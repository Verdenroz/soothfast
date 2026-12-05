#!/usr/bin/env bash
# Picks the runner for the heavy jobs: the labels in HEAVY_WANT when the
# pool's heartbeat in RUNNERS is under three minutes old (and no more than a
# minute ahead) and one advertised label set holds them all, else RUNS_ON. A
# bad or missing heartbeat is a fallback, never a failure. The image becomes
# the jobs' container only on the fallback.
# Inputs: HEAVY_WANT RUNNERS RUNS_ON HEAVY_IMAGE, and NOW to override the clock.
set -uo pipefail

out=${GITHUB_OUTPUT:-/dev/stdout}
now=${NOW:-$(date +%s)}

if [ -n "${HEAVY_WANT:-}" ] && [ -n "${RUNNERS:-}" ] &&
  jq -e --argjson want "$HEAVY_WANT" --argjson now "$now" '
    (.t | type == "number" and . > 0 and $now - . < 180 and . <= $now + 60)
    and any(.labels[]; . as $set | all($want[]; . as $l | any($set[]; . == $l)))
  ' <<<"$RUNNERS" >/dev/null 2>&1; then
  echo "runs_on_heavy=$(jq -c . <<<"$HEAVY_WANT")" >>"$out"
  echo "heavy_container=" >>"$out"
else
  echo "runs_on_heavy=$RUNS_ON" >>"$out"
  echo "heavy_container=${HEAVY_IMAGE:-}" >>"$out"
fi
