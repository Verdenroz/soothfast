#!/usr/bin/env bash
# Shared by the shell test scripts; source it, do not run it. A hung case fails with its name
# after TEST_CASE_TIMEOUT seconds instead of holding the job until the hosted runner's own
# limit, and a script fails when a process it started is still running at the end.
#
# guard_run NAME CMD...      runs CMD in its own process group with output discarded and stdin
#                            closed; kills the group at the limit and returns 124.
# guard_start / guard_mark NAME / guard_finish
#                            for scripts whose cases are inline: a watchdog kills the script when
#                            no case is marked for the limit; guard_finish fails when children
#                            are left, or processes whose environment holds $guard_marker.

guard_limit=${TEST_CASE_TIMEOUT:-120}

# guard_tree PID: PID and all its descendants, one per line.
guard_tree() {
  local child
  echo "$1"
  for child in $(pgrep -P "$1" || true); do
    guard_tree "$child"
  done
}

# guard_kill PID: ends PID's group and every descendant, TERM first so traps run.
guard_kill() {
  local pids self=$BASHPID
  pids=$(guard_tree "$1" | grep -vx "$self" | tr '\n' ' ')
  # shellcheck disable=SC2086
  kill -TERM -- "-$1" $pids 2>/dev/null || true
  sleep 2
  # shellcheck disable=SC2086
  kill -KILL -- "-$1" $pids 2>/dev/null || true
}

guard_run() {
  local name=$1 pid dog flag rc=0
  shift
  flag=$(mktemp -u)
  set -m
  "$@" >/dev/null 2>&1 </dev/null &
  pid=$!
  { sleep "$guard_limit"; : >"$flag"; guard_kill "$pid"; } &
  dog=$!
  set +m
  wait "$pid" || rc=$?
  kill -- "-$dog" 2>/dev/null || true
  wait "$dog" 2>/dev/null || true
  if [ -e "$flag" ]; then
    rm -f "$flag"
    echo "no result for '$name' within ${guard_limit}s; its process group was killed" >&2
    return 124
  fi
  return "$rc"
}

guard_start() {
  guard_owner=$$
  guard_state=$(mktemp)
  guard_mark start
  set -m
  (
    while kill -0 "$guard_owner" 2>/dev/null; do
      sleep 1
      IFS= read -r line <"$guard_state" || continue
      if [ $(($(date +%s) - ${line%% *})) -gt "$guard_limit" ]; then
        echo "FAIL no case finished within ${guard_limit}s after: ${line#* }" >&2
        guard_kill "$guard_owner"
      fi
    done
  ) &
  guard_dog=$!
  disown "$guard_dog"
  set +m
}

guard_mark() {
  echo "$(date +%s) $1" >"$guard_state"
}

guard_finish() {
  local env pid line state ppid orphans=() what=
  if [ -n "${guard_dog:-}" ]; then
    kill -- "-$guard_dog" 2>/dev/null || true
    rm -f "$guard_state"
  fi
  for env in /proc/[0-9]*/stat; do
    read -r line <"$env" 2>/dev/null || continue
    read -r state ppid _ <<<"${line##*) }"
    if [ "$ppid" != "$$" ] || [ "$state" = Z ]; then continue; fi
    pid=${env#/proc/}
    orphans+=("${pid%/stat}")
  done
  if [ -n "${guard_marker:-}" ]; then
    for env in /proc/[0-9]*/environ; do
      pid=${env#/proc/}
      pid=${pid%/environ}
      if [ "$pid" = "$$" ] || [ "$pid" = "$BASHPID" ]; then continue; fi
      ! grep -aq -- "$guard_marker" "$env" 2>/dev/null || orphans+=("$pid")
    done
  fi
  [ "${#orphans[@]}" -gt 0 ] || return 0
  for pid in "${orphans[@]}"; do
    what+=" [$pid: $(tr '\0' ' ' <"/proc/$pid/cmdline" 2>/dev/null | cut -c1-120)]"
  done
  echo "FAIL processes started by the tests are still running:$what" >&2
  kill -KILL "${orphans[@]}" 2>/dev/null || true
  return 1
}
