#!/usr/bin/env bash
# Trim .soothfast/bins to its budget for a cache save, keeping the whole store
# in .soothfast-bins-live for the step after the save to put back. Without room
# for a copy the store is left alone and saved as it is.
# Inputs: CLI, the cargo-soothfast binary.
set -euo pipefail

bins=.soothfast/bins
live=.soothfast-bins-live
copy=$live.tmp

[ -d "$bins" ] || exit 0
rm -rf "$live" "$copy"
if cp -al "$bins" "$copy" 2>/dev/null || { rm -rf "$copy" && cp -a "$bins" "$copy"; }; then
  mv "$copy" "$live"
  "$CLI" cache trim || echo "::warning::saving the bench executables untrimmed"
else
  rm -rf "$copy"
  echo "::warning::no room to trim the bench executables; saving them untrimmed"
fi
