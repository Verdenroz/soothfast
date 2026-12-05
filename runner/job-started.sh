#!/usr/bin/env bash
# Runner job-started hook: the trusted pool only runs default-branch pushes.
# Inputs: RUNNER_POOL, DEFAULT_BRANCH, GITHUB_EVENT_NAME, GITHUB_REF.
set -euo pipefail

[ "${RUNNER_POOL:-}" = trusted ] || exit 0

if [ "$GITHUB_EVENT_NAME" != push ] || [ "$GITHUB_REF" != "refs/heads/$DEFAULT_BRANCH" ]; then
  echo "the trusted pool only runs pushes to $DEFAULT_BRANCH, got $GITHUB_EVENT_NAME on $GITHUB_REF" >&2
  exit 1
fi
