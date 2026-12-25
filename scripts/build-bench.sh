#!/usr/bin/env bash
# Builds the benchmark for Windows and Linux in out/bench/. The programs need no other files than AC's.
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."
windows=x86_64-pc-windows-gnu
cargo build --release -p acvk-bench
cargo build --release -p acvk-bench --target "$windows"
mkdir -p out/bench
cp target/release/acvk-bench "target/$windows/release/acvk-bench.exe" out/bench/
ls -l out/bench/
