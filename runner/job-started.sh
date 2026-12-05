#!/usr/bin/env bash
# Runner job-started hook: refuses jobs this host must not run, failing closed.
# pr: same-repository events only, so a fork's workflow cannot use the runner.
# trusted: pushes to the default branch only.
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
