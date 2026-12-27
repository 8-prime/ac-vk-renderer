#!/usr/bin/env bash
# Packs the Windows programs as out/release/acvk-windows-x64.zip. With --publish, also makes a
# prerelease of the current commit on GitHub, which must be pushed: v0.1.0-pre.1, then pre.2 ...
# --notes FILE puts a text above the usual notes. gh must be logged in, see .t3loop/working-model.md.
# Only files that are named here are packed. Nothing of assets/ac/ or made from it may be.
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."
publish=
notes=
while [ $# -gt 0 ]; do
    case "$1" in
        --publish) publish=1 ;;
        --notes) notes="$(cat "${2:?--notes needs a file}")"; shift ;;
        *) echo "usage: $0 [--publish] [--notes FILE]" >&2; exit 2 ;;
    esac
    shift
done

commit="$(git rev-parse HEAD)"
name=local
if [ -n "$publish" ]; then
    [ -z "$(git status --porcelain)" ] || { echo "commit your changes first" >&2; exit 1; }
    repository="$(git remote get-url origin | sed -E 's#^.*github\.com[:/]##; s#\.git$##')"
    gh api "repos/$repository/commits/$commit" --silent || { echo "push $commit first" >&2; exit 1; }
    version="$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)"
    tags="$(gh api --paginate "repos/$repository/releases" --jq '.[].tag_name')"
    last="$(sed -n "s/^v$version-pre\.\([0-9]*\)$/\1/p" <<<"$tags" | sort -n | tail -1)"
    name="v$version-pre.$((${last:-0} + 1))"
fi

windows=x86_64-pc-windows-gnu
cargo build --release --target "$windows" -p acvk-bench -p acvk-hook -p acvk-inject -p acvk-test-app
scripts/setup-assets.sh
out=out/release
package="$out/acvk-windows-x64"
rm -rf "$out"
mkdir -p "$package/assets"
for file in acvk-bench.exe acvk-inject.exe acvk-test-app.exe acvk_hook.dll; do
    cp "target/$windows/release/$file" "$package/"
done
assets="${ACVK_HOME:-$HOME/.local/share/ac-vk}/assets"
for file in bark bark-normal bark-spruce bark-spruce-normal leaves; do
    cp "$assets/$file.dds" "$package/assets/"
done
cp "$assets/version" "$package/assets/"
printf '%s\n%s\n' "$name" "$commit" >"$package/VERSION"

cat >"$out/notes.md" <<NOTES
${notes:+$notes

}Built from $commit. For Windows x64. It has none of Assetto Corsa's files: an install of AC is needed.

**Speed:** \`acvk-bench.exe --runs normal,wet,night\` measures GPU times without AC running, and writes
\`acvk-bench.txt\`. Add \`--ac DIRECTORY\` if AC is not in Steam's usual place. \`--help\` lists all options.

**Hook DLL:** \`acvk-inject.exe acvk_hook.dll acvk-test-app.exe\` loads it into the test app. It does not
report frame rates or GPU times. README.md in the repository lists its environment variables.

\`VERSION\` in the zip has the name of the release and the commit.
NOTES
cp "$out/notes.md" "$package/README.md"
(cd "$out" && zip -qr acvk-windows-x64.zip acvk-windows-x64 && sha256sum acvk-windows-x64.zip >SHA256SUMS)
unzip -l "$out/acvk-windows-x64.zip"

if [ -n "$publish" ]; then
    gh release create "$name" "$out/acvk-windows-x64.zip" "$out/SHA256SUMS" --repo "$repository" \
        --prerelease --target "$commit" --title "$name" --notes-file "$out/notes.md"
fi
