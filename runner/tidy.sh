#!/usr/bin/env bash
# Deletes this host's offline, idle runners from GitHub: just-in-time runners whose container ended
# stay listed as offline until GitHub removes them. Only names this host generates for the pool
# (or one slot) are touched, and only when GitHub reports them offline and not busy.
# Usage: tidy.sh POOL [MODE SLOT]   (a launch runs it for its own slot; a stop hook can run it for the pool)
set -euo pipefail

# shellcheck source=runner/lib.sh
source "$(dirname "$0")/lib.sh"

[ $# -eq 1 ] || [ $# -eq 3 ] || { echo "usage: $0 POOL [MODE SLOT]" >&2; exit 2; }
load_pool "$1"
[[ $TIDY =~ ^[01]$ ]] || { echo "SOOTHFAST_RUNNER_TIDY must be 0 or 1, got $TIDY" >&2; exit 2; }
[ "$TIDY" = 1 ] || exit 0
: "${SOOTHFAST_RUNNER_REPO:?owner/repo the runners register to}"
: "${SOOTHFAST_RUNNER_TOKEN_FILE:?path to the token file}"

if [ $# -eq 3 ]; then
  prefix=$NAME_PREFIX-$POOL-$2-$3-
  suffix='^[0-9a-f]{6}$'
else
  prefix=$NAME_PREFIX-$POOL-
  suffix='^(pr|trusted)-[0-9A-Za-z_]+-[0-9a-f]{6}$'
fi

runners=$(api GET "/actions/runners?per_page=100") || { echo "tidy: cannot list the runners of $REPO" >&2; exit 1; }
for id in $(jq -r --arg prefix "$prefix" --arg suffix "$suffix" '
  .runners[] | select(.status == "offline" and .busy == false and (.name | startswith($prefix)) and (.name[($prefix | length):] | test($suffix))) | .id' <<<"$runners" | head -n 20); do
  [[ $id =~ ^[0-9]{1,20}$ ]] || continue
  if api DELETE "/actions/runners/$id" >/dev/null 2>&1; then
    echo "tidy: removed offline runner $id"
  else
    echo "tidy: could not remove runner $id" >&2
  fi
done
