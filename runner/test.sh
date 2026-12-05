#!/usr/bin/env bash
# Offline tests for the label-clash check and the heartbeat, with curl stubbed. Needs bash and jq.
# shellcheck disable=SC2317,SC2329
set -euo pipefail

dir=$(cd "$(dirname "$0")" && pwd)
# shellcheck source=action/guard.sh
source "$dir/../action/guard.sh"
work=$(mktemp -d)
guard_marker=$work
trap 'rm -rf -- "$work"' EXIT
failed=0

check() {
  local name=$1 rc=0
  shift
  guard_run "$name" "$@" || rc=$?
  if [ "$rc" = 0 ]; then
    echo "ok   $name"
  else
    echo "FAIL $name$([ "$rc" != 124 ] || echo " (hung, killed after ${guard_limit}s)")"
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
case "$*" in *token-*) echo "token in argv" >&2; exit 99 ;; esac
max_time=
for i in "${!args[@]}"; do
  [ "${args[$i]}" != --max-time ] || max_time=${args[$((i + 1))]}
done
[ -n "$max_time" ] || { echo "curl without --max-time" >&2; exit 98; }
if [ -n "${CURL_HANG:-}" ]; then sleep "$max_time"; echo "curl: (28) timed out" >&2; exit 28; fi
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
  lower=${url,,}
  path=${lower#*/repos/o/a}
  path=${path%%\?*}
  echo "$path" >>"$API_DIR/requests"
  grep -oE -- '-X [A-Z]+' <<<"$*" | sed "s|^-X ||; s|$| $path|" >>"$API_DIR/calls"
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
        [ -z "${CREATE_DELAY:-}" ] || sleep "$CREATE_DELAY"
        mkdir "$PV/v/$1" 2>/dev/null || { echo "Error: volume with name $1 already exists. Please use a different name" >&2; exit 125; }
        printf '%s\n' "${labels[@]}" >"$PV/l/$1"
        ;;
      inspect)
        key=$(sed -E 's/.*index \.Labels "([^"]+)".*/\1/' <<<"$4")
        sed -n "s/^$key=//p" "$PV/l/$5" 2>/dev/null | grep . || echo '<no value>'
        ;;
      rm) shift 2; for v in "$@"; do chmod -R u+rwX "$PV/v/$v" 2>/dev/null; rm -rf "$PV/v/$v" "$PV/l/$v"; done ;;
      rename) [ -z "${RENAME_FAIL:-}" ] || exit 125; mv "$PV/v/$3" "$PV/v/$4"; mv "$PV/l/$3" "$PV/l/$4" ;;
      ls)
        shift 2
        filters=()
        while [ $# -gt 0 ]; do
          case $1 in --filter) filters+=("${2#label=}"); shift 2 ;; *) shift ;; esac
        done
        for v in "$PV"/v/*; do
          [ -d "$v" ] || continue
          ok=1
          for f in "${filters[@]}"; do grep -qxF "$f" "$PV/l/${v##*/}" 2>/dev/null || ok=0; done
          [ "$ok" = 0 ] || echo "${v##*/}"
        done ;;
    esac ;;
  container)
    state=$(cat "$PV/proxy-state" 2>/dev/null || echo "${PROXY_STATE:-healthy}")
    case $2 in
      exists) [ "$3" = "${PROXY_NAME:-soothfast-runner-proxy}" ] && [ "$state" != missing ] ;;
      inspect)
        case $4 in
          *Running*) if [ "$state" = dead ]; then echo false; else echo true; fi ;;
          *ConmonPid*) if [ "$state" = nopid ]; then echo 99999999; else echo "$TEST_PID"; fi ;;
        esac ;;
    esac ;;
  exec) [ "$(cat "$PV/proxy-state" 2>/dev/null || echo "${PROXY_STATE:-healthy}")" != silent ] && echo 'HTTP/1.1 403 Forbidden' || exit 1 ;;
  ps) [ -z "${PS_IDS:-}" ] || echo "$PS_IDS" ;;
  rm) case " $* " in *" ${PROXY_NAME:-soothfast-runner-proxy} "*) echo missing >"$PV/proxy-state" ;; esac ;;
  network | start | stop) ;;
  run)
    case " $* " in *" -d --name ${PROXY_NAME:-soothfast-runner-proxy} "* | *" --replace --name ${PROXY_NAME:-soothfast-runner-proxy} "*) echo healthy >"$PV/proxy-state"; exit 0 ;; esac
    shift
    mounts=()
    entrypoint=
    timeout_s=
    while [ $# -gt 0 ]; do
      case $1 in
        --mount) mounts+=("$2"); shift 2 ;;
        --entrypoint) entrypoint=$2; shift 2 ;;
        --timeout) timeout_s=$2; shift 2 ;;
        --label | --network | --user | --memory | --pids-limit | --security-opt | --name | --cpus | --memory-swap | --cpuset-cpus | --cpu-shares | --blkio-weight | --tmpfs | -v | -e | --log-driver | --log-opt) shift 2 ;;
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
        if [ ! -d "$PV/v/$source" ]; then mkdir -p "$PV/v/$source" "$PV/l"; : >"$PV/l/$source"; fi
        case $destination in
          /store) env+=("PRCACHE_STORE=$PV/v/$source") ;;
          /overlay) env+=("PRCACHE_OVERLAY=$PV/v/$source") ;;
        esac
      done
      echo "$$" >>"$PV/pids"
      helper=$HELPER
      if [ "$1" = "${HELPER_HANG_CMD:-none}" ]; then helper=$HANG_HELPER; fi
      exec ${timeout_s:+timeout -s KILL "$timeout_s"} env "${env[@]}" PRCACHE_REFLINK=auto "$helper" "$@"
    fi
    if [[ $entrypoint == */diag-helper.sh ]]; then
      env=()
      for m in "${mounts[@]}"; do
        source=$(sed -E 's/.*source=([^,]+).*/\1/' <<<"$m")
        case $m in
          *destination=/diag* | *destination=/v,*) env+=("DIAG_SRC=$PV/v/$source") ;;
          *destination=/out*) env+=("DIAG_OUT=$source") ;;
        esac
      done
      exec env "${env[@]}" "${DIAG_HELPER:?}" "$@"
    fi
    [ -z "${JOB_SCRIPT:-}" ] || "$JOB_SCRIPT"
    ;;
esac
EOF
chmod +x "$work/bin/podman"
cat >"$work/bin/systemd-run" <<'EOF'
#!/usr/bin/env bash
[ -z "${NO_SCOPE:-}" ] || exit 1
echo "$*" >>"$PV/scope.log"
while [ "${1:-}" != "" ] && [[ $1 == --* ]]; do shift; done
exec "$@"
EOF
chmod +x "$work/bin/systemd-run"
export TEST_PID=$$
printf '#!/usr/bin/env bash\nexec sleep 30\n' >"$work/hang.sh"
chmod +x "$work/hang.sh"

heartbeat() {
  : >"$work/log"
  mkdir -p "$work/hbpv"
  : >"$work/hbpv/log"
  PATH=$work/bin:$PATH PV=$work/hbpv HEARTBEAT_LOG=$work/log SOOTHFAST_RUNNER_CONFIG_DIR=$work/cfg "$dir/heartbeat.sh" "$@"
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
  out=$(SOOTHFAST_RUNNER_HEARTBEAT_START_GRACE=0 EMPTY_B=1 heartbeat 2>&1) && return 1
  grep -q 'failed for: o/b' <<<"$out" &&
    grep -q '^o/a ' "$work/log"
}

