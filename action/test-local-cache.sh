#!/usr/bin/env bash
# Proves local-cache.sh: restoring nothing, a round trip that keeps mtimes,
# generations swapped and pruned, a read-only mount left alone, and
# concurrent saves leaving a valid current.
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
work=$(mktemp -d)
trap 'chmod -R u+w "$work"; rm -rf "$work"' EXIT
export SOOTHFAST_LOCAL_CACHE=$work/cache GITHUB_REPOSITORY=o/r
store=$SOOTHFAST_LOCAL_CACHE/o/r/t
cache=$here/local-cache.sh

expect() {
  if [ "$2" != "$3" ]; then
    echo "FAIL $1: got [$2], want [$3]" >&2
    exit 1
  fi
  echo "ok   $1"
}

generations() { find "$store" -mindepth 1 -maxdepth 1 -type d | wc -l; }

mkdir -p "$work/src/sub" "$SOOTHFAST_LOCAL_CACHE"
echo one >"$work/src/a"
echo two >"$work/src/sub/b"
touch -d 2001-02-03T04:05:06 "$work/src/a"

"$cache" restore t "$work/empty" >/dev/null
expect "restore with nothing present creates nothing" "$([ -e "$work/empty" ] && echo made || echo none)" none

"$cache" save t "$work/src" >/dev/null
"$cache" restore t "$work/out" >/dev/null
expect "a round trip keeps contents" "$(cat "$work/out/a" "$work/out/sub/b")" $'one\ntwo'
expect "a round trip keeps mtimes" "$(stat -c %Y "$work/out/a")" "$(stat -c %Y "$work/src/a")"

first=$(readlink "$store/current")
echo three >"$work/src/c"
"$cache" save t "$work/src" >/dev/null
second=$(readlink "$store/current")
expect "a second save moves current to a new generation" "$([ "$first" != "$second" ] && [ -d "$store/$first" ] && echo yes)" yes
expect "current holds the second save" "$(cat "$store/current/c")" three

"$cache" save t "$work/src" >/dev/null
expect "a third save prunes to two generations" "$(generations)" 2
expect "the first generation is the one pruned" "$([ -d "$store/$first" ] && echo kept || echo gone)" gone

if [ "$(id -u)" != 0 ]; then
  before=$(readlink "$store/current")
  chmod -R a-w "$SOOTHFAST_LOCAL_CACHE"
  "$cache" save t "$work/src" >/dev/null
  expect "a read-only cache is left unchanged" "$(readlink "$store/current") $(generations)" "$before 2"
  chmod -R u+w "$SOOTHFAST_LOCAL_CACHE"
fi

for _ in 1 2 3 4; do "$cache" save t "$work/src" >/dev/null & done
wait
expect "concurrent saves leave a valid current" "$(cat "$store/current/sub/b")" two
expect "concurrent saves leave two generations" "$(generations)" 2

mkdir -p "$work/big"
for i in $(seq 200); do head -c 100000 /dev/zero >"$work/big/$i"; done
"$cache" save t "$work/big" >/dev/null
"$cache" restore t "$work/restored" >/dev/null &
for _ in 1 2; do "$cache" save t "$work/src" >/dev/null & done
wait
expect "a restore racing two saves is complete" "$(find "$work/restored" -type f | wc -l)" 200

for keep in 1 3; do
  rm -rf "$store"
  for _ in 1 2 3 4 5; do SOOTHFAST_LOCAL_CACHE_KEEP=$keep "$cache" save t "$work/src" >/dev/null; done
  expect "keep=$keep leaves $keep generations" "$(generations)" "$keep"
done
for keep in 0 x -1 ""; do
  rm -rf "$store"
  for _ in 1 2 3 4; do SOOTHFAST_LOCAL_CACHE_KEEP=$keep "$cache" save t "$work/src" >/dev/null; done
  expect "keep=[$keep] falls back to two generations" "$(generations)" 2
done
