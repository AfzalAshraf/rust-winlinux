#!/usr/bin/env bash
#
# Container entry point. The daemon owns process supervision, so this script
# only validates the environment and then execs the binary.

set -euo pipefail

if [ ! -d "${WIN_AGENT_WINE_BASE:-/opt/wine-base}" ]; then
    echo "warning: golden Wine prefix is missing at ${WIN_AGENT_WINE_BASE:-/opt/wine-base}" >&2
    echo "         build it with: build-wine-base.sh" >&2
fi

# If Xvfb is not on PATH the daemon cannot create sessions at all.
if ! command -v Xvfb >/dev/null 2>&1; then
    echo "error: Xvfb is required but was not found on PATH" >&2
    exit 1
fi

exec /usr/local/bin/win-agent-sandbox "$@"
