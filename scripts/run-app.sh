#!/usr/bin/env bash
# Builds the test app and runs it under Wine and DXVK. Arguments go to the app; see --help.
# With --hook as the first argument, the hook DLL is loaded into the app and its log is written
# to out/hook.log.
# Without a display, it runs in a virtual one: use --frames and --capture to see something.
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."
. scripts/env.sh
[ -e "$WINEPREFIX/.acvk-ready" ] || { echo "run scripts/setup-wine.sh first" >&2; exit 1; }

cargo build --quiet --target x86_64-pc-windows-gnu -p acvk-test-app -p acvk-hook -p acvk-inject
export DXVK_LOG_LEVEL="${DXVK_LOG_LEVEL:-none}"
build=target/x86_64-pc-windows-gnu/debug
app=(wine)
if [ "${1:-}" = --hook ]; then
    shift
    mkdir -p out
    export ACVK_HOOK_LOG="${ACVK_HOOK_LOG:-out/hook.log}"
    app+=("$build/acvk-inject.exe" "$build/acvk_hook.dll")
fi
app+=("$build/acvk-test-app.exe" "$@")
if [ -n "${DISPLAY:-}" ]; then
    exec "${app[@]}"
fi
exec xvfb-run -a -s "-screen 0 1920x1080x24" "${app[@]}"
