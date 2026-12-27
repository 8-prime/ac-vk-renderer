#!/usr/bin/env bash
# Packs the Windows programs as out/release/acvk-windows-x64.zip, and what goes into the game's
# directory as out/release/acvk-assettocorsa.zip. --name NAME is the version that both contain.
# .github/workflows/release.yml runs this for each tag v* that is pushed, and makes a prerelease of it.
# With --publish, this script makes the prerelease of the current commit itself, which must be pushed:
# v0.1.0-pre.1, then pre.2 ... gh must be logged in, see .t3loop/working-model.md.
# --notes FILE puts a text above the usual notes.
# Only files that are named here are packed. Nothing of assets/ac/ or made from it may be.
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."
publish=
notes=
name=local
while [ $# -gt 0 ]; do
    case "$1" in
        --publish) publish=1 ;;
        --name) name="${2:?--name needs a name}"; shift ;;
        --notes) notes="$(cat "${2:?--notes needs a file}")"; shift ;;
        *) echo "usage: $0 [--name NAME | --publish] [--notes FILE]" >&2; exit 2 ;;
    esac
    shift
done
# It is written into JSON.
[[ "$name" =~ ^[A-Za-z0-9._+-]+$ ]] || { echo "bad name: $name" >&2; exit 2; }

commit="$(git rev-parse HEAD)"
if [ -n "$publish" ]; then
    [ -z "$(git status --porcelain)" ] || { echo "commit your changes first" >&2; exit 1; }
    repository="$(git remote get-url origin | sed -E 's#^.*github\.com[:/]##; s#\.git$##')"
    gh api "repos/$repository/commits/$commit" --silent || { echo "push $commit first" >&2; exit 1; }
    version="$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)"
    # Tags, as the workflow may not have made the release of the last one yet.
    tags="$(gh api --paginate "repos/$repository/tags" --jq '.[].name')"
    last="$(sed -n "s/^v$version-pre\.\([0-9]*\)$/\1/p" <<<"$tags" | sort -n | tail -1)"
    name="v$version-pre.$((${last:-0} + 1))"
fi

windows=x86_64-pc-windows-gnu
cargo build --locked --release --target "$windows" -p acvk-bake -p acvk-bench -p acvk-hook -p acvk-inject -p acvk-test-app
scripts/setup-assets.sh
out=out/release
package="$out/acvk-windows-x64"
game="$out/acvk-assettocorsa"
rm -rf "$out"
mkdir -p "$package" "$game/acvk" "$game/apps/lua/AcvkState"
for file in acvk-bench.exe acvk-inject.exe acvk-test-app.exe acvk_hook.dll; do
    cp "target/$windows/release/$file" "$package/"
done
assets="${ACVK_HOME:-$HOME/.local/share/ac-vk}/assets"
for directory in "$package/assets" "$game/acvk/assets"; do
    mkdir "$directory"
    for file in bark.dds bark-normal.dds bark-spruce.dds bark-spruce-normal.dds leaves.dds version; do
        cp "$assets/$file" "$directory/"
    done
done
scripts/check-relocations.py "$package"/*.{dll,exe}
printf '%s\n%s\n' "$name" "$commit" >"$package/VERSION"

# Muretto installs this one. Paths and package.json are an agreement with it: raise "interface" when they,
# or the environment variables that it sets, change in a way that it must know. See docs/real-ac.md.
# Muretto knows the DLL by the text "acvk-hook" in it, and may start the game without CSP if "needs_csp" is false.
# "bake" says that acvk-bake.exe is there, which prepares the light of a track.
cp "target/$windows/release/"{acvk_hook.dll,acvk-bake.exe} "$game/acvk/"
scripts/check-relocations.py "$game/acvk/acvk-bake.exe"
grep -q acvk-hook "$game/acvk/acvk_hook.dll" || { echo "acvk_hook.dll lacks its name" >&2; exit 1; }
printf '{"interface": 1, "version": "%s", "commit": "%s", "needs_csp": false, "online": true, "night": true, "bake": true}\n' "$name" "$commit" >"$game/acvk/package.json"
for file in manifest.ini AcvkState.lua; do
    cp "crates/hook/lua/AcvkState/$file" "$game/apps/lua/AcvkState/"
done

cat >"$out/notes.md" <<NOTES
${notes:+$notes

}Built from $commit. For Windows x64. It has none of Assetto Corsa's files: an install of AC is needed.

**In the game:** \`acvk-assettocorsa.zip\` is for [Muretto](https://github.com/8-prime/Muretto), which unpacks it
into the game's directory and starts the game with it. It works with and without the Custom Shaders Patch.

**Speed:** \`acvk-bench.exe --runs normal,wet,night\` in \`acvk-windows-x64.zip\` measures GPU times without AC
running, and writes \`acvk-bench.txt\`. Add \`--ac DIRECTORY\` if AC is not in Steam's usual place. \`--help\` lists
all options.

**Hook DLL:** \`acvk-inject.exe acvk_hook.dll acvk-test-app.exe\` loads it into the test app. It does not
report frame rates or GPU times. README.md in the repository lists its environment variables.

\`VERSION\` and \`acvk/package.json\` in the zips have the name of the release and the commit.
NOTES
cp "$out/notes.md" "$package/README.md"
(
    cd "$out"
    python3 -m zipfile -c acvk-windows-x64.zip acvk-windows-x64
    # Its paths start in the game's directory.
    (cd acvk-assettocorsa && python3 -m zipfile -c ../acvk-assettocorsa.zip acvk apps)
    sha256sum acvk-windows-x64.zip acvk-assettocorsa.zip >SHA256SUMS
    unzip -l acvk-windows-x64.zip
    unzip -l acvk-assettocorsa.zip
)

if [ -n "$publish" ]; then
    gh release create "$name" "$out"/acvk-{windows-x64,assettocorsa}.zip "$out/SHA256SUMS" \
        --repo "$repository" --prerelease --target "$commit" --title "$name" --notes-file "$out/notes.md"
fi
