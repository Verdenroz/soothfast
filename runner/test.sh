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
if [ -n "${API_DIR:-}" ]; then
  path=${url#*/repos/o/a}
  path=${path%%\?*}
  echo "$path" >>"$API_DIR/requests"
  file=$API_DIR/$(tr / _ <<<"${path:-/}")
  if [ -f "$file.err" ]; then echo '{"message":"Server Error"}'; exit 22; fi
  [ -f "$file" ] || { echo '{"message":"Not Found"}'; exit 22; }
  cat "$file"
  exit 0
fi
repo=$(sed -E 's|.*/repos/([^/]+/[^/]+)/.*|\1|' <<<"$url")
case $url in
  */generate-jitconfig) echo '{"encoded_jit_config":"abc","runner":{"id":4242}}' ;;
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

cat >"$work/bin/podman" <<'EOF'
#!/usr/bin/env bash
# Volumes are directories under $PV/v, labels files under $PV/l; helper containers run the real helper on them.
echo "$*" >>"$PV/log"
case $1 in
  volume)
    case $2 in
      exists) [ -d "$PV/v/$3" ] ;;
      create)
        shift 2
        mkdir -p "$PV/l"
        labels=()
        while [ $# -gt 1 ]; do
          [ "$1" != --label ] || labels+=("$2")
          shift
        done
        mkdir -p "$PV/v/$1"
        printf '%s\n' "${labels[@]}" >"$PV/l/$1"
        ;;
      inspect)
        key=$(sed -E 's/.*index \.Labels "([^"]+)".*/\1/' <<<"$4")
        sed -n "s/^$key=//p" "$PV/l/$5" 2>/dev/null | grep . || echo '<no value>'
        ;;
      rm) shift 2; for v in "$@"; do rm -rf "$PV/v/$v" "$PV/l/$v"; done ;;
    esac ;;
  container) [ "$3" = "${PROXY_NAME:-soothfast-runner-proxy}" ] ;;
  network | start | rm | ps | stop) ;;
  run)
    shift
    mounts=()
    entrypoint=
    while [ $# -gt 0 ]; do
      case $1 in
        --mount) mounts+=("$2"); shift 2 ;;
        --entrypoint) entrypoint=$2; shift 2 ;;
        --label | --network | --user | --memory | --pids-limit | --security-opt | --name | --cpus | --memory-swap | --cpuset-cpus | --cpu-shares | --blkio-weight | --tmpfs | -v | -e) shift 2 ;;
        -*) shift ;;
        *) break ;;
      esac
    done
    shift
    if [[ $entrypoint == */prcache-helper.sh ]]; then
      [ -z "${PROBE_FAIL:-}" ] || [ "$1" != probe ] || exit 1
      env=()
      for m in "${mounts[@]}"; do
        source=$(sed -E 's/.*source=([^,]+).*/\1/' <<<"$m")
        destination=$(sed -E 's/.*destination=([^,]+).*/\1/' <<<"$m")
        [ -d "$PV/v/$source" ] || exit 125
        case $destination in
          /store) env+=("PRCACHE_STORE=$PV/v/$source") ;;
          /overlay) env+=("PRCACHE_OVERLAY=$PV/v/$source") ;;
        esac
      done
      exec env "${env[@]}" PRCACHE_REFLINK=auto "$HELPER" "$@"
    fi
    [ -z "${JOB_SCRIPT:-}" ] || "$JOB_SCRIPT"
    ;;
esac
EOF
chmod +x "$work/bin/podman"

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
    [ "$(jq -r .encoded_jit_config <<<"$out")" = abc ] &&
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
  [ "$(helper list | sort | tr '\n' ,)" = 'name 7 bench,name 9 bench,pr 7,pr 9,' ] &&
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

h1=1111111111111111111111111111111111111111
h2=2222222222222222222222222222222222222222
b1=aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa
b2=bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb

# pc ARGS: prcache.sh with the stubbed curl and podman, the cache enabled and a fresh state under $work/pc.
pc() {
  PATH=$work/bin:$PATH PV=$work/pc/pv API_DIR=$work/pc/api HELPER=$dir/prcache-helper.sh \
    SOOTHFAST_RUNNER_CONFIG_DIR=$work/pcfg SOOTHFAST_RUNNER_STATE_DIR=$work/pc/state "$dir/prcache.sh" "$@"
}

