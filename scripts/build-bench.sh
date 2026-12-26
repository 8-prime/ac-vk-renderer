#!/usr/bin/env bash
# Builds the benchmark for Windows and Linux in out/bench/. Besides AC's files, the
# programs use the textures of scripts/setup-assets.sh, which are copied too.
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."
windows=x86_64-pc-windows-gnu
cargo build --release -p acvk-bench
cargo build --release -p acvk-bench --target "$windows"
scripts/setup-assets.sh
mkdir -p out/bench
rm -rf out/bench/assets
cp -r "${ACVK_HOME:-$HOME/.local/share/ac-vk}/assets" out/bench/assets
cp target/release/acvk-bench "target/$windows/release/acvk-bench.exe" out/bench/
ls -l out/bench/
