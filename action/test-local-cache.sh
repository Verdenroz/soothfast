#!/usr/bin/env bash
# Proves local-cache.sh: restoring nothing, a round trip that keeps mtimes,
# generations swapped and pruned, a read-only mount left alone, and
# concurrent saves leaving a valid current, stale names pruned by age, and an
# overlay root that takes saves and is preferred on restore.
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
# shellcheck source=action/guard.sh
source "$here/guard.sh"
guard_start
work=$(mktemp -d)
trap 'chmod -R u+w "$work"; rm -rf "$work"' EXIT
export SOOTHFAST_LOCAL_CACHE=$work/cache GITHUB_REPOSITORY=o/r
unset SOOTHFAST_LOCAL_CACHE_OVERLAY
store=$SOOTHFAST_LOCAL_CACHE/o/r/t
cache=$here/local-cache.sh

expect() {
  guard_mark "$1"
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

repo=$SOOTHFAST_LOCAL_CACHE/o/r
rm -rf "$repo"
now=$(date +%s)
aged() { # NAME DAYS_OLD: a name whose only generation is that old
  mkdir -p "$repo/$1/$((now - $2 * 86400))000000000"
  ln -s "$((now - $2 * 86400))000000000" "$repo/$1/current"
}
aged old 40
aged fresh 10
aged mixed 40
mkdir "$repo/mixed/$((now - 5 * 86400))000000000"
aged busy 40
aged building 40
mkdir "$repo/building/tmp.1"
mkdir "$repo/empty"
aged boundary 29
"$cache" save t "$work/src" >/dev/null
for name in old fresh mixed busy building empty boundary; do
  echo "$name $([ -d "$repo/$name" ] && echo kept || echo gone)"
done >"$work/stale.out"
expect "a name older than 30 days is removed" "$(grep '^old ' "$work/stale.out")" "old gone"
expect "a name used within 30 days is kept" "$(grep -E '^(fresh|boundary) ' "$work/stale.out" | tr '\n' ' ')" "fresh kept boundary kept "
expect "a name with one recent generation is kept" "$(grep '^mixed ' "$work/stale.out")" "mixed kept"
expect "a name with a build in progress is kept" "$(grep '^building ' "$work/stale.out")" "building kept"
expect "a name without generations is kept" "$(grep '^empty ' "$work/stale.out")" "empty kept"
expect "the saved name survives the pruning" "$(cat "$repo/t/current/sub/b")" two

aged busy 40
( exec 8>"$repo/busy/lock"; flock -x 8; sleep 5 ) &
holder=$!
sleep 1
"$cache" save t "$work/src" >/dev/null
expect "a name another process holds is skipped" "$([ -d "$repo/busy" ] && echo kept || echo gone)" kept
kill "$holder" 2>/dev/null || true
wait "$holder" 2>/dev/null || true

for days in 0 x; do
  aged old 40
  SOOTHFAST_LOCAL_CACHE_MAX_AGE_DAYS=$days "$cache" save t "$work/src" >/dev/null
  case $days in
  0) expect "max age 0 keeps every name" "$([ -d "$repo/old" ] && echo kept || echo gone)" kept ;;
  x) expect "an invalid max age falls back to 30 days" "$([ -d "$repo/old" ] && echo kept || echo gone)" gone ;;
  esac
done
aged old 40
SOOTHFAST_LOCAL_CACHE_MAX_AGE_DAYS=60 "$cache" save t "$work/src" >/dev/null
expect "a longer max age keeps a 40 day old name" "$([ -d "$repo/old" ] && echo kept || echo gone)" kept
SOOTHFAST_LOCAL_CACHE_MAX_AGE_DAYS=7 "$cache" save t "$work/src" >/dev/null
expect "a shorter max age removes a 10 day old name" "$([ -d "$repo/fresh" ] && echo kept || echo gone)" gone

overlay=$work/overlay
ov=$overlay/o/r
mkdir -p "$overlay"
export SOOTHFAST_LOCAL_CACHE_OVERLAY=$overlay
rm -rf "$repo"
mkdir "$work/b" "$work/o"
echo base >"$work/b/x"
echo over >"$work/o/x"
unset SOOTHFAST_LOCAL_CACHE_OVERLAY
"$cache" save t "$work/b" >/dev/null
export SOOTHFAST_LOCAL_CACHE_OVERLAY=$overlay

expect "restore falls back to the base without the name" "$("$cache" restore t "$work/r1")" "restored local cache t from the base"
expect "the base content is restored" "$(cat "$work/r1/x")" base

"$cache" save t "$work/o" >/dev/null
expect "a save lands in the overlay" "$(cat "$ov/t/current/x")" over
expect "a save leaves the base unchanged" "$(cat "$repo/t/current/x")" base
expect "restore prefers the overlay" "$("$cache" restore t "$work/r2")" "restored local cache t from the overlay"
expect "the overlay content is restored" "$(cat "$work/r2/x")" over

for _ in 1 2 3; do "$cache" save t "$work/o" >/dev/null; done
expect "the overlay keeps one generation" "$(find "$ov/t" -mindepth 1 -maxdepth 1 -type d | wc -l)" 1
SOOTHFAST_LOCAL_CACHE_KEEP=3 "$cache" save t "$work/o" >/dev/null
expect "the overlay ignores the keep setting" "$(find "$ov/t" -mindepth 1 -maxdepth 1 -type d | wc -l)" 1

aged old 40
"$cache" save t "$work/o" >/dev/null
expect "the overlay save does not age out names" "$([ -d "$repo/old" ] && echo kept || echo gone)" kept

"$cache" save registry "$work/o" >/dev/null
expect "registry is saved to the base only" "$([ -d "$ov/registry" ] && echo overlay || echo none) $([ -d "$repo/registry" ] && echo base)" "none base"
"$cache" restore registry "$work/r3" >/dev/null
expect "registry restores from the base" "$(cat "$work/r3/x")" over

if [ "$(id -u)" != 0 ]; then
  rm -rf "$ov"
  chmod -R a-w "$overlay"
  "$cache" save t "$work/o" >/dev/null
  chmod -R u+w "$overlay"
  expect "a read-only overlay saves to the base" "$(cat "$repo/t/current/x") $([ -d "$ov/t" ] && echo overlay || echo none)" "over none"
  chmod -R a-w "$repo"
  out=$("$cache" save registry "$work/o")
  chmod -R u+w "$repo"
  expect "registry with a read-only base is a no-op" "$out" "local cache registry is read only; not saved"
fi

export SOOTHFAST_LOCAL_CACHE_OVERLAY=$work/missing
expect "a missing overlay is ignored with a notice" "$("$cache" restore t "$work/r4")" $'SOOTHFAST_LOCAL_CACHE_OVERLAY is missing or unreadable; ignored\nrestored local cache t'
unset SOOTHFAST_LOCAL_CACHE_OVERLAY
expect "an unset overlay restores with the plain message" "$("$cache" restore t "$work/r5")" "restored local cache t"
guard_finish