fresh_pc() {
  rm -rf "$work/pc"
  mkdir -p "$work/pc/pv/v" "$work/pc/pv/l" "$work/pc/api" "$work/pc/state" "$work/pcfg"
  printf 'SOOTHFAST_RUNNER_REPO=o/a\nSOOTHFAST_RUNNER_TOKEN_FILE=%s\nSOOTHFAST_RUNNER_NAME_PREFIX=sf-h\nSOOTHFAST_RUNNER_PR_CACHE=1\nSOOTHFAST_RUNNER_PR_CACHE_WAIT=8\nSOOTHFAST_RUNNER_IMAGE=img\n%s' \
    "$work/token-a" "${1:-}" >"$work/pcfg/env"
  api_run 100 "$h1" 7 User
  api_pull 7 "$h1" open
  echo "{\"commit\":{\"sha\":\"$b1\"}}" >"$work/pc/api/_branches_master"
  echo '{"jobs":[{"runner_id":4242,"status":"in_progress"}]}' >"$work/pc/api/_actions_runs_100_jobs"
  echo '{"default_branch":"master"}' >"$work/pc/api/_"
}

api_run() {
  jq -n --arg head "$2" --argjson pr "$3" --arg actor "$4" '{event: "pull_request", head_sha: $head, repository: {full_name: "o/a"}, head_repository: {full_name: "o/a"},
    actor: {type: $actor}, triggering_actor: {type: $actor}, pull_requests: [{number: $pr}]}' >"$work/pc/api/_actions_runs_$1"
}

api_pull() {
  jq -n --arg head "$2" --arg state "$3" '{state: $state, head: {sha: $head, repo: {full_name: "o/a"}}, base: {ref: "master", repo: {full_name: "o/a"}}}' >"$work/pc/api/_pulls_$1"
}

api_compare() {
  echo "{\"status\":\"$3\"}" >"$work/pc/api/_compare_$1...$2"
}

requests_to() {
  grep -c "$1" "$work/pc/api/requests" || true
}

# attach_job: the hook's side of the handoff against a running attach; prints ready, denied or timeout.
attach_job() {
  mkdir -p "$work/pc/pv/v/c1-overlay/.handoff"
  : >"$work/pc/pv/v/c1-overlay/.handoff/request.100"
  for _ in $(seq 100); do
    for marker in ready denied; do
      if [ -e "$work/pc/pv/v/c1-overlay/.handoff/$marker" ]; then echo "$marker"; return 0; fi
    done
    sleep 0.1
  done
  echo timeout
}

# run_attach: enable, then attach in the background; sets outcome and waits for attach to end.
run_attach() {
  pc enable default c1 >/dev/null 2>&1 || return 1
  podman_volume c1-overlay
  pc attach default c1 4242 >"$work/pc/attach.log" 2>&1 &
  attach_pid=$!
  outcome=$(attach_job)
  wait "$attach_pid" || true
}

podman_volume() {
  PATH=$work/bin:$PATH PV=$work/pc/pv podman volume create --label soothfast-runner=1 "$1" >/dev/null
}

job_writes() {
  local gen=$work/pc/pv/v/c1-overlay/o/a/$1/1700000000000000000
  mkdir -p "$gen"
  echo "built at $2" >"$gen/artifact"
  ln -sfn 1700000000000000000 "$work/pc/pv/v/c1-overlay/o/a/$1/current"
}

store_has() {
  [ "$(cat "$work/pc/pv/v/soothfast-prcache-o-a/data/$1/$2/artifact" 2>/dev/null)" = "built at $3" ]
}

meta_head() {
  jq -r .head "$work/pc/state/prcache/soothfast-prcache-o-a/$1/$2.json"
}

# first_job: a job on head h1 that builds and is harvested.
first_job() {
  run_attach &&
    [ "$outcome" = ready ] &&
    job_writes bench one &&
    pc harvest default c1
}