no_runner_yet_at_startup_is_not_a_failure() {
  local out
  out=$(SOOTHFAST_RUNNER_HEARTBEAT_START_GRACE=999999999 EMPTY_B=1 heartbeat 2>&1) || return 1
  grep -q 'no runner of this host is online for o/b yet' <<<"$out" && grep -q '^o/a ' "$work/log" && ! grep -q '^o/b ' "$work/log" &&
    ! SOOTHFAST_RUNNER_HEARTBEAT_START_GRACE=999999999 FAIL_B=1 heartbeat >/dev/null 2>&1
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
check "no online runner right after boot exits 0 and an API error still fails" no_runner_yet_at_startup_is_not_a_failure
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
    helper gc 1440 &&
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

helper_reports_sizes_over_four_gib() {
  fresh_helper_dirs
  overlay_name bench
  truncate -s 5G "$work/h/overlay/o/r/bench/1700000000000000000/sparse"
  helper harvest o/r 7 10000000000 100 8 | grep -Eq '^saved bench 53687[0-9]{5} '
}

concurrent_probes_do_not_collide() {
  fresh_helper_dirs
  local i pids=()
  for i in 1 2 3 4 5 6 7 8; do
    helper probe >"$work/probe.$i" 2>&1 &
    pids+=($!)
  done
  for i in "${pids[@]}"; do wait "$i" || true; done
  [ "$(cat "$work"/probe.? | sort -u | tr '\n' ' ')" = "ok " ] && ! compgen -G "$work/h/*/.probe.*" >/dev/null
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

nonce=0123456789abcdef
h1=1111111111111111111111111111111111111111
h2=2222222222222222222222222222222222222222
b1=aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa
b2=bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb

# pc ARGS: prcache.sh with the stubbed curl and podman, the cache enabled and a fresh state under $work/pc.
pc() {
  PATH=$work/bin:$PATH PV=$work/pc/pv API_DIR=$work/pc/api HELPER=${HELPER:-$dir/prcache-helper.sh} HANG_HELPER=$work/hang.sh \
    SOOTHFAST_RUNNER_CONFIG_DIR=$work/pcfg SOOTHFAST_RUNNER_STATE_DIR=$work/pc/state "$dir/prcache.sh" "$@"
}

fresh_pc() {
  rm -rf "$work/pc" "$work/diag"
  mkdir -p "$work/pc/pv/v" "$work/pc/pv/l" "$work/pc/api" "$work/pc/state" "$work/pcfg"
  printf 'SOOTHFAST_RUNNER_REPO=o/a\nSOOTHFAST_RUNNER_TOKEN_FILE=%s\nSOOTHFAST_RUNNER_NAME_PREFIX=sf-h\nSOOTHFAST_RUNNER_PR_CACHE=1\nSOOTHFAST_RUNNER_PR_CACHE_WAIT=10\nSOOTHFAST_RUNNER_IMAGE=img\n%s' \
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
  grep -c "$@" "$work/pc/api/requests" || true
}

# attach_job: the hook's side of the handoff against a running attach; prints ready, denied or timeout.
attach_job() {
  mkdir -p "$work/pc/pv/v/c1-overlay-$nonce/.handoff"
  : >"$work/pc/pv/v/c1-overlay-$nonce/.handoff/request.100"
  for _ in $(seq 100); do
    for marker in ready denied; do
      if [ -e "$work/pc/pv/v/c1-overlay-$nonce/.handoff/$marker" ]; then echo "$marker"; return 0; fi
    done
    sleep 0.1
  done
  echo timeout
}

# run_attach: enable, then attach in the background; sets outcome and waits for attach to end.
run_attach() {
  pc enable default c1 >/dev/null 2>&1 || return 1
  podman_volume "c1-overlay-$nonce"
  pc attach default c1 4242 "$nonce" >"$work/pc/attach.log" 2>&1 &
  attach_pid=$!
  outcome=$(attach_job)
  wait "$attach_pid" || true
}

podman_volume() {
  PATH=$work/bin:$PATH PV=$work/pc/pv podman volume create --label soothfast-runner=1 "$1" >/dev/null
}

job_writes() {
  local gen=$work/pc/pv/v/c1-overlay-$nonce/o/a/$1/1700000000000000000
  mkdir -p "$gen"
  echo "built at $2" >"$gen/artifact"
  ln -sfn 1700000000000000000 "$work/pc/pv/v/c1-overlay-$nonce/o/a/$1/current"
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
    pc harvest default c1 "$nonce" 4242
}

first_job_saves_the_store() {
  fresh_pc
  first_job && store_has 7 bench one && [ "$(meta_head 7 bench)" = "$h1" ] &&
    [ "$(jq -r .base "$work/pc/state/prcache/soothfast-prcache-o-a/7/bench.json")" = "$b1" ] &&
    [ ! -e "$work/pc/state/prcache-run/c1-$nonce.json" ]
}

second_job_is_seeded() {
  fresh_pc
  first_job || return 1
  rm -rf "$work/pc/pv/v/c1-overlay-$nonce" "$work/pc/api/requests"
  run_attach &&
    [ "$outcome" = ready ] &&
    [ "$(cat "$work/pc/pv/v/c1-overlay-$nonce/o/a/bench/current/artifact")" = "built at one" ] &&
    [ "$(requests_to /compare/)" = 0 ]
}

pushes_that_add_commits_still_seed() {
  fresh_pc
  first_job || return 1
  rm -rf "$work/pc/pv/v/c1-overlay-$nonce" "$work/pc/api/requests"
  api_run 100 "$h2" 7 User
  api_pull 7 "$h2" open
  api_compare "$h1" "$h2" ahead
  run_attach &&
    [ "$outcome" = ready ] &&
    [ -e "$work/pc/pv/v/c1-overlay-$nonce/o/a/bench/current/artifact" ] &&
    [ "$(requests_to /compare/)" = 1 ]
}

rewrite_drops_the_store() {
  fresh_pc "${1:-}"
  first_job || return 1
  rm -rf "$work/pc/pv/v/c1-overlay-$nonce" "$work/pc/api/requests"
  api_run 100 "$h2" 7 User
  api_pull 7 "$h2" open
  [ "$2" = head ] && api_compare "$h1" "$h2" diverged
  [ "$2" = base ] && { api_compare "$h1" "$h2" ahead; echo "{\"commit\":{\"sha\":\"$b2\"}}" >"$work/pc/api/_branches_master"; api_compare "$b1" "$b2" behind; }
  [ "$2" = error ] && touch "$work/pc/api/_compare_$h1...$h2.err"
  run_attach &&
    [ "$outcome" = ready ] &&
    [ ! -e "$work/pc/pv/v/c1-overlay-$nonce/o/a/bench" ] &&
    [ ! -e "$work/pc/pv/v/soothfast-prcache-o-a/data/7" ] &&
    [ ! -e "$work/pc/state/prcache/soothfast-prcache-o-a/7" ]
}

keep_seeds_after_a_rewrite() {
  fresh_pc 'SOOTHFAST_RUNNER_PR_CACHE_ON_REWRITE=keep
'
  first_job || return 1
  rm -rf "$work/pc/pv/v/c1-overlay-$nonce" "$work/pc/api/requests"
  api_run 100 "$h2" 7 User
  api_pull 7 "$h2" open
  api_compare "$h1" "$h2" diverged
  run_attach &&
    [ "$outcome" = ready ] &&
    [ -e "$work/pc/pv/v/c1-overlay-$nonce/o/a/bench/current/artifact" ] &&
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
    [ ! -e "$work/pc/state/prcache-run/c1-$nonce.json" ]
}

a_second_request_is_ignored() {
  fresh_pc
  run_attach &&
    [ "$outcome" = ready ] &&
    : >"$work/pc/pv/v/c1-overlay-$nonce/.handoff/request.101" &&
    sleep 1 &&
    [ "$(requests_to /actions/runs/101)" = 0 ] &&
    ! kill -0 "$attach_pid" 2>/dev/null
}

harvest_discards_when_the_head_moved() {
  fresh_pc
  first_job || return 1
  rm -rf "$work/pc/pv/v/c1-overlay-$nonce"
  run_attach && [ "$outcome" = ready ] || return 1
  job_writes bench two
  api_pull 7 "$h2" open
  pc harvest default c1 "$nonce" 4242 &&
    store_has 7 bench one &&
    [ "$(meta_head 7 bench)" = "$h1" ]
}

harvest_discards_when_the_pull_request_closed() {
  fresh_pc
  first_job || return 1
  rm -rf "$work/pc/pv/v/c1-overlay-$nonce"
  run_attach && [ "$outcome" = ready ] || return 1
  job_writes bench two
  api_pull 7 "$h1" closed
  pc harvest default c1 "$nonce" 4242 &&
    [ ! -e "$work/pc/pv/v/soothfast-prcache-o-a/data/7" ] &&
    [ ! -e "$work/pc/state/prcache/soothfast-prcache-o-a/7" ]
}

harvest_discards_when_the_api_fails() {
  fresh_pc
  first_job || return 1
  rm -rf "$work/pc/pv/v/c1-overlay-$nonce"
  run_attach && [ "$outcome" = ready ] || return 1
  job_writes bench two
  touch "$work/pc/api/_pulls_7.err"
  pc harvest default c1 "$nonce" 4242 && store_has 7 bench one
}

harvest_over_the_cap_keeps_the_old_store() {
  fresh_pc 'SOOTHFAST_RUNNER_PR_CACHE_MAX_STORE=2k
'
  first_job || return 1
  rm -rf "$work/pc/pv/v/c1-overlay-$nonce"
  run_attach && [ "$outcome" = ready ] || return 1
  job_writes bench two
  head -c 20000 /dev/zero >"$work/pc/pv/v/c1-overlay-$nonce/o/a/bench/1700000000000000000/big"
  pc harvest default c1 "$nonce" 4242 && store_has 7 bench one
}

harvest_needs_a_normal_attach() {
  fresh_pc
  pc enable default c1 >/dev/null 2>&1 && podman_volume "c1-overlay-$nonce" && job_writes bench one &&
    pc harvest default c1 "$nonce" 4242 &&
    [ ! -e "$work/pc/pv/v/soothfast-prcache-o-a/data" ]
}

helper_mounts_are_narrow() {
  fresh_pc
  first_job || return 1
  rm -rf "$work/pc/pv/v/c1-overlay-$nonce"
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
  PATH=$work/bin:$PATH PV=$work/pc/pv DIAG_HELPER=$dir/diag-helper.sh HELPER=${HELPER:-$dir/prcache-helper.sh} HANG_HELPER=$work/hang.sh API_DIR=$work/pc/api XDG_RUNTIME_DIR=$work/pc \
    SOOTHFAST_RUNNER_CONFIG_DIR=$work/pcfg SOOTHFAST_RUNNER_STATE_DIR=$work/pc/state "$dir/launch.sh" "$@"
}

job_line() {
  grep -- "--name sf-h-default-$1-1 " "$work/pc/pv/log"
}

launch_mounts_the_overlay_only_for_pr() {
  fresh_pc
  echo '{"encoded_jit_config":"abc","runner":{"id":4242}}' >"$work/pc/api/_actions_runners_generate-jitconfig"
  launch 1 pr >/dev/null 2>&1 && launch 1 trusted >/dev/null 2>&1 &&
    job_line pr | grep -Eq 'source=sf-h-default-pr-1-overlay-[0-9a-f]{16},destination=/overlay,nosuid,nodev' &&
    ! job_line pr | grep -q -e prcache -e SOOTHFAST_LOCAL_CACHE_OVERLAY &&
    ! job_line trusted | grep -q -e overlay -e prcache &&
    ! compgen -G "$work/pc/pv/v/*overlay*" >/dev/null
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
  rm -rf "$work/pcfg2"
  cp -r "$work/pcfg" "$work/pcfg2"
  mkdir -p "$work/pcfg2/pools"
  printf 'SOOTHFAST_RUNNER_REPO=o/b\nSOOTHFAST_RUNNER_PR_CACHE_VOLUME=soothfast-prcache-o-a\nSOOTHFAST_RUNNER_LABELS_PR=self-hosted,x\nSOOTHFAST_RUNNER_LABELS_TRUSTED=self-hosted,y\n' >"$work/pcfg2/pools/other.env"
  ! (SOOTHFAST_RUNNER_CONFIG_DIR=$work/pcfg2 bash -c "source $dir/lib.sh; check_stores") 2>/dev/null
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
  bash -c "source $dir/lib.sh; load_pool default; PR_CACHE_OVERLAY=sf-x-pr-1-overlay-n; PR_CACHE_ACTIVE=\${ACTIVE:-}; sandbox_args $1 1"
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
    grep -qx 'type=volume,source=sf-x-pr-1-overlay-n,destination=/overlay,nosuid,nodev' <<<"$on" &&
    ! grep -q SOOTHFAST_LOCAL_CACHE_OVERLAY <<<"$on" &&
    ! grep -q prcache <<<"$on" &&
    [ "$(grep -cx -e '-v' <<<"$on")" = 1 ]
}

check "the overlay mount appears only for an active pr launch and never the store" overlay_only_in_active_pr_mode

# A second slot with its own runner, run and overlay, for the cases that need two jobs at once.
second_job_fixtures() {
  jq '.' "$work/pc/api/_actions_runs_100" >"$work/pc/api/_actions_runs_101"
  echo '{"jobs":[{"runner_id":4343,"status":"in_progress"}]}' >"$work/pc/api/_actions_runs_101_jobs"
}

# attach_slot CONTAINER NONCE RUNNER RUN: the attach and hook sides for another slot; prints the outcome.
attach_slot() {
  local volume=$work/pc/pv/v/$1-overlay-$2 marker attach
  podman_volume "$1-overlay-$2"
  mkdir -p "$volume/.handoff"
  pc enable default "$1" >/dev/null 2>&1
  pc attach default "$1" "$3" "$2" >"$work/pc/attach-$1.log" 2>&1 &
  attach=$!
  : >"$volume/.handoff/request.$4"
  for _ in $(seq 150); do
    for marker in ready denied; do
      if [ -e "$volume/.handoff/$marker" ]; then echo "$marker"; wait "$attach"; return 0; fi
    done
    sleep 0.1
  done
  echo timeout
}

stale_state_is_never_harvested() {
  fresh_pc
  first_job || return 1
  rm -rf "$work/pc/pv/v/c1-overlay-$nonce"
  # the first launch attached then died; a later launch gets an ineligible job
  rm -f "$work/pc/state/prcache-run/c1-$nonce.json"
  run_attach && [ "$outcome" = ready ] || return 1
  [ -f "$work/pc/state/prcache-run/c1-$nonce.json" ] || return 1
  jq '.event = "push"' "$work/pc/api/_actions_runs_100" >"$work/x" && mv "$work/x" "$work/pc/api/_actions_runs_100"
  rm -rf "$work/pc/pv/v/c1-overlay-$nonce"
  nonce=fedcba9876543210 run_attach
  [ "$outcome" = denied ] || { nonce=0123456789abcdef; return 1; }
  nonce=fedcba9876543210 job_writes bench evil
  nonce=fedcba9876543210 pc harvest default c1 fedcba9876543210 4242
  nonce=0123456789abcdef
  store_has 7 bench one && [ ! -e "$work/pc/state/prcache-run/c1-fedcba9876543210.json" ]
}

foreign_state_is_refused() {
  fresh_pc
  run_attach && [ "$outcome" = ready ] || return 1
  job_writes bench evil
  cp "$work/pc/state/prcache-run/c1-$nonce.json" "$work/pc/state/prcache-run/c1-fedcba9876543210.json"
  pc harvest default c1 fedcba9876543210 4242 &&
    [ ! -e "$work/pc/pv/v/soothfast-prcache-o-a/data/7" ] &&
    jq '.runner = "1"' "$work/pc/state/prcache-run/c1-$nonce.json" >"$work/x" && mv "$work/x" "$work/pc/state/prcache-run/c1-$nonce.json" &&
    pc harvest default c1 "$nonce" 4242 &&
    [ ! -e "$work/pc/pv/v/soothfast-prcache-o-a/data/7" ] &&
    [ ! -e "$work/pc/state/prcache-run/c1-$nonce.json" ]
}

launch_clears_stale_state_and_kills_the_attach_group() {
  fresh_pc
  echo '{"encoded_jit_config":"abc","runner":{"id":4242}}' >"$work/pc/api/_actions_runners_generate-jitconfig"
  mkdir -p "$work/pc/state/prcache-run"
  echo '{}' >"$work/pc/state/prcache-run/sf-h-default-pr-1-deadbeefdeadbeef.json"
  echo '{}' >"$work/pc/state/prcache-run/sf-h-default-pr-1-b-pr-1-deadbeefdeadbeef.json"
  cp "$dir/prcache-helper.sh" "$work/pc/helper-copy.sh"
  printf '#!/usr/bin/env bash\nsleep 3\n' >"$work/pc/job.sh"
  chmod +x "$work/pc/job.sh"
  PS_IDS=fakehelper JOB_SCRIPT=$work/pc/job.sh HELPER=$work/pc/helper-copy.sh launch 1 pr >/dev/null 2>&1 || return 1
  [ ! -e "$work/pc/state/prcache-run/sf-h-default-pr-1-deadbeefdeadbeef.json" ] || return 1
  [ -e "$work/pc/state/prcache-run/sf-h-default-pr-1-b-pr-1-deadbeefdeadbeef.json" ] || return 1
  [ "$(grep -c 'rm -f --time 0 fakehelper' "$work/pc/pv/log")" -ge 2 ] || return 1
  for _ in $(seq 30); do
    pgrep -f "$work/pc/helper-copy.sh watch" >/dev/null || return 0
    sleep 0.1
  done
  return 1
}

attach_killed_while_serving_reaps_its_helpers() {
  fresh_pc
  first_job || return 1
  rm -rf "$work/pc/pv/v/c1-overlay-$nonce"
  pc enable default c1 >/dev/null 2>&1 || return 1
  podman_volume "c1-overlay-$nonce"
  mkdir -p "$work/pc/pv/v/c1-overlay-$nonce/.handoff"
  local apid
  set -m
  PS_IDS=fakehelper HELPER_HANG_CMD=seed pc attach default c1 4242 "$nonce" >"$work/pc/attach.log" 2>&1 &
  apid=$!
  set +m
  : >"$work/pc/pv/v/c1-overlay-$nonce/.handoff/request.100"
  for _ in $(seq 50); do
    pgrep -f "$work/hang.sh" >/dev/null && break
    sleep 0.1
  done
  pgrep -f "$work/hang.sh" >/dev/null || return 1
  kill -TERM -- "-$apid"
  wait "$apid" 2>/dev/null || true
  for _ in $(seq 30); do
    if grep -q 'rm -f --time 0 fakehelper' "$work/pc/pv/log" && ! pgrep -f "$work/hang.sh" >/dev/null; then return 0; fi
    sleep 0.1
  done
  return 1
}

phase_timeout_must_cover_the_helper_limits() {
  fresh_pc 'SOOTHFAST_RUNNER_PR_CACHE_PHASE_TIMEOUT=1000
'
  local rc=0 out
  out=$(pc enable default c1 2>&1) || rc=$?
  [ "$rc" = 2 ] && grep -q PHASE_TIMEOUT <<<"$out" && grep -q HELPER_TIMEOUT <<<"$out" || return 1
  ! pc sweep >/dev/null 2>&1 && ! pc harvest default c1 "$nonce" 4242 >/dev/null 2>&1 &&
    ! pc report >/dev/null 2>&1 &&
    { echo 'SOOTHFAST_RUNNER_PR_CACHE_PHASE_TIMEOUT=1920' >>"$work/pcfg/env"; pc enable default c1 >/dev/null 2>&1; }
}

sweep_rechecks_the_store_inside_the_lock() {
  fresh_pc
  first_job || return 1
  local root=$work/pc/pv/v/soothfast-prcache-o-a lock=$work/pc/state/prcache/soothfast-prcache-o-a/7.lock holder
  cp -a "$root/data/7" "$work/stash" && rm -rf "$root/data/7"
  flock "$lock" bash -c "sleep 1; cp -a '$work/stash' '$root/data/7'" &
  holder=$!
  sleep 0.3
  pc sweep >/dev/null 2>&1
  wait "$holder"
  [ -e "$work/pc/state/prcache/soothfast-prcache-o-a/7/bench.json" ] && [ -e "$root/data/7/bench/artifact" ]
}

helpers_refuse_missing_or_unlabelled_volumes() {
  fresh_pc
  pc enable default c1 >/dev/null 2>&1 || return 1
  ! pc helper default c1 missing-overlay rw - list >/dev/null 2>&1 &&
    [ ! -e "$work/pc/pv/v/missing-overlay" ] &&
    mkdir "$work/pc/pv/v/plain" && ! pc helper default c1 plain rw - list >/dev/null 2>&1
}

drop_before_enable_creates_nothing() {
  fresh_pc
  pc drop 7 >/dev/null 2>&1 && pc sweep >/dev/null 2>&1 && pc report >/dev/null 2>&1 &&
    [ ! -e "$work/pc/pv/v/soothfast-prcache-o-a" ]
}

an_unlabelled_store_is_never_swept_or_dropped() {
  fresh_pc
  mkdir -p "$work/pc/pv/v/soothfast-prcache-o-a/data/7/bench"
  : >"$work/pc/pv/v/soothfast-prcache-o-a/data/7/bench/f"
  ! pc sweep >/dev/null 2>&1 && ! pc drop 7 >/dev/null 2>&1 &&
    [ -e "$work/pc/pv/v/soothfast-prcache-o-a/data/7/bench/f" ]
}

the_trusted_cache_is_never_a_store() {
  fresh_pc 'SOOTHFAST_RUNNER_PR_CACHE_VOLUME=soothfast-cache-o-a
'
  mkdir -p "$work/pc/pv/v/soothfast-cache-o-a/data/7/bench"
  : >"$work/pc/pv/v/soothfast-cache-o-a/data/7/bench/f"
  echo '1' >"$work/pc/pv/l/soothfast-cache-o-a"
  ! pc sweep >/dev/null 2>&1 && ! pc drop 7 >/dev/null 2>&1 &&
    [ -e "$work/pc/pv/v/soothfast-cache-o-a/data/7/bench/f" ]
}

metadata_without_a_store_still_attaches() {
  fresh_pc
  first_job || return 1
  rm -rf "$work/pc/pv/v/c1-overlay-$nonce" "$work/pc/pv/v/soothfast-prcache-o-a/data/7"
  run_attach && [ "$outcome" = ready ] &&
    [ -f "$work/pc/state/prcache-run/c1-$nonce.json" ] &&
    job_writes bench two && pc harvest default c1 "$nonce" 4242 && store_has 7 bench two
}

repository_case_follows_the_api() {
  fresh_pc 'SOOTHFAST_RUNNER_REPO=O/A
'
  sed -i '0,/SOOTHFAST_RUNNER_REPO=o\/a/{/SOOTHFAST_RUNNER_REPO=o\/a/d}' "$work/pcfg/env"
  first_job &&
    rm -rf "$work/pc/pv/v/c1-overlay-$nonce" && run_attach && [ "$outcome" = ready ] &&
    [ "$(cat "$work/pc/pv/v/c1-overlay-$nonce/o/a/bench/current/artifact")" = "built at one" ]
}

odd_base_branch_names_are_safe() {
  # shellcheck disable=SC2016
  local ref='feat/x;y$(touch '"$work"'/pwned)' encoded
  fresh_pc
  encoded=$(jq -rn --arg r "$ref" '$r | @uri')
  jq --arg ref "$ref" '.base.ref = $ref' "$work/pc/api/_pulls_7" >"$work/x" && mv "$work/x" "$work/pc/api/_pulls_7"
  echo "{\"commit\":{\"sha\":\"$b1\"}}" >"$work/pc/api/_branches_${encoded,,}"
  first_job && [ ! -e "$work/pwned" ] && grep -q "/branches/${encoded,,}" "$work/pc/api/requests"
}

hanging_api_is_bounded() {
  fresh_pc 'SOOTHFAST_RUNNER_API_TIMEOUT=1
'
  local start=$SECONDS
  CURL_HANG=1 run_attach && [ "$outcome" = denied ] && [ $((SECONDS - start)) -lt 10 ] || return 1
  rm -rf "$work/pc/pv/v/c1-overlay-$nonce"
  run_attach && [ "$outcome" = ready ] || return 1
  start=$SECONDS
  CURL_HANG=1 pc harvest default c1 "$nonce" 4242 && [ $((SECONDS - start)) -lt 10 ]
}

busy_lock_delays_attach_but_stays_inside_the_wait() {
  fresh_pc
  mkdir -p "$work/pc/state/prcache/soothfast-prcache-o-a"
  local lock=$work/pc/state/prcache/soothfast-prcache-o-a/7.lock start holder
  ( flock 8; sleep 1 ) 8>"$lock" &
  holder=$!
  sleep 0.2
  run_attach && [ "$outcome" = ready ] || return 1
  wait "$holder"
  rm -rf "$work/pc/pv/v/c1-overlay-$nonce" "$work/pc/pv/v/soothfast-prcache-o-a"
  exec 8>"$lock"
  flock 8
  start=$SECONDS
  run_attach
  exec 8>&-
  [ "$outcome" = denied ] && [ $((SECONDS - start)) -lt 10 ]
}

two_attaches_for_one_pull_request_are_serialised() {
  fresh_pc
  first_job || return 1
  second_job_fixtures
  rm -rf "$work/pc/pv/v/c1-overlay-$nonce"
  local b first
  attach_slot c1 "$nonce" 4242 100 >"$work/a.out" &
  first=$!
  b=$(attach_slot c2 aaaaaaaaaaaaaaaa 4343 101)
  wait "$first"
  [ "$b" = ready ] && [ "$(cat "$work/a.out")" = ready ] &&
    [ -e "$work/pc/pv/v/c2-overlay-aaaaaaaaaaaaaaaa/o/a/bench/current/artifact" ] &&
    [ -f "$work/pc/state/prcache-run/c2-aaaaaaaaaaaaaaaa.json" ] && [ -f "$work/pc/state/prcache-run/c1-$nonce.json" ]
}

a_hung_helper_is_killed_and_releases_the_lock() {
  fresh_pc 'SOOTHFAST_RUNNER_PR_CACHE_HELPER_TIMEOUT=2
'
  first_job || return 1
  rm -rf "$work/pc/pv/v/c1-overlay-$nonce"
  run_attach && [ "$outcome" = ready ] || return 1
  job_writes bench two
  local start=$SECONDS
  HELPER_HANG_CMD=harvest pc harvest default c1 "$nonce" 4242
  [ $((SECONDS - start)) -lt 20 ] && pc drop 7 >/dev/null 2>&1 && [ ! -e "$work/pc/pv/v/soothfast-prcache-o-a/data/7" ]
}

helper_walk_is_bounded_and_survives_a_pipe() {
  fresh_helper_dirs
  overlay_name small
  helper harvest o/r 7 1000000 100 8 >/dev/null || return 1
  overlay_name big
  local gen=$work/h/overlay/o/r/big/1700000000000000000
  mkdir -p "$gen/d"
  seq 1 60000 | (cd "$gen/d" && xargs touch)
  [ "$(helper harvest o/r 7 1000000 1000 8)" = rejected ] &&
    [ -e "$work/h/store/data/7/small/file" ]
}

helper_harvest_recovers_after_a_killed_helper() {
  fresh_helper_dirs
  overlay_name bench
  mkdir -p "$work/h/store/tmp/7.new.1" "$work/h/store/tmp/7.new.AAAAAA/x" "$work/h/store/tmp/8.new.1"
  chmod 500 "$work/h/store/tmp/7.new.AAAAAA/x"
  helper harvest o/r 7 1000000 100 8 >/dev/null &&
    [ -e "$work/h/store/data/7/bench/file" ] &&
    [ ! -e "$work/h/store/tmp/7.new.1" ] && [ ! -e "$work/h/store/tmp/7.new.AAAAAA" ] && [ -e "$work/h/store/tmp/8.new.1" ] || return 1
  local gen=$work/h/overlay/o/r/bench/1700000000000000000 hp
  seq 1 40000 | (cd "$gen" && xargs touch)
  PRCACHE_STORE=$work/h/store PRCACHE_OVERLAY=$work/h/overlay PRCACHE_REFLINK=auto setsid "$dir/prcache-helper.sh" harvest o/r 7 1000000 100000 8 >/dev/null 2>&1 &
  hp=$!
  sleep 0.3
  kill -9 -- "-$hp" 2>/dev/null || kill -9 "$hp" 2>/dev/null || true
  wait "$hp" 2>/dev/null || true
  helper harvest o/r 7 1000000 100000 8 >/dev/null &&
    [ -e "$work/h/store/data/7/bench/file" ] &&
    ! compgen -G "$work/h/store/tmp/7.*" >/dev/null
}

helper_counts_every_hard_link() {
  fresh_helper_dirs
  overlay_name bench
  local gen=$work/h/overlay/o/r/bench/1700000000000000000
  head -c 3000 /dev/zero >"$gen/big"
  ln "$gen/big" "$gen/twin1"
  ln "$gen/big" "$gen/twin2"
  [ "$(helper harvest o/r 7 7000 100 8)" = rejected ] &&
    helper harvest o/r 7 10000 100 8 | grep -q '^saved bench 9[0-9][0-9][0-9] '
}

helper_handles_awkward_file_names() {
  fresh_helper_dirs
  overlay_name bench
  local gen=$work/h/overlay/o/r/bench/1700000000000000000
  : >"$gen/-rf"
  : >"$gen/$(printf 'a\nb')"
  : >"$gen/--help"
  mkdir -p "$work/h/overlay/o/r/-x/1700000000000000000" "$work/h/overlay/o/r/$(printf 'has\nnewline')/1700000000000000000"
  ln -s 1700000000000000000 "$work/h/overlay/o/r/-x/current"
  helper harvest o/r 7 1000000 100 8 >"$work/out" &&
    [ "$(grep -c '^saved' "$work/out")" = 1 ] &&
    [ -e "$work/h/store/data/7/bench/-rf" ] && [ -e "$work/h/store/data/7/bench/--help" ] &&
    [ -e "$work/h/store/data/7/bench/$(printf 'a\nb')" ]
}

check "a stale run state from a dead launch is never harvested into another pull request" stale_state_is_never_harvested
check "run state for another launch nonce or runner is refused" foreign_state_is_refused
check "launch clears stale state and kills the whole attach group" launch_clears_stale_state_and_kills_the_attach_group
check "an attach killed while serving reaps the helper it started" attach_killed_while_serving_reaps_its_helpers
check "a phase limit below the helper limits plus the wait is refused everywhere" phase_timeout_must_cover_the_helper_limits
check "sweep re-reads the store under the lock before dropping metadata" sweep_rechecks_the_store_inside_the_lock
check "helpers refuse a missing or unlabelled volume without creating it" helpers_refuse_missing_or_unlabelled_volumes
check "drop, sweep and report before the store exists create nothing" drop_before_enable_creates_nothing
check "sweep and drop refuse an unlabelled store volume" an_unlabelled_store_is_never_swept_or_dropped
check "sweep and drop refuse a store setting that names the trusted cache" the_trusted_cache_is_never_a_store
check "metadata without a store still attaches and can be harvested" metadata_without_a_store_still_attaches
check "the repository path follows the API's case" repository_case_follows_the_api
check "a base branch with a slash and shell metacharacters is safe" odd_base_branch_names_are_safe
check "a hanging API is bounded for attach and harvest" hanging_api_is_bounded
check "a busy lock delays attach inside the wait and then denies" busy_lock_delays_attach_but_stays_inside_the_wait
check "two attaches for one pull request both finish" two_attaches_for_one_pull_request_are_serialised
check "a hung helper is killed at its limit and the lock is released" a_hung_helper_is_killed_and_releases_the_lock
check "the helper rejects a tree far over the file cap and keeps the old store" helper_walk_is_bounded_and_survives_a_pipe
check "a helper killed mid-harvest does not block the next harvest" helper_harvest_recovers_after_a_killed_helper
check "the size cap counts every hard link" helper_counts_every_hard_link
check "names with newlines and leading dashes are handled" helper_handles_awkward_file_names
check "sizes over 4 GiB are reported whole" helper_reports_sizes_over_four_gib
check "concurrent probes do not collide" concurrent_probes_do_not_collide

# kp ARGS: keep.sh with the stubbed podman against the volumes under $work/pc/pv.
kp() {
  PATH=$work/bin:$PATH PV=$work/pc/pv DIAG_HELPER=$dir/diag-helper.sh SOOTHFAST_RUNNER_CONFIG_DIR=$work/pcfg \
    SOOTHFAST_RUNNER_STATE_DIR=$work/pc/state "$dir/keep.sh" "$@"
}

# job_volume NAME VOLUME [POOL]: a labelled job volume as launch.sh creates it.
job_volume() {
  PATH=$work/bin:$PATH PV=$work/pc/pv podman volume create --label soothfast-runner=1 --label "soothfast-runner.container=$1" \
    --label "soothfast-runner.pool=${3:-default}" "$2" >/dev/null
}

# listener_file FILE RESULT: what the listener prints for a job, RESULT being a result, started or none.
listener_file() {
  {
    echo '2026-12-05 03:00:00Z: Listening for Jobs'
    [ "$2" = none ] || echo '2026-12-05 03:00:10Z: Running job: build'
    case $2 in none | started) ;; *) echo "2026-12-05 03:05:00Z: Job build completed with result: $2" ;; esac
  } >"$1"
  : >"$1.done"
}

