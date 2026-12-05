#!/usr/bin/env bash
# Checks with real transient user units and a real proxy container that the shared proxy outlives
# the runner unit that started it. Skipped without podman, the proxy image or a user systemd.
# Everything it creates has a test-only name; it never touches the kit's own units or proxy.
# Usage: systemd-test.sh
# shellcheck disable=SC2317,SC2329
set -euo pipefail

dir=$(cd "$(dirname "$0")" && pwd)
id=sf-pxtest-$$
export SOOTHFAST_RUNNER_CONFIG_DIR=$dir/.no-config SOOTHFAST_RUNNER_PROXY=$id-proxy SOOTHFAST_RUNNER_NETWORK=$id-net
export SOOTHFAST_RUNNER_PROXY_LOG=1 SOOTHFAST_RUNNER_PROXY_START_WAIT=40

work=$(mktemp -d)
export SOOTHFAST_RUNNER_STATE_DIR=$work/state SOOTHFAST_RUNNER_LOCK_FILE=$work/lock

# shellcheck source=runner/lib.sh
source "$dir/lib.sh"

if ! command -v podman >/dev/null || ! systemd-run --user --quiet --collect --scope true 2>/dev/null; then
  echo "skip: no podman or user systemd"
  exit 0
fi
load_pool default
podman image exists "$PROXY_IMAGE" || { echo "skip: the proxy image $PROXY_IMAGE is not present"; exit 0; }

units=()
cleanup() {
  local unit
  for unit in "${units[@]}"; do systemctl --user stop "$unit.service" 2>/dev/null || true; done
  podman rm -f --time 0 "$PROXY" >/dev/null 2>&1 || true
  podman network rm "$NETWORK" >/dev/null 2>&1 || true
  rm -rf -- "$work"
}
trap cleanup EXIT

failed=0
check() {
  local name=$1
  shift
  if "$@"; then echo "ok   $name"; else echo "FAIL $name"; failed=1; fi
}

# start_unit NAME BODY: a transient unit standing in for a runner unit; it runs BODY, then stays up.
start_unit() {
  units+=("$id-$1")
  systemd-run --user --quiet --collect --unit "$id-$1" \
    --setenv=SOOTHFAST_RUNNER_CONFIG_DIR --setenv=SOOTHFAST_RUNNER_PROXY --setenv=SOOTHFAST_RUNNER_NETWORK --setenv=SOOTHFAST_RUNNER_PROXY_LOG \
    --setenv=SOOTHFAST_RUNNER_PROXY_START_WAIT --setenv=SOOTHFAST_RUNNER_STATE_DIR --setenv=SOOTHFAST_RUNNER_LOCK_FILE \
    bash -c "source $dir/lib.sh; load_pool default; $2; touch $work/ready-$1; exec sleep 3600"
}

# unit_ready NAME: waits until the unit has run its body and is sleeping.
unit_ready() {
  local i
  for ((i = 0; i < 60; i++)); do
    [ -e "$work/ready-$1" ] && return 0
    sleep 1
  done
  return 1
}

not_healthy() {
  ! proxy_healthy 2>/dev/null
}

conmon_outside() {
  ! grep -q "$id-$1.service" "/proc/$conmon/cgroup"
}

replaced() {
  [ "$before" != "$(podman container inspect --format '{{.Id}}' "$PROXY")" ]
}

healthy_soon() {
  proxy_wait 20 2>/dev/null
}

stop_survives() {
  # the proxy must stay healthy after its unit is stopped, restarted and killed
  local name=$1 action=$2 pid
  case $action in
    stop) systemctl --user stop "$id-$name.service" ;;
    restart) rm -f "$work/ready-$name"; systemctl --user restart "$id-$name.service" ;;
    kill9)
      pid=$(systemctl --user show -p MainPID --value "$id-$name.service")
      rm -f "$work/ready-$name"
      kill -9 "$pid"
      ;;
  esac
  sleep 3
  proxy_healthy 2>/dev/null
}

echo "== control: a proxy started the way the units used to start it"
start_unit old "podman network exists $NETWORK || podman network create --internal $NETWORK >/dev/null; podman run -d --name $PROXY --network $NETWORK --network podman --read-only --cap-drop=all --cap-add=setuid --cap-add=setgid --tmpfs /var/spool/squid:size=16m --tmpfs /var/log/squid:size=16m --tmpfs /run:size=4m --tmpfs /tmp:size=16m --log-driver k8s-file -v $(proxy_conf):/etc/squid/squid.conf:ro $PROXY_IMAGE >/dev/null"
sleep 8
healthy_soon || echo "note: the control proxy never became healthy"
systemctl --user stop "$id-old.service"
sleep 2
if proxy_healthy 2>/dev/null; then
  # the conmon is gone but squid only dies on its next log write
  podman exec "$PROXY" bash -c 'exec 3<>/dev/tcp/127.0.0.1/3128; printf "GET http://127.0.0.1/ HTTP/1.0\r\n\r\n" >&3; head -n 1 <&3' >/dev/null 2>&1 || true
fi
check "control: the old way leaves a proxy that stopping its unit breaks" not_healthy
podman rm -f --time 0 "$PROXY" >/dev/null 2>&1 || true

echo "== the proxy outlives any runner unit"
start_unit a "ensure_proxy"
unit_ready a
start_unit b "ensure_proxy"
sleep 3
check "the proxy is healthy with two units up" proxy_healthy
conmon=$(podman container inspect --format '{{.State.ConmonPid}}' "$PROXY")
check "its conmon is not in the cgroup of the unit that started it" conmon_outside a
check "stopping the unit that started it" stop_survives a stop
start_unit c "ensure_proxy"
unit_ready c
check "restarting a unit" stop_survives c restart
unit_ready c
check "kill -9 of a unit" stop_survives c kill9
check "the proxy answers a real request after all three" proxy_healthy

echo "== a killed proxy is replaced at the next launch"
before=$(podman container inspect --format '{{.Id}}' "$PROXY")
kill -9 "$(podman container inspect --format '{{.State.ConmonPid}}' "$PROXY")"
sleep 2
check "a proxy whose conmon was killed is reported unhealthy" not_healthy
start_unit d "ensure_proxy"
unit_ready d
check "the next launch replaced it" replaced
check "and the replacement is healthy" proxy_healthy

exit "$failed"
