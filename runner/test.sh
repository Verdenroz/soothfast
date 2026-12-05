#!/usr/bin/env bash
# Offline tests for the label-clash check and the heartbeat, with curl stubbed. Needs bash and jq.
# shellcheck disable=SC2317,SC2329
set -euo pipefail

dir=$(cd "$(dirname "$0")" && pwd)
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
failed=0

check() {
  local name=$1
  shift
  if ( "$@" ) >/dev/null 2>&1; then
    echo "ok   $name"
  else
    echo "FAIL $name"
    failed=1
  fi
}

mkdir -p "$work/bin" "$work/cfg/pools"
echo token-a >"$work/token-a"
echo token-b >"$work/token-b"
printf 'SOOTHFAST_RUNNER_REPO=o/a\nSOOTHFAST_RUNNER_TOKEN_FILE=%s\nSOOTHFAST_RUNNER_NAME_PREFIX=sf-h\n' "$work/token-a" >"$work/cfg/env"
printf 'SOOTHFAST_RUNNER_REPO=o/b\nSOOTHFAST_RUNNER_TOKEN_FILE=%s\nSOOTHFAST_RUNNER_HEARTBEAT_VAR=SOOTHFAST_RUNNERS_B\n' "$work/token-b" >"$work/cfg/pools/second.env"

cat >"$work/bin/curl" <<'EOF'
#!/usr/bin/env bash
args=("$@")
url=${args[${#args[@]}-1]}
for i in "${!args[@]}"; do
  [ "${args[$i]}" = -d ] && body=${args[$((i + 1))]} || true
  case ${args[$i]} in https://*) url=${args[$i]} ;; esac
done
repo=$(sed -E 's|.*/repos/([^/]+/[^/]+)/.*|\1|' <<<"$url")
case $url in
  */actions/runners*)
    if [ "$repo" = o/b ]; then
      [ -z "${FAIL_B:-}" ] || { echo "curl: (22) 500" >&2; exit 22; }
      [ -z "${EMPTY_B:-}" ] || { echo '{"runners":[]}'; exit 0; }
      echo '{"runners":[{"name":"sf-h-second-pr-1-ab","status":"online","labels":[{"name":"self-hosted"},{"name":"soothfast"}]}]}'
    else
      echo '{"runners":[{"name":"sf-h-default-trusted-1-cd","status":"online","labels":[{"name":"self-hosted"},{"name":"soothfast-trusted"}]}]}'
    fi ;;
  *) jq -r --arg repo "$repo" '"\($repo) \(.name) \(.value)"' <<<"$body" >>"$HEARTBEAT_LOG" ;;
esac
EOF
chmod +x "$work/bin/curl"

heartbeat() {
  : >"$work/log"
  PATH=$work/bin:$PATH HEARTBEAT_LOG=$work/log SOOTHFAST_RUNNER_CONFIG_DIR=$work/cfg "$dir/heartbeat.sh" "$@"
}

publishes_each_repository() {
  heartbeat &&
    grep -q '^o/a SOOTHFAST_RUNNERS {.*"labels":\[\["self-hosted","soothfast-trusted"\]\]}$' "$work/log" &&
    grep -q '^o/b SOOTHFAST_RUNNERS_B {.*"labels":\[\["self-hosted","soothfast"\]\]}$' "$work/log"
}

failing_repository_is_named() {
  local out
  out=$(FAIL_B=1 heartbeat 2>&1) && return 1
  grep -q 'failed for: o/b' <<<"$out" &&
    grep -q '^o/a ' "$work/log" &&
    ! grep -q '^o/b ' "$work/log"
}

empty_repository_is_named() {
  local out
  out=$(EMPTY_B=1 heartbeat 2>&1) && return 1
  grep -q 'failed for: o/b' <<<"$out" &&
    grep -q '^o/a ' "$work/log"
}

stop_writes_every_repository() {
  heartbeat stop &&
    grep -q '^o/a SOOTHFAST_RUNNERS {"t":0,"labels":\[\]}$' "$work/log" &&
    grep -q '^o/b SOOTHFAST_RUNNERS_B {"t":0,"labels":\[\]}$' "$work/log"
}

labels_across_repositories() {
  SOOTHFAST_RUNNER_CONFIG_DIR=$work/cfg
  export SOOTHFAST_RUNNER_CONFIG_DIR
  # shellcheck source=runner/lib.sh
  source "$dir/lib.sh" &&
    check_labels
}

labels_within_repository() {
  local out
  SOOTHFAST_RUNNER_CONFIG_DIR=$work/cfg
  export SOOTHFAST_RUNNER_CONFIG_DIR
  printf 'SOOTHFAST_RUNNER_REPO=o/a\n' >"$work/cfg/pools/third.env"
  # shellcheck source=runner/lib.sh
  source "$dir/lib.sh" &&
    ! out=$(check_labels 2>&1) &&
    grep -q 'share the labels .* in o/a' <<<"$out"
}

check "heartbeat publishes each repository's own label sets" publishes_each_repository
check "a failing repository does not stop the others and is named" failing_repository_is_named
check "a repository with no runner online is named and the others still publish" empty_repository_is_named
check "stop writes the stop value to every repository" stop_writes_every_repository
check "pools of different repositories may share labels" labels_across_repositories
check "pools of one repository sharing labels are refused" labels_within_repository

exit "$failed"
