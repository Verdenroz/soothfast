#!/usr/bin/env bash
# Proves labels.sh waives a gate only for a writer's label, and that reading a
# fork's pull request takes nothing but GET requests.
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
# shellcheck source=action/guard.sh
source "$here/guard.sh"
guard_start
# shellcheck source=action/labels.sh
source "$here/labels.sh"
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
mkdir "$work/bin"
failed=0

# A gh with a fork run's read-only token: it refuses anything but a read.
cat >"$work/bin/gh" <<'STUB'
#!/usr/bin/env bash
echo "$*" >>"$GH_LOG"
case "$*" in
*"-X "* | *"--method "* | *" -f "* | *" -F "*) exit 1 ;;
"pr view 7 --json labels"*) printf '%s\n' "$ON_PR" ;;
*"/issues/7/events"*) printf '%s\n' $LABELERS ;;
*"/collaborators/"*"/permission"*)
  [ "$PERMISSION" != unreadable ] || exit 1
  echo "$PERMISSION"
  ;;
*) exit 1 ;;
esac
STUB
chmod +x "$work/bin/gh"

expect() { # NAME RESULT OUTPUT_PATTERN
  local got=refused out=$work/out
  guard_mark "$1"
  : >"$work/log"
  if PATH=$work/bin:$PATH GH_LOG=$work/log GITHUB_REPOSITORY=o/r GH_TOKEN=read-only \
    perf_accepted 7 soothfast:perf-accepted waive >"$out"; then
    got=$accepted_label
  fi
  if [ "$got" != "$2" ] || ! grep -q "$3" <(cat "$out" && echo end); then
    echo "FAIL $1: $got, $(cat "$out")"
    failed=1
  fi
}

export ON_PR LABELERS PERMISSION
ON_PR=soothfast:perf-accepted LABELERS=alice PERMISSION=admin
expect "a writer's label waives on a read-only token" soothfast:perf-accepted end
PERMISSION="write"
expect "write permission is enough" soothfast:perf-accepted end
ON_PR=waive
expect "a renamed label waives" waive end
ON_PR=bug
expect "another label waives nothing" refused end
ON_PR=soothfast:perf-accepted PERMISSION=triage
expect "a triage label is refused by name" refused "applied by alice (triage)"
PERMISSION=read LABELERS="alice mallory"
expect "the last labeler decides" refused "applied by mallory (read)"
PERMISSION=unreadable
expect "an unreadable permission is refused and said" refused "could not read whether mallory can write"

guard_finish || failed=1
[ "$failed" -eq 0 ] && echo "labels: all cases passed"
exit "$failed"