held_count() {
  PATH=$work/bin:$PATH PV=$work/pc/pv podman volume ls -q --filter label=soothfast-runner=1 | grep -c '^soothfast-held-' || true
}

hold_decisions() {
  local hold status stopped result want
  while read -r hold status stopped result want; do
    fresh_pc "SOOTHFAST_RUNNER_HOLD=$hold
"
    job_volume c1 c1-runner
    job_volume c1 c1-home
    job_volume c1 "c1-overlay-$nonce"
    listener_file "$work/listener" "$result"
    kp finish default c1 "$status" "$stopped" "$work/listener" c1-runner c1-home "c1-overlay-$nonce" || return 1
    [ "$(held_count)" = "$want" ] || { echo "$hold $status $stopped $result: held $(held_count), want $want" >&2; return 1; }
    [ ! -e "$work/pc/pv/v/c1-runner" ] && [ ! -e "$work/pc/pv/v/c1-overlay-$nonce" ] || return 1
  done <<'ROWS'
never 0 0 Failed 0
failed 0 0 Failed 2
failed 0 0 Succeeded 0
failed 0 0 Skipped 0
failed 0 0 Canceled 2
failed 0 0 started 2
failed 1 0 Succeeded 2
failed 1 0 none 0
failed 1 1 Failed 0
always 0 0 Succeeded 2
always 0 0 none 0
ROWS
}

