#!/usr/bin/env bash
# Sets every tracked file's mtime to the time of the last commit that touched
# it. Cargo decides a path dependency is fresh by comparing its source mtimes
# with its artifacts, and a checkout stamps every file with the clone time.
# A file that differs from BASE, the commit the cached target was built at,
# gets the current time instead, so it is newer than every cached artifact
# whatever its commit date says.
# Inputs: BASE (without it there is no cached target, so nothing is touched),
# DIR (default: the current directory).
set -euo pipefail

cd "${DIR:-.}"
[ -n "${BASE:-}" ] || exit 0
if [ "$(git rev-parse --is-shallow-repository)" = true ]; then
  echo "::warning::shallow checkout: files outside the fetched history keep their checkout mtimes and rebuild"
fi
changed=$(mktemp)
trap 'rm -f "$changed"' EXIT
if git cat-file -e "$BASE^{commit}" 2>/dev/null; then
  git diff --name-only --no-renames "$BASE" HEAD >"$changed"
else
  git ls-files >"$changed"
fi

now=$(date +%s)
paths=()
flush() {
  [ "${#paths[@]}" -eq 0 ] || printf '%s\n' "${paths[@]}" | xargs -d '\n' touch -c -d "@$1" --
  paths=()
}

mapfile -t paths <"$changed"
flush "$now"

stamp=$now
while IFS= read -r line; do
  if [[ $line == $'\001'* ]]; then
    flush "$stamp"
    stamp=${line#$'\001'}
  else
    paths+=("$line")
  fi
done < <(
  git -c core.quotepath=off log --format=%x01%ct --name-only --no-renames HEAD |
    awk -v changed="$changed" '
      BEGIN { while ((getline p < changed) > 0) skip[p] = 1 }
      /^\001/ || (NF && !($0 in skip) && !($0 in seen)) { seen[$0] = 1; print }
    '
)
flush "$stamp"
