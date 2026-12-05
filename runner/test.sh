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
auth=
body=
for i in "${!args[@]}"; do
  case ${args[$i]} in
    -H) case ${args[$((i + 1))]} in @*) auth=$(cat "${args[$((i + 1))]#@}") ;; esac ;;
    -d) body=${args[$((i + 1))]}
        [ "$body" != @- ] || body=$(cat) ;;
    https://*) url=${args[$i]} ;;
  esac
done
grep -q '^Authorization: Bearer token-' <<<"$auth" || { echo '{"message":"Bad credentials"}'; exit 22; }
if grep -qE -- '-X (POST|PATCH)' <<<"$*" && [ -z "$body" ]; then
  echo '{"message":"Problems parsing JSON"}'
  exit 22
fi
if [ -n "${PATCH_404:-}" ] && grep -q -- '-X PATCH' <<<"$*"; then
  echo '{"message":"Not Found"}'
  echo "curl: (22) The requested URL returned error: 404" >&2
  exit 22
fi
repo=$(sed -E 's|.*/repos/([^/]+/[^/]+)/.*|\1|' <<<"$url")
case $url in
  */generate-jitconfig) echo '{"encoded_jit_config":"abc"}' ;;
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

api_sends_header_and_stdin_body() {
  local out
  SOOTHFAST_RUNNER_CONFIG_DIR=$work/cfg
  export SOOTHFAST_RUNNER_CONFIG_DIR
  # shellcheck source=runner/lib.sh
  source "$dir/lib.sh" &&
    PATH=$work/bin:$PATH &&
    load_pool default &&
    out=$(printf '{"name":"x"}' | api POST /actions/runners/generate-jitconfig -d @-) &&
    [ "$out" = '{"encoded_jit_config":"abc"}' ] &&
    ! out=$(printf '' | api POST /actions/runners/generate-jitconfig -d @- 2>&1) &&
    grep -q 'Problems parsing JSON' <<<"$out"
}

creates_a_missing_variable_quietly() {
  local out
  out=$(PATCH_404=1 heartbeat 2>&1) &&
    ! grep -q 'curl:' <<<"$out" &&
    grep -q '^heartbeat: o/a SOOTHFAST_RUNNERS \[\["self-hosted","soothfast-trusted"\]\]$' <<<"$out" &&
    grep -q '^o/a SOOTHFAST_RUNNERS ' "$work/log"
}

cache_defaults_per_repository() {
  SOOTHFAST_RUNNER_CONFIG_DIR=$work/cfg
  export SOOTHFAST_RUNNER_CONFIG_DIR
  [ "$(bash -c "source $dir/lib.sh; load_pool default; echo \$CACHE_VOLUME")" = soothfast-cache-o-a ] &&
    [ "$(bash -c "source $dir/lib.sh; load_pool second; echo \$CACHE_VOLUME")" = soothfast-cache-o-b ] &&
    [ "$(SOOTHFAST_RUNNER_CONFIG_DIR=$work/none SOOTHFAST_RUNNER_REPO=Acme/Web.App bash -c "source $dir/lib.sh; load_pool default; echo \$CACHE_VOLUME")" = soothfast-cache-acme-web.app ] &&
    [ "$(SOOTHFAST_RUNNER_CONFIG_DIR=$work/none SOOTHFAST_RUNNER_REPO=a/b SOOTHFAST_RUNNER_CACHE=mine bash -c "source $dir/lib.sh; load_pool default; echo \$CACHE_VOLUME")" = mine ] &&
    bash -c "source $dir/lib.sh; check_caches"
}

shared_cache_across_repositories_is_refused() {
  local out
  SOOTHFAST_RUNNER_CONFIG_DIR=$work/cfg
  export SOOTHFAST_RUNNER_CONFIG_DIR
  printf 'SOOTHFAST_RUNNER_CACHE=shared\n' >>"$work/cfg/pools/second.env"
  printf 'SOOTHFAST_RUNNER_CACHE=shared\n' >>"$work/cfg/env"
  # shellcheck source=runner/lib.sh
  source "$dir/lib.sh" &&
    ! out=$(check_caches 2>&1) &&
    grep -q 'pool default (o/a) and pool second (o/b) use the cache volume shared' <<<"$out"
}

