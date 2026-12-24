# Shared settings for the Wine test environment. Source this file, do not run it.
# Everything lives outside the repository.

ACVK_HOME="${ACVK_HOME:-$HOME/.local/share/ac-vk}"

WINE_VERSION="proton-11.0-3"
WINE_NAME="wine-$WINE_VERSION-amd64"
WINE_URL="https://github.com/Kron4ek/Wine-Builds/releases/download/$WINE_VERSION/$WINE_NAME.tar.xz"
WINE_SHA256="c37984b9709accbf8b2769a1268a041affcc7860261175a9f4f5d11421b7d647"

DXVK_VERSION="3.2.1"
DXVK_NAME="dxvk-$DXVK_VERSION"
DXVK_URL="https://github.com/doitsujin/dxvk/releases/download/v$DXVK_VERSION/$DXVK_NAME.tar.gz"
DXVK_SHA256="18798917339c189a6b310f7f72a52fb85bbffc3b2c947b7934b5d271e522405c"

WINE_DIR="$ACVK_HOME/$WINE_NAME"
DXVK_DIR="$ACVK_HOME/$DXVK_NAME"

export WINEPREFIX="$ACVK_HOME/prefix-$WINE_VERSION-dxvk-$DXVK_VERSION"
# Run everything on the 64-bit loader. With "win64" or no value this build starts its i386
# loader, which needs 32-bit system libraries that we do not have.
export WINEARCH=wow64
export WINEDEBUG="${WINEDEBUG:--all}"
# No Mono or Gecko prompts, and no desktop menu entries.
WINE_BASE_OVERRIDES="mscoree,mshtml=;winemenubuilder.exe=d"
# "n" without a builtin fallback: a missing DXVK DLL is an error, never WineD3D.
export WINEDLLOVERRIDES="$WINE_BASE_OVERRIDES;d3d11,dxgi,d3d10core=n"
# lavapipe only, whatever other drivers are installed.
export VK_DRIVER_FILES="${VK_DRIVER_FILES:-/usr/share/vulkan/icd.d/lvp_icd.json}"
export PATH="$WINE_DIR/bin:$PATH"
