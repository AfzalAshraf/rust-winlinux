#!/usr/bin/env bash
# Cross-compile hello.c to a Win64 GUI executable using Zig (no MinGW needed).
# Requires: pip install ziglang   (or set ZIG=/path/to/zig-wrapper)
set -euo pipefail
cd "$(dirname "$0")"
if [[ -n "${ZIG:-}" ]]; then
  ZIG_CMD=("$ZIG")
else
  ZIG_CMD=(python3 -m ziglang)
fi
"${ZIG_CMD[@]}" cc -target x86_64-windows-gnu -O2 -Wl,--subsystem,windows \
  hello.c -o hello.exe -luser32 -lgdi32
echo "built $(pwd)/hello.exe"
