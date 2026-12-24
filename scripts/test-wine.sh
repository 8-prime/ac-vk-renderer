#!/usr/bin/env bash
# End-to-end tests: the Windows test app under Xvfb, Wine, DXVK and lavapipe.
# Arguments go to the test runner, e.g. a test name. Images are written to out/e2e/.
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."
scripts/setup-wine.sh
. scripts/env.sh

for tool in xvfb-run import; do
    command -v "$tool" >/dev/null || { echo "missing tool: $tool" >&2; exit 1; }
done

cargo build --target x86_64-pc-windows-gnu -p acvk-test-app -p acvk-hook -p acvk-inject
cargo build --target x86_64-pc-windows-gnu -p acvk-hook --example share_probe
build="$PWD/target/x86_64-pc-windows-gnu/debug"
export ACVK_APP="$build/acvk-test-app.exe"
export ACVK_INJECT="$build/acvk-inject.exe" ACVK_HOOK="$build/acvk_hook.dll"
export ACVK_PROBE="$build/examples/share_probe.exe"
export ACVK_OUT="$PWD/out/e2e"
export DXVK_LOG_LEVEL="${DXVK_LOG_LEVEL:-warn}" DXVK_LOG_PATH=none
trap 'wineserver -k 2>/dev/null || true' EXIT
# One test at a time: they share the prefix and the screen.
xvfb-run -a -s "-screen 0 1920x1080x24" \
    cargo test -p acvk-e2e -- --ignored --test-threads=1 "$@"