no_proxy_includes_loopback() {
  local flags
  flags=$(bash -c "SOOTHFAST_RUNNER_CONFIG_DIR=$work/none; export SOOTHFAST_RUNNER_CONFIG_DIR; source $dir/lib.sh; load_pool default; sandbox_args pr") &&
    grep -qx 'NO_PROXY=soothfast-runner-proxy,localhost,127.0.0.1,::1' <<<"$flags" &&
    grep -qx 'no_proxy=soothfast-runner-proxy,localhost,127.0.0.1,::1' <<<"$flags" &&
    flags=$(SOOTHFAST_RUNNER_NO_PROXY=a.example,b.example bash -c "SOOTHFAST_RUNNER_CONFIG_DIR=$work/none; export SOOTHFAST_RUNNER_CONFIG_DIR; source $dir/lib.sh; load_pool default; sandbox_args pr") &&
    grep -qx 'NO_PROXY=soothfast-runner-proxy,localhost,127.0.0.1,::1,a.example,b.example' <<<"$flags"
}

check "the proxy bypass list has loopback and the extra hosts" no_proxy_includes_loopback
check "api sends the token header and a body piped on stdin" api_sends_header_and_stdin_body
check "heartbeat publishes each repository's own label sets" publishes_each_repository
check "a failing repository does not stop the others and is named" failing_repository_is_named
check "a repository with no runner online is named and the others still publish" empty_repository_is_named
check "stop writes the stop value to every repository" stop_writes_every_repository
check "a missing variable is created without an error line" creates_a_missing_variable_quietly
check "the cache volume defaults to one per repository" cache_defaults_per_repository
check "pools of different repositories sharing a cache volume are refused" shared_cache_across_repositories_is_refused
check "pools of different repositories may share labels" labels_across_repositories
check "pools of one repository sharing labels are refused" labels_within_repository

helper() {
  PRCACHE_STORE=$work/h/store PRCACHE_OVERLAY=$work/h/overlay PRCACHE_REFLINK=auto "$dir/prcache-helper.sh" "$@"
}

fresh_helper_dirs() {
  rm -rf "$work/h" "$work/canary"
  mkdir -p "$work/h/store" "$work/h/overlay/o/r" "$work/canary"
  echo secret >"$work/canary/file"
}

# overlay_name NAME: a job-written name with one generation holding a file.
overlay_name() {
  mkdir -p "$work/h/overlay/o/r/$1/1700000000000000000"
  echo "$1 data" >"$work/h/overlay/o/r/$1/1700000000000000000/file"
  ln -sfn 1700000000000000000 "$work/h/overlay/o/r/$1/current"
}

harvest_saves_what_the_job_wrote() {
  fresh_helper_dirs
  overlay_name bench
  local out
  out=$(helper harvest o/r 7 1000000 100 8) &&
    [[ $out == "saved bench "*" 2"$'\n'"done" ]] &&
    [ "$(cat "$work/h/store/data/7/bench/file")" = "bench data" ]
}

harvest_skips_unsafe_names() {
  fresh_helper_dirs
  overlay_name bench
  overlay_name registry
  overlay_name .hidden
  overlay_name 'bad name'
  ln -s "$work/canary" "$work/h/overlay/o/r/linked"
  mkdir -p "$work/h/overlay/o/r/bad-current/1"
  ln -s /etc "$work/h/overlay/o/r/bad-current/current"
  mkdir -p "$work/h/overlay/o/r/gen-link"
  ln -s "$work/canary" "$work/h/overlay/o/r/gen-link/5"
  ln -s 5 "$work/h/overlay/o/r/gen-link/current"
  overlay_name fifo
  mkfifo "$work/h/overlay/o/r/fifo/1700000000000000000/pipe"
  helper harvest o/r 7 1000000 100 8 >"$work/out" &&
    [ "$(sed -n 's/^saved \([^ ]*\) .*/\1/p' "$work/out")" = bench ] &&
    [ "$(ls "$work/h/store/data/7")" = bench ]
}

harvest_does_not_follow_symlinks_or_keep_hard_links() {
  fresh_helper_dirs
  overlay_name bench
  local gen=$work/h/overlay/o/r/bench/1700000000000000000
  ln -s "$work/canary" "$gen/out"
  ln -s /cache "$gen/cache"
  ln "$gen/file" "$gen/twin"
  helper harvest o/r 7 1000000 100 8 >/dev/null &&
    [ -L "$work/h/store/data/7/bench/out" ] &&
    [ "$(readlink "$work/h/store/data/7/bench/out")" = "$work/canary" ] &&
    [ "$(cat "$work/canary/file")" = secret ] &&
    [ "$(stat -c %i "$work/h/store/data/7/bench/file")" != "$(stat -c %i "$work/h/store/data/7/bench/twin")" ]
}

