#!/usr/bin/env bash
# Runner job-started hook: refuses jobs this host must not run, failing closed.
# pr: same-repository events only, so a fork's workflow cannot use the runner.
# trusted: pushes to the default branch only.
# pr with an /overlay mount also asks the host for a pull request cache (see prcache.sh).
# Inputs: RUNNER_POOL, DEFAULT_BRANCH, GITHUB_EVENT_NAME, GITHUB_REF, GITHUB_REPOSITORY, GITHUB_EVENT_PATH.
set -euo pipefail

refuse() {
  echo "$1" >&2
  exit 1
}

case ${RUNNER_POOL:-} in
  trusted)
    if [ "${GITHUB_EVENT_NAME:-}" != push ] || [ "${GITHUB_REF:-}" != "refs/heads/${DEFAULT_BRANCH:?}" ]; then
      refuse "the trusted pool only runs pushes to $DEFAULT_BRANCH, got ${GITHUB_EVENT_NAME:-} on ${GITHUB_REF:-}"
    fi
    ;;
  pr)
    case ${GITHUB_EVENT_NAME:-} in
      push | workflow_dispatch | schedule | merge_group) ;;
      pull_request)
        head=$(jq -er .pull_request.head.repo.full_name "${GITHUB_EVENT_PATH:-/nonexistent}") ||
          refuse "cannot read the pull request head repository"
        [ "$head" = "${GITHUB_REPOSITORY:?}" ] || refuse "pull request from $head is not from $GITHUB_REPOSITORY"
        ;;
      *) refuse "the pr pool does not run ${GITHUB_EVENT_NAME:-an unknown event}" ;;
    esac
    ;;
  *) refuse "unknown runner pool '${RUNNER_POOL:-}'" ;;
esac

# The host decides whether this job may use the pull request cache, so the overlay stays unused
# until it says ready. Nothing below can fail the job.
handoff=/overlay/.handoff
if [ "${RUNNER_POOL:-}" = pr ] && [ "${GITHUB_EVENT_NAME:-}" = pull_request ] && [ -d /overlay ] &&
  [[ ${GITHUB_RUN_ID:-} =~ ^[0-9]+$ && -n ${GITHUB_ENV:-} ]]; then
  if mkdir -p "$handoff" && : >"$handoff/request.$GITHUB_RUN_ID"; then
    for ((i = 0; i < ${SOOTHFAST_RUNNER_PR_CACHE_WAIT:-60}; i++)); do
      if [ -f "$handoff/ready" ]; then
        echo SOOTHFAST_LOCAL_CACHE_OVERLAY=/overlay >>"$GITHUB_ENV" || true
        break
      fi
      [ ! -e "$handoff/denied" ] || break
      sleep 1
    done
  fi
fi
exit 0
