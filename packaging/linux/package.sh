#!/usr/bin/env bash
# Build the release packages: a .deb, an .rpm and an Arch package with the same files.
#
#   packaging/linux/package.sh <output directory>
#
# They carry their own FFmpeg and x264 (rust/tools/build_codecs_linux.sh) and run on every
# distribution with the build machine's glibc or a newer one, so releases build on Ubuntu 24.04.
# RUBYLIGHT_PACKAGE_CACHE keeps the codecs for the next build.
set -euo pipefail
umask 022
out=$(realpath -m "${1:?usage: package.sh <output directory>}")
cd "$(dirname "$0")/../.."
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml)
nfpm_version=2.48.0
nfpm_sha256=6d7f9a28b2f397934403950fcbba83f598b08d02edbe79a0815b3b4897341750
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
mkdir -p "$out" "$work/build" "$work/root"

codecs=${RUBYLIGHT_PACKAGE_CACHE:-$work}/codecs
rust/tools/build_codecs_linux.sh "$codecs"
export RUBYLIGHT_CODECS=$codecs PKG_CONFIG_PATH=$codecs/lib/pkgconfig
packaging/linux/build.sh "$work/build"
packaging/linux/stage.sh "$work/build" "$work/root" "$version"
install -Dm644 -t "$work/root/usr/share/licenses/rubylight/codecs" "$codecs/share/licenses/codecs/"*
install -Dm755 -t "$work/root/usr/lib/rubylight" "$work/build/bin/rubylight-update"
install -Dm755 packaging/linux/rubylight-home.sh "$work/root/usr/lib/rubylight/rubylight-home"
install -Dm644 -t "$work/root/usr/share/polkit-1/actions" packaging/linux/io.github.ramazankara.rubylight.policy

# What the programs link has to be what the packages ask for below.
mapfile -t programs < <(find "$work/root/usr" -type f \( -perm -u+x -o -name '*.so*' \) -exec sh -c 'readelf -h "$1" >/dev/null 2>&1' _ {} \; -print)
needed=$(for file in "${programs[@]}"; do readelf -d "$file"; done | sed -n 's/.*(NEEDED).*\[\(.*\)\]/\1/p' | sort -u | xargs)
expected='ld-linux-x86-64.so.2 libc.so.6 libdrm.so.2 libgcc_s.so.1 libm.so.6 libpipewire-0.3.so.0 libsqlite3.so.0 libstdc++.so.6 libva-drm.so.2 libva.so.2'
# Ubuntu's --as-needed drops glibc's libresolv from the Go SDK. Other linkers retain it.
if [[ ${RUBYLIGHT_NETWORK_SDKS:-0} == 1 ]] &&
   readelf -d "$work/root/usr/lib/rubylight/librltsnet.so" | grep -E '\(NEEDED\).*\[libresolv\.so\.2\]' >/dev/null; then
  expected=${expected/libsqlite3.so.0/libresolv.so.2 libsqlite3.so.0}
fi
[[ $needed == "$expected" ]] || { printf 'error: the programs link\n  %s\nand the packages ask for\n  %s\n' "$needed" "$expected" >&2; exit 1; }
glibc=$(for file in "${programs[@]}"; do objdump -T "$file"; done | grep -o 'GLIBC_[0-9.]*' | sed 's/GLIBC_//' | sort -uV | tail -n1)

curl -sSLf --retry 5 --retry-all-errors -o "$work/nfpm.tar.gz" \
  "https://github.com/goreleaser/nfpm/releases/download/v$nfpm_version/nfpm_${nfpm_version}_Linux_x86_64.tar.gz"
echo "$nfpm_sha256  $work/nfpm.tar.gz" | sha256sum -c -
tar -C "$work" -xzf "$work/nfpm.tar.gz" nfpm

# The updater (rust/host/stream/src/updater/package.rs) reads here which package it replaces.
for format in deb rpm arch; do echo "$format $version" >"$work/$format"; done
{
  cat <<YAML
name: rubylight
arch: amd64
platform: linux
version: "$version"
version_schema: semver
release: 1
section: net
priority: optional
maintainer: "RamazanKara <github@r-kara.de>"
vendor: RamazanKara
homepage: https://github.com/RamazanKara/Rubylight
license: GPL-3.0-only
description: Game streaming host for Nightjar, Moonlight and web browsers
scripts:
  postinstall: packaging/linux/postinstall.sh
overrides:
  deb:
    depends: ["libc6 (>= $glibc)", libdrm2, libgbm1, libgcc-s1, libopus0, "libpipewire-0.3-0t64 | libpipewire-0.3-0", libsqlite3-0, libstdc++6, libva2, libva-drm2, libvulkan1, libwayland-client0, libxkbcommon0, pipewire, systemd, udev, wireplumber, xdg-utils]
    recommends: [libcap2-bin, libcap2, pipewire-pulse, pkexec, rtkit, "va-driver-all | va-driver", xdg-desktop-portal]
    suggests: [bubblewrap, dbus-daemon, libei1, openbox, xterm, xvfb, xwayland]
  rpm:
    depends: ["libc.so.6(GLIBC_$glibc)(64bit)", "libdrm.so.2()(64bit)", "libgbm.so.1()(64bit)", "libgcc_s.so.1()(64bit)", "libopus.so.0()(64bit)", "libpipewire-0.3.so.0()(64bit)", "libsqlite3.so.0()(64bit)", "libstdc++.so.6()(64bit)", "libva.so.2()(64bit)", "libva-drm.so.2()(64bit)", "libvulkan.so.1()(64bit)", "libwayland-client.so.0()(64bit)", "libxkbcommon.so.0()(64bit)", pipewire, systemd, wireplumber, xdg-utils]
    recommends: ["/usr/sbin/setcap", "libpsx.so.2()(64bit)", pipewire-pulseaudio, polkit, rtkit, xdg-desktop-portal]
    suggests: [bubblewrap, gamescope, openbox, xterm]
  archlinux:
    depends: [libcap, gcc-libs, "glibc>=$glibc", libdrm, libpipewire, libva, libxkbcommon, mesa, opus, pipewire-audio, pipewire-session-manager, polkit, sqlite, systemd, vulkan-icd-loader, wayland, xdg-utils]
archlinux:
  scripts:
    postupgrade: packaging/linux/postinstall.sh
  packager: "RamazanKara <github@r-kara.de>"
contents:
YAML
  for format in deb rpm arch; do
    packager=${format/arch/archlinux}
    printf '  - {src: "%s", dst: /usr/lib/rubylight/package, packager: %s, file_info: {mode: 0644}}\n' "$work/$format" "$packager"
  done
  # File by file, and only the folders that are Rubylight's: the others belong to the system's packages.
  find "$work/root/usr" -type d \( -name rubylight -o -path '*/rubylight/*' \) -printf '  - {dst: "/usr/%P", type: dir, file_info: {mode: 0755}}\n'
  find "$work/root/usr" -type f -printf '  - {src: "%p", dst: "/usr/%P", file_info: {mode: 0%m}}\n'
  find "$work/root/usr" -type l -printf '  - {src: "%l", dst: "/usr/%P", type: symlink}\n'
} >"$work/nfpm.yaml"
name=$out/rubylight-$version-linux-x86_64
"$work/nfpm" package -f "$work/nfpm.yaml" -p deb -t "$name.deb"
"$work/nfpm" package -f "$work/nfpm.yaml" -p rpm -t "$name.rpm"
"$work/nfpm" package -f "$work/nfpm.yaml" -p archlinux -t "$name.pkg.tar.zst"
