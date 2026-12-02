#!/usr/bin/env bash
# Deletes the units of a cargo target dir that a build did not read and that
# no build has written for AGE_DAYS. Cargo reads a unit's fingerprint to find
# it fresh, so a file read since STAMP belongs to a unit the build used, and
# one written since belongs to a unit it compiled. Without access times
# nothing is told apart, so nothing is deleted.
# Inputs: DIR (the profile dir, e.g. target/release), STAMP (a file touched
# before the build), AGE_DAYS (default 7).
set -euo pipefail

probe=$(mktemp -p "$DIR")
trap 'rm -f "$probe"' EXIT
echo x >"$probe"
touch -d 2000-01-01 "$probe"
cat "$probe" >/dev/null
if [ "$(stat -c %X "$probe")" -le 946684800 ]; then
  echo "access times are not recorded here; target not pruned"
  exit 0
fi

for unit in "$DIR"/build/*/*/; do
  [ -d "$unit" ] || continue
  if [ -z "$(find "$unit" -type f \( -anewer "$STAMP" -o -newer "$STAMP" -o -mtime "-${AGE_DAYS:-7}" \) -print -quit)" ]; then
    rm -rf "$unit"
  fi
done
find "$DIR/build" -mindepth 1 -maxdepth 1 -type d -empty -delete