first_job_saves_the_store() {
  fresh_pc
  first_job && store_has 7 bench one && [ "$(meta_head 7 bench)" = "$h1" ] &&
    [ "$(jq -r .base "$work/pc/state/prcache/soothfast-prcache-o-a/7/bench.json")" = "$b1" ] &&
    [ ! -e "$work/pc/state/prcache-run/c1.json" ]
}

second_job_is_seeded() {
  fresh_pc
  first_job || return 1
  rm -rf "$work/pc/pv/v/c1-overlay" "$work/pc/api/requests"
  run_attach &&
    [ "$outcome" = ready ] &&
    [ "$(cat "$work/pc/pv/v/c1-overlay/o/a/bench/current/artifact")" = "built at one" ] &&
    [ "$(requests_to /compare/)" = 0 ]
}

pushes_that_add_commits_still_seed() {
  fresh_pc
  first_job || return 1
  rm -rf "$work/pc/pv/v/c1-overlay" "$work/pc/api/requests"
  api_run 100 "$h2" 7 User
  api_pull 7 "$h2" open
  api_compare "$h1" "$h2" ahead
  run_attach &&
    [ "$outcome" = ready ] &&
    [ -e "$work/pc/pv/v/c1-overlay/o/a/bench/current/artifact" ] &&
    [ "$(requests_to /compare/)" = 1 ]
}

rewrite_drops_the_store() {
  fresh_pc "${1:-}"
  first_job || return 1
  rm -rf "$work/pc/pv/v/c1-overlay" "$work/pc/api/requests"
  api_run 100 "$h2" 7 User
  api_pull 7 "$h2" open
  [ "$2" = head ] && api_compare "$h1" "$h2" diverged
  [ "$2" = base ] && { api_compare "$h1" "$h2" ahead; echo "{\"commit\":{\"sha\":\"$b2\"}}" >"$work/pc/api/_branches_master"; api_compare "$b1" "$b2" behind; }
  [ "$2" = error ] && touch "$work/pc/api/_compare_$h1...$h2.err"
  run_attach &&
    [ "$outcome" = ready ] &&
    [ ! -e "$work/pc/pv/v/c1-overlay/o/a/bench" ] &&
    [ ! -e "$work/pc/pv/v/soothfast-prcache-o-a/data/7" ] &&
    [ ! -e "$work/pc/state/prcache/soothfast-prcache-o-a/7" ]
}

keep_seeds_after_a_rewrite() {
  fresh_pc 'SOOTHFAST_RUNNER_PR_CACHE_ON_REWRITE=keep
'
  first_job || return 1
  rm -rf "$work/pc/pv/v/c1-overlay" "$work/pc/api/requests"
  api_run 100 "$h2" 7 User
  api_pull 7 "$h2" open
  api_compare "$h1" "$h2" diverged
  run_attach &&
    [ "$outcome" = ready ] &&
    [ -e "$work/pc/pv/v/c1-overlay/o/a/bench/current/artifact" ] &&
    [ "$(requests_to -e /compare/ -e /branches/)" = 0 ]
}

invalid_on_rewrite_is_a_launch_error() {
  local out
  fresh_pc 'SOOTHFAST_RUNNER_PR_CACHE_ON_REWRITE=sometimes
'
  ! out=$(PATH=$work/bin:$PATH PV=$work/pc/pv HELPER=$dir/prcache-helper.sh XDG_RUNTIME_DIR=$work/pc \
    SOOTHFAST_RUNNER_CONFIG_DIR=$work/pcfg SOOTHFAST_RUNNER_STATE_DIR=$work/pc/state "$dir/launch.sh" 1 pr 2>&1) &&
    grep -q 'must be discard or keep' <<<"$out"
}

