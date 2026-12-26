#!/usr/bin/env bash
# Downloads Blender for scripts/truth.sh to out/tools/blender. Safe to run again.
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."
version=5.2.6
name="blender-$version-linux-x64"
from="https://download.blender.org/release/Blender${version%.*}"
mkdir -p out/tools/blender
cd out/tools/blender
if [ ! -x "$name/blender" ]; then
    curl -fsSL -o sums "$from/blender-$version.sha256"
    # The server breaks off now and then.
    for _ in 1 2 3 4 5 6 7 8 9 10; do
        curl -fsSL -C - --speed-limit 50000 --speed-time 20 -o "$name.tar.xz" "$from/$name.tar.xz" && break
    done
    grep "$name.tar.xz" sums | sha256sum --check --quiet
    tar xf "$name.tar.xz"
    rm "$name.tar.xz" sums
fi
ln -sfn "$name/blender" blender
echo "ready: $PWD/blender"
