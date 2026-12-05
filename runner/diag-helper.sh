#!/usr/bin/env bash
# Runs in a throwaway container with no network. Copies the runner's _diag volume, which a job can
# write to, into the directory the host mounted at /out. Regular files only, never through a link,
# with every name checked and the sizes capped; each copy is mode 0600 and each directory 0700.
# The host reads only the last line, which says how much was copied. `size` instead prints how
# much disk a volume mounted read-only at /v uses, and fails when anything in it cannot be read.
# Usage: diag-helper.sh copy MAX_FILE MAX_JOB MAX_FILES | size
set -euo pipefail
umask 077

if [ "${1:-}" = size ]; then
  tree=${DIAG_SRC:-/v}
  [ -d "$tree" ] && [ ! -L "$tree" ]
  used=$(du -s -x --block-size=1 -- "$tree" | cut -f1)
  echo "size $used"
  exit 0
fi

src=${DIAG_SRC:-/diag}
out=${DIAG_OUT:-/out}
part='[A-Za-z0-9_][A-Za-z0-9._-]{0,127}'
path_re="^$part(/$part){0,2}\$"

[ "${1:-}" = copy ] || { echo "unknown command ${1:-}" >&2; exit 2; }
max_file=$2 max_job=$3 max_files=$4
[[ $max_file =~ ^[0-9]{1,12}$ && $max_job =~ ^[0-9]{1,12}$ && $max_files =~ ^[0-9]{1,9}$ ]]
[ -d "$src" ] && [ ! -L "$src" ]

files=0 bytes=0 skipped=0
# lists at most ten times the file cap of entries, whatever the tree holds
while IFS= read -r -d '' record; do
  size=${record##*$'\t'}
  rel=${record%$'\t'*}
  [[ $size =~ ^[0-9]{1,12}$ ]] || { skipped=$((skipped + 1)); continue; }
  ok=0
  [[ $rel =~ $path_re ]] && ok=1
  keep=$((size > max_file ? max_file : size))
  if [ "$ok" = 0 ] || [ "$files" -ge "$max_files" ] || [ $((bytes + keep)) -gt "$max_job" ]; then
    skipped=$((skipped + 1))
    continue
  fi
  [ "${rel%/*}" = "$rel" ] || mkdir -p -- "$out/${rel%/*}"
  if tail -c "$keep" -- "$src/$rel" >"$out/$rel" 2>/dev/null; then
    chmod 0600 -- "$out/$rel"
    files=$((files + 1))
    bytes=$((bytes + keep))
  else
    rm -f -- "$out/$rel"
    skipped=$((skipped + 1))
  fi
done < <(find -P "$src" -mindepth 1 -maxdepth 3 -type f -printf '%P\t%s\0' | head -z -n "$((max_files * 10))" | sort -rz)
echo "done $files $bytes $skipped"
