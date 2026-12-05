#!/usr/bin/env bash
# Shared by launch.sh, heartbeat.sh and smoke.sh; source it, do not run it.
# Every setting is a SOOTHFAST_RUNNER_* variable, optionally set in the shared env
# file or a pool file (see env.example); the table in README.md lists them all.

RUNNER_DIR=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
# The settings in the caller's environment, so each load_pool starts from them and not from another pool's file.
SETTINGS_SNAPSHOT=$(export -p | sed -n 's/^declare -x \(SOOTHFAST_\(RUNNER\|LOCAL\)_[A-Za-z0-9_]*=.*\)/export \1/p' | grep -v '^export SOOTHFAST_RUNNER_CONFIG_DIR=' || true)

config_dir() {
  echo "${SOOTHFAST_RUNNER_CONFIG_DIR:-$HOME/.config/soothfast-runner}"
}

# Every pool with a settings file, plus default.
pool_names() {
  local file
  {
    echo default
    for file in "$(config_dir)"/pools/*.env; do
      [ -f "$file" ] && basename "$file" .env
    done
  } | sort -u
}

# load_pool [POOL]: read the shared env file, then the pool's, and set the
# variables below. Call it once per shell, or inside a subshell per pool.
load_pool() {
  local dir name
  POOL=${1:-default}
  [[ $POOL =~ ^[a-z0-9-]+$ ]] || { echo "pool names are lowercase letters, digits and hyphens, got $POOL" >&2; return 1; }
  dir=$(config_dir)
  for name in $(compgen -e | grep -E '^SOOTHFAST_(RUNNER|LOCAL)_' | grep -vx SOOTHFAST_RUNNER_CONFIG_DIR || true); do
    unset "$name"
  done
  eval "$SETTINGS_SNAPSHOT"
  set -a
  # shellcheck disable=SC1090,SC1091
  [ ! -f "$dir/env" ] || source "$dir/env"
  # shellcheck disable=SC1090,SC1091
  [ ! -f "$dir/pools/$POOL.env" ] || source "$dir/pools/$POOL.env"
  set +a
  REPO=${SOOTHFAST_RUNNER_REPO:-}
  repo_slug=${REPO:+-$(printf '%s' "${REPO,,}" | tr -c 'a-z0-9_.' '-')}
  CACHE_VOLUME=${SOOTHFAST_RUNNER_CACHE:-soothfast-cache$repo_slug}
  PR_CACHE=${SOOTHFAST_RUNNER_PR_CACHE:-}
  PR_CACHE_VOLUME=${SOOTHFAST_RUNNER_PR_CACHE_VOLUME:-soothfast-prcache$repo_slug}
  # shellcheck disable=SC2034 # read by prcache.sh
  PR_CACHE_ON_REWRITE=${SOOTHFAST_RUNNER_PR_CACHE_ON_REWRITE:-discard}
  PR_CACHE_WAIT=${SOOTHFAST_RUNNER_PR_CACHE_WAIT:-60}
  # shellcheck disable=SC2034 # read by prcache.sh
  PR_CACHE_MAX_STORE=${SOOTHFAST_RUNNER_PR_CACHE_MAX_STORE:-8g}
  # shellcheck disable=SC2034 # read by prcache.sh
  PR_CACHE_MAX_TOTAL=${SOOTHFAST_RUNNER_PR_CACHE_MAX_TOTAL:-40g}
  # shellcheck disable=SC2034 # read by prcache.sh
  PR_CACHE_MAX_FILES=${SOOTHFAST_RUNNER_PR_CACHE_MAX_FILES:-500000}
  # shellcheck disable=SC2034 # read by prcache.sh
  PR_CACHE_MAX_NAMES=${SOOTHFAST_RUNNER_PR_CACHE_MAX_NAMES:-8}
  # shellcheck disable=SC2034 # read by prcache.sh
  PR_CACHE_MAX_AGE_DAYS=${SOOTHFAST_RUNNER_PR_CACHE_MAX_AGE_DAYS:-14}
  # shellcheck disable=SC2034 # read by prcache.sh
  PR_CACHE_HELPER_TIMEOUT=${SOOTHFAST_RUNNER_PR_CACHE_HELPER_TIMEOUT:-900}
  # shellcheck disable=SC2034 # read by prcache.sh
  PR_CACHE_PHASE_TIMEOUT=${SOOTHFAST_RUNNER_PR_CACHE_PHASE_TIMEOUT:-2400}
  # shellcheck disable=SC2034 # read by prcache.sh
  STATE_DIR=${SOOTHFAST_RUNNER_STATE_DIR:-${XDG_STATE_HOME:-$HOME/.local/state}/soothfast-runner}
  PR_CACHE_ACTIVE=
  PR_CACHE_OVERLAY=
  NETWORK=${SOOTHFAST_RUNNER_NETWORK:-soothfast-runner-net}
  PROXY=${SOOTHFAST_RUNNER_PROXY:-soothfast-runner-proxy}
  PROXY_IMAGE=${SOOTHFAST_RUNNER_PROXY_IMAGE:-docker.io/ubuntu/squid@sha256:6a097f68bae708cedbabd6188d68c7e2e7a38cedd05a176e1cc0ba29e3bbe029}
  PROXY_CONF=${SOOTHFAST_RUNNER_PROXY_CONF:-$RUNNER_DIR/proxy/squid.conf}
  PROXY_URL=http://$PROXY:3128
  CPUS=${SOOTHFAST_RUNNER_CPUS:-8}
  MEMORY=${SOOTHFAST_RUNNER_MEMORY:-13g}
  PIDS=${SOOTHFAST_RUNNER_PIDS:-4096}
  TMP_SIZE=${SOOTHFAST_RUNNER_TMP_SIZE:-4g}
  DIAG_SIZE=${SOOTHFAST_RUNNER_DIAG_SIZE:-256m}
  LABELS_PR=${SOOTHFAST_RUNNER_LABELS_PR:-self-hosted,soothfast}
  LABELS_TRUSTED=${SOOTHFAST_RUNNER_LABELS_TRUSTED:-self-hosted,soothfast-trusted}
  # shellcheck disable=SC2034 # read by launch.sh
  GROUP_ID=${SOOTHFAST_RUNNER_GROUP_ID:-1}
  # shellcheck disable=SC2034 # read by launch.sh and heartbeat.sh
  NAME_PREFIX=${SOOTHFAST_RUNNER_NAME_PREFIX:-sf-$(hostname -s)}
  API_URL=${SOOTHFAST_RUNNER_API_URL:-https://api.github.com}
  API_TIMEOUT=${SOOTHFAST_RUNNER_API_TIMEOUT:-30}
  TIDY=${SOOTHFAST_RUNNER_TIDY:-1}
  PROXY_START_WAIT=${SOOTHFAST_RUNNER_PROXY_START_WAIT:-30}
  LOCK_FILE=${SOOTHFAST_RUNNER_LOCK_FILE:-${XDG_RUNTIME_DIR:-/run/user/$UID}/soothfast-runner.lock}
  PROXY_LOG=${SOOTHFAST_RUNNER_PROXY_LOG:-0}
  PROXY_LOG_MAX_SIZE=${SOOTHFAST_RUNNER_PROXY_LOG_MAX_SIZE:-20m}
  DIAG_DIR=${SOOTHFAST_RUNNER_DIAG_DIR:-}
  # shellcheck disable=SC2034 # read by keep.sh
  DIAG_MAX_AGE_DAYS=${SOOTHFAST_RUNNER_DIAG_MAX_AGE_DAYS:-14}
  # shellcheck disable=SC2034 # read by keep.sh
  DIAG_MAX_TOTAL=${SOOTHFAST_RUNNER_DIAG_MAX_TOTAL:-1g}
  # shellcheck disable=SC2034 # read by keep.sh
  DIAG_MAX_FILE=${SOOTHFAST_RUNNER_DIAG_MAX_FILE:-16m}
  # shellcheck disable=SC2034 # read by keep.sh
  DIAG_MAX_JOB=${SOOTHFAST_RUNNER_DIAG_MAX_JOB:-128m}
  # shellcheck disable=SC2034 # read by keep.sh
  DIAG_MAX_FILES=${SOOTHFAST_RUNNER_DIAG_MAX_FILES:-500}
  # shellcheck disable=SC2034 # read by keep.sh
  DIAG_TIMEOUT=${SOOTHFAST_RUNNER_DIAG_TIMEOUT:-120}
  # shellcheck disable=SC2034 # read by keep.sh
  LISTENER_MAX=${SOOTHFAST_RUNNER_LISTENER_MAX:-1m}
  HOLD=${SOOTHFAST_RUNNER_HOLD:-never}
  # shellcheck disable=SC2034 # read by keep.sh
  HOLD_MAX=${SOOTHFAST_RUNNER_HOLD_MAX:-3}
  # shellcheck disable=SC2034 # read by keep.sh
  HOLD_MAX_AGE_DAYS=${SOOTHFAST_RUNNER_HOLD_MAX_AGE_DAYS:-3}
  # shellcheck disable=SC2034 # read by keep.sh
  HOLD_MAX_SIZE=${SOOTHFAST_RUNNER_HOLD_MAX_SIZE:-8g}
  # shellcheck disable=SC2034 # read by keep.sh
  HOLD_MAX_TOTAL=${SOOTHFAST_RUNNER_HOLD_MAX_TOTAL:-20g}
}

# check_keep: fail when a setting of the proxy log, the kept diagnostics or the held volumes is malformed.
check_keep() {
  local setting value
  [[ $TIDY =~ ^[01]$ ]] || { echo "SOOTHFAST_RUNNER_TIDY must be 0 or 1, got $TIDY" >&2; return 1; }
  [[ $PROXY_LOG =~ ^[01]$ ]] || { echo "SOOTHFAST_RUNNER_PROXY_LOG must be 0 or 1, got $PROXY_LOG" >&2; return 1; }
  case $HOLD in
    never | failed | always) ;;
    *) echo "SOOTHFAST_RUNNER_HOLD must be never, failed or always, got $HOLD" >&2; return 1 ;;
  esac
  [ -z "$DIAG_DIR" ] || [[ $DIAG_DIR =~ ^/[^[:space:]]+$ && $DIAG_DIR != / ]] ||
    { echo "SOOTHFAST_RUNNER_DIAG_DIR must be an absolute path without spaces, got $DIAG_DIR" >&2; return 1; }
  for setting in DIAG_MAX_AGE_DAYS DIAG_MAX_FILES DIAG_TIMEOUT HOLD_MAX HOLD_MAX_AGE_DAYS PROXY_START_WAIT; do
    value=$setting
    [[ ${!value} =~ ^[1-9][0-9]{0,8}$ ]] || { echo "SOOTHFAST_RUNNER_$setting must be a positive integer, got ${!value}" >&2; return 1; }
  done
  for setting in PROXY_LOG_MAX_SIZE DIAG_MAX_TOTAL DIAG_MAX_FILE DIAG_MAX_JOB LISTENER_MAX HOLD_MAX_SIZE HOLD_MAX_TOTAL; do
    value=$setting
    numfmt --from=iec "${!value^^}" >/dev/null 2>&1 || { echo "SOOTHFAST_RUNNER_$setting must be a size such as 16m, got ${!value}" >&2; return 1; }
  done
  [ -z "$DIAG_DIR" ] || check_diag_dir
}

# check_diag_dir: fail unless the diagnostics directory is one the kit may clean, that is not the home
# directory and holds nothing but entries this feature created.
check_diag_dir() {
  local stamp='[0-9]{8}T[0-9]{6}Z' foreign
  if [ "$(realpath -m -- "$DIAG_DIR")" = "$(realpath -m -- "$HOME")" ]; then
    echo "SOOTHFAST_RUNNER_DIAG_DIR must not be the home directory" >&2
    return 1
  fi
  [ -d "$DIAG_DIR" ] || return 0
  foreign=$(find "$DIAG_DIR" -mindepth 1 -maxdepth 1 -printf '%y %f\n' | { grep -vE "^d ([A-Za-z0-9][A-Za-z0-9._-]*-$stamp(-[0-9]+)?|\.partial-.+)$" || true; } | head -n 1)
  [ -z "$foreign" ] || { echo "SOOTHFAST_RUNNER_DIAG_DIR must be a dedicated directory, but $DIAG_DIR holds: ${foreign#? }" >&2; return 1; }
}

# cpuset SLOT: the slot's cpuset, else the shared one, else nothing.
cpuset() {
  local slotted=SOOTHFAST_RUNNER_CPUSET_$1
  echo "${!slotted:-${SOOTHFAST_RUNNER_CPUSET:-}}"
}

# require_controller NAME SETTING: fail unless the user manager delegates the cgroup controller.
require_controller() {
  local file=/sys/fs/cgroup/user.slice/user-$UID.slice/user@$UID.service/cgroup.controllers
  grep -qw "$1" "$file" 2>/dev/null && return 0
  echo "$2 needs the $1 cgroup controller, which is not delegated to your user session; add" >&2
  echo "'Delegate=cpuset cpu io memory pids' under [Service] in a drop-in for user@.service (see README), then log in again" >&2
  return 1
}

# labels_json MODE: the loaded pool's labels for the trust mode as a JSON array, trimmed.
labels_json() {
  local csv=$LABELS_PR
  [ "$1" = trusted ] && csv=$LABELS_TRUSTED
  jq -cn --arg csv "$csv" '[$csv | split(",")[] | gsub("^\\s+|\\s+$"; "") | select(. != "")]'
}

# check_labels: fail when two pool and mode pairs of one repository on this host share a label set.
check_labels() {
  local pool mode
  for pool in $(pool_names); do
    for mode in pr trusted; do
      ( load_pool "$pool"; printf '%s\t%s\t%s/%s\n' "$REPO" "$(labels_json "$mode" | jq -c sort)" "$pool" "$mode" )
    done
  done | sort | awk -F'\t' '
    $1 == prevrepo && $2 == prevlabels { printf "%s and %s share the labels %s in %s; give each pool and mode of a repository its own label set\n", prevname, $3, $2, ($1 == "" ? "the unset repository" : $1) > "/dev/stderr"; bad = 1 }
    { prevrepo = $1; prevlabels = $2; prevname = $3 }
    END { exit bad }'
}

# check_caches: fail when pools of different repositories use the same cache volume.
check_caches() {
  local pool
  for pool in $(pool_names); do
    ( load_pool "$pool"; [ -z "$REPO" ] || printf '%s\t%s\t%s\n' "$CACHE_VOLUME" "$REPO" "$pool" )
  done | sort | awk -F'\t' '
    $1 == prevvolume && $2 != prevrepo { printf "pool %s (%s) and pool %s (%s) use the cache volume %s; a cache must belong to one repository\n", prevpool, prevrepo, $3, $2, $1 > "/dev/stderr"; bad = 1 }
    { prevvolume = $1; prevrepo = $2; prevpool = $3 }
    END { exit bad }'
}

# check_stores: fail when a pull request cache store is also a trusted cache, or is shared by repositories.
check_stores() {
  local pool
  for pool in $(pool_names); do
    (
      load_pool "$pool"
      [ -z "$REPO" ] || printf '%s\t%s\t%s\tcache\n' "$CACHE_VOLUME" "$REPO" "$pool"
      [ "$PR_CACHE" != 1 ] || printf '%s\t%s\t%s\tstore\n' "$PR_CACHE_VOLUME" "$REPO" "$pool"
    )
  done | sort | awk -F'\t' '
    $1 == prevvolume && ($4 != prevkind || $2 != prevrepo) && ($4 == "store" || prevkind == "store") {
      printf "pool %s (%s %s) and pool %s (%s %s) use the volume %s; a pull request store belongs to one repository and is never a trusted cache\n", prevpool, prevrepo, prevkind, $3, $2, $4, $1 > "/dev/stderr"; bad = 1 }
    { prevvolume = $1; prevrepo = $2; prevpool = $3; prevkind = $4 }
    END { exit bad }'
}

# proxy_conf: prints the squid.conf to mount; with the log on it is the configured one with its
# `access_log none` line replaced by the shipped access log lines.
proxy_conf() {
  local conf=$STATE_DIR/proxy/$PROXY.conf tmp
  [ "$PROXY_LOG" = 1 ] || { echo "$PROXY_CONF"; return 0; }
  mkdir -p "$STATE_DIR/proxy"
  tmp=$(mktemp "$conf.XXXXXX")
  sed -e "/^access_log none\$/{r $RUNNER_DIR/proxy/access-log.conf" -e 'd}' "$PROXY_CONF" >"$tmp"
  grep -q '^access_log stdio:' "$tmp" || { rm -f "$tmp"; echo "SOOTHFAST_RUNNER_PROXY_LOG needs an 'access_log none' line in $PROXY_CONF" >&2; return 1; }
  chmod 644 "$tmp"
  mv "$tmp" "$conf"
  echo "$conf"
}

# proxy_healthy: succeeds when the proxy container runs, its conmon is alive and squid answers a
# real request. Prints why on stderr when not; returns 2 when it merely does not answer yet. A proxy
# whose conmon died (it lived in the cgroup of a unit that was stopped) still shows as Up in podman
# and dies on its next access log write.
proxy_healthy() {
  local running conmon reply
  podman container exists "$PROXY" || { echo "the proxy $PROXY does not exist" >&2; return 1; }
  running=$(podman container inspect --format '{{.State.Running}}' "$PROXY" 2>/dev/null) || running=
  [ "$running" = true ] || { echo "the proxy $PROXY is not running" >&2; return 1; }
  conmon=$(podman container inspect --format '{{.State.ConmonPid}}' "$PROXY" 2>/dev/null) || conmon=
  if ! [[ $conmon =~ ^[1-9][0-9]*$ ]] || ! kill -0 "$conmon" 2>/dev/null; then
    echo "the proxy $PROXY lost its conmon process (the unit that started it was stopped)" >&2
    return 1
  fi
  reply=$(timeout 10 podman exec "$PROXY" bash -c 'exec 3<>/dev/tcp/127.0.0.1/3128 && printf "GET http://127.0.0.1/ HTTP/1.0\r\n\r\n" >&3 && head -n 1 <&3' 2>/dev/null) || reply=
  [[ $reply == HTTP/1.*\ 403* ]] || { echo "the proxy $PROXY does not answer requests" >&2; return 2; }
}

# proxy_wait SECONDS: waits for the proxy to become healthy, then reports why it is not.
proxy_wait() {
  local i
  for ((i = 0; i < $1; i++)); do
    proxy_healthy 2>/dev/null && return 0
    sleep 1
  done
  proxy_healthy
}

# proxy_run_args: fills proxy_args with the flags that create the proxy container.
proxy_run_args() {
  local conf log_args=()
  conf=$(proxy_conf) || return 1
  if [ "$PROXY_LOG" = 1 ]; then
    log_args=(--log-driver k8s-file --log-opt "max-size=$PROXY_LOG_MAX_SIZE" --label soothfast-runner.proxy-log=1)
  fi
  proxy_args=(--name "$PROXY" --network "$NETWORK" --network podman
    --read-only --cap-drop=all --cap-add=setuid --cap-add=setgid
    --security-opt no-new-privileges
    --memory 512m --memory-swap 512m --pids-limit 256
    --tmpfs /var/spool/squid:size=16m --tmpfs /var/log/squid:size=16m --tmpfs /run:size=4m --tmpfs /tmp:size=16m
    "${log_args[@]}"
    -v "$conf:/etc/squid/squid.conf:ro"
    "$PROXY_IMAGE")
}

# proxy_lock_file: the lock every launch and proxy.sh take while they create the network or the proxy.
proxy_lock_file() {
  echo "$LOCK_FILE"
}

# ensure_proxy: leaves a healthy proxy running, creating or replacing it under the lock. The shared
# proxy must outlive whichever runner unit starts it, and a container's conmon lands in the cgroup of
# the caller, which systemd kills with the unit; so it is started in a scope of its own.
ensure_proxy() {
  local have want="" scope=() proxy_args=() rc
  [ "$PROXY_LOG" != 1 ] || want=1
  if systemd-run --user --scope --quiet --collect true 2>/dev/null; then
    scope=(systemd-run --user --scope --quiet --collect)
  fi
  proxy_run_args || return 1
  (
    flock 9
    podman network exists "$NETWORK" || podman network create --internal "$NETWORK" >/dev/null
    if podman container exists "$PROXY"; then
      rc=0
      proxy_healthy || rc=$?
      [ "$rc" != 2 ] || { proxy_wait "$PROXY_START_WAIT" 2>/dev/null && rc=0 || rc=1; }
      if [ "$rc" = 0 ]; then
        have=$(podman container inspect --format '{{index .Config.Labels "soothfast-runner.proxy-log"}}' "$PROXY" 2>/dev/null || true)
        [ "$have" = "$want" ] || echo "the proxy $PROXY was created with the log ${have:-off}; run podman rm -f $PROXY so the next launch applies SOOTHFAST_RUNNER_PROXY_LOG=$PROXY_LOG" >&2
        exit 0
      fi
      echo "replacing the proxy $PROXY" >&2
      podman rm -f --time 0 "$PROXY" >/dev/null
    fi
    "${scope[@]}" podman run -d "${proxy_args[@]}" >/dev/null 9>&-
    proxy_wait "$PROXY_START_WAIT"
  ) 9>"$(proxy_lock_file)"
}

# Prints the flags shared by every sandboxed container of the loaded pool: mode is pr or trusted.
sandbox_args() {
  local mode=$1 slot=${2:-} cache_mode=ro cpus_set
  local no_proxy=$PROXY,localhost,127.0.0.1,::1${SOOTHFAST_RUNNER_NO_PROXY:+,$SOOTHFAST_RUNNER_NO_PROXY}
  local diag_mount="type=tmpfs,destination=/opt/runner/_diag,tmpfs-size=$DIAG_SIZE,U=true"
  [ -z "$DIAG_DIR" ] || [ -z "${VOLUME_PREFIX:-}" ] || diag_mount="type=volume,source=$VOLUME_PREFIX-diag,destination=/opt/runner/_diag"
  [ "$mode" = trusted ] && cache_mode=rw
  cpus_set=$(cpuset "$slot")
  if [ -n "$cpus_set" ]; then require_controller cpuset "SOOTHFAST_RUNNER_CPUSET" || return 1; fi
  if [ -n "${SOOTHFAST_RUNNER_CPU_WEIGHT:-}" ]; then require_controller cpu "SOOTHFAST_RUNNER_CPU_WEIGHT" || return 1; fi
  if [ -n "${SOOTHFAST_RUNNER_IO_WEIGHT:-}" ]; then require_controller io "SOOTHFAST_RUNNER_IO_WEIGHT" || return 1; fi
  printf '%s\n' \
    --rm --read-only --cap-drop=all --security-opt no-new-privileges \
    --network "$NETWORK" \
    --cpus "$CPUS" --memory "$MEMORY" --memory-swap "$MEMORY" --pids-limit "$PIDS" \
    ${cpus_set:+--cpuset-cpus "$cpus_set"} \
    ${SOOTHFAST_RUNNER_CPU_WEIGHT:+--cpu-shares "$SOOTHFAST_RUNNER_CPU_WEIGHT"} \
    ${SOOTHFAST_RUNNER_IO_WEIGHT:+--blkio-weight "$SOOTHFAST_RUNNER_IO_WEIGHT"} \
    --tmpfs /tmp:rw,exec,nosuid,size="$TMP_SIZE" \
    --mount "type=volume${VOLUME_PREFIX:+,source=$VOLUME_PREFIX-home},destination=/home/runner" \
    --mount "type=volume${VOLUME_PREFIX:+,source=$VOLUME_PREFIX-runner},destination=/opt/runner" \
    --mount "$diag_mount" \
    -v "$CACHE_VOLUME:/cache:$cache_mode" \
    -e SOOTHFAST_LOCAL_CACHE=/cache \
    ${SOOTHFAST_LOCAL_CACHE_KEEP:+-e "SOOTHFAST_LOCAL_CACHE_KEEP=$SOOTHFAST_LOCAL_CACHE_KEEP"} \
    ${SOOTHFAST_LOCAL_CACHE_MAX_AGE_DAYS:+-e "SOOTHFAST_LOCAL_CACHE_MAX_AGE_DAYS=$SOOTHFAST_LOCAL_CACHE_MAX_AGE_DAYS"} \
    -e CARGO_BUILD_JOBS="${SOOTHFAST_RUNNER_BUILD_JOBS:-$CPUS}" \
    -e "HTTP_PROXY=$PROXY_URL" -e "HTTPS_PROXY=$PROXY_URL" \
    -e "http_proxy=$PROXY_URL" -e "https_proxy=$PROXY_URL" \
    -e "NO_PROXY=$no_proxy" -e "no_proxy=$no_proxy" \
    -e "RUNNER_POOL=$mode"
  if [ "$mode" = pr ] && [ -n "$PR_CACHE_ACTIVE" ]; then
    printf '%s\n' \
      --mount "type=volume${PR_CACHE_OVERLAY:+,source=$PR_CACHE_OVERLAY},destination=/overlay,nosuid,nodev" \
      -e "SOOTHFAST_RUNNER_PR_CACHE_WAIT=$PR_CACHE_WAIT"
  fi
}

# api METHOD PATH [curl args]: the token comes from the file named by SOOTHFAST_RUNNER_TOKEN_FILE;
# the header goes through a descriptor so stdin stays free for a request body.
api() {
  local method=$1 path=$2
  shift 2
  curl -sS --fail-with-body --connect-timeout 10 --max-time "$API_TIMEOUT" -X "$method" \
    -H @<(printf 'Authorization: Bearer %s\n' "$(<"$SOOTHFAST_RUNNER_TOKEN_FILE")") \
    -H 'Accept: application/vnd.github+json' -H 'X-GitHub-Api-Version: 2022-11-28' \
    "$API_URL/repos/$REPO$path" "$@"
}

