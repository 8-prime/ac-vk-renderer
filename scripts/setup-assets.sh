#!/usr/bin/env bash
# Downloads the CC0 textures listed in docs/assets.md and turns them into what the renderer reads, in
# ~/.local/share/ac-vk/assets (or $ACVK_HOME/assets). Safe to run again: what is there is kept.
# --again makes the results again. Needs ImageMagick.
set -euo pipefail
. "$(dirname "${BASH_SOURCE[0]}")/env.sh"

assets="$ACVK_HOME/assets"
downloads="$ACVK_HOME/downloads/assets"
# Change this when the results change.
version=1
case "${1:-}" in
    "") ;;
    --again) rm -rf "$assets" ;;
    *) echo "usage: $0 [--again]" >&2; exit 2 ;;
esac
if [ "$(cat "$assets/version" 2>/dev/null)" = "$version" ]; then
    echo "ready: $assets"
    exit
fi
for tool in curl sha256sum unzip convert; do
    command -v "$tool" >/dev/null || { echo "missing tool: $tool" >&2; exit 1; }
done
mkdir -p "$downloads"
work="$assets.part"
rm -rf "$work"
mkdir -p "$work"

# fetch <file> <sha256> <url>
fetch() {
    local file="$downloads/$1"
    if ! echo "$2  $file" | sha256sum --check --status 2>/dev/null; then
        echo "downloading $1"
        # A server that does not answer is tried again soon, as it once kept a release from being built.
        curl -fsSL --connect-timeout 15 --speed-limit 1000 --speed-time 30 --retry 10 --retry-connrefused \
            -A ac-vk-renderer -o "$file.part" "$3"
        echo "$2  $file.part" | sha256sum --check --quiet
        mv "$file.part" "$file"
    fi
}

# texture <source> <name>: 512 pixels, all mip levels, not compressed.
texture() {
    convert "$1" -alpha off -resize 512x512! -define dds:compression=none -define dds:mipmaps=9 \
        "$work/$2.dds"
}

poly=https://dl.polyhaven.org/file/ph-assets/Textures/png/1k
while read -r name bark kind sum; do
    fetch "${bark}_$kind.png" "$sum" "$poly/$bark/${bark}_${kind}_1k.png"
    texture "$downloads/${bark}_$kind.png" "$name"
done <<'LIST'
bark bark_brown_02 diff 22144dbe0e9f1cfd44de3f3c8311c898fe672f087c1e81a18baab77476dc046f
bark-normal bark_brown_02 nor_dx 927eebec151c2316e8b6dbdb8f20afa8d28275d6beac2fcee02e8e031eb78a61
bark-spruce pine_bark diff 8496fcea72b809f95d0091fb93da74ef5944033eec33ea0b58101a9bf755f042
bark-spruce-normal pine_bark nor_dx 2ebfb0253eb241dc3f5315f8c83ff1da140013131945710f144b581c00b90cb6
LIST

fetch LeafSet024.zip d5cc56cede89f9ed4f6c115b41cf04a724956a2de4190f7c54f5df36d757db74 "https://ambientcg.com/get?file=LeafSet024_1K-PNG.zip"
unzip -qp "$downloads/LeafSet024.zip" LeafSet024_1K-PNG_Color.png >"$work/leaves.png"
texture "$work/leaves.png" leaves
rm "$work/leaves.png"

echo "$version" >"$work/version"
rm -rf "$assets"
mv "$work" "$assets"
echo "ready: $assets"
