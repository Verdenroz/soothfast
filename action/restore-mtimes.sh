#!/usr/bin/env bash
# Sets every tracked file's mtime to the time of the last commit that touched
# it. Cargo decides a path dependency is fresh by comparing its source mtimes
# with its artifacts, and a checkout stamps every file with the clone time.
# A file that differs from the cached target's tree gets the current time
# instead, so it is newer than every cached artifact whatever its commit date
# says. The tree is MANIFEST, a `git ls-tree -r -z HEAD` taken when the target
# was saved, which needs no history; else BASE, the commit it was built at.
# Inputs: MANIFEST (a file) or BASE (without either there is no cached target,
# so nothing is touched), DIR (default: the current directory).
set -euo pipefail

[ -z "${MANIFEST:-}" ] || MANIFEST=$(realpath -m "$MANIFEST")
cd "${DIR:-.}"
if [ ! -f "${MANIFEST:-}" ]; then
  MANIFEST=
  [ -n "${BASE:-}" ] || exit 0
fi
if [ "$(git rev-parse --is-shallow-repository)" = true ]; then
  echo "::warning::shallow checkout: files outside the fetched history keep their checkout mtimes and rebuild"
fi
changed=$(mktemp)
trap 'rm -f "$changed"' EXIT
if [ -n "$MANIFEST" ]; then
  declare -A was=() now_has=()
  while IFS= read -r -d '' entry; do
    was[${entry#*$'\t'}]=${entry%%$'\t'*}
  done <"$MANIFEST"
  while IFS= read -r -d '' entry; do
    path=${entry#*$'\t'}
    now_has[$path]=1
    [ "${was[$path]:-}" = "${entry%%$'\t'*}" ] || printf '%s\0' "$path"
  done < <(git ls-tree -r -z HEAD) >"$changed"
  for path in "${!was[@]}"; do
    [ -n "${now_has[$path]:-}" ] || printf '%s\0' "$path" >>"$changed"
  done
elif git cat-file -e "$BASE^{commit}" 2>/dev/null; then
  git diff -z --name-only --no-renames "$BASE" HEAD >"$changed"
else
  git ls-files -z >"$changed"
fi

now=$(date +%s)
paths=()
flush() {
  [ "${#paths[@]}" -eq 0 ] || printf '%s\0' "${paths[@]}" | xargs -0 touch -c -d "@$1" --
  paths=()
}

declare -A skip=()
while IFS= read -r -d '' path; do
  skip[$path]=1
done <"$changed"
mapfile -d '' -t paths <"$changed"
flush "$now"

# With -z, git ends each commit header with a NUL and a newline, so the first
# path after a header carries a leading newline.
stamp=$now
header=
while IFS= read -r -d '' path; do
  if [[ $path == $'\001'* ]]; then
    flush "$stamp"
    stamp=${path#$'\001'}
    header=1
    continue
  fi
  if [ -n "$header" ]; then
    path=${path#$'\n'}
    header=
  fi
  [ -z "$path" ] || [ -n "${skip[$path]:-}" ] && continue
  skip[$path]=1
  paths+=("$path")
done < <(git log -z --format=%x01%ct --name-only --no-renames HEAD)
flush "$stamp"
