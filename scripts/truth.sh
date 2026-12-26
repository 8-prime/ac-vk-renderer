#!/usr/bin/env bash
# Renders a view with our renderer and with a path tracer, to see what is wrong with ours. Writes ours.png, truth.png,
# both.png (ours on the left) and truth.exr, which has the parts of the light. They are made from Assetto Corsa's
# files, so keep them in out/. Takes some minutes, most of them for the samples.
#
#     scripts/setup-blender.sh
#     SAMPLES=64 scripts/truth.sh out/truth/car --track <directory> --car <directory> --at -20,5,-28 --eye ...
#
# The options are those of the `render` example that say what is seen: --track, --car, --skin, --at, --heading, --eye,
# --target, --fov and --sun.
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."
out="${1:?usage: $0 <directory> [options]}"
shift
size="${SIZE:-1280x720}"
blender="${BLENDER:-out/tools/blender/blender}"
[ -x "$blender" ] || { echo "missing: $blender, run scripts/setup-blender.sh" >&2; exit 1; }
mkdir -p "$out"
cargo build --quiet --release -p acvk-content --example render --example export
target/release/examples/render "$out/ours.png" "$@" --size "$size" >"$out/ours.txt"
# About 1.5 GB for Magione.
scene="$out/scene"
trap 'rm -rf "$scene"' EXIT
target/release/examples/export "$scene" "$@" >"$out/scene.txt"
"$blender" --background --factory-startup --python-exit-code 1 --python scripts/reference.py -- \
    "$scene" "$out/truth.png" "$size" "${SAMPLES:-256}" >"$out/truth.txt" 2>&1 ||
    { tail -20 "$out/truth.txt" >&2; exit 1; }
echo "saved: $out/both.png"