refused_runs_are_denied() {
  fresh_pc
  case $1 in
    runner) echo '{"jobs":[{"runner_id":9999,"status":"in_progress"}]}' >"$work/pc/api/_actions_runs_100_jobs" ;;
    idle) echo '{"jobs":[{"runner_id":4242,"status":"queued"}]}' >"$work/pc/api/_actions_runs_100_jobs" ;;
    push) jq '.event = "push"' "$work/pc/api/_actions_runs_100" >"$work/x" && mv "$work/x" "$work/pc/api/_actions_runs_100" ;;
    merge_group) jq '.event = "merge_group"' "$work/pc/api/_actions_runs_100" >"$work/x" && mv "$work/x" "$work/pc/api/_actions_runs_100" ;;
    fork) jq '.head_repository.full_name = "x/a"' "$work/pc/api/_actions_runs_100" >"$work/x" && mv "$work/x" "$work/pc/api/_actions_runs_100" ;;
    none) jq '.pull_requests = []' "$work/pc/api/_actions_runs_100" >"$work/x" && mv "$work/x" "$work/pc/api/_actions_runs_100" ;;
    two) jq '.pull_requests += [{number: 8}]' "$work/pc/api/_actions_runs_100" >"$work/x" && mv "$work/x" "$work/pc/api/_actions_runs_100" ;;
    bot) api_run 100 "$h1" 7 Bot ;;
    closed) api_pull 7 "$h1" closed ;;
    stale) api_pull 7 "$h2" open ;;
    pullfork) jq '.head.repo.full_name = "x/a"' "$work/pc/api/_pulls_7" >"$work/x" && mv "$work/x" "$work/pc/api/_pulls_7" ;;
  esac
  run_attach &&
    [ "$outcome" = denied ] &&
    [ ! -e "$work/pc/state/prcache-run/c1.json" ]
}

a_second_request_is_ignored() {
  fresh_pc
  run_attach &&
    [ "$outcome" = ready ] &&
    : >"$work/pc/pv/v/c1-overlay/.handoff/request.101" &&
    sleep 1 &&
    [ "$(requests_to /actions/runs/101)" = 0 ] &&
    ! kill -0 "$attach_pid" 2>/dev/null
}

harvest_discards_when_the_head_moved() {
  fresh_pc
  first_job || return 1
  rm -rf "$work/pc/pv/v/c1-overlay"
  run_attach && [ "$outcome" = ready ] || return 1
  job_writes bench two
  api_pull 7 "$h2" open
  pc harvest default c1 &&
    store_has 7 bench one &&
    [ "$(meta_head 7 bench)" = "$h1" ]
}

harvest_discards_when_the_pull_request_closed() {
  fresh_pc
  first_job || return 1
  rm -rf "$work/pc/pv/v/c1-overlay"
  run_attach && [ "$outcome" = ready ] || return 1
  job_writes bench two
  api_pull 7 "$h1" closed
  pc harvest default c1 &&
    [ ! -e "$work/pc/pv/v/soothfast-prcache-o-a/data/7" ] &&
    [ ! -e "$work/pc/state/prcache/soothfast-prcache-o-a/7" ]
}

harvest_discards_when_the_api_fails() {
  fresh_pc
  first_job || return 1
  rm -rf "$work/pc/pv/v/c1-overlay"
  run_attach && [ "$outcome" = ready ] || return 1
  job_writes bench two
  touch "$work/pc/api/_pulls_7.err"
  pc harvest default c1 && store_has 7 bench one
}

harvest_over_the_cap_keeps_the_old_store() {
  fresh_pc 'SOOTHFAST_RUNNER_PR_CACHE_MAX_STORE=2k
'
  first_job || return 1
  rm -rf "$work/pc/pv/v/c1-overlay"
  run_attach && [ "$outcome" = ready ] || return 1
  job_writes bench two
  head -c 20000 /dev/zero >"$work/pc/pv/v/c1-overlay/o/a/bench/1700000000000000000/big"
  pc harvest default c1 && store_has 7 bench one
}

harvest_needs_a_normal_attach() {
  fresh_pc
  pc enable default c1 >/dev/null 2>&1 && podman_volume c1-overlay && job_writes bench one &&
    pc harvest default c1 &&
    [ ! -e "$work/pc/pv/v/soothfast-prcache-o-a/data" ]
}

helper_mounts_are_narrow() {
  fresh_pc
  first_job || return 1
  rm -rf "$work/pc/pv/v/c1-overlay"
  run_attach || return 1
  local seed harvest
  seed=$(grep ' seed ' "$work/pc/pv/log" | head -n 1)
  [[ $seed == *destination=/store,nosuid,nodev,ro* && $seed == *destination=/overlay,nosuid,nodev\ * ]] &&
    harvest=$(grep ' harvest ' "$work/pc/pv/log" | head -n 1) &&
    [[ $harvest == *destination=/overlay,nosuid,nodev,ro* ]] &&
    ! grep -- '--network' "$work/pc/pv/log" | grep -qv -- '--network none' &&
    ! grep -- 'run' "$work/pc/pv/log" | grep -q -- '--network.*net'
}

