#!/usr/bin/env bash
# Host side of the per-pull-request compile cache. A pull request job gets a private overlay
# volume; this script decides from the GitHub API whether the job may use a store kept for that
# pull request, seeds the overlay from it, and saves the overlay back after the job. Every
# failure leaves the job without a pull request cache. Nothing here reads a job-written tree:
# prcache-helper.sh does that in a container, and its output is matched against fixed patterns.
# Usage: prcache.sh sweep [POOL] | drop PR [POOL] | report [POOL]
# Internal, called by launch.sh: enable POOL CONTAINER | attach POOL CONTAINER RUNNER_ID NONCE |
# harvest POOL CONTAINER NONCE RUNNER_ID (the nonce is per launch; harvest saves only what attach set up for it)
# Internal, called by smoke.sh: helper POOL CONTAINER OVERLAY_VOLUME OVERLAY STORE ARGS... (see prcache-helper.sh)
set -euo pipefail

# shellcheck source=runner/lib.sh
source "$(dirname "$0")/lib.sh"

sha_re='^[0-9a-f]{40}$'
pr_re='^[0-9]{1,9}$'
helper_path=/usr/local/libexec/soothfast-runner/prcache-helper.sh

log() {
  echo "pr cache: $*" >&2
}

setup() {
  local setting
  load_pool "$1"
  HELPER_IMAGE=${SOOTHFAST_RUNNER_IMAGE:-soothfast-runner:latest}
  meta_root=$STATE_DIR/prcache/$PR_CACHE_VOLUME
  case $PR_CACHE_ON_REWRITE in
    discard | keep) ;;
    *) echo "SOOTHFAST_RUNNER_PR_CACHE_ON_REWRITE must be discard or keep, got $PR_CACHE_ON_REWRITE" >&2; return 1 ;;
  esac
  [[ $PR_CACHE_VOLUME =~ ^[A-Za-z0-9][A-Za-z0-9_.-]*$ ]] || { echo "SOOTHFAST_RUNNER_PR_CACHE_VOLUME is not a volume name: $PR_CACHE_VOLUME" >&2; return 1; }
  for setting in WAIT MAX_FILES MAX_NAMES MAX_AGE_DAYS HELPER_TIMEOUT PHASE_TIMEOUT; do
    local value=PR_CACHE_$setting
    [[ ${!value} =~ ^[1-9][0-9]*$ ]] || { echo "SOOTHFAST_RUNNER_PR_CACHE_$setting must be a positive integer, got ${!value}" >&2; return 1; }
  done
  for setting in MAX_STORE MAX_TOTAL; do
    local value=PR_CACHE_$setting
    numfmt --from=iec "${!value^^}" >/dev/null 2>&1 || { echo "SOOTHFAST_RUNNER_PR_CACHE_$setting must be a size such as 8g, got ${!value}" >&2; return 1; }
  done
  [ "$PR_CACHE_WAIT" -ge 10 ] || { echo "SOOTHFAST_RUNNER_PR_CACHE_WAIT must be at least 10, got $PR_CACHE_WAIT" >&2; return 1; }
  [ "$PR_CACHE_PHASE_TIMEOUT" -ge $((2 * PR_CACHE_HELPER_TIMEOUT + PR_CACHE_WAIT + 60)) ] ||
    { echo "SOOTHFAST_RUNNER_PR_CACHE_PHASE_TIMEOUT ($PR_CACHE_PHASE_TIMEOUT) must be at least 2 * SOOTHFAST_RUNNER_PR_CACHE_HELPER_TIMEOUT + SOOTHFAST_RUNNER_PR_CACHE_WAIT + 60 ($((2 * PR_CACHE_HELPER_TIMEOUT + PR_CACHE_WAIT + 60)))" >&2; return 1; }
  max_store=$(numfmt --from=iec "${PR_CACHE_MAX_STORE^^}")
  max_total=$(numfmt --from=iec "${PR_CACHE_MAX_TOTAL^^}")
}

