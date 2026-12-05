#!/usr/bin/env bash
# Create the internal network and start the egress proxy; no-op when both are up.
set -euo pipefail

source "$(dirname "$0")/../lib.sh"

ensure_proxy
