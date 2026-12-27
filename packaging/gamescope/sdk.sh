#!/usr/bin/env bash
# Sourced by package.sh inside an empty container. Older distributions need
# newer wlroots dependencies. Keep their runtime libraries private to Gamescope.
set -euo pipefail
sdk=$PWD/sdk
export PKG_CONFIG_PATH="$sdk/lib/pkgconfig:$sdk/share/pkgconfig"
export PATH="$sdk/bin:$PATH"
export LD_LIBRARY_PATH="$sdk/lib"
checkout() {
    git init -q "$1"
    git -C "$1" fetch --depth 1 "https://$2.git" "$3"
    git -C "$1" checkout -q --detach "$3"
}
dependency() {
    local name=$1
    checkout "$1" "$2" "$3"
    shift 3
    meson setup "$name/build" "$name" --prefix="$sdk" --libdir=lib --buildtype=release "$@"
    meson compile -C "$name/build" -j "$JOBS"
    meson install -C "$name/build" --no-rebuild
    mkdir -p "$licenses/$name"
    if [[ $name == drm ]]; then
        # libdrm carries its notices at the head of each source file.
        for file in drm/xf86*.[ch] drm/include/drm/{drm,drm_mode,drm_fourcc}.h; do
            sed '/^#/,$d' "$file" >> "$licenses/$name/COPYING"
        done
    elif [[ -e $name/COPYING ]]; then
        cp "$name/COPYING" "$licenses/$name/"
    else
        cp "$name/LICENSE" "$licenses/$name/"
    fi
}
if ! pkg-config --atleast-version=1.4.335 vulkan; then
    checkout headers github.com/KhronosGroup/Vulkan-Headers 2fa203425eb4af9dfc6b03f97ef72b0b5bcb8350
    export CFLAGS="-I$PWD/headers/include" CXXFLAGS="-I$PWD/headers/include"
fi
if ! pkg-config --atleast-version=1.26 wayland-server; then
    dependency wayland gitlab.freedesktop.org/wayland/wayland 87cc8a8728a923fc57938faa81ba0e74f34ecdc7 \
        -Dtests=false -Ddocumentation=false
fi
if ! pkg-config --atleast-version=2.4.129 libdrm; then
    dependency drm gitlab.freedesktop.org/mesa/drm a8e5e10a873f67f557dc70e5407af4553f35edd9 \
        -Dauto_features=disabled -Dtests=false
fi
if ! pkg-config --atleast-version=1.8 xkbcommon; then
    dependency xkbcommon github.com/xkbcommon/libxkbcommon b3465081878e80ca6c11fe35c81787ec374ec15a \
        -Dxkb-config-root=/usr/share/X11/xkb -Dxkb-config-extra-path=/etc/xkb -Dx-locale-root=/usr/share/X11/locale \
        -Denable-tools=false -Denable-x11=false -Denable-docs=false -Denable-xkbregistry=false
fi
if ! pkg-config --atleast-version=0.46 pixman-1; then
    dependency pixman gitlab.freedesktop.org/pixman/pixman 9cc163c9da0fb4da430641715313d95a6ec466d9 \
        -Dwerror=false
fi