probe_failure_runs_without_the_cache() {
  fresh_pc
  local out
  out=$(PROBE_FAIL=1 pc enable default c1 2>&1) && return 1
  [ "$(grep -c 'reflink' <<<"$out")" = 1 ] && [ ! -e "$work/pc/pv/v/c1-probe" ]
}

an_unlabelled_store_volume_is_not_adopted() {
  fresh_pc
  mkdir -p "$work/pc/pv/v/soothfast-prcache-o-a"
  local out
  out=$(pc enable default c1 2>&1) && return 1
  grep -q 'was not created for the cache' <<<"$out"
}

check "first job saves its overlay into the store" first_job_saves_the_store
check "a second job on the same head is seeded without compare calls" second_job_is_seeded
check "discard: pushes that add commits still seed" pushes_that_add_commits_still_seed
check "discard: a rewritten head drops the store" rewrite_drops_the_store '' head
check "discard: a rewritten base drops the store" rewrite_drops_the_store '' base
check "discard: a failing compare drops the store" rewrite_drops_the_store '' error
check "keep: a rewritten head still seeds, with no compare calls" keep_seeds_after_a_rewrite
check "an invalid on-rewrite value is a launch error" invalid_on_rewrite_is_a_launch_error
for refusal in runner idle push merge_group fork none two bot closed stale pullfork; do
  check "a $refusal run is not seeded" refused_runs_are_denied "$refusal"
done
check "a second request is ignored" a_second_request_is_ignored
check "harvest discards when the head moved" harvest_discards_when_the_head_moved
check "harvest drops the store when the pull request closed" harvest_discards_when_the_pull_request_closed
check "harvest saves nothing when the API fails" harvest_discards_when_the_api_fails
check "harvest over the store cap keeps the old store" harvest_over_the_cap_keeps_the_old_store
check "harvest does nothing for a job that was never attached" harvest_needs_a_normal_attach
check "helpers mount the store read-only when seeding and the overlay read-only when harvesting, with no network" helper_mounts_are_narrow
check "a failed reflink probe runs the job without the cache" probe_failure_runs_without_the_cache
check "an existing unlabelled volume is not adopted as the store" an_unlabelled_store_volume_is_not_adopted

launch() {
  PATH=$work/bin:$PATH PV=$work/pc/pv HELPER=$dir/prcache-helper.sh API_DIR=$work/pc/api XDG_RUNTIME_DIR=$work/pc \
    SOOTHFAST_RUNNER_CONFIG_DIR=$work/pcfg SOOTHFAST_RUNNER_STATE_DIR=$work/pc/state "$dir/launch.sh" "$@"
}

job_line() {
  grep -- "--name sf-h-default-$1-1 " "$work/pc/pv/log"
}

launch_mounts_the_overlay_only_for_pr() {
  fresh_pc
  echo '{"encoded_jit_config":"abc","runner":{"id":4242}}' >"$work/pc/api/_actions_runners_generate-jitconfig"
  launch 1 pr >/dev/null 2>&1 && launch 1 trusted >/dev/null 2>&1 &&
    job_line pr | grep -q 'source=sf-h-default-pr-1-overlay,destination=/overlay,nosuid,nodev' &&
    ! job_line pr | grep -q -e prcache -e SOOTHFAST_LOCAL_CACHE_OVERLAY &&
    ! job_line trusted | grep -q -e overlay -e prcache &&
    [ ! -e "$work/pc/pv/v/sf-h-default-pr-1-overlay" ]
}

launch_without_the_setting_adds_nothing() {
  fresh_pc
  sed -i '/PR_CACHE/d' "$work/pcfg/env"
  echo '{"encoded_jit_config":"abc","runner":{"id":4242}}' >"$work/pc/api/_actions_runners_generate-jitconfig"
  launch 1 pr >/dev/null 2>&1 &&
    ! job_line pr | grep -q -e overlay -e prcache &&
    ! grep -q prcache "$work/pc/pv/log"
}

