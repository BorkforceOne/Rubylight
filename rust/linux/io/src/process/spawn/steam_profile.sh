# Embedded by steam_profile.rs. Gamescope, never the desktop, set these two names.
profile=$1 home=$2 layer=$3
shift 3
display=${DISPLAY#:}
case "$display" in ''|*[!0-9]*) exit 1 ;; esac
case "$WAYLAND_DISPLAY" in ''|.|..|*/*) exit 1 ;; esac
socket=/tmp/.X11-unix/X$display
runtime=$XDG_RUNTIME_DIR
set -- -- /usr/bin/dbus-run-session -- "$@"
# Recreate just this session's Vulkan layer after --clearenv. A user-local
# package may live outside the profile, so bind only its two files.
if [ -n "$layer" ]; then
    set -- --ro-bind "$layer/wsi.so" /run/rubylight-wsi/wsi.so \
        --ro-bind "$layer/wsi.json" /run/rubylight-wsi/wsi.json \
        --setenv VK_ADD_IMPLICIT_LAYER_PATH /run/rubylight-wsi \
        --setenv GAMESCOPE_WAYLAND_DISPLAY "$WAYLAND_DISPLAY" \
        --setenv ENABLE_GAMESCOPE_WSI 1 --setenv DISABLE_GAMESCOPE_WSI 1 "$@"
fi
for gpu in /dev/nvidia[0-9]*; do
    if [ -c "$gpu" ]; then set -- --dev-bind "$gpu" "$gpu" "$@"; fi
done
exec /usr/bin/bwrap --unshare-user --unshare-pid --unshare-ipc --cap-drop ALL \
    --ro-bind /usr /usr --ro-bind /etc /etc --ro-bind /sys /sys \
    --ro-bind-try /opt /opt --ro-bind /bin /bin --ro-bind /lib /lib --ro-bind-try /lib64 /lib64 \
    --proc /proc --dev /dev --dev-bind-try /dev/dri /dev/dri --dev-bind-try /dev/input /dev/input \
    --dev-bind-try /dev/nvidiactl /dev/nvidiactl \
    --dev-bind-try /dev/nvidia-uvm /dev/nvidia-uvm --dev-bind-try /dev/nvidia-modeset /dev/nvidia-modeset \
    --tmpfs /tmp --tmpfs /var/tmp --ro-bind "$socket" "$socket" \
    --perms 0700 --dir "$runtime" --ro-bind "$runtime/$WAYLAND_DISPLAY" "$runtime/$WAYLAND_DISPLAY" \
    --ro-bind "$runtime/pipewire-0" "$runtime/pipewire-0" \
    --ro-bind-try "$runtime/pulse/native" "$runtime/pulse/native" \
    --ro-bind-try /run/systemd/resolve /run/systemd/resolve --ro-bind-try /run/udev/data /run/udev/data \
    --bind "$profile" "$home" --chdir "$home" --clearenv \
    --setenv HOME "$home" --setenv USER "$USER" --setenv LANG "${LANG:-C.UTF-8}" \
    --setenv PATH /usr/local/bin:/usr/bin:/usr/games:/bin --setenv RUBYLIGHT_JOB "$RUBYLIGHT_JOB" \
    --setenv DISPLAY "$DISPLAY" --setenv WAYLAND_DISPLAY "$WAYLAND_DISPLAY" \
    --setenv XDG_RUNTIME_DIR "$runtime" --setenv XDG_CURRENT_DESKTOP gamescope \
    --setenv PULSE_SINK "$PULSE_SINK" --setenv PIPEWIRE_NODE "$PIPEWIRE_NODE" \
    --setenv SRT_URLOPEN_PREFER_STEAM 1 --setenv DXVK_FRAME_RATE "$DXVK_FRAME_RATE" \
    --setenv VKD3D_FRAME_RATE "$VKD3D_FRAME_RATE" \
    "$@"
