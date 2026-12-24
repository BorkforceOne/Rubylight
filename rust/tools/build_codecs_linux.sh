#!/usr/bin/env bash
# Build the FFmpeg and x264 that Rubylight's own Linux packages carry, as static libraries, so that
# one package runs on every distribution and none of its updates can break the host.
#
# Usage: rust/tools/build_codecs_linux.sh <prefix>
# Then:  RUBYLIGHT_CODECS=<prefix> PKG_CONFIG_PATH=<prefix>/lib/pkgconfig cargo build …
#
# FFmpeg gets only what rust/linux/encode uses, and never --enable-gpl or --enable-nonfree. The
# NVIDIA and Vulkan headers are the ones Nightjar pins. A finished prefix is kept.
# Needs git, curl, gcc, make, nasm, patch, pkg-config and the headers of libdrm and VA-API.
set -euo pipefail

prefix=${1:?usage: build_codecs_linux.sh <prefix>}
root=$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)
pin() { sed -n "s/^$1=//p" "$root/client/protocol/desktop-media/ffmpeg-deps-linux.sh"; }
ffmpeg=9.1
ffmpeg_sha256=1a4d394ae63d190a526cd052eb4415c156b5c5e2df37efab41a7de0b8fde2433
x264=b35605ace3ddf7c1a5d67a2eb553f034aef41d55
nvcodec=$(pin nvcodec_version)
vulkan=$(pin vulkan_version)
configure=(
	--disable-everything --disable-autodetect --disable-programs --disable-doc --disable-network
	--disable-avdevice --disable-avformat --disable-swscale --disable-swresample --disable-debug
	--enable-static --disable-shared --enable-pic
	--enable-libdrm --enable-vaapi --enable-vulkan --enable-ffnvcodec --enable-cuda --enable-nvenc
	--enable-encoder=h264_vaapi,hevc_vaapi,av1_vaapi,h264_nvenc,hevc_nvenc,av1_nvenc,ac3,eac3
	--enable-decoder=h264,ac3,eac3
	--enable-filter=hwmap,pad_vaapi,scale_vaapi
)
# Our one change to FFmpeg. build-info.txt carries it into the packages.
patch=$(cat <<'EOF'
--- a/libavcodec/vaapi_encode_h265.c
+++ b/libavcodec/vaapi_encode_h265.c
@@ -952,5 +952,16 @@
            priv->min_cb_size, priv->min_cb_size);

+    // Changed for Rubylight on 2026-12-24: AMD's encoder codes whole blocks of 64x16. Mesa says so
+    // only when both sides are built with VA-API 1.21, and the header has to crop the rest: without
+    // it a picture of 1080 lines arrives with 1088.
+    {
+        const char *driver = vaQueryVendorString(priv->common.hwctx->display);
+        if (driver && strstr(driver, "radeonsi")) {
+            priv->common.surface_alignment_width  = FFMAX(priv->common.surface_alignment_width, 64);
+            priv->common.surface_alignment_height = FFMAX(priv->common.surface_alignment_height, 16);
+        }
+    }
+
     base_ctx->surface_width  = FFALIGN(avctx->width,
         FFMAX(priv->min_cb_size, priv->common.surface_alignment_width));
     base_ctx->surface_height = FFALIGN(avctx->height,
EOF
)
info="ffmpeg=$ffmpeg
source=https://ffmpeg.org/releases/ffmpeg-$ffmpeg.tar.xz
source_sha256=$ffmpeg_sha256
configure=${configure[*]}
x264=https://code.videolan.org/videolan/x264/-/tree/$x264
nv-codec-headers=$nvcodec
vulkan-headers=$vulkan
compiler=$(cc --version | head -n 1)
$patch"

mkdir -p "$prefix"
prefix=$(cd "$prefix" && pwd)
licenses=$prefix/share/licenses/codecs
if [[ -f $licenses/build-info.txt && $(<"$licenses/build-info.txt") == "$info" ]]; then
	echo "The codecs are already in $prefix"
	exit 0
fi
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
cd "$work"
fetch() {
	curl -sSLf --retry 5 --retry-all-errors -o "$1" "$2"
	echo "$3  $1" | sha256sum -c -
	tar -xf "$1"
}
fetch ffmpeg.tar.xz "https://ffmpeg.org/releases/ffmpeg-$ffmpeg.tar.xz" "$ffmpeg_sha256"
patch -d "ffmpeg-$ffmpeg" -p1 --fuzz=0 <<<"$patch"
fetch nv-codec-headers.tar.gz "https://github.com/FFmpeg/nv-codec-headers/releases/download/n$nvcodec/nv-codec-headers-$nvcodec.tar.gz" "$(pin nvcodec_sha256)"
fetch vulkan-headers.tar.gz "https://github.com/KhronosGroup/Vulkan-Headers/archive/refs/tags/vulkan-sdk-$vulkan.0.tar.gz" "$(pin vulkan_sha256)"
git init -q x264
git -C x264 fetch -q --depth 1 https://code.videolan.org/videolan/x264.git "$x264"
git -C x264 -c advice.detachedHead=false checkout -q FETCH_HEAD
[[ $(git -C x264 rev-parse HEAD) == "$x264" ]] || { echo "error: wrong x264 commit" >&2; exit 1; }

jobs=${CODECS_JOBS:-$(nproc)}
(cd x264 && ./configure --prefix="$prefix" --enable-static --enable-pic --disable-cli --disable-opencl)
make -C x264 -j "$jobs"
make -C x264 install

# FFmpeg finds these headers through pkg-config; nothing of them is linked.
make -C "nv-codec-headers-$nvcodec" PREFIX="$work/headers" install
mkdir -p headers/include
cp -R "Vulkan-Headers-vulkan-sdk-$vulkan.0/include/"{vulkan,vk_video} headers/include/
printf '%s\n' "Name: vulkan" "Description: Vulkan headers" "Version: $vulkan" "Cflags: -I$work/headers/include" \
	>headers/lib/pkgconfig/vulkan.pc
mkdir build
(cd build && PKG_CONFIG_PATH="$work/headers/lib/pkgconfig${PKG_CONFIG_PATH:+:$PKG_CONFIG_PATH}" \
	"../ffmpeg-$ffmpeg/configure" --prefix="$prefix" "${configure[@]}")
grep -Eq '^#define CONFIG_(GPL|NONFREE) 1' build/config.h && { echo "error: the configuration is not LGPL" >&2; exit 1; }
make -C build -j "$jobs"
make -C build install

# av.c includes FFmpeg's Vulkan header, which includes Vulkan's: the host compiles with the same one.
cp -R headers/include/{vulkan,vk_video} "$prefix/include/"
install -Dm644 -t "$licenses" "ffmpeg-$ffmpeg/COPYING.LGPLv2.1" "ffmpeg-$ffmpeg/LICENSE.md"
install -Dm644 x264/COPYING "$licenses/COPYING.x264"
echo "$info" >"$licenses/build-info.txt"