held_volumes_keep_their_labels_and_name_the_time() {
  fresh_pc 'SOOTHFAST_RUNNER_HOLD=failed
'
  job_volume c1 c1-runner
  job_volume c1 c1-home
  listener_file "$work/listener" Failed
  kp finish default c1 0 0 "$work/listener" c1-runner c1-home
  local held
  held=$(PATH=$work/bin:$PATH PV=$work/pc/pv podman volume ls -q | grep -E '^soothfast-held-[0-9]{8}T[0-9]{6}Z-c1-runner$')
  [ -n "$held" ] &&
    [ "$(PATH=$work/bin:$PATH PV=$work/pc/pv podman volume inspect --format '{{index .Labels "soothfast-runner.pool"}}' "$held")" = default ] &&
    [ "$(PATH=$work/bin:$PATH PV=$work/pc/pv podman volume inspect --format '{{index .Labels "soothfast-runner.container"}}' "$held")" = c1 ]
}

# held_set STAMP NAME POOL: a held pair as finish leaves it.
held_set() {
  job_volume "$2" "soothfast-held-$1-$2-runner" "$3"
  job_volume "$2" "soothfast-held-$1-$2-home" "$3"
}

held_clean_enforces_count_and_age_per_pool() {
  fresh_pc 'SOOTHFAST_RUNNER_HOLD_MAX=2
SOOTHFAST_RUNNER_HOLD_MAX_AGE_DAYS=3
SOOTHFAST_RUNNER_HOLD_MAX_TOTAL=1000g
'
  local s5 s2 s1 s0
  s5=$(date -u -d '5 days ago' +%Y%m%dT%H%M%SZ)
  s2=$(date -u -d '2 days ago' +%Y%m%dT%H%M%SZ)
  s1=$(date -u -d '1 day ago' +%Y%m%dT%H%M%SZ)
  s0=$(date -u -d '1 hour ago' +%Y%m%dT%H%M%SZ)
  held_set "$s5" c1 default
  held_set "$s2" c1 default
  held_set "$s1" c1 default
  held_set "$s0" c1 default
  held_set "$s5" c9 other
  job_volume c1 c1-runner
  kp clean default || return 1
  [ ! -e "$work/pc/pv/v/soothfast-held-$s5-c1-runner" ] && [ ! -e "$work/pc/pv/v/soothfast-held-$s2-c1-home" ] &&
    [ -e "$work/pc/pv/v/soothfast-held-$s1-c1-runner" ] && [ -e "$work/pc/pv/v/soothfast-held-$s0-c1-home" ] &&
    [ -e "$work/pc/pv/v/soothfast-held-$s5-c9-runner" ] && [ -e "$work/pc/pv/v/c1-runner" ]
}

