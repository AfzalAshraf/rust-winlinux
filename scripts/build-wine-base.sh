#!/usr/bin/env bash
#
# Build the golden, pre-warmed WINEPREFIX that every session clones.
#
# Run this once on the host or inside the runtime image:
#
#     sudo WINEPREFIX=/opt/wine-base scripts/build-wine-base.sh
#
# The resulting prefix is read-only input for the daemon. At runtime it is
# cloned per session with `cp --reflink=auto -a`, so a session starts with a
# clean registry and filesystem in well under a second on Btrfs/XFS/ZFS.

set -euo pipefail

export WINEPREFIX="${WINEPREFIX:-/opt/wine-base}"
export WINEDEBUG="${WINEDEBUG:--all}"
# Never let Wine try to install Mono/Gecko in front of an agent.
export WINEDLLOVERRIDES="mscoree,mshtml="

mkdir -p "$WINEPREFIX"

echo "[1/4] Initialising prefix..."
wineboot -u

echo "[2/4] Installing core fonts, VC++ 2022 runtime and .NET 4.8..."
winetricks -q corefonts vcrun2022 dotnet48

echo "[3/4] Disabling the Wine crash debugger..."
wine reg add "HKCU\\Software\\Wine\\WineDbg" /v ShowCrashDialog /t REG_DWORD /d 0 /f || true
wine reg add "HKCU\\Software\\Wine\\WineDbg" /v StartupStyle /t REG_DWORD /d 0 /f || true

echo "[4/4] Shutting wineserver down cleanly..."
wineserver -w

echo "Golden prefix ready at $WINEPREFIX"
