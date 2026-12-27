#!/usr/bin/env bash
# Run only inside a disposable distribution container, in a new build directory.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
version=${1:?Package version}
[[ $version =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]]
. /etc/os-release
case $ID in
    ubuntu|debian) format=deb; ext=deb ;;
    fedora|opensuse-tumbleweed) format=rpm; ext=rpm ;;
    arch) format=archlinux; ext=pkg.tar.zst ;;
    *) exit 1 ;;
esac
DESTDIR=$PWD/root JOBS=${JOBS:-4} PREFIX=/usr
private=$DESTDIR/usr/lib/rubylight-gamescope/v1
licenses=$DESTDIR/usr/share/licenses/rubylight-gamescope
source "$here/sdk.sh"
export DESTDIR JOBS PREFIX
bash "$here/build.sh" "$PWD/source"
unset LD_LIBRARY_PATH
# Meson build paths must never reach the host. Bundle only missing SONAMEs,
# and never export an LD_LIBRARY_PATH that could affect the game.
for lib in "$sdk"/lib/*.so.[0-9]; do
    [[ -e $lib ]] || continue
    install -m755 "$lib" "$private/"
done
: > runtime-libs
for binary in "$private"/*; do
    [[ -x $binary ]] || continue
    strip --strip-unneeded "$binary"
    patchelf --set-rpath '$ORIGIN' "$binary"
    ldd -r "$binary" > linkage.txt
    if grep -E 'not found|undefined symbol' linkage.txt; then exit 1; fi
    # Ask the builder for the owners of the directly linked system libraries.
    # Exclude the private objects which are shipped in this package.
    objdump -p "$binary" | awk '$1 == "NEEDED" { print $2 }' > needed.txt
    awk 'NR == FNR { libs[$1] = 1; next } $1 in libs && $2 == "=>" && $3 ~ /^\/(usr|lib)/ { print $3 }' \
        needed.txt linkage.txt >> runtime-libs
done
"$private/rubylight-gamescope" --version
curl -fsSL --retry 5 --retry-all-errors -o nfpm.tar.gz \
    https://github.com/goreleaser/nfpm/releases/download/v2.48.0/nfpm_2.48.0_Linux_x86_64.tar.gz
echo '6d7f9a28b2f397934403950fcbba83f598b08d02edbe79a0815b3b4897341750  nfpm.tar.gz' | sha256sum -c -
tar -xzf nfpm.tar.gz nfpm
mapfile -t libs < <(sort -u runtime-libs | xargs -r realpath)
case $format in
    deb)
        # Neither supported apt image offers gamescope. Users can supply it
        # separately for fallback without an unsatisfiable package dependency.
        dpkg-query -S "${libs[@]}" | cut -d: -f1 > requires
        printf '%s\n' xwayland libvulkan1 >> requires ;;
    rpm)
        rpm -qf --qf '%{NAME}\n' "${libs[@]}" /usr/bin/Xwayland > requires ;;
    archlinux)
        pacman -Qqo "${libs[@]}" /usr/bin/Xwayland > requires
        echo gamescope >> requires ;;
esac
cat > nfpm.yaml <<YAML
name: rubylight-gamescope
arch: amd64
platform: linux
version: "$version"
maintainer: "RamazanKara <github@r-kara.de>"
homepage: https://github.com/RamazanKara/Rubylight
license: BSD-2-Clause AND MIT
description: Private headless Gamescope for Rubylight
depends: [$(sort -u requires | paste -sd,)]
recommends: [gamescope]
archlinux:
  packager: "RamazanKara <github@r-kara.de>"
contents:
YAML
# Folders of our own, so that removing the package leaves none behind.
find root/usr -type d -path '*/rubylight-gamescope*' -printf '  - {dst: "/usr/%P", type: dir, file_info: {mode: 0755}}\n' >> nfpm.yaml
find root/usr -type f -printf '  - {src: "%p", dst: "/usr/%P", file_info: {mode: 0%m}}\n' >> nfpm.yaml
find root/usr -type l -printf '  - {src: "%l", dst: "/usr/%P", type: symlink}\n' >> nfpm.yaml
name=rubylight-gamescope-$version-$ID${VERSION_ID:-}-x86_64.$ext
./nfpm package -f nfpm.yaml -p "$format" -t "/out/$name"
cd /out
sha256sum "$name" > "$name.sha256"
du -h "$name"
