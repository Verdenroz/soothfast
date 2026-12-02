#!/usr/bin/env bash
# Sets the access time of every file under DIR to the epoch. A restored cache
# is extracted with access times newer than its modification times, so under
# relatime a read would not be recorded, and prune-target.sh could not tell the
# units a build read from the ones it left alone.
# Inputs: DIR.
set -euo pipefail

find "$DIR" -type f -exec touch -a -d @0 {} +
