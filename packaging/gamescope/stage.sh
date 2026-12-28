#!/usr/bin/env bash
# Run from the patched Gamescope tree. Keep the helper and Vulkan layer private.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
root=${1:?Missing staging prefix}
private=$root/lib/rubylight-gamescope/v1
licenses=$root/share/licenses/rubylight-gamescope
install -Dm755 build/src/gamescope "$private/rubylight-gamescope"
install -Dm755 build/src/gamescopereaper "$private/gamescopereaper"
install -Dm755 build/layer/libVkLayer_FROG_gamescope_wsi_*.so "$private/wsi.so"
# The loader resolves a relative library path against the manifest directory.
python3 - "$private/wsi.json" build/layer/VkLayer_FROG_gamescope_wsi.*.json <<'PY'
import json, sys
with open(sys.argv[2]) as source:
    manifest = json.load(source)
layer = manifest["layer"]
layer["name"] = layer["name"].replace("FROG", "RUBYLIGHT")
layer["library_path"] = "./wsi.so"
layer["disable_environment"] = {"DISABLE_RUBYLIGHT_WSI": "1"}
with open(sys.argv[1], "w") as out:
    json.dump(manifest, out, indent=2)
PY
install -Dm644 LICENSE "$licenses/Gamescope"
install -Dm644 "$here/../../third-party/licenses/punktfunk-LICENSE-MIT.txt" "$licenses/Punktfunk"
for source in src/reshade subprojects/{libdisplay-info,libliftoff,vkroots,wlroots,glm,stb,wayland-protocols} thirdparty/SPIRV-Headers; do
    found=
    for file in "$source"/{LICENSE*,COPYING*,copying.txt}; do
        [[ -e $file ]] || continue
        mkdir -p "$licenses/${source##*/}"
        cp -R "$file" "$licenses/${source##*/}/"
        found=1
    done
    [[ -n $found ]] || { echo "No licence file in $source" >&2; exit 1; }
done
mkdir -p "$root/bin"
if [[ -L $root/bin/rubylight-gamescope && $(readlink "$root/bin/rubylight-gamescope") == ../lib/rubylight-gamescope/v1/rubylight-gamescope ]]; then exit 0; fi
ln -s ../lib/rubylight-gamescope/v1/rubylight-gamescope "$root/bin/rubylight-gamescope"