launch_keeps_a_failed_job_and_its_diagnostics() {
  fresh_pc "SOOTHFAST_RUNNER_HOLD=failed
SOOTHFAST_RUNNER_DIAG_DIR=$work/diag
"
  echo '{"encoded_jit_config":"abc","runner":{"id":4242}}' >"$work/pc/api/_actions_runners_generate-jitconfig"
  local name=sf-h-default-trusted-1 old
  old=$(date -u -d '1 day ago' +%Y%m%dT%H%M%SZ)
  held_set "$old" "$name" default
  cat >"$work/pc/job.sh" <<JOB
#!/usr/bin/env bash
printf '2026-12-05 03:00:10Z: Running job: build\n2026-12-05 03:05:00Z: Job build completed with result: Failed\n'
echo worker >"\$PV/v/$name-diag/Worker_1.log"
JOB
  chmod +x "$work/pc/job.sh"
  JOB_SCRIPT=$work/pc/job.sh launch 1 trusted >"$work/launch.out" 2>/dev/null || return 1
  grep -q 'completed with result: Failed' "$work/launch.out" &&
    [ "$(held_count)" = 4 ] &&
    [ -e "$work/pc/pv/v/soothfast-held-$old-$name-runner" ] &&
    [ ! -e "$work/pc/pv/v/$name-diag" ] &&
    compgen -G "$work/diag/$name-*/Worker_1.log" >/dev/null &&
    grep -q 'completed with result: Failed' "$work/diag/$name"-*/listener.log &&
    [ "$(stat -c %a "$work/diag")" = 700 ] &&
    [ "$(stat -c %a "$work/diag/$name"-*/Worker_1.log)" = 600 ]
}

launch_with_the_settings_off_keeps_nothing() {
  fresh_pc
  echo '{"encoded_jit_config":"abc","runner":{"id":4242}}' >"$work/pc/api/_actions_runners_generate-jitconfig"
  printf '#!/usr/bin/env bash\nprintf "2026-12-05 03:00:10Z: Running job: build\\n2026-12-05 03:05:00Z: Job build completed with result: Failed\\n"\n' >"$work/pc/job.sh"
  chmod +x "$work/pc/job.sh"
  JOB_SCRIPT=$work/pc/job.sh launch 1 trusted >"$work/launch.out" 2>/dev/null || return 1
  [ "$(held_count)" = 0 ] && ! compgen -G "$work/pc/pv/v/sf-h-*" >/dev/null && [ ! -e "$work/pc/state/listener" ] &&
    ! grep -q 'prcache\|keep.sh\|-diag' "$work/pc/pv/log"
}

launch_reclaim_leaves_held_volumes() {
  fresh_pc
  echo '{"encoded_jit_config":"abc","runner":{"id":4242}}' >"$work/pc/api/_actions_runners_generate-jitconfig"
  held_set "$(date -u +%Y%m%dT%H%M%SZ)" sf-h-default-trusted-1 default
  job_volume sf-h-default-trusted-1 sf-h-default-trusted-1-runner
  launch 1 trusted >/dev/null 2>&1 || return 1
  [ "$(held_count)" = 2 ] && [ ! -e "$work/pc/pv/v/sf-h-default-trusted-1-runner" ]
}

capture_is_bounded_and_passes_everything_through() {
  fresh_pc
  local total
  total=$(head -c 3000000 /dev/zero | tr '\0' a | fold -w 100 | kp capture "$work/cap" 64k | wc -c)
  [ "$total" -ge 3000000 ] && [ -e "$work/cap.done" ] &&
    [ "$(stat -c %s "$work/cap")" -le 70000 ] && [ "$(stat -c %s "$work/cap.old")" -le 70000 ]
}

keep_settings_are_validated() {
  fresh_pc
  local setting
  for setting in HOLD=sometimes PROXY_LOG=2 DIAG_DIR=relative/dir DIAG_DIR=/ HOLD_MAX=0 DIAG_MAX_TOTAL=lots DIAG_TIMEOUT=x; do
    printf 'SOOTHFAST_RUNNER_%s\n' "$setting" >>"$work/pcfg/env"
    ! kp clean default >/dev/null 2>"$work/err" || return 1
    grep -q "SOOTHFAST_RUNNER_${setting%%=*}" "$work/err" || return 1
    sed -i '$d' "$work/pcfg/env"
  done
}

diag_tree() {
  rm -rf "$work/dsrc" "$work/dout"
  mkdir -p "$work/dsrc/pages" "$work/dsrc/a/b/c/d" "$work/dout" "$work/outside"
  echo outside >"$work/outside/secret"
  echo runner >"$work/dsrc/Runner_1.log"
  echo worker >"$work/dsrc/Worker_1.log"
  chmod 4755 "$work/dsrc/Worker_1.log"
  seq 1 5000 >"$work/dsrc/big.log"
  echo page >"$work/dsrc/pages/p1.log"
  echo deep >"$work/dsrc/a/b/c/d/e.log"
  echo deep3 >"$work/dsrc/a/b/c.log"
  ln -s "$work/outside/secret" "$work/dsrc/link.log"
  ln -s "$work/outside" "$work/dsrc/ldir"
  ln -s "$work/outside/secret" "$work/dsrc/pages/link.log"
  mkfifo "$work/dsrc/pipe"
  : >"$work/dsrc/-rf"
  : >"$work/dsrc/has space"
  : >"$work/dsrc/$(printf 'a\nb')"
}

diag_helper() {
  DIAG_SRC=$work/dsrc DIAG_OUT=$work/dout "$dir/diag-helper.sh" copy "$@"
}

diag_helper_copies_only_safe_regular_files() {
  diag_tree
  local out
  out=$(diag_helper 4000 1000000 100) || return 1
  [[ $out =~ ^done\ [0-9]+\ [0-9]+\ [0-9]+$ ]] &&
    [ -f "$work/dout/Runner_1.log" ] && [ -f "$work/dout/Worker_1.log" ] && [ -f "$work/dout/pages/p1.log" ] && [ -f "$work/dout/a/b/c.log" ] &&
    [ ! -e "$work/dout/link.log" ] && [ ! -e "$work/dout/ldir" ] && [ ! -e "$work/dout/pages/link.log" ] && [ ! -e "$work/dout/pipe" ] &&
    [ ! -e "$work/dout/-rf" ] && [ ! -e "$work/dout/has space" ] && [ ! -e "$work/dout/a/b/c/d/e.log" ] &&
    [ "$(find "$work/dout" -type f | wc -l)" = 5 ] &&
    [ -z "$(find "$work/dout" -type f ! -perm 600)" ] && [ -z "$(find "$work/dout" -mindepth 1 -type d ! -perm 700)" ] &&
    [ -z "$(find "$work/dout" -type l)" ] &&
    [ "$(stat -c %s "$work/dout/big.log")" = 4000 ] && [ "$(tail -n 1 "$work/dout/big.log")" = 5000 ]
}

diag_helper_caps_total_and_count() {
  diag_tree
  diag_helper 4000 5000 100 >/dev/null || return 1
  [ "$(cat "$work/dout"/* "$work/dout"/*/* 2>/dev/null | wc -c)" -le 5000 ] || return 1
  rm -rf "$work/dout" && mkdir "$work/dout"
  diag_helper 4000 1000000 2 >/dev/null && [ "$(find "$work/dout" -type f | wc -l)" = 2 ]
}

diag_clean_enforces_age_and_total() {
  fresh_pc "SOOTHFAST_RUNNER_DIAG_DIR=$work/diag
SOOTHFAST_RUNNER_DIAG_MAX_AGE_DAYS=14
SOOTHFAST_RUNNER_DIAG_MAX_TOTAL=30k
"
  mkdir -p "$work/diag"
  local d
  for d in c1-20261101T000000Z:20 c1-20261120T000000Z:2 c1-20261121T000000Z:1 c1-20261122T000000Z:0; do
    mkdir "$work/diag/${d%%:*}"
    head -c 12000 /dev/zero >"$work/diag/${d%%:*}/f"
    touch -d "${d##*:} days ago" "$work/diag/${d%%:*}"
  done
  mkdir -p "$work/diag/.partial-c1-AAAAAA" "$work/diag/.partial-c1-BBBBBB"
  touch -d '3 days ago' "$work/diag/.partial-c1-AAAAAA"
  kp clean default || return 1
  [ ! -e "$work/diag/c1-20261101T000000Z" ] && [ ! -e "$work/diag/c1-20261120T000000Z" ] &&
    [ -e "$work/diag/c1-20261121T000000Z" ] && [ -e "$work/diag/c1-20261122T000000Z" ] &&
    [ ! -e "$work/diag/.partial-c1-AAAAAA" ] && [ -e "$work/diag/.partial-c1-BBBBBB" ]
}

diag_dir_is_private() {
  fresh_pc "SOOTHFAST_RUNNER_DIAG_DIR=$work/diag
"
  mkdir -p "$work/diag" && chmod 755 "$work/diag"
  job_volume c1 c1-diag
  echo log >"$work/pc/pv/v/c1-diag/Worker_1.log"
  listener_file "$work/listener" Succeeded
  kp finish default c1 0 0 "$work/listener" c1-diag || return 1
  [ "$(stat -c %a "$work/diag")" = 700 ] && [ -z "$(find "$work/diag" -mindepth 1 -type d ! -perm 700)" ] &&
    [ ! -e "$work/pc/pv/v/c1-diag" ] && [ -z "$(find "$work/diag" -name '.partial-*')" ]
}

diag_unlabelled_volume_is_refused() {
  fresh_pc "SOOTHFAST_RUNNER_DIAG_DIR=$work/diag
"
  PATH=$work/bin:$PATH PV=$work/pc/pv podman volume create c1-diag >/dev/null
  echo log >"$work/pc/pv/v/c1-diag/Worker_1.log"
  listener_file "$work/listener" Succeeded
  kp finish default c1 0 0 "$work/listener" c1-diag >/dev/null 2>&1
  ! compgen -G "$work/diag/c1-*" >/dev/null
}

