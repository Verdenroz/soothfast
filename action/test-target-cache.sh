#!/usr/bin/env bash
# Proves the cross-run reuse of workspace members: after a fresh checkout over
# a cached target, restore-mtimes.sh lets cargo skip an unchanged member and
# still rebuilds a changed one and its dependents, even when the change's
# commit is older than the cached artifacts.
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
# shellcheck source=action/guard.sh
source "$here/guard.sh"
guard_start
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
export CARGO_TARGET_DIR=$work/target CARGO_INCREMENTAL=0
export GIT_AUTHOR_NAME=t GIT_AUTHOR_EMAIL=t@t GIT_COMMITTER_NAME=t GIT_COMMITTER_EMAIL=t@t
origin=$work/origin
src=$work/src

commit() {
  git -C "$origin" add -A
  GIT_AUTHOR_DATE=$2 GIT_COMMITTER_DATE=$2 git -C "$origin" commit -qm "$1"
}

mkdir -p "$origin"
git -C "$origin" init -q
cd "$origin"
printf '[workspace]\nmembers = ["leaf", "mid", "side", "app"]\nresolver = "2"\n' >Cargo.toml
printf 'target\n' >.gitignore
for crate in leaf mid side app; do
  mkdir -p "$crate/src"
  deps=
  case $crate in
  mid) deps='leaf = { path = "../leaf" }' ;;
  app) deps=$'mid = { path = "../mid" }\nside = { path = "../side" }' ;;
  esac
  printf '[package]\nname = "%s"\nversion = "0.0.0"\nedition = "2021"\n\n[dependencies]\n%s\n' "$crate" "$deps" >"$crate/Cargo.toml"
  echo "pub fn $crate() -> u32 { 1 }" >"$crate/src/lib.rs"
done
echo 'pub fn mid() -> u32 { include_str!("données.txt").trim().parse().unwrap() }' >mid/src/lib.rs
echo 1 >mid/src/données.txt
commit base 2020-01-01T00:00:00
base=$(git rev-parse HEAD)
echo 2 >mid/src/données.txt
commit change 2020-01-02T00:00:00
change=$(git rev-parse HEAD)
echo "pub fn side() -> u32 { 2 }" >side/src/lib.rs
commit later 2020-01-03T00:00:00
later=$(git rev-parse HEAD)

# A fresh checkout at the same path, as CI has after restoring a cache.
checkout() {
  rm -rf "$src"
  git clone -q --no-checkout "$origin" "$src"
  git -C "$src" checkout -q --detach "$1"
}

# Prints the crates cargo compiled, sorted.
built() {
  (cd "$src" && cargo build --release --workspace 2>&1) |
    sed -n 's/^ *Compiling \([a-z]*\) .*/\1/p' | sort | tr '\n' ' '
}

expect() {
  guard_mark "$1"
  if [ "$2" != "$3" ]; then
    echo "FAIL $1: built [$2], want [$3]" >&2
    exit 1
  fi
  echo "ok   $1: built [$2]"
}

checkout "$base"
built >/dev/null
sleep 1

checkout "$base"
expect "fresh checkout rebuilds every member without the restore" "$(built)" "app leaf mid side "

sleep 1
checkout "$base"
BASE=$base DIR=$src "$here/restore-mtimes.sh"
expect "unchanged members are skipped" "$(built)" ""

cp -a "$CARGO_TARGET_DIR" "$work/target-at-base"
checkout "$change"
BASE=$base DIR=$src "$here/restore-mtimes.sh"
expect "a changed member and its dependents rebuild" "$(built)" "app mid "

rm -rf "$CARGO_TARGET_DIR"
mv "$work/target-at-base" "$CARGO_TARGET_DIR"
checkout "$later"
BASE=$base DIR=$src "$here/restore-mtimes.sh"
expect "every change since the cache commit rebuilds" "$(built)" "app mid side "

# Units the build never read go; the ones it used stay, so the next build
# still skips them. Needs a filesystem that records access times.
ghost=$CARGO_TARGET_DIR/release/build/ghost/0000000000000000
mkdir -p "$ghost/fingerprint"
echo x >"$ghost/fingerprint/lib-ghost"
touch -d 2000-01-01 "$ghost/fingerprint/lib-ghost"
young=$CARGO_TARGET_DIR/release/build/young/0000000000000000
mkdir -p "$young/fingerprint"
echo x >"$young/fingerprint/lib-young"
tar -C "$work" -cf "$work/target.tar" target
rm -rf "$CARGO_TARGET_DIR"
tar -C "$work" -xf "$work/target.tar"
DIR=$CARGO_TARGET_DIR/release "$here/reset-atimes.sh"
touch "$work/stamp"
sleep 1
checkout "$later"
BASE=$later DIR=$src "$here/restore-mtimes.sh"
built >/dev/null
pruned=$(DIR=$CARGO_TARGET_DIR/release STAMP=$work/stamp "$here/prune-target.sh")
if [ -n "$pruned" ]; then
  echo "skip pruning: $pruned"
else
  expect "a unit the build did not read is pruned" "$([ -d "$ghost" ] && echo kept || echo gone)" gone
  expect "a recently written unit the build did not read is pruned" "$([ -d "$young" ] && echo kept || echo gone)" gone
  expect "the units it read are kept" "$(built)" ""

  old=$CARGO_TARGET_DIR/release/build/old/0000000000000000
  mkdir -p "$old/fingerprint" "$CARGO_TARGET_DIR/release/.fingerprint"
  echo x >"$old/fingerprint/lib-old"
  touch -a -d @0 "$old/fingerprint/lib-old"
  DIR=$CARGO_TARGET_DIR/release STAMP=$work/stamp "$here/prune-target.sh" >/dev/null
  expect "the layout with a .fingerprint dir is not pruned" "$([ -d "$old" ] && echo kept || echo gone)" kept
fi

# A pull request's temporary merge commit does not exist on the next run, so
# BASE names nothing there; the saved tree still finds the changed file.
rm -rf "$CARGO_TARGET_DIR"
checkout "$later"
built >/dev/null
git -C "$src" ls-tree -r -z HEAD >"$work/manifest"
cp -a "$CARGO_TARGET_DIR" "$work/target-at-later"
sleep 1
GIT_AUTHOR_DATE=2020-01-04T00:00:00 GIT_COMMITTER_DATE=2020-01-04T00:00:00 git -C "$origin" commit -q --allow-empty -m "merge one"
echo "pub fn leaf() -> u32 { 3 }" >"$origin/leaf/src/lib.rs"
commit "merge two" 2020-01-05T00:00:00
merged=$(git -C "$origin" rev-parse HEAD)
gone=0000000000000000000000000000000000000000

checkout "$merged"
BASE=$gone DIR=$src "$here/restore-mtimes.sh"
expect "a base commit that does not exist rebuilds every member" "$(built)" "app leaf mid side "

rm -rf "$CARGO_TARGET_DIR"
cp -a "$work/target-at-later" "$CARGO_TARGET_DIR"
checkout "$merged"
MANIFEST=$work/manifest BASE=$gone DIR=$src "$here/restore-mtimes.sh"
expect "a manifest rebuilds only the changed member and its dependents" "$(built)" "app leaf mid "

rm -rf "$CARGO_TARGET_DIR"
cp -a "$work/target-at-later" "$CARGO_TARGET_DIR"
checkout "$later"
MANIFEST=$work/manifest BASE=$gone DIR=$src "$here/restore-mtimes.sh"
expect "an unchanged tree under another commit is skipped" "$(built)" ""
guard_finish
