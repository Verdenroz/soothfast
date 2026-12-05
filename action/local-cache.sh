#!/usr/bin/env bash
# Keeps a cache directory in $SOOTHFAST_LOCAL_CACHE, the persistent mount of a
# self-hosted runner, in place of actions/cache.
# Usage: local-cache.sh restore NAME DEST | save NAME SRC
set -euo pipefail

root=$SOOTHFAST_LOCAL_CACHE/$GITHUB_REPOSITORY/$2

case $1 in
restore)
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
  echo "restored local cache $2"
  ;;
save)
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
  # shellcheck disable=SC2012
  ls -d "$root"/[0-9]* | sort | head -n "-$keep" | xargs -r rm -rf
  echo "saved local cache $2"
  ;;
esac