diag_mount_is_a_volume_only_when_kept() {
  local off on
  export SOOTHFAST_RUNNER_CONFIG_DIR=$work/cfg
  off=$(bash -c "source $dir/lib.sh; load_pool default; VOLUME_PREFIX=sf-x; sandbox_args pr 1")
  on=$(SOOTHFAST_RUNNER_DIAG_DIR=/var/tmp/d bash -c "source $dir/lib.sh; load_pool default; VOLUME_PREFIX=sf-x; sandbox_args pr 1")
  grep -qx 'type=tmpfs,destination=/opt/runner/_diag,tmpfs-size=256m,U=true' <<<"$off" && ! grep -q -- '-diag' <<<"$off" &&
    grep -qx 'type=volume,source=sf-x-diag,destination=/opt/runner/_diag' <<<"$on" && ! grep -q '_diag,tmpfs' <<<"$on" &&
    [ "$(diff <(echo "$off") <(echo "$on") | grep -c '^>')" = 1 ]
}

proxy_conf_replaces_only_the_access_log_line() {
  fresh_pc
  local conf
  conf=$(SOOTHFAST_RUNNER_CONFIG_DIR=$work/pcfg bash -c "source $dir/lib.sh; export SOOTHFAST_RUNNER_STATE_DIR=$work/pc/state; load_pool default; PROXY_LOG=0; proxy_conf")
  [ "$conf" = "$dir/proxy/squid.conf" ] || return 1
  conf=$(bash -c "source $dir/lib.sh; export SOOTHFAST_RUNNER_STATE_DIR=$work/pc/state; load_pool default; PROXY_LOG=1; PROXY=tproxy; proxy_conf")
  [ "$conf" = "$work/pc/state/proxy/tproxy.conf" ] &&
    ! grep -q '^access_log none' "$conf" && grep -q '^access_log stdio:/dev/stdout soothfast' "$conf" && grep -q '^logformat soothfast ' "$conf" &&
    [ "$(diff "$dir/proxy/squid.conf" "$conf" | grep -c '^<')" = 1 ] &&
    ! grep -q '%ru\|%>ru\|%rp\|%>h\|%{User' "$conf"
  printf 'http_port 3128\n' >"$work/plain.conf"
  ! bash -c "source $dir/lib.sh; export SOOTHFAST_RUNNER_STATE_DIR=$work/pc/state; load_pool default; PROXY_LOG=1; PROXY_CONF=$work/plain.conf; proxy_conf" >/dev/null 2>&1
}

proxy_is_created_with_a_bounded_log_only_when_asked() {
  fresh_pc
  local off on
  off=$(SOOTHFAST_RUNNER_CONFIG_DIR=$work/pcfg PATH=$work/bin:$PATH PV=$work/pc/pv XDG_RUNTIME_DIR=$work/pc bash -c "source $dir/lib.sh; export SOOTHFAST_RUNNER_STATE_DIR=$work/pc/state; load_pool default; PROXY=tproxy; ensure_proxy; grep 'run -d' \$PV/log")
  on=$(SOOTHFAST_RUNNER_CONFIG_DIR=$work/pcfg PATH=$work/bin:$PATH PV=$work/pc/pv XDG_RUNTIME_DIR=$work/pc SOOTHFAST_RUNNER_PROXY_LOG=1 SOOTHFAST_RUNNER_PROXY_LOG_MAX_SIZE=5m bash -c "source $dir/lib.sh; export SOOTHFAST_RUNNER_STATE_DIR=$work/pc/state; load_pool default; PROXY=tproxy; ensure_proxy; grep 'run -d' \$PV/log | tail -n 1")
  ! grep -q -e '--log' <<<"$off" && grep -q -e '--log-driver k8s-file --log-opt max-size=5m' <<<"$on" && grep -q 'proxy/tproxy.conf:/etc/squid/squid.conf:ro' <<<"$on" &&
    grep -q "$dir/proxy/squid.conf:/etc/squid/squid.conf:ro" <<<"$off"
}

check "a held job keeps its labels and carries the hold time in its name" held_volumes_keep_their_labels_and_name_the_time
check "hold never, failed and always decide on exit status, listener result, stop and a started job" hold_decisions
check "held volumes are cleaned by count and age, per pool, leaving other volumes" held_clean_enforces_count_and_age_per_pool
check "a launch keeps a failed job's volumes and diagnostics and reclaim leaves held sets alone" launch_keeps_a_failed_job_and_its_diagnostics
check "a launch with the settings off creates no keep state" launch_with_the_settings_off_keeps_nothing
check "reclaiming a slot's leftovers skips held volumes" launch_reclaim_leaves_held_volumes
check "capture passes output through and keeps a bounded tail" capture_is_bounded_and_passes_everything_through
check "keep settings are validated and named" keep_settings_are_validated
check "the diagnostics helper copies only regular files with valid names, truncated and private" diag_helper_copies_only_safe_regular_files
check "the diagnostics helper caps the job total and the file count" diag_helper_caps_total_and_count
check "kept diagnostics are cleaned by age and total size, oldest first" diag_clean_enforces_age_and_total
check "the diagnostics directory and its entries are mode 700" diag_dir_is_private
check "an unlabelled diagnostics volume is not copied" diag_unlabelled_volume_is_refused
check "_diag is a volume only when diagnostics are kept" diag_mount_is_a_volume_only_when_kept
check "the proxy log replaces only the access_log line and logs no path or header" proxy_conf_replaces_only_the_access_log_line
check "the proxy gets a bounded log driver only when the log is on" proxy_is_created_with_a_bounded_log_only_when_asked

capture_survives_a_newline_free_flood() {
  fresh_pc
  local bytes
  bytes=$(head -c 24000000 /dev/zero | tr '\0' a | (ulimit -v 80000; kp capture "$work/cap" 1m) | wc -c)
  [ "$bytes" = 24000000 ] && [ -e "$work/cap.done" ] &&
    [ "$(stat -c %s "$work/cap")" -le 1114112 ] && [ "$(stat -c %s "$work/cap.old")" -le 1114112 ] &&
    [ "$(( $(stat -c %s "$work/cap") + $(stat -c %s "$work/cap.old") ))" -ge 1048576 ]
}

capture_keeps_line_endings_exactly() {
  fresh_pc
  local want got
  want=$(printf 'one\n\ntwo\nthree-without-newline')
  got=$(printf 'one\n\ntwo\nthree-without-newline' | kp capture "$work/cap" 1m; echo x)
  [ "$got" = "${want}x" ] && [ "$(cat "$work/cap")" = "$want" ] &&
    [ "$(head -c 100000 /dev/zero | tr '\0' b | kp capture "$work/cap" 1m | wc -c)" = 100000 ] &&
    [ "$(printf '%s\n' "$(head -c 65536 /dev/zero | tr '\0' c)" | kp capture "$work/cap" 1m | wc -c)" = 65537 ]
}

capture_never_detaches_the_launch_from_the_output() {
  fresh_pc
  mkdir "$work/ro" && chmod 555 "$work/ro"
  local got
  got=$(printf 'a\nb\n' | kp capture "$work/ro/cap" 1m; echo "rc=$?") && [ "$got" = $'a\nb\nrc=0' ] &&
    got=$(printf 'a\nb\n' | kp capture "$work/missing-dir/cap" 1m; echo "rc=$?") && [ "$got" = $'a\nb\nrc=0' ]
  local status=$?
  chmod 755 "$work/ro"
  return "$status"
}

held_volume_over_the_size_cap_is_removed_not_held() {
  fresh_pc 'SOOTHFAST_RUNNER_HOLD=failed
SOOTHFAST_RUNNER_HOLD_MAX_SIZE=64k
'
  job_volume c1 c1-runner
  job_volume c1 c1-home
  head -c 200000 /dev/zero >"$work/pc/pv/v/c1-runner/big"
  listener_file "$work/listener" Failed
  kp finish default c1 0 0 "$work/listener" c1-runner c1-home 2>"$work/err" || return 1
  [ "$(held_count)" = 0 ] && [ ! -e "$work/pc/pv/v/c1-runner" ] && [ ! -e "$work/pc/pv/v/c1-home" ] && grep -q 'HOLD_MAX_SIZE' "$work/err"
}

held_volume_that_cannot_be_measured_is_not_held() {
  fresh_pc 'SOOTHFAST_RUNNER_HOLD=failed
'
  job_volume c1 c1-runner
  job_volume c1 c1-home
  mkdir "$work/pc/pv/v/c1-home/sealed" && : >"$work/pc/pv/v/c1-home/sealed/f" && chmod 000 "$work/pc/pv/v/c1-home/sealed"
  listener_file "$work/listener" Failed
  kp finish default c1 0 0 "$work/listener" c1-runner c1-home 2>"$work/err"
  local status=$?
  chmod 755 "$work/pc/pv/v/c1-home/sealed" 2>/dev/null || true
  [ "$status" = 0 ] && [ "$(held_count)" = 0 ] && grep -q 'could not measure' "$work/err"
}

held_total_cap_removes_the_oldest_sets() {
  fresh_pc 'SOOTHFAST_RUNNER_HOLD_MAX=10
SOOTHFAST_RUNNER_HOLD_MAX_SIZE=10k
SOOTHFAST_RUNNER_HOLD_MAX_TOTAL=15k
'
  local s3 s2 s1
  s3=$(date -u -d '3 hours ago' +%Y%m%dT%H%M%SZ)
  s2=$(date -u -d '2 hours ago' +%Y%m%dT%H%M%SZ)
  s1=$(date -u -d '1 hour ago' +%Y%m%dT%H%M%SZ)
  held_set "$s3" c1 default
  held_set "$s2" c2 default
  held_set "$s1" c3 default
  mkdir -p "$work/pc/state/held"
  echo 9000 >"$work/pc/state/held/soothfast-held-$s3-c1"
  echo 9000 >"$work/pc/state/held/soothfast-held-$s1-c3"
  kp clean default || return 1
  [ ! -e "$work/pc/pv/v/soothfast-held-$s3-c1-runner" ] && [ ! -e "$work/pc/state/held/soothfast-held-$s3-c1" ] &&
    [ ! -e "$work/pc/pv/v/soothfast-held-$s2-c2-runner" ] && [ -e "$work/pc/pv/v/soothfast-held-$s1-c3-home" ] &&
    [ -e "$work/pc/state/held/soothfast-held-$s1-c3" ]
}

held_set_is_recorded_and_a_failed_rename_falls_back_to_removal() {
  fresh_pc 'SOOTHFAST_RUNNER_HOLD=failed
'
  job_volume c1 c1-runner
  job_volume c1 c1-home
  listener_file "$work/listener" Failed
  kp finish default c1 0 0 "$work/listener" c1-runner c1-home 2>/dev/null || return 1
  [ "$(held_count)" = 2 ] && [ -n "$(ls "$work/pc/state/held")" ] || return 1
  job_volume c2 c2-runner
  job_volume c2 c2-home
  RENAME_FAIL=1 kp finish default c2 0 0 "$work/listener" c2-runner c2-home 2>"$work/err" || return 1
  [ "$(held_count)" = 2 ] && [ ! -e "$work/pc/pv/v/c2-runner" ] && [ ! -e "$work/pc/pv/v/c2-home" ] && grep -q 'could not rename' "$work/err"
}

