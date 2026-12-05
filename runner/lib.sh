#!/usr/bin/env bash
# Shared by launch.sh, heartbeat.sh and smoke.sh; source it, do not run it.
# Inputs (all optional): SOOTHFAST_RUNNER_{IMAGE,CACHE,CPUS,MEMORY,PIDS,NETWORK,PROXY}.

RUNNER_DIR=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
IMAGE=${SOOTHFAST_RUNNER_IMAGE:-soothfast-runner:latest}
CACHE_VOLUME=${SOOTHFAST_RUNNER_CACHE:-soothfast-cache}
CPUS=${SOOTHFAST_RUNNER_CPUS:-8}
MEMORY=${SOOTHFAST_RUNNER_MEMORY:-13g}
PIDS=${SOOTHFAST_RUNNER_PIDS:-4096}
NETWORK=${SOOTHFAST_RUNNER_NETWORK:-soothfast-runner-net}
PROXY=${SOOTHFAST_RUNNER_PROXY:-soothfast-runner-proxy}
PROXY_IMAGE=docker.io/ubuntu/squid@sha256:6a097f68bae708cedbabd6188d68c7e2e7a38cedd05a176e1cc0ba29e3bbe029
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
        -v "$RUNNER_DIR/proxy/squid.conf:/etc/squid/squid.conf:ro" \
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
    --tmpfs /tmp:rw,exec,nosuid,size=4g \
    --mount type=tmpfs,destination=/home/runner,tmpfs-size=8g,U=true \
    --mount type=tmpfs,destination=/opt/runner/_work,tmpfs-size=24g,U=true \
    --mount type=tmpfs,destination=/opt/runner/_diag,tmpfs-size=256m,U=true \
    -v "$CACHE_VOLUME:/cache:$cache_mode" \
    -e SOOTHFAST_LOCAL_CACHE=/cache \
    -e CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-$CPUS}" \
    -e "HTTP_PROXY=$PROXY_URL" -e "HTTPS_PROXY=$PROXY_URL" \
    -e "http_proxy=$PROXY_URL" -e "https_proxy=$PROXY_URL" \
    -e "NO_PROXY=$PROXY" -e "no_proxy=$PROXY" \
    -e "RUNNER_POOL=$mode"
}

# api METHOD PATH [curl args]: the token comes from the file named by SOOTHFAST_RUNNER_TOKEN_FILE.
api() {
  local method=$1 path=$2
  shift 2
  printf 'Authorization: Bearer %s\n' "$(<"$SOOTHFAST_RUNNER_TOKEN_FILE")" |
    curl -fsS -X "$method" -H @- \
      -H 'Accept: application/vnd.github+json' -H 'X-GitHub-Api-Version: 2022-11-28' \
      "https://api.github.com/repos/$REPO$path" "$@"
}

REPO=${SOOTHFAST_RUNNER_REPO:-Verdenroz/soothfast}
