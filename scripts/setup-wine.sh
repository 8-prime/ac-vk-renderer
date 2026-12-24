#!/usr/bin/env bash
# Sets up a pinned Wine, DXVK and prefix in ~/.local/share/ac-vk (or $ACVK_HOME).
# Needs no root. Safe to run again: finished steps are skipped.
# --reset recreates the prefix.
set -euo pipefail
. "$(dirname "${BASH_SOURCE[0]}")/env.sh"

case "${1:-}" in
    "") ;;
    --reset)
        [ ! -x "$WINE_DIR/bin/wineserver" ] || wineserver -k || true
        rm -rf "$WINEPREFIX"
        ;;
    *) echo "usage: $0 [--reset]" >&2; exit 2 ;;
esac

for tool in curl sha256sum tar xz xvfb-run; do
    command -v "$tool" >/dev/null || { echo "missing tool: $tool" >&2; exit 1; }
done

# fetch <url> <sha256> <target directory>
fetch() {
    local url="$1" sum="$2" dir="$3"
    local file="$ACVK_HOME/downloads/${url##*/}"
    [ ! -d "$dir" ] || return 0
    mkdir -p "$ACVK_HOME/downloads"
    if ! echo "$sum  $file" | sha256sum --check --status 2>/dev/null; then
        echo "downloading ${url##*/}"
        curl -fsSL --retry 3 -o "$file.part" "$url"
        echo "$sum  $file.part" | sha256sum --check --quiet
        mv "$file.part" "$file"
    fi
    # Unpack beside the target, so an interrupted run leaves no half-filled directory.
    rm -rf "$dir.part"
    mkdir "$dir.part"
    tar -xf "$file" -C "$dir.part" --strip-components=1
    mv "$dir.part" "$dir"
}

fetch "$WINE_URL" "$WINE_SHA256" "$WINE_DIR"
fetch "$DXVK_URL" "$DXVK_SHA256" "$DXVK_DIR"

if [ ! -e "$WINEPREFIX/.acvk-ready" ]; then
    echo "creating prefix $WINEPREFIX"
    mkdir -p "$WINEPREFIX"
    # DXVK is not installed yet, so its "native only" overrides must not apply here.
    WINEDLLOVERRIDES="$WINE_BASE_OVERRIDES" xvfb-run -a wineboot --init
    wineserver -w
    for dll in d3d11 dxgi d3d10core; do
        rm -f "$WINEPREFIX/drive_c/windows/system32/$dll.dll"
        cp "$DXVK_DIR/x64/$dll.dll" "$WINEPREFIX/drive_c/windows/system32/"
    done
    touch "$WINEPREFIX/.acvk-ready"
fi

echo "ready: $(wine --version), DXVK $DXVK_VERSION"
echo "prefix: $WINEPREFIX"