proxy_conf_is_safe_under_concurrent_slots() {
  fresh_pc
  local i out
  for i in $(seq 40); do
    ( SOOTHFAST_RUNNER_CONFIG_DIR=$work/pcfg SOOTHFAST_RUNNER_STATE_DIR=$work/pc/state bash -c "source $dir/lib.sh; load_pool default; PROXY_LOG=1; PROXY=tproxy; proxy_conf" >"$work/conf.$i" 2>&1 ) &
  done
  wait
  for i in $(seq 40); do
    out=$(cat "$work/conf.$i")
    [ "$out" = "$work/pc/state/proxy/tproxy.conf" ] || return 1
  done
  [ "$(find "$work/pc/state/proxy" -type f | wc -l)" = 1 ] &&
    [ "$(diff "$dir/proxy/squid.conf" "$work/pc/state/proxy/tproxy.conf" | grep -c '^<')" = 1 ] && [ "$(stat -c %a "$work/pc/state/proxy/tproxy.conf")" = 644 ]
}

diag_dir_must_be_dedicated() {
  fresh_pc "SOOTHFAST_RUNNER_DIAG_DIR=$work/diag
"
  mkdir -p "$work/diag"
  kp clean default >/dev/null 2>&1 || return 1
  mkdir "$work/diag/c1-20261101T000000Z" "$work/diag/.partial-c1-AAAAAA"
  kp clean default >/dev/null 2>&1 || return 1
  : >"$work/diag/notes.txt"
  ! kp clean default >/dev/null 2>"$work/err" && grep -q 'dedicated' "$work/err" || return 1
  rm "$work/diag/notes.txt"
  mkdir "$work/diag/photos"
  ! kp clean default >/dev/null 2>&1 || return 1
  rmdir "$work/diag/photos"
  printf 'SOOTHFAST_RUNNER_DIAG_DIR=%s\n' "$HOME" >"$work/pcfg/env2" && cat "$work/pcfg/env2" >>"$work/pcfg/env"
  ! kp clean default >/dev/null 2>"$work/err" && grep -q 'home directory' "$work/err"
}

logs_script_prints_a_locked_down_inspect_command() {
  fresh_pc "SOOTHFAST_RUNNER_DIAG_DIR=$work/diag
SOOTHFAST_RUNNER_PROXY_LOG=1
"
  held_set "$(date -u +%Y%m%dT%H%M%SZ)" c1 default
  mkdir -p "$work/diag/c1-20261101T000000Z"
  local out
  out=$(PATH=$work/bin:$PATH PV=$work/pc/pv SOOTHFAST_RUNNER_CONFIG_DIR=$work/pcfg SOOTHFAST_RUNNER_STATE_DIR=$work/pc/state "$dir/logs.sh" default) || return 1
  grep -q 'proxy log:     on' <<<"$out" && grep -q 'c1-20261101T000000Z' <<<"$out" && grep -q -e '--network none' <<<"$out" &&
    grep -q 'ro,nosuid,nodev,noexec' <<<"$out" && grep -q -e '--read-only' <<<"$out" && grep -q -e '--cap-drop=all' <<<"$out" &&
    grep -q 'soothfast-held-.*-c1-runner' <<<"$out"
}

diag_helper_bounds_its_listing() {
  diag_tree
  rm -rf "$work/dsrc/"* && mkdir "$work/dsrc/many"
  seq 1 200 | (cd "$work/dsrc/many" && xargs -I{} sh -c 'echo x >f{}')
  local out
  out=$(diag_helper 4000 1000000 1) || return 1
  [[ $out =~ ^done\ ([0-9]+)\ [0-9]+\ ([0-9]+)$ ]] && [ "${BASH_REMATCH[1]}" = 1 ] && [ $((BASH_REMATCH[1] + BASH_REMATCH[2])) -le 10 ]
}

diag_helper_copies_hard_links_sparse_and_odd_files_safely() {
  diag_tree
  rm -rf "$work/dsrc/"* "$work/dout/"*
  echo shared >"$work/dsrc/a.log"
  ln "$work/dsrc/a.log" "$work/dsrc/b.log"
  truncate -s 5G "$work/dsrc/sparse.log"
  truncate -s 2T "$work/dsrc/huge.log"
  echo secret >"$work/dsrc/sealed.log" && chmod 000 "$work/dsrc/sealed.log"
  : >"$work/dsrc/$(printf 'tab\tname.log')"
  : >"$work/dsrc/$(printf 'new\nline.log')"
  local out
  out=$(diag_helper 4000 1000000 100) || return 1
  chmod 600 "$work/dsrc/sealed.log"
  [ -f "$work/dout/a.log" ] && [ -f "$work/dout/b.log" ] && [ "$(stat -c %h "$work/dout/a.log")" = 1 ] &&
    [ "$(stat -c %s "$work/dout/sparse.log")" = 4000 ] && [ ! -e "$work/dout/huge.log" ] && [ ! -e "$work/dout/sealed.log" ] &&
    [ "$(find "$work/dout" -type f | wc -l)" = 3 ] && [[ $out =~ ^done\ 3\  ]]
}

launch_arguments_with_the_settings_off_match_the_recorded_ones() {
  local mode got want
  mkdir -p "$work/emptycfg"
  for mode in pr trusted; do
    got=$(SOOTHFAST_RUNNER_CONFIG_DIR=$work/emptycfg bash -c "source $dir/lib.sh; load_pool default; VOLUME_PREFIX=sf-x; PR_CACHE_ACTIVE=; sandbox_args $mode 1")
    want=$(recorded_launch_arguments)
    [ "$mode" = pr ] || want=$(sed -e 's|^soothfast-cache:/cache:ro$|soothfast-cache:/cache:rw|' -e 's|^RUNNER_POOL=pr$|RUNNER_POOL=trusted|' <<<"$want")
    [ "$got" = "$want" ] || { diff <(echo "$want") <(echo "$got") >&2; return 1; }
  done
}

recorded_launch_arguments() {
  cat <<'ARGS'
--rm
--read-only
--cap-drop=all
--security-opt
no-new-privileges
--network
soothfast-runner-net
--cpus
8
--memory
13g
--memory-swap
13g
--pids-limit
4096
--tmpfs
/tmp:rw,exec,nosuid,size=4g
--mount
type=volume,source=sf-x-home,destination=/home/runner
--mount
type=volume,source=sf-x-runner,destination=/opt/runner
--mount
type=tmpfs,destination=/opt/runner/_diag,tmpfs-size=256m,U=true
-v
soothfast-cache:/cache:ro
-e
SOOTHFAST_LOCAL_CACHE=/cache
-e
CARGO_BUILD_JOBS=8
-e
HTTP_PROXY=http://soothfast-runner-proxy:3128
-e
HTTPS_PROXY=http://soothfast-runner-proxy:3128
-e
http_proxy=http://soothfast-runner-proxy:3128
-e
https_proxy=http://soothfast-runner-proxy:3128
-e
NO_PROXY=soothfast-runner-proxy,localhost,127.0.0.1,::1
-e
no_proxy=soothfast-runner-proxy,localhost,127.0.0.1,::1
-e
RUNNER_POOL=pr
ARGS
}

check "a newline-free flood is read in bounded chunks and the capture stays bounded" capture_survives_a_newline_free_flood
check "capture passes every byte through, newlines included" capture_keeps_line_endings_exactly
check "a failing capture file never stops the output" capture_never_detaches_the_launch_from_the_output
check "a held set over the size cap is removed, not held" held_volume_over_the_size_cap_is_removed_not_held
check "a volume that cannot be measured is not held" held_volume_that_cannot_be_measured_is_not_held
check "held sets past the total cap are removed oldest first, unrecorded ones counting as the cap" held_total_cap_removes_the_oldest_sets
check "a held set is recorded and a failed rename removes the volumes" held_set_is_recorded_and_a_failed_rename_falls_back_to_removal
check "concurrent slots writing the proxy config always get a whole file" proxy_conf_is_safe_under_concurrent_slots
check "the diagnostics directory must be dedicated and not the home directory" diag_dir_must_be_dedicated
check "logs.sh prints a read-only, no-network inspect command for a held volume" logs_script_prints_a_locked_down_inspect_command
check "the diagnostics helper stops listing at ten times the file cap" diag_helper_bounds_its_listing
check "the diagnostics helper handles hard links, sparse, oversized, unreadable and odd names" diag_helper_copies_hard_links_sparse_and_odd_files_safely
check "launch arguments with the settings off equal the recorded ones" launch_arguments_with_the_settings_off_match_the_recorded_ones

concurrent_launches_share_one_cache_volume() {
  fresh_pc
  local i
  for i in 1 2 3 4 5 6; do
    ( CREATE_DELAY=0.3 pc enable default "c$i" >"$work/en.$i" 2>&1; echo $? >"$work/en.$i.rc" ) &
  done
  wait
  for i in 1 2 3 4 5 6; do
    [ "$(cat "$work/en.$i.rc")" = 0 ] || { cat "$work/en.$i" >&2; return 1; }
  done
  [ "$(PATH=$work/bin:$PATH PV=$work/pc/pv podman volume ls -q --filter label=soothfast-runner.prcache=1 | wc -l)" = 1 ]
}

concurrent_launch_does_not_fail_on_the_cache_volume() {
  fresh_pc
  echo '{"encoded_jit_config":"abc","runner":{"id":4242}}' >"$work/pc/api/_actions_runners_generate-jitconfig"
  local i
  for i in 1 2 3 4; do
    ( CREATE_DELAY=0.2 launch "$i" trusted >"$work/ln.$i" 2>&1; echo $? >"$work/ln.$i.rc" ) &
  done
  wait
  for i in 1 2 3 4; do
    [ "$(cat "$work/ln.$i.rc")" = 0 ] || { cat "$work/ln.$i" >&2; return 1; }
  done
}

stale_runners() {
  cat <<'JSON'
{"runners":[
{"id":101,"name":"sf-h-default-pr-1-a1b2c3","status":"offline","busy":false},
{"id":102,"name":"sf-h-default-pr-1-d4e5f6","status":"offline","busy":true},
{"id":103,"name":"sf-h-default-pr-1-0a0a0a","status":"online","busy":false},
{"id":104,"name":"sf-h-default-pr-2-a1b2c3","status":"offline","busy":false},
{"id":105,"name":"sf-h-other-pr-1-a1b2c3","status":"offline","busy":false},
{"id":106,"name":"sf-h-default-pr-1-zzzzzz","status":"offline","busy":false},
{"id":107,"name":"sf-h-default-big-pr-1-a1b2c3","status":"offline","busy":false},
{"id":108,"name":"someone-else","status":"offline","busy":false}
]}
JSON
}

tidy() {
  PATH=$work/bin:$PATH PV=$work/pc/pv API_DIR=$work/pc/api SOOTHFAST_RUNNER_CONFIG_DIR=$work/pcfg SOOTHFAST_RUNNER_STATE_DIR=$work/pc/state "$dir/tidy.sh" "$@"
}

