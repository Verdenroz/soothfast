#!/usr/bin/env bash
# Deletes the units of a cargo target dir that a build did not read or write,
# so every unit left was checked by cargo at the commit that build ran at.
# Cargo reads a unit's fingerprint to find it fresh, so a file read since STAMP
# belongs to a unit the build used, and one written since belongs to a unit it
# compiled. Without access times nothing is told apart, so nothing is deleted;
# nor on the layout with a top-level .fingerprint dir, whose build script
# output dirs a build does not read.
# Inputs: DIR (the profile dir, e.g. target/release), STAMP (a file touched
# before the build).
set -euo pipefail

probe=$(mktemp -p "$DIR")
trap 'rm -f "$probe"' EXIT
echo x >"$probe"
touch -d @946684800 "$probe"
cat "$probe" >/dev/null
if [ "$(stat -c %X "$probe")" -le 946684800 ]; then
  echo "access times are not recorded here; target not pruned"
  exit 0
fi

if [ -d "$DIR/.fingerprint" ]; then
  echo "target uses the per-profile fingerprint layout; target not pruned"
  exit 0
fi

for unit in "$DIR"/build/*/*/; do
  [ -d "$unit/fingerprint" ] || continue
  if [ -z "$(find "$unit" -type f \( -anewer "$STAMP" -o -newer "$STAMP" \) -print -quit)" ]; then
    rm -rf "$unit"
  fi
done
find "$DIR/build" -mindepth 1 -maxdepth 1 -type d -empty -delete
