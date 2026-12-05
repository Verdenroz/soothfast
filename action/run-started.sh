#!/usr/bin/env bash
# Writes `at=EPOCH`, the second the current run attempt started, which is when
# the `vars` context a caller passes on was read. The actions context holds no
# such time, so the attempt is read from the API: a public repository answers
# without a token, a private one needs `actions: read` on the job's token. An
# answer that cannot be had writes nothing and is no failure.
# Inputs: GH_TOKEN, and the runner's GITHUB_REPOSITORY, GITHUB_RUN_ID,
# GITHUB_RUN_ATTEMPT and GITHUB_API_URL.
set -uo pipefail

url="${GITHUB_API_URL:-https://api.github.com}/repos/${GITHUB_REPOSITORY}/actions/runs/${GITHUB_RUN_ID}/attempts/${GITHUB_RUN_ATTEMPT}"
get() { curl -fsS --max-time 20 -H "Accept: application/vnd.github+json" "$@" "$url" 2>/dev/null; }

body=$(get -H "Authorization: Bearer ${GH_TOKEN:-}") || body=$(get) || {
  echo "run-started: could not read the run attempt from the API" >&2
  exit 0
}
at=$(jq -r '(.run_started_at // .created_at) | fromdateiso8601' <<<"$body" 2>/dev/null) || exit 0
echo "at=$at" >>"${GITHUB_OUTPUT:-/dev/stdout}"
