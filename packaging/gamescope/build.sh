#!/usr/bin/env bash
# Build the optional private compositor in a new directory. No system install.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
pin=87b52b06af91aaf5339264a437ea97f070793c7e
prefix=${PREFIX:-/usr}
: "${DESTDIR:?Set DESTDIR to an empty staging directory}"
[[ $DESTDIR == /* && $prefix == /* && $DESTDIR != / ]]
src=${1:?Supply a new source directory}
pkg-config --atleast-version=1.0 libpipewire-0.3
git init -q "$src"
cd "$src"
git remote add origin https://github.com/ValveSoftware/gamescope.git
git fetch --depth 1 origin "$pin"
git checkout -q --detach "$pin"
git submodule update --init --depth 1 -- src/reshade thirdparty/SPIRV-Headers \
    subprojects/{libdisplay-info,libliftoff,vkroots,wlroots}
for patch in "$here"/patches/*.patch "$here"/patches/session/*.patch; do
    git apply --index --unidiff-zero "$patch"
done
# Check the whole patched source tree, including the exact location of each insertion.
[[ $(git write-tree) == 4b7ebdec1bdd788a55dbc838e7cffd5e2b9fb7ad ]]
cp "$here/wayland-protocols.wrap" subprojects/
meson setup build --buildtype=release --prefix="$prefix" --libdir=lib \
    -Dforce_fallback_for=libliftoff,vkroots,wlroots,libdisplay-info,wayland-protocols \
    -Dpipewire=enabled -Dinput_emulation=enabled -Denable_openvr_support=false \
    -Denable_tests=false -Dbenchmark=disabled
meson compile -C build -j "${JOBS:-4}" gamescope gamescopereaper "VkLayer_FROG_gamescope_wsi_$(uname -m)"
bash "$here/stage.sh" "$DESTDIR$prefix"
