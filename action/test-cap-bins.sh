#!/usr/bin/env bash
# Tests cap-bins.sh with a stub CLI and a cp that can be made to fail.
set -euo pipefail

script=$(cd "$(dirname "$0")" && pwd)/cap-bins.sh
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
real_cp=$(command -v cp)
mkdir "$work/stub"
cat >"$work/stub/cli" <<'S'
#!/usr/bin/env bash
[ "$*" = "cache trim" ] && rm .soothfast/bins/old.bin
S
cat >"$work/stub/cp" <<S
#!/usr/bin/env bash
if [[ " \${CP_FAILS:-} " == *" \$1 "* ]]; then
  mkdir "\$3"
  exit 1
fi
exec "$real_cp" "\$@"
S
chmod +x "$work"/stub/*

check() {
  local what=$1 fails=$2 bins=$3 live=$4
  rm -rf "$work/repo"
  mkdir -p "$work/repo/.soothfast/bins"
  cd "$work/repo"
  touch .soothfast/bins/{old,new}.bin
  CP_FAILS=$fails CLI=$work/stub/cli PATH="$work/stub:$PATH" "$script" >/dev/null
  local got_bins got_live
  got_bins=$(find .soothfast/bins -type f -printf '%P ' | tr ' ' '\n' | sort | xargs)
  got_live=$(if [ -d .soothfast-bins-live ]; then find .soothfast-bins-live -type f -printf '%P ' | tr ' ' '\n' | sort | xargs; else echo none; fi)
  if [ "$got_bins" != "$bins" ] || [ "$got_live" != "$live" ] || [ -e .soothfast-bins-live.tmp ]; then
    echo "FAIL $what: bins '$got_bins', live '$got_live'" >&2
    exit 1
  fi
  echo "ok $what"
}

check "a trimmed save keeps the whole store aside" "" "new.bin" "new.bin old.bin"
check "a failed hard link falls back to a copy" "-al" "new.bin" "new.bin old.bin"
check "a failed copy leaves the store alone" "-al -a" "new.bin old.bin" "none"