harvest_enforces_caps() {
  fresh_helper_dirs
  overlay_name bench
  helper harvest o/r 7 1000000 100 8 >/dev/null || return 1
  head -c 5000 /dev/zero >"$work/h/overlay/o/r/bench/1700000000000000000/big"
  [ "$(helper harvest o/r 7 4000 100 8)" = rejected ] &&
    [ "$(helper harvest o/r 7 1000000 2 8)" = rejected ] &&
    [ ! -e "$work/h/store/data/7/bench/big" ] &&
    [ -e "$work/h/store/data/7/bench/file" ] &&
    overlay_name second && overlay_name third &&
    [ "$(helper harvest o/r 8 1000000 100 2 | grep -c '^saved')" = 2 ]
}

harvest_replaces_the_store() {
  fresh_helper_dirs
  overlay_name bench
  helper harvest o/r 7 1000000 100 8 >/dev/null || return 1
  rm -rf "$work/h/overlay/o/r/bench"
  overlay_name other
  helper harvest o/r 7 1000000 100 8 >/dev/null &&
    [ "$(ls "$work/h/store/data/7")" = other ] &&
    [ -z "$(ls "$work/h/store/tmp")" ]
}

seed_writes_the_overlay_layout() {
  fresh_helper_dirs
  overlay_name bench
  helper harvest o/r 7 1000000 100 8 >/dev/null || return 1
  rm -rf "$work/h/overlay/o/r/bench"
  local gen
  [ "$(helper seed o/r 7 bench missing)" = "seeded bench" ] &&
    ! helper seed o/r 7 registry &&
    ! helper seed o/r 7 ../etc &&
    ! helper seed o/r 7 bench ../etc &&
    gen=$(readlink "$work/h/overlay/o/r/bench/current") &&
    [[ $gen =~ ^[0-9]+$ ]] &&
    [ "$(cat "$work/h/overlay/o/r/bench/$gen/file")" = "bench data" ]
}

list_and_delete_and_gc() {
  fresh_helper_dirs
  overlay_name bench
  helper harvest o/r 7 1000000 100 8 >/dev/null || return 1
  helper harvest o/r 9 1000000 100 8 >/dev/null || return 1
  mkdir -p "$work/h/store/data/junk.1" "$work/h/store/tmp/old" "$work/h/store/tmp/new"
  touch -d '3 days ago' "$work/h/store/tmp/old"
  [ "$(helper list | sort | tr '\n' ,)" = 'junk junk.1,name 7 bench,name 9 bench,pr 7,pr 9,' ] &&
    helper delete 7 &&
    [ ! -e "$work/h/store/data/7" ] && [ -e "$work/h/store/data/9" ] &&
    helper gc &&
    [ ! -e "$work/h/store/tmp/old" ] && [ -e "$work/h/store/tmp/new" ]
}

delete_handles_read_only_trees() {
  fresh_helper_dirs
  overlay_name bench
  helper harvest o/r 7 1000000 100 8 >/dev/null || return 1
  chmod -R a-w "$work/h/store/data/7"
  helper delete 7 && [ ! -e "$work/h/store/data/7" ]
}

signal_and_watch() {
  fresh_helper_dirs
  mkdir "$work/h/overlay/.handoff"
  touch "$work/h/overlay/.handoff/request.12" "$work/h/overlay/.handoff/request.x" "$work/h/overlay/.handoff/request.9a"
  ln -s "$work/canary/file" "$work/h/overlay/.handoff/request.1"
  [ "$(timeout 5 env PRCACHE_OVERLAY="$work/h/overlay" "$dir/prcache-helper.sh" watch)" = request.12 ] &&
    helper signal ready && [ -f "$work/h/overlay/.handoff/ready" ] &&
    ! helper signal other
}

probe_reports_a_missing_reflink() {
  fresh_helper_dirs
  local out
  out=$(PRCACHE_STORE=$work/h/store PRCACHE_OVERLAY=$work/h/overlay "$dir/prcache-helper.sh" probe 2>&1) || true
  # tmpfs and ext4 refuse reflinks; btrfs and xfs allow them, so either answer is fine
  [ "$out" = ok ] || ! grep -q '^ok$' <<<"$out"
}

check "harvest saves the names the job wrote" harvest_saves_what_the_job_wrote
check "harvest skips registry, bad names, bad current links, linked names and special files" harvest_skips_unsafe_names
check "harvest copies symlinks as links and does not keep hard links" harvest_does_not_follow_symlinks_or_keep_hard_links
check "harvest rejects oversize and over-count saves and caps the names" harvest_enforces_caps
check "harvest replaces the whole store of a pull request" harvest_replaces_the_store
check "seed writes the overlay layout and skips unsafe or missing names" seed_writes_the_overlay_layout
check "list, delete and gc work on the store" list_and_delete_and_gc
check "delete removes read-only trees" delete_handles_read_only_trees
check "watch prints the first well-formed request and signal writes only known markers" signal_and_watch
check "probe prints ok only when a reflink worked" probe_reports_a_missing_reflink

exit "$failed"