mount_spec() {
  printf 'type=volume,source=%s,destination=%s,nosuid,nodev%s' "$1" "$2" "$([ "$3" = ro ] && echo ,ro)"
}

volume_label() {
  podman volume inspect --format "{{index .Labels \"$2\"}}" "$1" 2>/dev/null
}

# helper OVERLAY STORE ARGS...: runs one helper command with the volumes it needs, each rw, ro or -.
# A volume that is missing or lacks the kit's label is refused, never auto-created. The container
# is killed at HELPER_LIMIT seconds, or the setting; 0 means no limit.
helper() {
  local overlay=$1 store=$2 mounts=() limit=${HELPER_LIMIT:-$PR_CACHE_HELPER_TIMEOUT} limits=()
  shift 2
  if [ "$overlay" != - ]; then
    [ "$(volume_label "$overlay_volume" soothfast-runner)" = 1 ] || { log "refusing $overlay_volume: not a volume of the kit"; return 1; }
    mounts+=(--mount "$(mount_spec "$overlay_volume" /overlay "$overlay")")
  fi
  if [ "$store" != - ]; then
    [ "$(volume_label "$PR_CACHE_VOLUME" soothfast-runner.prcache)" = 1 ] || { log "refusing $PR_CACHE_VOLUME: not created for the cache"; return 1; }
    mounts+=(--mount "$(mount_spec "$PR_CACHE_VOLUME" /store "$store")")
  fi
  # timeout alone only signals the client, and the helper's pid 1 ignores TERM
  [ "$limit" = 0 ] || limits=(--timeout "$limit")
  timeout --foreground -k 10 "$((limit == 0 ? 0 : limit + 15))" podman run --rm "${limits[@]}" --label "soothfast-runner.helper=$helper_owner" \
    --network none --read-only --cap-drop=all --security-opt no-new-privileges \
    --user 1000:1000 --memory 1g --pids-limit 256 \
    "${mounts[@]}" --entrypoint "$helper_path" "$HELPER_IMAGE" "$@" 9>&-
}

reap_helpers() {
  podman ps -aq --filter "label=soothfast-runner.helper=$helper_owner" | xargs -r podman rm -f --time 0 >/dev/null 2>&1 || true
}

# locked PR COMMAND...: runs the command holding the pull request's lock; fails when the lock stays busy.
locked() {
  local pr=$1
  shift
  mkdir -p "$meta_root"
  (
    exec 9>"$meta_root/$pr.lock"
    flock -w "${LOCK_WAIT:-$PR_CACHE_WAIT}" 9 || exit 75
    "$@"
  )
}