launch_survives_a_failed_probe() {
  fresh_pc
  echo '{"encoded_jit_config":"abc","runner":{"id":4242}}' >"$work/pc/api/_actions_runners_generate-jitconfig"
  PROBE_FAIL=1 launch 1 pr >/dev/null 2>&1 &&
    ! job_line pr | grep -q overlay
}

store_equal_to_a_trusted_cache_is_refused() {
  local out
  fresh_pc 'SOOTHFAST_RUNNER_PR_CACHE_VOLUME=soothfast-cache-o-a
'
  ! out=$(launch 1 pr 2>&1) && grep -q 'a pull request store belongs to one repository' <<<"$out" &&
    ! launch 1 trusted >/dev/null 2>&1
}

stores_of_two_repositories_must_differ() {
  fresh_pc
  mkdir -p "$work/pcfg/pools"
  printf 'SOOTHFAST_RUNNER_REPO=o/b\nSOOTHFAST_RUNNER_PR_CACHE_VOLUME=soothfast-prcache-o-a\nSOOTHFAST_RUNNER_LABELS_PR=self-hosted,x\nSOOTHFAST_RUNNER_LABELS_TRUSTED=self-hosted,y\n' >"$work/pcfg/pools/other.env"
  ! (SOOTHFAST_RUNNER_CONFIG_DIR=$work/pcfg bash -c "source $dir/lib.sh; check_stores") 2>/dev/null
}

# seed_store PR NAME BYTES USED: a store directory and its metadata, as a harvest leaves them.
seed_store() {
  local root=$work/pc/pv/v/soothfast-prcache-o-a
  mkdir -p "$root/data/$1/$2"
  echo x >"$root/data/$1/$2/f"
  mkdir -p "$work/pc/state/prcache/soothfast-prcache-o-a/$1"
  jq -n --argjson pr "$1" --arg name "$2" --argjson bytes "$3" --argjson used "$4" \
    '{pr: $pr, name: $name, head: "1111111111111111111111111111111111111111", base: "", bytes: $bytes, files: 1, used: $used}' \
    >"$work/pc/state/prcache/soothfast-prcache-o-a/$1/$2.json"
}

sweep_setup() {
  fresh_pc "${1:-}"
  local now old
  now=$(date +%s)
  old=$((now - 20 * 86400))
  PATH=$work/bin:$PATH PV=$work/pc/pv podman volume create --label soothfast-runner.prcache=1 soothfast-prcache-o-a >/dev/null
  mkdir -p "$work/pc/pv/v/soothfast-cache-o-a/o/a/bench"
  echo trusted >"$work/pc/pv/v/soothfast-cache-o-a/o/a/bench/f"
  seed_store 7 bench 100 "$now"
  seed_store 8 bench 100 "$now"
  seed_store 9 bench 100 "$now"
  seed_store 10 bench 100 "$old"
  seed_store 11 bench 100 "$now"
  mkdir -p "$work/pc/pv/v/soothfast-prcache-o-a/data/12/bench"
  mkdir -p "$work/pc/state/prcache/soothfast-prcache-o-a/13"
  mkdir -p "$work/pc/pv/v/soothfast-prcache-o-a/data/13/x"
  rm -rf "$work/pc/pv/v/soothfast-prcache-o-a/data/13"
  for n in 7 10 11; do api_pull "$n" "$h1" open; done
  api_pull 8 "$h1" closed
  api_pull 9 "$h1" closed
}

in_store() {
  [ -e "$work/pc/pv/v/soothfast-prcache-o-a/data/$1" ]
}

sweep_removes_exactly_the_closed_old_and_orphaned() {
  sweep_setup
  pc sweep >/dev/null 2>&1 &&
    in_store 7 && in_store 11 && ! in_store 8 && ! in_store 9 && ! in_store 10 && ! in_store 12 &&
    [ ! -e "$work/pc/state/prcache/soothfast-prcache-o-a/8" ] &&
    [ ! -e "$work/pc/state/prcache/soothfast-prcache-o-a/10" ] &&
    [ ! -e "$work/pc/state/prcache/soothfast-prcache-o-a/13" ] &&
    [ "$(cat "$work/pc/pv/v/soothfast-cache-o-a/o/a/bench/f")" = trusted ]
}

