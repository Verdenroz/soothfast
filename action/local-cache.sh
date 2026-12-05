#!/usr/bin/env bash
# Keeps a cache directory in $SOOTHFAST_LOCAL_CACHE, the persistent mount of a
# self-hosted runner, in place of actions/cache.
# Usage: local-cache.sh restore NAME DEST | save NAME SRC
set -euo pipefail

root=$SOOTHFAST_LOCAL_CACHE/$GITHUB_REPOSITORY/$2

# Cargo trusts extracted registry sources without re-checking them, so that cache never takes the overlay.
overlay=
if [ -n "${SOOTHFAST_LOCAL_CACHE_OVERLAY:-}" ] && [ "$2" != registry ]; then
  if [ -d "$SOOTHFAST_LOCAL_CACHE_OVERLAY" ] && [ -r "$SOOTHFAST_LOCAL_CACHE_OVERLAY" ]; then
    overlay=$SOOTHFAST_LOCAL_CACHE_OVERLAY/$GITHUB_REPOSITORY/$2
  else
    echo "SOOTHFAST_LOCAL_CACHE_OVERLAY is missing or unreadable; ignored"
  fi
fi

# Generation names are creation times in nanoseconds, so age needs no access times.
stale() {
  local newest
  newest=$(find "$1" -mindepth 1 -maxdepth 1 -type d -name '[0-9]*' -printf '%f\n' | sort | tail -n 1)
  [[ $newest =~ ^[0-9]{10,}$ ]] && [ "${newest%?????????}" -lt "$2" ]
}

# Removes a name whose newest generation predates the cutoff, unless a restore, a save or a
# build in progress holds it.
prune_stale() (
  stale "$1" "$2" || exit 0
  compgen -G "$1/tmp.*" >/dev/null && exit 0
  { exec 8>"$1/lock"; } 2>/dev/null || exit 0
  flock -xn 8 || exit 0
  stale "$1" "$2" || exit 0
  rm -rf "$1"
  echo "removed stale local cache $(basename "$1")"
)

case $1 in
restore)
  from=
  if [ -n "$overlay" ]; then
    if [ -d "$overlay/current" ]; then
      root=$overlay
      from=" from the overlay"
    else
      from=" from the base"
    fi
  fi
  if [ ! -d "$root/current" ]; then
    echo "no local cache $2 to restore"
    exit 0
  fi
  if [ -e "$root/lock" ]; then
    exec 9<"$root/lock"
    flock -s 9
  fi
  mkdir -p "$3"
  cp -a --reflink=auto "$root/current/." "$3"
  echo "restored local cache $2$from"
  ;;
save)
  to=
  if [ -n "$overlay" ] && mkdir -p "$overlay" 2>/dev/null && [ -w "$overlay" ]; then
    root=$overlay
    to=" to the overlay"
  fi
  if ! mkdir -p "$root" 2>/dev/null || [ ! -w "$root" ]; then
    echo "local cache $2 is read only; not saved"
    exit 0
  fi
  mkdir "$root/tmp.$$"
  cp -a --reflink=auto "$3/." "$root/tmp.$$"
  exec 9>"$root/lock"
  flock 9
  gen=$(date +%s%N)
  mv "$root/tmp.$$" "$root/$gen"
  ln -sfn "$gen" "$root/current.$$"
  mv -T "$root/current.$$" "$root/current"
  keep=${SOOTHFAST_LOCAL_CACHE_KEEP:-2}
  if ! [[ $keep =~ ^[1-9][0-9]*$ ]]; then
    echo "SOOTHFAST_LOCAL_CACHE_KEEP=$keep is not a positive integer; keeping 2"
    keep=2
  fi
  if [ -n "$to" ]; then keep=1; fi
  # shellcheck disable=SC2012
  ls -d "$root"/[0-9]* | sort | head -n "-$keep" | xargs -r rm -rf
  max_age=${SOOTHFAST_LOCAL_CACHE_MAX_AGE_DAYS:-30}
  if ! [[ $max_age =~ ^[0-9]+$ ]]; then
    echo "SOOTHFAST_LOCAL_CACHE_MAX_AGE_DAYS=$max_age is not a non-negative integer; using 30"
    max_age=30
  fi
  if [ "$max_age" -gt 0 ] && [ -z "$to" ]; then
    cutoff=$(($(date +%s) - max_age * 86400))
    for name in "$(dirname "$root")"/*/; do
      name=${name%/}
      [ "$name" = "$root" ] || prune_stale "$name" "$cutoff"
    done
  fi
  echo "saved local cache $2$to"
  ;;
esac
