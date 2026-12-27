#!/usr/bin/env bash
# Shows the Abarth 500 on Magione in the test app, through the hook DLL and under the app's UI.
# Needs the files in assets/ac/. Saves frames in out/demo/. Arguments go to the app, for example
# --size 1920x1080, or --car ID/SKIN for each car. With a display and without arguments it still ends after 121 frames.
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."
content=assets/ac/content
for directory in "$content/tracks/magione" "$content/cars/abarth500"; do
    [ -d "$directory" ] || { echo "missing: $directory (see README, Assets)" >&2; exit 1; }
done
export ACVK_HOOK_SHOW=scene
# The app waits for our scene, so that the frames are the same each time.
export ACVK_TRACK="$content/tracks/magione" ACVK_LOAD="${ACVK_LOAD-wait}"
# Wine has no home directory of ours. Its drive Z: is the root.
assets="${ACVK_HOME:-$HOME/.local/share/ac-vk}/assets"
[ -d "$assets" ] && export ACVK_ASSETS="${ACVK_ASSETS-Z:$assets}"
scripts/run-app.sh --hook --drive --frames 121 \
    --capture out/demo --capture-frames 0,30,60,90,120 "$@"
echo "saved: out/demo/"
