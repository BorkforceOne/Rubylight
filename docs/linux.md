# Stream from a Linux PC

[Install Rubylight](linux-install.md) in the graphical session you want to stream. A desktop
stream uses the monitors and sound of that login. For a game that should have its own screen,
sound and controls, see [Gamescope](#gamescope). Both work with Moonlight and Nightjar.

## First start

Open **Rubylight** in the applications menu or run `rubylight-start` as the signed-in user.
Set a password in the console, normally at <https://localhost:47990>, then open **Devices**
and pair the client with its four-digit PIN. Keep the administration console on the host.

On a standalone compositor, run these commands from its startup hook after the display is ready.
Import only the variables the session sets. The service needs the compositor's socket to find
screens and windows.

```sh
systemctl --user import-environment WAYLAND_DISPLAY DISPLAY XAUTHORITY SWAYSOCK HYPRLAND_INSTANCE_SIGNATURE XDG_CURRENT_DESKTOP XDG_SESSION_TYPE
systemctl --user restart rubylight.service
```

Open **Desktop** first. Confirm the right screen, sound and pointer, then disconnect and
reconnect. For discovery and connection problems, see [Troubleshooting](troubleshooting.md#moonlight-cannot-find-or-pair-with-the-pc).

## Choose what the client sees

| Source | How it works |
| --- | --- |
| Wayland desktop | Rubylight uses image copy or screencopy where available, Mutter on GNOME and KWin on Plasma. The screen-sharing portal may ask you to select a screen locally. |
| X11 desktop | A local X server supplies changed pictures through shared memory. Select a RandR output to limit capture to one monitor. |
| App window | Select **App window** in the game's capture settings. Rubylight follows a window belonging to the game. A launcher that exits early may need the executable name of the actual game. |
| Virtual display | Use a compositor's supported virtual output or the [optional display driver](linux-vdisplay-install.md). The driver is unnecessary for ordinary desktop capture and Gamescope. |

A window stream uses a native surface on Sway with foreign-toplevel identifiers and image
copy, a KWin window ID on supported Plasma sessions, or an XComposite pixmap on local X11.
On GNOME Wayland, a system installation can use the [optional GNOME Shell extension](../packaging/linux/gnome/README.md)
to identify windows on the current workspace for Mutter. You enable the extension yourself.
The compositor must expose the identity of the window and its owner. On X11, the server must
support Composite and X-Resource. Other desktops can still stream a screen or a game in Gamescope.

While a window starts, is minimised or is being replaced, the picture stays black. By default
the stream ends if the window closes and stays closed for five seconds. Choose a focus or
close action that shows the desktop only if the client may also see other apps. Pointer
coordinates follow the captured window when it moves. **Privacy curtain** can cover the
other monitors during a stream on X11 and on compositors with layer shell.

## Gamescope

Install Gamescope, libei and XWayland. In the console, enable Gamescope on an app with
a command that stays alive until the game exits. Close any copy of its launcher already
running on the desktop. Launch it from the client. Rubylight gives the game a headless
display at the requested size and rate, and routes its sound and input to that session.
If the game is silent, desktop audio should stay out of the stream.

This uses the signed-in account. It provides no separate account or filesystem isolation.
Windows Workstation sessions and Nucleus Co-op require a Windows host.

## Picture and latency

- Choose a GPU with VA-API on AMD or Intel, or NVENC on NVIDIA. For CPU encoding,
  choose **Software** explicitly. Automatic reports an unavailable hardware encoder.
  **Static area sharpening** works with 8-bit H.264 in software. It checks the encoder's
  treatment of static and moving regions before applying the setting.
- The capture log names the protocol and whether pictures pass directly to the GPU or
  through shared memory. For high refresh rates leave some GPU time for capture and encoding.
- **AMD Radeon 760M/780M (PCI 1002:1900)** refuses AV1 HDR at 1920×1080, 60 fps and
  60 Mbps. A test at those settings timed out the video engine and the driver reset it.
  The cause remains under investigation. Use another codec. If the driver hangs, stop
  streaming and save the kernel log before doing any further hardware testing.
- For a 64-bit Vulkan game, including compatible Proton and Wine games, the host can
  pass a frame cap to its Vulkan layer. When Steam is already open, use
  `RUBYLIGHT_LIMITER=1 %command%` in the game's launch options. Set
  `DISABLE_RUBYLIGHT_LIMITER=1` for games with their own limiter. Use the game's controls
  with OpenGL, 32-bit games and containers that cannot see the layer.

## Input and audio

PipeWire, its PulseAudio compatibility service and a session manager provide sound.
Set **Audio source** to **Game only (stereo)** to follow the launched game and its child processes. Rubylight
mixes up to 32 simultaneous playback streams and sends silence while the game is quiet.
Check the selected output and the game's own audio destination if only one app is silent.

Enable **Full-screen pairing PIN prompt** to pair from the couch. It requires SDL 3,
an unlocked desktop and a local request while idle. The console works without SDL 3.
A desktop with a system tray can also open the console from the Rubylight icon.

For kernel input, the active local graphical session on the primary seat needs access to
`/dev/uinput` and `/dev/uhid`. The package provides udev rules. Sign in again after
installing them. Switching users revokes virtual input and ends the session. A compositor
can also handle input scoped to its own display.

Desktop automation has separate [computer-use permissions](linux-mcp.md).

## Recovery

- Read **Logs** in the console or run `journalctl --user -u rubylight.service -b`.
  Remove device names, network addresses and account information before sharing logs.
- If the monitor layout changed after a crash, restart the user service so it can restore
  the saved layout. You can also use your desktop's display settings.
- If a virtual display persists, close its owner and wait for the grace period. See
  [virtual display installation and removal](linux-vdisplay-install.md) before changing
  kernel modules. To recover a machine that boots without a picture after installing the
  driver, use `module_blacklist=rubylight_vdisplay` on the kernel command line.

## Verification

A source checkout uses the same Rust checks as the Linux CI job.

```sh
python3 tools/dev.py check --local --paths Cargo.toml
```

[Linux stream checks](../tests/linux/) use a separate profile and record the
test host, process and ports in a run manifest. Run them in a disposable session
with its own compositor, PipeWire server, input devices and network namespace.
The software path works without a render node. Keep the installed host idle.
See the [release-build measurements](../rust/PERFORMANCE.md#december-24-linux-host-integration)
for latency, pacing and CPU use, including the limits of the hardware results.
