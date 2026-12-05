#!/usr/bin/env bash
# Runs one job on a just-in-time registered runner, then exits.
# Inputs: JITCONFIG, RUNNER_POOL (pr|trusted), DEFAULT_BRANCH.
set -euo pipefail

# run.sh rewrites run-helper.sh in the runner directory, which is read-only
export ACTIONS_RUNNER_HOOK_JOB_STARTED=/opt/runner/job-started.sh
exec ./bin/Runner.Listener run --jitconfig "$JITCONFIG"
