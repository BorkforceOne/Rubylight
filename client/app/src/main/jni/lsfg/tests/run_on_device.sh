#!/usr/bin/env bash
# Builds frame_gen_device_test and runs it on the connected Android device.
#   NDK=<ndk> tests/run_on_device.sh <Lossless.dll on the device> <3|4> [width height flow-percent fp16 fps seconds]
set -euo pipefail
export MSYS_NO_PATHCONV=1
here="$(cd "$(dirname "$0")" && { pwd -W 2>/dev/null || pwd; })"
out="${OUT:-$(mktemp -d)}"
case "$(uname -s)" in MINGW*|MSYS*) host=windows-x86_64; exe=.exe ;; Darwin) host=darwin-x86_64; exe= ;; *) host=linux-x86_64; exe= ;; esac
clang="$NDK/toolchains/llvm/prebuilt/$host/bin/clang++$exe"
jobs=()
for source in "$here"/../*.cpp "$here/../../vulkan/vk_api.cpp" "$here/frame_gen_device_test.cpp" \
        "$here"/../third-party/dxbc/src/*/*.cpp "$here/../third-party/dxbc/translate/dxbc_translate.cpp"; do
    # With OUT set, only what changed is built again. A header change means a new OUT.
    [ "$out/$(basename "$source").o" -nt "$source" ] && continue
    flags=()
    case "$source" in
        */third-party/dxbc/*)
            dxbc="$here/../third-party/dxbc/include"
            flags=(-w "-I$dxbc/dxbc" "-I$dxbc/spirv" "-I$dxbc/util" "-I$dxbc/dxvk") ;;
    esac
    "$clang" --target=aarch64-linux-android29 -std=c++20 -O2 -Wall "${flags[@]}" -I"$here/../../adrenotools/include" \
        -c "$source" -o "$out/$(basename "$source").o" & jobs+=($!)
done
for job in ${jobs[@]+"${jobs[@]}"}; do wait "$job"; done
"$clang" --target=aarch64-linux-android29 -static-libstdc++ "$out"/*.o -llog -ldl -o "$out/frame_gen_device_test"
adb push "$out/frame_gen_device_test" /data/local/tmp/ >/dev/null
adb shell "input keyevent KEYCODE_WAKEUP; chmod 755 /data/local/tmp/frame_gen_device_test && ${DUMP:+DUMP=$DUMP} /data/local/tmp/frame_gen_device_test $*"
