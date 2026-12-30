#!/bin/bash
# Homebrew bottles target the builder's OS. Build the same source as Nightjar for Ventura.
set -euo pipefail
mkdir -p "$1"
prefix=$(cd "$1" && pwd)
work=$(mktemp -d "$prefix/build.XXXXXXXX")
trap 'rm -rf "$work"' EXIT
cd "$work"
curl --fail --location --retry 3 https://ftp.osuosl.org/pub/xiph/releases/opus/opus-1.6.1.tar.gz -o opus.tar.gz
echo '6ffcb593207be92584df15b32466ed64bbec99109f007c82205f0194572411a1  opus.tar.gz' | shasum -a 256 -c -
tar xf opus.tar.gz
cd opus-1.6.1
export MACOSX_DEPLOYMENT_TARGET=13.0
./configure --prefix="$prefix" --disable-static --disable-doc --disable-extra-programs
make -j4 install
cp COPYING "$prefix/"
