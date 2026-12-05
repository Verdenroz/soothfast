#!/usr/bin/env bash
# Proves run-started.sh reads the start of the run attempt, retries without
# the token, and says nothing when the API gives no answer.
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
# shellcheck source=action/guard.sh
source "$here/guard.sh"
guard_start
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
mkdir "$work/bin"
failed=0

# A curl that records its arguments, answers per CURL_MODE, and leaves jq to the real one.
cat >"$work/bin/curl" <<'STUB'
#!/usr/bin/env bash
echo "$*" >>"$CURL_LOG"
case "$CURL_MODE" in
ok) echo '{"created_at":"2026-12-05T01:52:40Z","run_started_at":"2026-12-05T01:52:47Z"}' ;;
created) echo '{"created_at":"2026-12-05T01:52:40Z","run_started_at":null}' ;;
anonymous) case "$*" in *Authorization*) exit 22 ;; *) echo '{"run_started_at":"2026-12-05T01:52:47Z"}' ;; esac ;;
*) exit 22 ;;
esac
STUB
chmod +x "$work/bin/curl"

run() { # MODE
  : >"$work/out"
  : >"$work/log"
  PATH=$work/bin:$PATH CURL_MODE=$1 CURL_LOG=$work/log GH_TOKEN=tok GITHUB_REPOSITORY=o/r \
    GITHUB_RUN_ID=7 GITHUB_RUN_ATTEMPT=2 GITHUB_OUTPUT=$work/out "$here/run-started.sh" 2>"$work/err"
}
expect() { # NAME EXPECTED_OUTPUT
  guard_mark "$1"
  if [ "$(cat "$work/out")" != "$2" ]; then
    echo "FAIL $1: $(cat "$work/out")"
    failed=1
  fi
}

epoch=$(date -u -d 2026-12-05T01:52:47Z +%s)
run ok
expect "the attempt's start" "at=$epoch"
grep -q "repos/o/r/actions/runs/7/attempts/2" "$work/log" || { echo "FAIL wrong URL: $(cat "$work/log")"; failed=1; }
run created
expect "created_at when the start is missing" "at=$(date -u -d 2026-12-05T01:52:40Z +%s)"
run anonymous
expect "a retry without the token" "at=$epoch"
[ "$(wc -l <"$work/log")" = 2 ] || { echo "FAIL expected two requests"; failed=1; }
run down
expect "no answer" ""
grep -q "run-started" "$work/err" || { echo "FAIL no reason on stderr"; failed=1; }

guard_finish || failed=1
exit "$failed"
