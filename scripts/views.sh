#!/usr/bin/env bash
# Renders the views of docs/rendering-plan.md to <directory>/<name>.png. Needs the files in
# assets/ac/. Arguments after the directory go to the `render` example, e.g. --size 1920x1080.
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."
out="${1:?usage: $0 <directory> [options]}"
shift
content=assets/ac/content
mkdir -p "$out"
render="${RENDER:-}"
if [[ -z "$render" ]]; then
    cargo build --quiet --release -p acvk-content --example render
    render=target/release/examples/render
fi
# ONLY="wall rail" draws some of them. RENDER is another build of the example, e.g. of an earlier commit.
view() {
    local name="$1"
    [[ " ${ONLY:-$name} " == *" $name "* ]] || return 0
    shift
    "$render" "$out/$name.png" --track "$content/tracks/magione" "$@" >"$out/$name.txt"
}
view trackside --eye 45,8,60 --target 100,10,75 --sun -0.3,0.6,0.7 "$@"
view paddock --eye 57,14,62 --target 50,4,120 --fov 50 --sun 0.6,0.5,0.3 "$@"
view car --eye -26.2,6.5,-32.8 --target -20,5.6,-28 --sun 0.5,0.55,-0.3 \
    --car "$content/cars/abarth500" --skin 0_white_scorpion --at -20,5,-28 --heading 60 "$@"
view wall --eye 76,8,40 --target 91,11,48 --fov 55 --sun -0.7,0.6,-0.3 "$@"
view rail --eye 87.9,6.1,76.4 --target 91.1,5.45,82.8 --sun -0.5,0.5,-0.3 "$@"
view evening-car --eye -18.5,6.3,-23.6 --target -19.6,5.6,-27 --sun 0.3,0.09,0.5 \
    --car "$content/cars/abarth500" --skin black_red --at -20,5,-28 --heading 60 "$@"
view evening-trackside --eye 45,8,60 --target 100,10,75 --sun 0.8,0.13,0.6 "$@"
view inside --eye -20.1,6.15,-28.35 --target -19,5.9,-27.35 --fov 70 --sun -0.3,0.5,0.6 \
    --car "$content/cars/abarth500" --skin 0_white_scorpion --at -20,5,-28 --heading 60 "$@"
view rail-end --eye 118,6.1,208.5 --target 122.5,5.45,214.1 --sun -0.3,0.5,0.6 "$@"
view stand --eye 138,7,238 --target 153,6.5,262 --fov 60 --sun -0.3,0.5,0.6 "$@"
# Those of milestone 10: a wet road, mirrors, and the night.
view wet --eye -18.5,6.3,-23.6 --target -19.6,5.6,-27 --sun 0.3,0.09,0.5 --wet 1 \
    --car "$content/cars/abarth500" --skin black_red --at -20,5,-28 --heading 60 "$@"
view mirrors --eye -20.05,6.12,-28.41 --target -19.74,6.2,-27.85 --fov 70 --sun -0.3,0.5,0.6 \
    --car "$content/cars/abarth500" --skin 0_white_scorpion --at -20,5,-28 --heading 60 "$@"
view night --eye -26.2,6.5,-32.8 --target -20,5.6,-28 --sun 0.3,-0.4,0.5 --lamps car,brake,track \
    --car "$content/cars/abarth500" --skin 0_white_scorpion --at -20,5,-28 --heading 60 "$@"
view night-wet --eye -18.5,6.3,-23.6 --target -19.6,5.6,-27 --sun 0.3,-0.4,0.5 --lamps car,track --wet 1 \
    --car "$content/cars/abarth500" --skin 0_white_scorpion --at -20,5,-28 --heading 60 "$@"
view headlights --eye -20.05,6.2,-28.41 --target -13,5.8,-24.4 --fov 62 --sun 0.3,-0.4,0.5 --lamps car \
    --car "$content/cars/abarth500" --skin 0_white_scorpion --at -20,5,-28 --heading 60 "$@"
view garage --eye -24,6.2,-3 --target -28,5.5,1.5 --fov 50 --sun -0.3,0.5,0.6 \
    --car "$content/cars/abarth500" --skin 0_white_scorpion --at -28,5,1.5 --heading 150 "$@"