# Every name of the pull request that has metadata, one per line.
meta_names() {
  local file
  for file in "$meta_root/$1"/*.json; do
    [ -f "$file" ] || continue
    basename "$file" .json
  done
}

write_meta() {
  local pr=$1 name=$2 head=$3 base=$4 bytes=$5 files=$6 used=$7
  mkdir -p "$meta_root/$pr"
  jq -n --argjson pr "$pr" --arg name "$name" --arg head "$head" --arg base "$base" \
    --argjson bytes "$bytes" --argjson files "$files" --argjson used "$used" \
    '{pr: $pr, name: $name, head: $head, base: $base, bytes: $bytes, files: $files, used: $used}' >"$meta_root/$pr/$name.json.tmp"
  mv "$meta_root/$pr/$name.json.tmp" "$meta_root/$pr/$name.json"
}

# drop_pr PR: removes the store and the metadata; the metadata stays when the store could not be removed.
drop_pr() {
  helper - rw delete "$1" >/dev/null || return 1
  rm -rf "${meta_root:?}/$1"
}

# pull_facts PR: prints state, head sha, base branch, head repository and base repository, tab separated.
pull_facts() {
  local json
  json=$(api GET "/pulls/$1") || return 1
  jq -er '[.state, .head.sha, .base.ref, (.head.repo.full_name // "" | ascii_downcase), (.base.repo.full_name | ascii_downcase)] | @tsv' <<<"$json"
}

branch_tip() {
  api GET "/branches/$(jq -rn --arg ref "$1" '$ref | @uri')" | jq -er .commit.sha
}

# descends OLD NEW: true when NEW contains OLD, so a push added commits instead of rewriting history.
descends() {
  [ "$1" = "$2" ] && return 0
  api GET "/compare/$1...$2" | jq -e '.status == "ahead" or .status == "identical"' >/dev/null
}

# enable POOL CONTAINER: exit 0 when this launch may use the cache, 1 to run without it (one log
# line says why), 2 for a setting that is wrong.
enable() {
  local label probe overlay_volume=$2-probe helper_owner=$2
  setup "$1" || return 2
  [ -n "$REPO" ] || { log "off: no repository set"; return 1; }
  # Slots start together, and the loser of the create race finds the volume the winner made.
  podman volume exists "$PR_CACHE_VOLUME" || podman volume create --label soothfast-runner.prcache=1 "$PR_CACHE_VOLUME" >/dev/null 2>&1 ||
    podman volume exists "$PR_CACHE_VOLUME" || { log "off: cannot create $PR_CACHE_VOLUME"; return 1; }
  label=$(podman volume inspect --format '{{index .Labels "soothfast-runner.prcache"}}' "$PR_CACHE_VOLUME") || { log "off: cannot inspect $PR_CACHE_VOLUME"; return 1; }
  [ "$label" = 1 ] || { log "off: volume $PR_CACHE_VOLUME exists and was not created for the cache"; return 1; }
  podman volume create --label soothfast-runner=1 --label "soothfast-runner.container=$2" "$overlay_volume" >/dev/null || { log "off: cannot create a probe volume"; return 1; }
  probe=$(helper rw rw probe 2>/dev/null) || probe=
  podman volume rm "$overlay_volume" >/dev/null 2>&1 || true
  [ "$probe" = ok ] || { log "off: the volumes do not support reflink copies"; return 1; }
}

# identify RUN_ID RUNNER_ID: prints the pull request number, head sha, base branch and the
# repository's canonical name (the case GITHUB_REPOSITORY has in the job) of a job that
# this runner is running for a same-repository pull request opened by a person, or fails.
identify() {
  local run_id=$1 runner_id=$2 tries i jobs run pr facts state head base_ref head_repo base_repo full_name
  tries=$(((PR_CACHE_WAIT - 5) / 3))
  [ "$tries" -ge 1 ] || tries=1
  for ((i = 1; i <= tries; i++)); do
    if jobs=$(api GET "/actions/runs/$run_id/jobs?filter=latest&per_page=100") &&
      jq -e --argjson id "$runner_id" '[.jobs[] | select(.runner_id == $id and .status == "in_progress")] | length == 1' <<<"$jobs" >/dev/null; then
      break
    fi
    [ "$i" -lt "$tries" ] || { log "run $run_id has no job in progress on this runner"; return 1; }
    sleep 3
  done
  run=$(api GET "/actions/runs/$run_id") || { log "cannot read run $run_id"; return 1; }
  jq -e --arg repo "${REPO,,}" '
    .event == "pull_request"
    and (.repository.full_name | ascii_downcase) == $repo
    and (.head_repository.full_name // "" | ascii_downcase) == $repo
    and .actor.type == "User" and .triggering_actor.type == "User"
    and (.pull_requests | length) == 1
    and (.head_sha | test("^[0-9a-f]{40}$"))' <<<"$run" >/dev/null || { log "run $run_id is not a same-repository pull request run by a person"; return 1; }
  pr=$(jq -r '.pull_requests[0].number | tostring' <<<"$run")
  [[ $pr =~ $pr_re ]] || { log "run $run_id names no usable pull request"; return 1; }
  facts=$(pull_facts "$pr") || { log "cannot read pull request $pr"; return 1; }
  IFS=$'\t' read -r state head base_ref head_repo base_repo <<<"$facts"
  if ! { [ "$state" = open ] && [ "$head_repo" = "${REPO,,}" ] && [ "$base_repo" = "${REPO,,}" ] &&
    [ "$head" = "$(jq -r .head_sha <<<"$run")" ] && [[ $head =~ $sha_re ]]; }; then
    log "pull request $pr is closed, from a fork or has a new head"
    return 1
  fi
  full_name=$(jq -r .repository.full_name <<<"$run")
  printf '%s\t%s\t%s\t%s\n' "$pr" "$head" "$base_ref" "$full_name"
}

# seed_names PR HEAD BASE: prints the names of the store that may seed this job; drops the store
# when its history was rewritten. One harvest writes every name of a pull request, so they share a head.
seed_names() {
  local pr=$1 head=$2 base=$3 names first stored_head stored_base
  names=$(meta_names "$pr")
  [ -n "$names" ] || return 0
  first=$(head -n 1 <<<"$names")
  stored_head=$(jq -r .head "$meta_root/$pr/$first.json")
  stored_base=$(jq -r .base "$meta_root/$pr/$first.json")
  if [ "$PR_CACHE_ON_REWRITE" = discard ] && ! { [[ $stored_head =~ $sha_re && $stored_base =~ $sha_re ]] &&
    descends "$stored_head" "$head" && descends "$stored_base" "$base"; }; then
    log "pull request $pr was rewritten or could not be compared; dropping its store"
    drop_pr "$pr" || true
    return 0
  fi
  echo "$names"
}

state_file() {
  echo "$STATE_DIR/prcache-run/$1-$2.json"
}

attach_pr() {
  local pr=$1 head=$2 base=$3 run_id=$4 repo=$5 names out line name now
  mapfile -t names < <(seed_names "$pr" "$head" "$base")
  names=("${names[@]:0:$PR_CACHE_MAX_NAMES}")
  if [ "${#names[@]}" -gt 0 ]; then
    out=$(helper rw ro seed "$repo" "$pr" "${names[@]}") || return 1
    now=$(date +%s)
    while read -r line; do
      [ -n "$line" ] || continue
      [[ $line =~ ^seeded\ ([A-Za-z0-9_][A-Za-z0-9._-]{0,127})$ ]] || return 1
      name=${BASH_REMATCH[1]}
      jq --argjson used "$now" '.used = $used' "$meta_root/$pr/$name.json" >"$meta_root/$pr/$name.json.tmp" || return 1
      mv "$meta_root/$pr/$name.json.tmp" "$meta_root/$pr/$name.json"
    done <<<"$out"
  fi
  mkdir -p "$STATE_DIR/prcache-run"
  jq -n --arg container "$container" --arg nonce "$nonce" --arg runner "$runner_id" --argjson pr "$pr" \
    --arg head "$head" --arg base "$base" --arg run "$run_id" --arg repo "$repo" \
    '{container: $container, nonce: $nonce, runner: $runner, pr: $pr, head: $head, base: $base, run: $run, repo: $repo}' >"$(state_file "$container" "$nonce")"
}

# launch_names CONTAINER NONCE: the names every launch-scoped command works with.
launch_names() {
  container=$1
  nonce=$2
  [[ $nonce =~ ^[0-9a-f]{16}$ ]] || { log "bad launch nonce"; return 1; }
  overlay_volume=$container-overlay-$nonce
  helper_owner=$container
}

# serve: the work after the job's request, run under a time limit shorter than the hook's wait.
serve() {
  local run_id=$1 verdict pr head base_ref repo base=
  verdict=$(identify "$run_id" "$runner_id") || return 1
  IFS=$'\t' read -r pr head base_ref repo <<<"$verdict"
  if [ "$PR_CACHE_ON_REWRITE" = discard ]; then
    if ! { base=$(branch_tip "$base_ref") && [[ $base =~ $sha_re ]]; }; then
      log "cannot read the tip of $base_ref"
      return 1
    fi
  fi
  LOCK_WAIT=$(((PR_CACHE_WAIT - 5) / 2)) locked "$pr" attach_pr "$pr" "$head" "$base" "$run_id" "$repo" || { log "could not seed pull request $pr"; return 1; }
  helper rw - signal ready >/dev/null
}

# attach POOL CONTAINER RUNNER_ID NONCE: waits for the job's request, checks it against the API,
# seeds the overlay and tells the hook. Any failure tells it to go without.
attach() {
  local request run_id serve_pid
  setup "$1"
  launch_names "$2" "$4" || return 0
  runner_id=$3
  rm -f "$STATE_DIR/prcache-run/$container"-????????????????.json
  [[ $runner_id =~ ^[0-9]{1,20}$ ]] || { log "no runner id"; return 0; }
  request=$(HELPER_LIMIT=0 helper ro - watch | head -c 64) || true
  [[ $request =~ ^request\.([0-9]{1,20})$ ]] || return 0
  run_id=${BASH_REMATCH[1]}
  timeout -k 3 "$((PR_CACHE_WAIT - 5))" "$0" serve "$1" "$container" "$runner_id" "$nonce" "$run_id" &
  serve_pid=$!
  trap 'kill -- "-$serve_pid" 2>/dev/null; reap_helpers; exit 143' TERM
  if ! wait "$serve_pid"; then
    reap_helpers
    helper rw - signal denied >/dev/null 2>&1 || true
  fi
}

# harvest POOL CONTAINER NONCE RUNNER_ID: saves the overlay of a job that ended normally, when its
# pull request is still open at the head the job started from. It saves only for the launch that
# attach set up, and drops the state either way.
harvest() {
  local state pr head base repo facts now_state now_head out line name bytes files now saved=()
  setup "$1"
  launch_names "$2" "$3" || return 0
  runner_id=$4
  state=$(state_file "$container" "$nonce")
  [ -f "$state" ] || return 0
  trap reap_helpers EXIT
  trap 'exit 143' TERM
  if ! jq -e --arg container "$container" --arg nonce "$nonce" --arg runner "$runner_id" \
    '.container == $container and .nonce == $nonce and .runner == $runner' "$state" >/dev/null; then
    rm -f "$state"
    log "run state does not belong to this launch; not saving"
    return 0
  fi
  pr=$(jq -r .pr "$state") head=$(jq -r .head "$state") base=$(jq -r .base "$state") repo=$(jq -r .repo "$state")
  rm -f "$state"
  [[ $pr =~ $pr_re ]] || return 0
  mkdir -p "$meta_root"
  (
    exec 9>"$meta_root/$pr.lock"
    flock -w "$PR_CACHE_WAIT" 9 || exit 0
    if ! facts=$(pull_facts "$pr"); then
      log "cannot read pull request $pr; not saving"
      exit 0
    fi
    IFS=$'\t' read -r now_state now_head _ <<<"$facts"
    if [ "$now_state" != open ]; then
      log "pull request $pr is closed; dropping its store"
      drop_pr "$pr" || true
      exit 0
    fi
    [ "$now_head" = "$head" ] || { log "pull request $pr has a new head; not saving"; exit 0; }
    if ! out=$(helper ro rw harvest "$repo" "$pr" "$max_store" "$PR_CACHE_MAX_FILES" "$PR_CACHE_MAX_NAMES"); then
      log "saving pull request $pr failed; dropping its store"
      drop_pr "$pr" || true
      exit 0
    fi
    [ "$out" != rejected ] || { log "pull request $pr is over a limit; not saving"; exit 0; }
    while read -r line; do
      case $line in
        "done") saved+=("done") ;;
        saved\ *)
          [[ $line =~ ^saved\ ([A-Za-z0-9_][A-Za-z0-9._-]{0,127})\ ([0-9]{1,15})\ ([0-9]{1,9})$ ]] && saved+=("${BASH_REMATCH[1]} ${BASH_REMATCH[2]} ${BASH_REMATCH[3]}") || saved+=(bad)
          ;;
        *) saved+=(bad) ;;
      esac
    done <<<"$out"
    if [ "${saved[-1]:-}" != "done" ] || [[ " ${saved[*]} " == *" bad "* ]]; then
      log "unexpected output saving pull request $pr; dropping its store"
      drop_pr "$pr" || true
      exit 0
    fi
    rm -rf "${meta_root:?}/$pr"
    now=$(date +%s)
    for line in "${saved[@]}"; do
      [ "$line" != "done" ] || continue
      read -r name bytes files <<<"$line"
      write_meta "$pr" "$name" "$head" "$base" "$bytes" "$files" "$now"
    done
  )
  evict_to_total
}

# summary: pr, bytes and last use per pull request, one per line, tab separated.
summary() {
  [ -d "$meta_root" ] || return 0
  find "$meta_root" -mindepth 2 -maxdepth 2 -name '*.json' -print0 |
    xargs -0 -r jq -rs 'group_by(.pr)[] | [.[0].pr, (map(.bytes) | add), (map(.used) | max), length] | @tsv'
}

# evict_to_total: drops the least recently used pull requests until the store fits its total cap.
evict_to_total() {
  local total pr bytes used count
  while :; do
    total=$(summary | awk -F'\t' '{ sum += $2 } END { print sum + 0 }')
    [ "$total" -gt "$max_total" ] || return 0
    pr=$(summary | sort -t$'\t' -k3,3n | head -n 1 | cut -f1)
    [ -n "$pr" ] || return 0
    log "store is over its total cap; dropping the least recently used pull request $pr"
    locked "$pr" drop_pr "$pr" || return 0
  done
}

# sweep_pr PR: with the pull request's lock held, removes what is closed, too old or orphaned. An
# API error removes nothing.
sweep_pr() {
  local pr=$1 in_store=$2 facts state used cutoff listed
  if [ "$in_store" = 0 ]; then
    listed=$(store_listing) || { log "unexpected store listing; keeping pull request $pr"; return 0; }
    ! grep -qx "$pr" <<<"$listed" || in_store=1
  fi
  if [ -z "$(meta_names "$pr")" ]; then
    [ "$in_store" = 0 ] || { log "dropping a store with no metadata for pull request $pr"; drop_pr "$pr" || true; }
    rm -rf "${meta_root:?}/$pr"
    return 0
  fi
  if [ "$in_store" = 0 ]; then
    log "dropping the metadata of pull request $pr, whose store is gone"
    rm -rf "${meta_root:?}/$pr"
    return 0
  fi
  facts=$(pull_facts "$pr") || { log "cannot read pull request $pr; keeping it"; return 0; }
  IFS=$'\t' read -r state _ <<<"$facts"
  if [ "$state" != open ]; then
    log "pull request $pr is $state; dropping its store"
    drop_pr "$pr" || true
    return 0
  fi
  used=$(summary | awk -F'\t' -v pr="$pr" '$1 == pr { print $3 }')
  cutoff=$(($(date +%s) - PR_CACHE_MAX_AGE_DAYS * 86400))
  if [ "${used:-0}" -lt "$cutoff" ]; then
    log "pull request $pr was last used more than $PR_CACHE_MAX_AGE_DAYS days ago; dropping its store"
    drop_pr "$pr" || true
  fi
}

# store_listing: the pull requests that have a directory in the store, one per line, or fail.
store_listing() {
  local out line
  out=$(helper - ro list) || return 1
  while read -r line; do
    if [[ $line =~ ^pr\ ([0-9]{1,9})$ ]]; then
      echo "${BASH_REMATCH[1]}"
    elif [ -n "$line" ] && ! [[ $line =~ ^name\ [0-9]{1,9}\ [A-Za-z0-9_][A-Za-z0-9._-]{0,127}$ ]]; then
      return 1
    fi
  done <<<"$out"
}

sweep_store() {
  local pr prs listed
  listed=$(store_listing) || { log "unexpected store listing; not sweeping $PR_CACHE_VOLUME"; return 1; }
  prs=$({ echo "$listed"; [ ! -d "$meta_root" ] || find "$meta_root" -mindepth 1 -maxdepth 1 -type d -printf '%f\n'; } | grep -E "$pr_re" | sort -un || true)
  for pr in $prs; do
    if grep -qx "$pr" <<<"$listed"; then
      locked "$pr" sweep_pr "$pr" 1 || log "pull request $pr is busy; skipped"
    else
      locked "$pr" sweep_pr "$pr" 0 || log "pull request $pr is busy; skipped"
    fi
  done
  evict_to_total
  helper - rw gc "$((PR_CACHE_HELPER_TIMEOUT * 2 / 60 + 5))" >/dev/null || true
}

# require_store: 0 when the store volume exists and was made for the cache and no store setting
# clashes, 1 when there is nothing to do yet, 2 when it must not be touched.
require_store() {
  podman volume exists "$PR_CACHE_VOLUME" || return 1
  [ "$(volume_label "$PR_CACHE_VOLUME" soothfast-runner.prcache)" = 1 ] || { log "refusing $PR_CACHE_VOLUME: not created for the cache"; return 2; }
  check_stores || return 2
}

# in_store POOL: a command run for one pool's store with its own helper label, reaped when it ends.
in_store() {
  setup "$1"
  overlay_volume=
  helper_owner=$command-$$-$RANDOM
  trap reap_helpers EXIT
  trap 'exit 143' TERM
}

# stores [POOL]: one pool per distinct store volume among the pools with the cache enabled.
stores() {
  local pool
  for pool in ${1:-$(pool_names)}; do
    ( load_pool "$pool"; [ "$PR_CACHE" != 1 ] || printf '%s\t%s\n' "$PR_CACHE_VOLUME" "$pool" )
  done | sort -u -t$'\t' -k1,1 | cut -f2
}

report_store() {
  local pr bytes used count now
  now=$(date +%s)
  printf '%s\t%s\n' "$PR_CACHE_VOLUME" "$(numfmt --to=iec --suffix=B "$(summary | awk -F'\t' '{ sum += $2 } END { print sum + 0 }')")"
  summary | sort -t$'\t' -k3,3nr | while IFS=$'\t' read -r pr bytes used count; do
    printf '  pr %s\t%s\t%s names\t%sd since use\n' "$pr" "$(numfmt --to=iec --suffix=B "$bytes")" "$count" "$(((now - used) / 86400))"
  done
}

# each_store COMMAND ARGS...: runs the internal command bounded, once per store that passes require_store.
each_store() {
  local pool rc
  status=0
  for pool in $(stores "$1"); do
    rc=0
    ( setup "$pool" ) || { status=1; continue; }
    ( setup "$pool"; require_store ) || rc=$?
    case $rc in
      0) ( setup "$pool"; timeout -k 30 "$PR_CACHE_PHASE_TIMEOUT" "$0" "run-$command" "$pool" "${@:2}" ) || status=1 ;;
      1) ;;
      *) status=1 ;;
    esac
  done
  return "$status"
}

command=${1:-}
[ $# -gt 0 ] && shift
case $command in
  enable) enable "$@" ;;
  attach) attach "$@" ;;
  serve)
    setup "$1"
    launch_names "$2" "$4"
    runner_id=$3
    serve "$5"
    ;;
  harvest)
    setup "$1"
    timeout -k 30 "$PR_CACHE_PHASE_TIMEOUT" "$0" run-harvest "$@"
    ;;
  run-harvest) harvest "$@" ;;
  helper)
    setup "$1"
    container=$2
    overlay_volume=$3
    helper_owner=$container
    require_store
    shift 3
    helper "$@"
    ;;
  sweep) each_store "${1:-}" ;;
  report) each_store "${1:-}" ;;
  run-sweep)
    in_store "$1"
    sweep_store
    ;;
  run-report)
    setup "$1"
    report_store
    ;;
  drop)
    [[ ${1:-} =~ $pr_re ]] || { echo "usage: $0 drop PR [POOL]" >&2; exit 2; }
    each_store "${2:-}" "$1"
    ;;
  run-drop)
    in_store "$1"
    locked "$2" drop_pr "$2"
    ;;
  *)
    echo "usage: $0 sweep [POOL] | drop PR [POOL] | report [POOL]" >&2
    exit 2
    ;;
esac
