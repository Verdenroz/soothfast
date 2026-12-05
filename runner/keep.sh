#!/usr/bin/env bash
# Keeps what a finished job leaves for debugging, as the settings ask: the runner's diagnostics
# copied to a host directory, and the work volumes of a failed job. Both are bounded by age and size
# and removed oldest first; launch.sh runs `clean` for its pool before each job.
# Usage: keep.sh clean [POOL]
# Internal, called by launch.sh: capture FILE MAX | finish POOL CONTAINER STATUS STOPPED LISTENER VOLUME...
set -euo pipefail

# shellcheck source=runner/lib.sh
source "$(dirname "$0")/lib.sh"

held_prefix=soothfast-held-
stamp_re='[0-9]{8}T[0-9]{6}Z'
diag_helper=/usr/local/libexec/soothfast-runner/diag-helper.sh

log() {
  echo "keep: $*" >&2
}

bytes() {
  numfmt --from=iec "${1^^}"
}

# capture FILE MAX: copies stdin to stdout and keeps between MAX and twice MAX of the last bytes in
# FILE and FILE.old; FILE.done appears at the end of the input.
capture() {
  local file=$1 max line size=0
  max=$(bytes "$2")
  : >"$file"
  rm -f "$file.old" "$file.done"
  while IFS= read -r line || [ -n "$line" ]; do
    printf '%s\n' "$line"
    printf '%s\n' "$line" >>"$file"
    size=$((size + ${#line} + 1))
    if [ "$size" -ge "$max" ]; then
      mv "$file" "$file.old"
      : >"$file"
      size=0
    fi
  done
  : >"$file.done"
}

# outcome FILE: none when the listener never started a job, started when it printed no result, else the result.
outcome() {
  local text result
  text=$(cat "$1.old" "$1" 2>/dev/null || true)
  grep -aqE '^[0-9]{4}-[0-9]{2}-[0-9]{2} [0-9:]{8}Z: Running job: ' <<<"$text" || { echo none; return 0; }
  result=$(grep -aE '^[0-9]{4}-[0-9]{2}-[0-9]{2} [0-9:]{8}Z: Job .* completed with result: (Succeeded|Failed|Canceled|Abandoned|Skipped)$' <<<"$text" | tail -n 1 | sed -E 's/.*result: //' || true)
  echo "${result:-started}"
}

# should_hold STATUS STOPPED OUTCOME: whether the job's work volumes are kept.
should_hold() {
  [ "$HOLD" != never ] && [ "$2" != 1 ] && [ "$3" != none ] || return 1
  [ "$HOLD" = always ] || [ "$1" != 0 ] || { [ "$3" != Succeeded ] && [ "$3" != Skipped ]; }
}

# collect NAME VOLUME LISTENER: copies the diagnostics volume into DIAG_DIR/NAME-STAMP through the
# helper container; the host only creates the directory and reads the helper's last line.
collect() {
  local name=$1 volume=$2 listener=$3 stamp partial dest out limit=$DIAG_TIMEOUT image max_file max_job
  [[ $name =~ ^[A-Za-z0-9][A-Za-z0-9._-]*$ ]] || { log "not keeping the diagnostics of $name: odd container name"; return 1; }
  [ "$(podman volume inspect --format '{{index .Labels "soothfast-runner"}}' "$volume" 2>/dev/null)" = 1 ] || { log "no diagnostics volume $volume"; return 1; }
  image=${SOOTHFAST_RUNNER_IMAGE:-soothfast-runner:latest}
  max_file=$(bytes "$DIAG_MAX_FILE")
  max_job=$(bytes "$DIAG_MAX_JOB")
  mkdir -p "$DIAG_DIR"
  chmod 700 "$DIAG_DIR"
  stamp=$(date -u +%Y%m%dT%H%M%SZ)
  partial=$(mktemp -d "$DIAG_DIR/.partial-$name-XXXXXX")
  out=$(timeout --foreground -k 10 "$((limit + 15))" podman run --rm --timeout "$limit" --label "soothfast-runner.helper=$name" \
    --network none --read-only --cap-drop=all --security-opt no-new-privileges --user 0:0 --memory 512m --pids-limit 64 \
    --mount "type=volume,source=$volume,destination=/diag,ro,nosuid,nodev,noexec" \
    --mount "type=bind,source=$partial,destination=/out,rw,nosuid,nodev,noexec" \
    --entrypoint "$diag_helper" "$image" copy "$max_file" "$max_job" "$DIAG_MAX_FILES") || { rm -rf "$partial"; log "the diagnostics helper failed for $name"; return 1; }
  [[ $out =~ (^|$'\n')done\ [0-9]{1,9}\ [0-9]{1,12}\ [0-9]{1,9}$ ]] || { rm -rf "$partial"; log "unexpected output from the diagnostics helper for $name"; return 1; }
  cat "$listener.old" "$listener" 2>/dev/null | tail -c "$(bytes "$LISTENER_MAX")" >"$partial/listener.log" || true
  chmod 600 "$partial/listener.log"
  dest=$DIAG_DIR/$name-$stamp
  [ ! -e "$dest" ] || dest=$dest-$RANDOM
  mv "$partial" "$dest"
}

# finish POOL CONTAINER STATUS STOPPED LISTENER VOLUME...: keeps the diagnostics, then holds or
# removes the volumes.
finish() {
  local pool=$1 name=$2 status=$3 stopped=$4 listener=$5 volume held=0 result stamp i
  shift 5
  load_pool "$pool"
  for ((i = 0; i < 50; i++)); do
    [ ! -e "$listener" ] || [ -e "$listener.done" ] && break
    sleep 0.1
  done
  [ -z "$DIAG_DIR" ] || collect "$name" "$name-diag" "$listener" || true
  result=$(outcome "$listener")
  if should_hold "$status" "$stopped" "$result"; then held=1; fi
  stamp=$(date -u +%Y%m%dT%H%M%SZ)
  for volume in "$@"; do
    if [ "$held" = 1 ] && [[ $volume == *-runner || $volume == *-home ]]; then
      podman volume rename "$volume" "$held_prefix$stamp-$volume" >/dev/null
      log "holding $held_prefix$stamp-$volume (job result: $result, exit $status)"
    else
      podman volume rm "$volume" >/dev/null
    fi
  done
  clean_pool
}

# stamp_epoch STAMP: seconds since the epoch for a 20261204T101500Z stamp.
stamp_epoch() {
  date -u -d "${1:0:4}-${1:4:2}-${1:6:2} ${1:9:2}:${1:11:2}:${1:13:2}" +%s
}

clean_diag() {
  local entry name total size cutoff
  [ -n "$DIAG_DIR" ] && [ -d "$DIAG_DIR" ] || return 0
  find "$DIAG_DIR" -mindepth 1 -maxdepth 1 -type d -name '.partial-*' -mmin +1440 -exec rm -rf {} +
  find "$DIAG_DIR" -mindepth 1 -maxdepth 1 -type d -regextype posix-extended -regex ".*/[A-Za-z0-9][A-Za-z0-9._-]*-$stamp_re(-[0-9]+)?" \
    -mtime "+$DIAG_MAX_AGE_DAYS" -exec rm -rf {} +
  cutoff=$(bytes "$DIAG_MAX_TOTAL")
  while :; do
    total=0
    name=
    while IFS= read -r -d '' entry; do
      entry=${entry#*$'\t'}
      size=$(du -sb -- "$DIAG_DIR/$entry" | cut -f1)
      total=$((total + size))
      [ -n "$name" ] || name=$entry
    done < <(find "$DIAG_DIR" -mindepth 1 -maxdepth 1 -type d -regextype posix-extended -regex ".*/[A-Za-z0-9][A-Za-z0-9._-]*-$stamp_re(-[0-9]+)?" -printf '%T@\t%f\0' | sort -z -n)
    [ "$total" -gt "$cutoff" ] && [ -n "$name" ] || return 0
    log "the diagnostics directory is over its size cap; removing $name"
    rm -rf -- "${DIAG_DIR:?}/$name"
  done
}

# clean_held: removes the pool's held volume sets older than HOLD_MAX_AGE_DAYS, then the oldest beyond HOLD_MAX.
clean_held() {
  local sets set count cutoff stamp volume
  sets=$(podman volume ls -q --filter label=soothfast-runner=1 --filter "label=soothfast-runner.pool=$POOL" |
    { grep -E "^$held_prefix$stamp_re-.+-(runner|home)$" || true; } | sed -E 's/-(runner|home)$//' | sort -u)
  [ -n "$sets" ] || return 0
  cutoff=$(($(date +%s) - HOLD_MAX_AGE_DAYS * 86400))
  count=$(wc -l <<<"$sets")
  for set in $sets; do
    stamp=${set#"$held_prefix"}
    stamp=${stamp:0:16}
    if [ "$(stamp_epoch "$stamp")" -lt "$cutoff" ] || [ "$count" -gt "$HOLD_MAX" ]; then
      log "removing the held volumes $set"
      for volume in "$set-runner" "$set-home"; do
        ! podman volume exists "$volume" || podman volume rm "$volume" >/dev/null || log "could not remove $volume"
      done
      count=$((count - 1))
    fi
  done
}

clean_pool() {
  check_keep
  clean_diag
  clean_held
}

command=${1:-}
[ $# -gt 0 ] && shift
case $command in
  capture) capture "$@" ;;
  finish) finish "$@" ;;
  clean)
    for pool in ${1:-$(pool_names)}; do
      ( load_pool "$pool"; clean_pool )
    done
    ;;
  *)
    echo "usage: $0 clean [POOL]" >&2
    exit 2
    ;;
esac
