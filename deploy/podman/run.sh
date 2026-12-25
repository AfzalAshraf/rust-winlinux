#!/usr/bin/env bash
#
# Rootless, network-isolated runtime for win-agent-sandbox.
#
# Windows .exe files driven by autonomous agents are untrusted input, so the
# daemon runs with no network, no capabilities, a read-only root filesystem and
# explicit CPU/RAM limits. Only the working directory is writable.

set -euo pipefail

IMAGE="${WIN_AGENT_IMAGE:-win-agent-sandbox:latest}"
WINE_BASE="${WIN_AGENT_WINE_BASE:-/opt/wine-base}"
WORKSPACE="${WIN_AGENT_WORKSPACE:-$PWD}"

exec podman run --rm -it \
    --network=none \
    --cap-drop=ALL \
    --memory=4g \
    --memory-swap=4g \
    --cpus=2 \
    --read-only \
    --tmpfs /tmp:rw,noexec,nosuid,nodev,size=2g \
    --mount type=bind,src="${WORKSPACE}",dst=/workspace,relabel=shared \
    --mount type=bind,src="${WINE_BASE}",dst=/opt/wine-base,readonly,relabel=shared \
    -e WIN_AGENT_WINE_BASE=/opt/wine-base \
    -e WIN_AGENT_SESSION_ROOT=/tmp/sessions \
    -e WIN_AGENT_STDIO=true \
    -e WIN_AGENT_LOG_LEVEL=info \
    "${IMAGE}"
