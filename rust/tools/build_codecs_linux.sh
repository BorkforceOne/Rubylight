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
# Our changes to FFmpeg. build-info.txt carries them into the packages.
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
--- a/libavcodec/vaapi_encode.c
+++ b/libavcodec/vaapi_encode.c
@@ -276,6 +276,9 @@ static int vaapi_encode_issue(AVCodecContext *avctx,
     int err = 0, i;
     char data[MAX_PARAM_BUFFER_SIZE];
     size_t bit_len;
+    // Changed for Rubylight on 2026-12-29: what the driver has, for a picture that fails.
+    const VAEncMiscParameterRateControl rc_params = ctx->rc_params;
+    const VAEncMiscParameterHRD        hrd_params = ctx->hrd_params;
     av_unused AVFrameSideData *sd;

     av_log(avctx, AV_LOG_DEBUG, "Issuing encode for pic %"PRId64"/%"PRId64" "
@@ -346,6 +349,32 @@ static int vaapi_encode_issue(AVCodecContext *avctx,
             goto fail;
     }

+    // Changed for Rubylight on 2026-12-29: a bitrate or buffer size that changed
+    // in the context goes to the driver with this picture. An IDR picture sends
+    // both structures below; any other one stays what it is, not a keyframe.
+    if (ctx->rubylight_live_rate &&
+        avctx->bit_rate > 0 && avctx->bit_rate <= UINT32_MAX && avctx->rc_buffer_size > 0 &&
+        (avctx->bit_rate       != ctx->rc_params.bits_per_second ||
+         avctx->rc_buffer_size != ctx->hrd_params.buffer_size)) {
+        ctx->rc_params.bits_per_second          = avctx->bit_rate;
+        ctx->rc_params.window_size              = avctx->rc_buffer_size * 1000LL / avctx->bit_rate;
+        ctx->hrd_params.buffer_size             = avctx->rc_buffer_size;
+        ctx->hrd_params.initial_buffer_fullness = avctx->rc_buffer_size * 3LL / 4;
+        if (base_pic->type != FF_HW_PICTURE_TYPE_IDR) {
+            // The buffer size last: Mesa derives one from the bitrate.
+            err = vaapi_encode_make_misc_param_buffer(avctx, pic,
+                                                      VAEncMiscParameterTypeRateControl,
+                                                      &ctx->rc_params, sizeof(ctx->rc_params));
+            if (err < 0)
+                goto fail;
+            err = vaapi_encode_make_misc_param_buffer(avctx, pic,
+                                                      VAEncMiscParameterTypeHRD,
+                                                      &ctx->hrd_params, sizeof(ctx->hrd_params));
+            if (err < 0)
+                goto fail;
+        }
+    }
+
     if (base_pic->type == FF_HW_PICTURE_TYPE_IDR) {
         for (i = 0; i < ctx->nb_global_params; i++) {
             err = vaapi_encode_make_misc_param_buffer(avctx, pic,
@@ -645,6 +674,10 @@ fail:
             av_freep(&pic->slices[i].codec_slice_params);
     }
 fail_at_end:
+    // Changed for Rubylight on 2026-12-29: a new bitrate that did not get
+    // through still differs from these, and is not taken for sent.
+    ctx->rc_params  = rc_params;
+    ctx->hrd_params = hrd_params;
     av_freep(&pic->codec_picture_params);
     av_freep(&pic->param_buffers);
     av_freep(&pic->slices);
@@ -1555,6 +1588,11 @@ rc_mode_found:
                                       sizeof(ctx->hrd_params));
     }

+    // Changed for Rubylight on 2026-12-29: both modes hold the peak at the
+    // bitrate then, so that a new one needs no other target_percentage.
+    ctx->rubylight_live_rate = (rc_mode->mode == RC_MODE_CBR || rc_mode->mode == RC_MODE_VBR) &&
+                               avctx->rc_max_rate == avctx->bit_rate && avctx->rc_buffer_size > 0;
+
     if (avctx->framerate.num > 0 && avctx->framerate.den > 0)
         av_reduce(&fr_num, &fr_den,
                   avctx->framerate.num, avctx->framerate.den, 65535);
--- a/libavcodec/vaapi_encode.h
+++ b/libavcodec/vaapi_encode.h
@@ -158,6 +158,11 @@ typedef struct VAAPIEncodeContext {
     // Block Level based bitrate control.
     int             blbrc;

+    // Changed for Rubylight on 2026-12-29: set once the encoder is open and
+    // takes a new bitrate and buffer size with the next picture, see
+    // vaapi_encode_issue(). The option lets the host read it.
+    int             rubylight_live_rate;
+
     // Explicitly-set QP, for use with the "qp" options.
     // (Forces CQP mode when set, overriding everything else.)
     int             explicit_qp;
@@ -362,6 +367,9 @@ int ff_vaapi_encode_close(AVCodecContext *avctx);
     { #name, desc, 0, AV_OPT_TYPE_CONST, { .i64 = RC_MODE_ ## name }, \
       0, 0, FLAGS, .unit = "rc_mode" }
 #define VAAPI_ENCODE_RC_OPTIONS \
+    { "rubylight_live_rate", "Takes a new bitrate without a keyframe", \
+      OFFSET(common.rubylight_live_rate), AV_OPT_TYPE_BOOL, { .i64 = 0 }, 0, 1, \
+      FLAGS | AV_OPT_FLAG_EXPORT | AV_OPT_FLAG_READONLY }, \
     { "rc_mode",\
       "Set rate control mode", \
       OFFSET(common.explicit_rc_mode), AV_OPT_TYPE_INT, \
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