tidy_setup() {
  fresh_pc "${1:-}"
  stale_runners >"$work/pc/api/_actions_runners"
  : >"$work/pc/api/_actions_runners_101" && : >"$work/pc/api/_actions_runners_104"
}

tidy_removes_only_this_slots_offline_idle_runners() {
  tidy_setup
  tidy default pr 1 >/dev/null 2>&1 || return 1
  [ "$(grep -c '^DELETE ' "$work/pc/api/calls")" = 1 ] && grep -qx 'DELETE /actions/runners/101' "$work/pc/api/calls"
}

tidy_for_a_pool_covers_its_slots_only() {
  tidy_setup
  tidy default >/dev/null 2>&1 || return 1
  [ "$(grep '^DELETE ' "$work/pc/api/calls" | sort | tr '\n' ' ')" = 'DELETE /actions/runners/101 DELETE /actions/runners/104 ' ]
}

tidy_can_be_turned_off_and_survives_a_failed_delete() {
  tidy_setup 'SOOTHFAST_RUNNER_TIDY=0
'
  tidy default >/dev/null 2>&1 || return 1
  ! grep -q '^DELETE ' "$work/pc/api/calls" 2>/dev/null || return 1
  tidy_setup
  : >"$work/pc/api/_actions_runners_101.err"
  tidy default >"$work/out" 2>&1 || return 1
  grep -qx 'DELETE /actions/runners/104' "$work/pc/api/calls" && grep -q 'could not remove runner 101' "$work/out"
}

tidy_listing_failure_is_reported() {
  tidy_setup
  rm "$work/pc/api/_actions_runners"
  ! tidy default pr 1 >/dev/null 2>"$work/err" && grep -q 'cannot list' "$work/err"
}

launch_tidies_its_slot_and_a_failure_never_blocks_it() {
  tidy_setup
  echo '{"encoded_jit_config":"abc","runner":{"id":4242}}' >"$work/pc/api/_actions_runners_generate-jitconfig"
  : >"$work/pc/api/_actions_runners_101.err"
  launch 1 pr >/dev/null 2>&1 || return 1
  grep -qx 'DELETE /actions/runners/101' "$work/pc/api/calls" && grep -qx 'POST /actions/runners/generate-jitconfig' "$work/pc/api/calls"
}

launch_without_tidy_makes_no_delete_call() {
  tidy_setup 'SOOTHFAST_RUNNER_TIDY=0
'
  echo '{"encoded_jit_config":"abc","runner":{"id":4242}}' >"$work/pc/api/_actions_runners_generate-jitconfig"
  launch 1 pr >/dev/null 2>&1 || return 1
  ! grep -q '^DELETE ' "$work/pc/api/calls"
}

job_container_output_is_not_also_sent_to_the_journal_driver() {
  fresh_pc
  echo '{"encoded_jit_config":"abc","runner":{"id":4242}}' >"$work/pc/api/_actions_runners_generate-jitconfig"
  launch 1 trusted >/dev/null 2>&1 || return 1
  [ "$(grep -c '^run --name sf-h-default-trusted-1 --log-driver none ' "$work/pc/pv/log")" = 1 ]
}

check "slots starting together all get the pull request cache" concurrent_launches_share_one_cache_volume
check "launches starting together all survive creating the shared volumes" concurrent_launch_does_not_fail_on_the_cache_volume
check "tidy deletes only this slot's offline, idle runners" tidy_removes_only_this_slots_offline_idle_runners
check "tidy for a pool covers its slots and not another pool's" tidy_for_a_pool_covers_its_slots_only
check "tidy can be turned off and carries on past a failed delete" tidy_can_be_turned_off_and_survives_a_failed_delete
check "tidy fails when the runner list cannot be read" tidy_listing_failure_is_reported
check "a launch tidies its slot and a failure does not block it" launch_tidies_its_slot_and_a_failure_never_blocks_it
check "a launch with tidy off deletes nothing" launch_without_tidy_makes_no_delete_call
check "the job container does not also log through the journal driver" job_container_output_is_not_also_sent_to_the_journal_driver

# proxy_run STATE CODE: runs lib.sh code against the stub with the proxy in the given state.
proxy_run() {
  local state=$1
  shift
  fresh_pc
  echo "$state" >"$work/pc/pv/proxy-state"
  : >"$work/pc/pv/log"
  PATH=$work/bin:$PATH PV=$work/pc/pv XDG_RUNTIME_DIR=$work/pc SOOTHFAST_RUNNER_CONFIG_DIR=$work/pcfg SOOTHFAST_RUNNER_STATE_DIR=$work/pc/state \
    SOOTHFAST_RUNNER_PROXY_START_WAIT=2 SOOTHFAST_RUNNER_LOCK_FILE=$work/pc/lock bash -c "source $dir/lib.sh; load_pool default; $*"
}

proxy_health_names_what_is_wrong() {
  local out
  proxy_run healthy proxy_healthy &&
    ! out=$(proxy_run missing proxy_healthy 2>&1) && grep -q 'does not exist' <<<"$out" &&
    ! out=$(proxy_run dead proxy_healthy 2>&1) && grep -q 'not running' <<<"$out" &&
    ! out=$(proxy_run nopid proxy_healthy 2>&1) && grep -q 'lost its conmon' <<<"$out" &&
    ! out=$(proxy_run silent proxy_healthy 2>&1) && grep -q 'does not answer' <<<"$out"
}

proxy_is_left_alone_when_healthy_and_replaced_otherwise() {
  local state
  proxy_run healthy ensure_proxy 2>/dev/null || return 1
  ! grep -q -e 'run -d' -e 'rm -f' "$work/pc/pv/log" || return 1
  for state in missing dead nopid silent; do
    proxy_run "$state" ensure_proxy 2>/dev/null || return 1
    grep -q 'run -d --name soothfast-runner-proxy ' "$work/pc/pv/log" || { echo "$state: no new proxy" >&2; return 1; }
    [ "$state" = missing ] || grep -q 'rm -f --time 0 soothfast-runner-proxy' "$work/pc/pv/log" || { echo "$state: not removed first" >&2; return 1; }
    [ "$(cat "$work/pc/pv/proxy-state")" = healthy ] || return 1
  done
}

proxy_is_started_in_a_scope_of_its_own_when_systemd_is_there() {
  proxy_run missing ensure_proxy 2>/dev/null &&
    grep -q -e '--user --scope .* podman run -d --name soothfast-runner-proxy' "$work/pc/pv/scope.log" || return 1
  NO_SCOPE=1 proxy_run missing ensure_proxy 2>/dev/null && grep -q 'run -d --name soothfast-runner-proxy ' "$work/pc/pv/log"
}

slots_starting_together_create_one_proxy() {
  fresh_pc
  echo missing >"$work/pc/pv/proxy-state"
  : >"$work/pc/pv/log"
  local i
  for i in 1 2 3 4 5 6; do
    ( PATH=$work/bin:$PATH PV=$work/pc/pv XDG_RUNTIME_DIR=$work/pc SOOTHFAST_RUNNER_CONFIG_DIR=$work/pcfg SOOTHFAST_RUNNER_STATE_DIR=$work/pc/state \
        SOOTHFAST_RUNNER_LOCK_FILE=$work/pc/lock bash -c "source $dir/lib.sh; load_pool default; ensure_proxy" >/dev/null 2>&1; echo $? >"$work/px.$i" ) &
  done
  wait
  for i in 1 2 3 4 5 6; do [ "$(cat "$work/px.$i")" = 0 ] || return 1; done
  [ "$(grep -c 'run -d --name soothfast-runner-proxy ' "$work/pc/pv/log")" = 1 ]
}

proxy_service_entry_point_runs_in_the_foreground() {
  fresh_pc
  : >"$work/pc/pv/log"
  echo missing >"$work/pc/pv/proxy-state"
  local env=("PATH=$work/bin:$PATH" "PV=$work/pc/pv" "XDG_RUNTIME_DIR=$work/pc" "SOOTHFAST_RUNNER_CONFIG_DIR=$work/pcfg" "SOOTHFAST_RUNNER_STATE_DIR=$work/pc/state" "SOOTHFAST_RUNNER_LOCK_FILE=$work/pc/lock" SOOTHFAST_RUNNER_PROXY_START_WAIT=2)
  env "${env[@]}" "$dir/proxy.sh" up >/dev/null 2>&1 &&
    grep -q '^run --replace --name soothfast-runner-proxy ' "$work/pc/pv/log" && ! grep -q 'run --replace.* -d ' "$work/pc/pv/log" &&
    env "${env[@]}" "$dir/proxy.sh" wait &&
    env "${env[@]}" "$dir/proxy.sh" down && grep -q 'rm -f --time 10 soothfast-runner-proxy' "$work/pc/pv/log" &&
    ! env "${env[@]}" "$dir/proxy.sh" bogus 2>/dev/null
}

heartbeat_stops_advertising_when_the_proxy_is_down() {
  local out
  rm -f "$work/cfg/pools/third.env"
  out=$(PROXY_STATE=silent heartbeat 2>&1) && return 1
  grep -q 'does not answer' <<<"$out" && grep -q 'not advertising' <<<"$out" && grep -q '^o/a SOOTHFAST_RUNNERS {"t":0,"labels":\[\]}$' "$work/log" &&
    ! grep -q '"labels":\[\["' "$work/log"
}

unit_files_tie_the_runners_to_a_proxy_service_of_its_own() {
  grep -q '^Wants=soothfast-proxy.service$' "$dir/systemd/soothfast-runner@.service" &&
    grep -q '^After=soothfast-proxy.service$' "$dir/systemd/soothfast-runner@.service" &&
    ! grep -q '^Requires=' "$dir/systemd/soothfast-runner@.service" &&
    grep -q '^Restart=always$' "$dir/systemd/soothfast-proxy.service" &&
    grep -q 'proxy.sh up$' "$dir/systemd/soothfast-proxy.service" && grep -q 'proxy.sh wait$' "$dir/systemd/soothfast-proxy.service" &&
    grep -q 'proxy.sh down$' "$dir/systemd/soothfast-proxy.service"
}

check "proxy health says which of missing, stopped, orphaned or silent it is" proxy_health_names_what_is_wrong
check "a healthy proxy is left alone and any other is replaced under the lock" proxy_is_left_alone_when_healthy_and_replaced_otherwise
check "the proxy is created in a scope of its own, and still created without systemd-run" proxy_is_started_in_a_scope_of_its_own_when_systemd_is_there
check "six slots starting together create the proxy once" slots_starting_together_create_one_proxy
check "proxy.sh runs the proxy in the foreground, waits for it and takes it down" proxy_service_entry_point_runs_in_the_foreground
check "the heartbeat stops advertising when the proxy does not answer" heartbeat_stops_advertising_when_the_proxy_is_down
check "the runner unit wants the proxy unit and the proxy unit restarts always" unit_files_tie_the_runners_to_a_proxy_service_of_its_own

guard_finish || failed=1
exit "$failed"
