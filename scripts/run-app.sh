#!/usr/bin/env bash
# Builds the test app and runs it under Wine and DXVK. Arguments go to the app; see --help.
# Without a display, it runs in a virtual one: use --frames and --capture to see something.
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."
. scripts/env.sh
[ -e "$WINEPREFIX/.acvk-ready" ] || { echo "run scripts/setup-wine.sh first" >&2; exit 1; }

cargo build --quiet --target x86_64-pc-windows-gnu -p acvk-test-app
export DXVK_LOG_LEVEL="${DXVK_LOG_LEVEL:-none}"
app=(wine target/x86_64-pc-windows-gnu/debug/acvk-test-app.exe "$@")
if [ -n "${DISPLAY:-}" ]; then
    exec "${app[@]}"
fi
exec xvfb-run -a -s "-screen 0 1920x1080x24" "${app[@]}"
