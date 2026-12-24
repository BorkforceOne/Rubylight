#!/usr/bin/env bash
# Build the local checkout against the target system's libraries, without root.
set -euo pipefail
umask 022
here=$(cd "$(dirname "$0")" && pwd)
out=$(realpath -m "${1:-$here/work}")
[[ $(dpkg --print-architecture) == amd64 ]] || { echo "Build on amd64." >&2; exit 1; }
mkdir -p "$out"
work=$(mktemp -d "$out/.rubylight.XXXXXXXX")
trap 'rm -rf -- "$work"' EXIT

cd "$here/../.."
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml)
root=$work/debian/rubylight
mkdir -p "$work/build" "$root/DEBIAN"
packaging/linux/build.sh "$work/build"
packaging/linux/stage.sh "$work/build" "$root" "$version"

cd "$work"
cp "$here/control" debian/
cat >debian/changelog <<EOF
rubylight ($version-1) unstable; urgency=medium

  * Build the Linux host from the local source tree.

 -- Local builder <root@localhost>  $(date -R)
EOF
doc=$root/usr/share/doc/rubylight
gzip -n -9c debian/changelog >"$doc/changelog.Debian.gz"
ln "$root/usr/share/licenses/rubylight/NOTICE" "$doc/copyright"

# Derive FFmpeg, x264 and other linked ABIs from the actual host and helpers.
dpkg-shlibdeps debian/rubylight/usr/{bin/rubylight-mcp,lib/rubylight/*,lib/librubylight_linux_limiter.so}
dpkg-gencontrol -Pdebian/rubylight
# An interrupted build must leave any previously usable package intact.
dpkg-deb --build --root-owner-group debian/rubylight .
mv -v -- ./*.deb "$out/"
