#!/usr/bin/env bash
# Shared by launch.sh, heartbeat.sh and smoke.sh; source it, do not run it.
# Every setting is a SOOTHFAST_RUNNER_* variable, optionally set in the env file
# (see env.example); the table in README.md lists them all.

RUNNER_DIR=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
env_file=${SOOTHFAST_RUNNER_ENV:-$HOME/.config/soothfast-runner/env}
if [ -f "$env_file" ]; then
  set -a
  # shellcheck disable=SC1090
  source "$env_file"
  set +a
fi
CACHE_VOLUME=${SOOTHFAST_RUNNER_CACHE:-soothfast-cache}
CPUS=${SOOTHFAST_RUNNER_CPUS:-8}
MEMORY=${SOOTHFAST_RUNNER_MEMORY:-13g}
PIDS=${SOOTHFAST_RUNNER_PIDS:-4096}
NETWORK=${SOOTHFAST_RUNNER_NETWORK:-soothfast-runner-net}
PROXY=${SOOTHFAST_RUNNER_PROXY:-soothfast-runner-proxy}
PROXY_IMAGE=${SOOTHFAST_RUNNER_PROXY_IMAGE:-docker.io/ubuntu/squid@sha256:6a097f68bae708cedbabd6188d68c7e2e7a38cedd05a176e1cc0ba29e3bbe029}
PROXY_CONF=${SOOTHFAST_RUNNER_PROXY_CONF:-$RUNNER_DIR/proxy/squid.conf}
TMP_SIZE=${SOOTHFAST_RUNNER_TMP_SIZE:-4g}
DIAG_SIZE=${SOOTHFAST_RUNNER_DIAG_SIZE:-256m}
LABELS_PR=${SOOTHFAST_RUNNER_LABELS_PR:-self-hosted,soothfast}
LABELS_TRUSTED=${SOOTHFAST_RUNNER_LABELS_TRUSTED:-self-hosted,soothfast-trusted}
GROUP_ID=${SOOTHFAST_RUNNER_GROUP_ID:-1}
NAME_PREFIX=${SOOTHFAST_RUNNER_NAME_PREFIX:-sf-$(hostname -s)}
API_URL=${SOOTHFAST_RUNNER_API_URL:-https://api.github.com}
PROXY_URL=http://$PROXY:3128

ensure_proxy() {
  (
    flock 9
    podman network exists "$NETWORK" || podman network create --internal "$NETWORK" >/dev/null
    if ! podman container exists "$PROXY"; then
      podman run -d --name "$PROXY" --network "$NETWORK" --network podman \
        --read-only --cap-drop=all --cap-add=setuid --cap-add=setgid \
        --security-opt no-new-privileges \
        --tmpfs /var/spool/squid --tmpfs /var/log/squid --tmpfs /run --tmpfs /tmp \
        -v "$PROXY_CONF:/etc/squid/squid.conf:ro" \
        "$PROXY_IMAGE" >/dev/null 9>&-
    else
      podman start "$PROXY" >/dev/null 9>&-
    fi
  ) 9>"${XDG_RUNTIME_DIR:-/run/user/$UID}/soothfast-runner.lock"
}

# Prints the flags shared by every sandboxed container: mode is pr or trusted.
sandbox_args() {
  local mode=$1 cache_mode=ro
  [ "$mode" = trusted ] && cache_mode=rw
  printf '%s\n' \
    --rm --read-only --cap-drop=all --security-opt no-new-privileges \
    --network "$NETWORK" \
    --cpus "$CPUS" --memory "$MEMORY" --memory-swap "$MEMORY" --pids-limit "$PIDS" \
    --tmpfs /tmp:rw,exec,nosuid,size="$TMP_SIZE" \
    --mount type=volume,destination=/home/runner \
    --mount type=volume,destination=/opt/runner/_work \
    --mount type=tmpfs,destination=/opt/runner/_diag,tmpfs-size="$DIAG_SIZE",U=true \
    -v "$CACHE_VOLUME:/cache:$cache_mode" \
    -e SOOTHFAST_LOCAL_CACHE=/cache \
    ${SOOTHFAST_LOCAL_CACHE_KEEP:+-e "SOOTHFAST_LOCAL_CACHE_KEEP=$SOOTHFAST_LOCAL_CACHE_KEEP"} \
    -e CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-$CPUS}" \
    -e "HTTP_PROXY=$PROXY_URL" -e "HTTPS_PROXY=$PROXY_URL" \
    -e "http_proxy=$PROXY_URL" -e "https_proxy=$PROXY_URL" \
    -e "NO_PROXY=$PROXY" -e "no_proxy=$PROXY" \
    -e "RUNNER_POOL=$mode"
}

# labels_json POOL: the pool's labels as a JSON array, trimmed.
labels_json() {
  local csv=$LABELS_PR
  [ "$1" = trusted ] && csv=$LABELS_TRUSTED
  jq -cn --arg csv "$csv" '[$csv | split(",")[] | gsub("^\\s+|\\s+$"; "") | select(. != "")]'
}

# api METHOD PATH [curl args]: the token comes from the file named by SOOTHFAST_RUNNER_TOKEN_FILE.
api() {
  local method=$1 path=$2
  shift 2
  printf 'Authorization: Bearer %s\n' "$(<"$SOOTHFAST_RUNNER_TOKEN_FILE")" |
    curl -fsS -X "$method" -H @- \
      -H 'Accept: application/vnd.github+json' -H 'X-GitHub-Api-Version: 2022-11-28' \
      "$API_URL/repos/$REPO$path" "$@"
}

REPO=${SOOTHFAST_RUNNER_REPO:-Verdenroz/soothfast}