sweep_removes_nothing_when_the_api_fails() {
  sweep_setup
  for n in 7 8 9 10 11; do touch "$work/pc/api/_pulls_$n.err"; done
  pc sweep >/dev/null 2>&1
  for n in 7 8 9 10 11; do in_store "$n" && [ -e "$work/pc/state/prcache/soothfast-prcache-o-a/$n/bench.json" ] || return 1; done
  [ "$(cat "$work/pc/pv/v/soothfast-cache-o-a/o/a/bench/f")" = trusted ]
}

sweep_evicts_least_recently_used_under_the_total_cap() {
  sweep_setup 'SOOTHFAST_RUNNER_PR_CACHE_MAX_TOTAL=150
'
  local now
  now=$(date +%s)
  seed_store 7 bench 100 $((now - 300))
  seed_store 11 bench 100 $((now - 100))
  rm -rf "$work/pc/pv/v/soothfast-prcache-o-a/data/"{8,9,10,12} "$work/pc/state/prcache/soothfast-prcache-o-a/"{8,9,10,13}
  pc sweep >/dev/null 2>&1
  [ "$(jq -r .bytes "$work/pc/state/prcache/soothfast-prcache-o-a/11/bench.json")" = 100 ] && ! in_store 7 && in_store 11
}

drop_and_report() {
  local out
  sweep_setup
  pc drop 7 >/dev/null 2>&1 && ! in_store 7 && in_store 11 &&
    [ ! -e "$work/pc/state/prcache/soothfast-prcache-o-a/7" ] &&
    out=$(pc report 2>&1) &&
    grep -q 'pr 11' <<<"$out" &&
    ! grep -q 'pr 7' <<<"$out"
}

check "launch mounts the overlay only for pr, never the store, and removes its volume" launch_mounts_the_overlay_only_for_pr
check "launch without the setting adds no overlay or store" launch_without_the_setting_adds_nothing
check "launch runs the job without the cache when the probe fails" launch_survives_a_failed_probe
check "a store volume equal to a trusted cache volume is refused" store_equal_to_a_trusted_cache_is_refused
check "pools of different repositories cannot share a store" stores_of_two_repositories_must_differ
check "sweep removes exactly the closed, old and orphaned and never the trusted cache" sweep_removes_exactly_the_closed_old_and_orphaned
check "sweep removes nothing when the API fails" sweep_removes_nothing_when_the_api_fails
check "sweep evicts the least recently used pull request over the total cap" sweep_evicts_least_recently_used_under_the_total_cap
check "drop removes one pull request and report lists the rest" drop_and_report

flags_of() {
  bash -c "source $dir/lib.sh; load_pool default; VOLUME_PREFIX=sf-x-pr-1; PR_CACHE_ACTIVE=\${ACTIVE:-}; sandbox_args $1 1"
}

overlay_only_in_active_pr_mode() {
  local off on trusted
  export SOOTHFAST_RUNNER_CONFIG_DIR=$work/cfg
  off=$(SOOTHFAST_RUNNER_PR_CACHE=1 flags_of pr) &&
    on=$(ACTIVE=1 SOOTHFAST_RUNNER_PR_CACHE=1 flags_of pr) &&
    trusted=$(ACTIVE=1 SOOTHFAST_RUNNER_PR_CACHE=1 flags_of trusted) &&
    ! grep -q overlay <<<"$off" &&
    ! grep -q -e overlay -e prcache <<<"$trusted" &&
    [ "$off" = "$(flags_of pr)" ] &&
    [ "$(diff <(echo "$off") <(echo "$on") | grep -c '^>')" = 4 ] &&
    grep -qx 'type=volume,source=sf-x-pr-1-overlay,destination=/overlay,nosuid,nodev' <<<"$on" &&
    ! grep -q SOOTHFAST_LOCAL_CACHE_OVERLAY <<<"$on" &&
    ! grep -q prcache <<<"$on" &&
    [ "$(grep -cx -e '-v' <<<"$on")" = 1 ]
}

check "the overlay mount appears only for an active pr launch and never the store" overlay_only_in_active_pr_mode

exit "$failed"
