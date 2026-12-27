#!/usr/bin/env bash
# Runs the installed Assetto Corsa with the hook DLL, through Muretto. Steam must be running.
# usage: scripts/run-ac.sh [--watch] [--no-csp] <car> <skin> <track>[/<layout>] [options for `muretto drive`]
# With --watch the game's own picture stays. With --no-csp, Custom Shaders Patch is not loaded.
# The session is a hotlap, or another mode of `muretto drive` in $ACVK_MODE. The hook's log is out/ac/hook.log.
#   ACVK_MODE=race scripts/run-ac.sh --no-csp abarth500 0_white_scorpion magione --opponents 6
# ACVK_HOOK_* and other variables of the README are passed on.
# The DLL and the Lua app are put into the game's directory, and removed when the game ends.
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."
export ACVK_HOOK_SHOW="${ACVK_HOOK_SHOW-scene}"
csp=1
while :; do
    case "${1:-}" in
        --watch) ACVK_HOOK_SHOW= ;;
        --no-csp) csp= ;;
        *) break ;;
    esac
    shift
done
[ $# -ge 3 ] || { sed -n 3,6p "$0" >&2; exit 2; }
car=$1 skin=$2 track=$3
shift 3
layout=
case "$track" in
    */*) layout=${track#*/} track=${track%%/*} ;;
esac

# The first of Steam's libraries that has the game.
game="${ACVK_GAME:-}"
if [ -z "$game" ]; then
    libraries="$HOME/.local/share/Steam/steamapps/libraryfolders.vdf"
    while read -r library; do
        [ ! -f "$library/steamapps/common/assettocorsa/acs.exe" ] ||
            { game="$library/steamapps/common/assettocorsa"; break; }
    done < <(sed -nE 's/^\s*"path"\s+"(.*)"$/\1/p' "$libraries")
fi
[ -f "$game/acs.exe" ] || { echo "no game found, set ACVK_GAME" >&2; exit 1; }
game=$(realpath "$game")
for path in "content/cars/$car" "content/cars/$car/skins/$skin" "content/tracks/$track"; do
    [ -d "$game/$path" ] || { echo "no directory $game/$path" >&2; exit 1; }
done
# Muretto and the renderer must not each choose their own.
shopt -s nullglob
layouts=("$game/content/tracks/$track"/models_*.ini)
layouts=("${layouts[@]##*/models_}")
layouts=("${layouts[@]%.ini}")
if [ -n "$layout" ] && [ ! -f "$game/content/tracks/$track/models_$layout.ini" ]; then
    echo "$track has no layout $layout, but: ${layouts[*]:-none}" >&2
    exit 1
elif [ -z "$layout" ] && [ ${#layouts[@]} -gt 0 ] && [ ! -f "$game/content/tracks/$track/models.ini" ]; then
    echo "add a layout, as in $track/${layouts[0]}. There are: ${layouts[*]}" >&2
    exit 1
fi
# By its path, as CSP gives the process another name.
if pgrep -f '[\\/]acs\.exe *$' >/dev/null; then
    echo "the game is already running" >&2
    exit 1
fi

cargo build --quiet --release --target x86_64-pc-windows-gnu -p acvk-hook
mkdir -p out/ac
dll="$game/dinput8.dll"
app="$game/apps/lua/AcvkState"
# Never over files that are not ours.
for path in "$dll" "$app"; do
    if [ -e "$path" ] && [ ! -L "$path" ]; then
        echo "$path is in the way" >&2
        exit 1
    fi
done
[ -d "$game/apps/lua" ] || made=1
clean() {
    for path in "$dll" "$app"; do
        if [ -L "$path" ]; then rm "$path"; fi
    done
    # Only if it is empty.
    [ -z "${made:-}" ] || rmdir "$game/apps/lua" 2>/dev/null || true
}
trap clean EXIT
trap 'exit 130' INT TERM HUP
ln -sfn "$PWD/target/x86_64-pc-windows-gnu/release/acvk_hook.dll" "$dll"
if [ -n "$csp" ]; then
    mkdir -p "$game/apps/lua"
    ln -sfn "$PWD/crates/hook/lua/AcvkState" "$app"
fi

windows() { printf 'Z:%s' "${1//\//\\}"; }
export WINEDLLOVERRIDES="${WINEDLLOVERRIDES:+$WINEDLLOVERRIDES;}dinput8=n,b"
# CSP is the game's dwrite.dll, for which Muretto adds "dwrite=n,b". For a DLL beside the program,
# Wine looks for the name with a star first, so its own dwrite.dll is taken.
[ -n "$csp" ] || WINEDLLOVERRIDES="$WINEDLLOVERRIDES;*dwrite=b"
export ACVK_HOOK_LOG="${ACVK_HOOK_LOG:-$(windows "$PWD/out/ac/hook.log")}"
export ACVK_ASSETS="${ACVK_ASSETS:-$(windows "$HOME/.local/share/ac-vk/assets")}"
ACVK_TRACK=$(windows "$game/content/tracks/$track")
export ACVK_TRACK ACVK_LAYOUT="$layout"
# Baked light, apart from the prefix that belongs to the game.
export ACVK_CACHE="${ACVK_CACHE:-$(windows "$HOME/.cache/ac-vk")}"
muretto drive "${ACVK_MODE:-hotlap}" --car "$car" --skin "$skin" --track "$track" \
    ${layout:+--layout "$layout"} "$@"
