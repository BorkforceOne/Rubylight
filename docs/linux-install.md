# Install Rubylight on Linux

Build on x86-64 as your desktop user. The host needs PipeWire with a session
manager such as WirePlumber. Install `pipewire-pulse` for games using PulseAudio
and your GPU's video driver for hardware encoding.

## Debian 13 and Ubuntu 24.04

Install [rustup](https://rustup.rs/) and [Node.js](https://nodejs.org/en/download)
with npm. Use Node.js 22.12 or newer for the console. From the
[Rubylight source tree](https://github.com/RamazanKara/Rubylight), run

```sh
sudo apt update
sudo apt-get --no-install-recommends build-dep ./packaging
rustup toolchain install "$(sed -n 's/^channel = "\(.*\)"/\1/p' rust-toolchain.toml)" --profile minimal
out=$(mktemp -d)
packaging/debian/build.sh "$out"
sudo apt install "$out"/rubylight_*_amd64.deb
systemctl --user daemon-reload
```

APT reads the build dependencies from `packaging/debian/control`. Build
on the distribution and release you intend to run. The package derives
its runtime dependencies from the linked FFmpeg, x264 and PipeWire libraries.
Omit the last two commands to build without installing. With no output
directory argument, the package goes to `packaging/debian/work/`.

## Arch Linux and CachyOS

From the [Rubylight source tree](https://github.com/RamazanKara/Rubylight), run

```sh
sudo pacman -S --needed base-devel git rustup
rustup toolchain install "$(sed -n 's/^channel = "\(.*\)"/\1/p' rust-toolchain.toml)" --profile minimal
packaging/arch/build.sh --syncdeps --install
```

`makepkg` asks for missing dependencies and permission to install the package.
The build uses the current checkout, Cargo's shared build cache, the Linux web
console and the pinned PyroWave SDK. To build without installing, omit
`--install`. Packages are written to `packaging/arch/work/`.

## Other distributions

Build on the target distribution so the FFmpeg and x264 libraries match.
Use the pinned Rust toolchain above, a C/C++17 toolchain, binutils, Git,
Python 3, CMake, Ninja, pkg-config, jq, bsdtar, glslangValidator, Node.js
22.12 or a current LTS release and npm.
Install Vulkan and SQLite development files and check the other headers with

```sh
pkg-config --print-errors --exists 'libpipewire-0.3 >= 0.3.65' 'libdrm >= 2.4' \
  'x264 >= 0.155' 'libavcodec >= 60' 'libavfilter >= 9' 'libavutil >= 58'
```

Create a native package tree and archive for your distribution's package manager
without writing to the running system.

```sh
out=$(mktemp -d)
mkdir "$out/build" "$out/root"
packaging/linux/build.sh "$out/build"
packaging/linux/stage.sh "$out/build" "$out/root"
tar -C "$out/root" --owner=0 --group=0 -czf "$out/rubylight-linux.tar.gz" usr
```

The tree includes the user service, udev rules and desktop entries. Account for
systemd, xdg-utils, Opus, libxkbcommon, GBM, VA-API and the Vulkan loader in
addition to the linked libraries and your desktop's display server.

## First launch

Choose **Rubylight** in the applications menu or run `rubylight-start`. It
starts the user service and opens the configured console, normally
<https://localhost:47990>. Set a password and pair the client. To start
automatically with a desktop that activates `graphical-session.target`, run

```sh
systemctl --user enable --now rubylight.service
```

For standalone compositors, see [session startup](linux.md#first-start).
Run `rubylight` in a terminal for foreground operation after stopping the unit.
The host runs as the signed-in user. Settings and pairings live under
`$XDG_CONFIG_HOME/rubylight` (normally `~/.config/rubylight`), data under
`$XDG_DATA_HOME/rubylight` (normally `~/.local/share/rubylight`).

The package configures `uinput` and `uhid` to load at boot. Its udev rules
grant device access to the active local seat. If input is unavailable after
installation, reboot and check `/dev/uinput` and `/dev/uhid`. Inspect startup errors with
`journalctl --user -u rubylight.service -b`.

## Optional features

- For the optional pairing PIN prompt, install SDL 3.2 or newer
  (`libSDL3.so.0`, package `libsdl3-0` on Debian 13 or `sdl3` on Arch).
  The web console also handles pairing without SDL.
- Use `rubylight-mcp --version` to check the packaged command. Configure a
  local assistant to run `rubylight-mcp --troubleshoot --target host` for
  troubleshooting, or see [computer use](linux-mcp.md) for desktop access.
  The package does not start an MCP server automatically.
- Native X11 capture requires a local TrueColor desktop with RandR, Damage
  and MIT-SHM 1.2. Cursor capture uses XFixes and XInput 2. Window capture
  also requires Composite 0.2 and X-Resource 1.2 for process verification.
  Xwayland windows on a Wayland desktop use the Wayland capture path.
- For single-window capture on GNOME Wayland, see
  `/usr/share/rubylight/gnome/README.md`. The package leaves the optional
  extension outside GNOME Shell's search path until you install it yourself.
- Install `rtkit` to let media threads request real-time scheduling.
- For a private Work desktop, install `bubblewrap` and `openbox`, plus
  `xvfb` and `dbus-daemon` on Debian or Ubuntu, or `xorg-server-xvfb` and
  `dbus` on Arch. Work needs unprivileged user namespaces and a current
  distro package of Bubblewrap with `--bind-fd` and `--ro-bind-fd`.
  Install `xterm` for the terminal. Work audio needs PipeWire,
  `pipewire-pulse` and WirePlumber.
- For private game sessions install Gamescope, libei and Xwayland where
  available (`gamescope`, `libei` and `xorg-xwayland` on Arch).
  Enable Gamescope for the game in the console. Close any already-running
  desktop copy of its launcher first.
- The Vulkan limiter loads only for opted-in games. Set
  `DISABLE_RUBYLIGHT_LIMITER=1` for a game with its own limiter.
- [Virtual displays via DKMS](linux-vdisplay-install.md) are optional and
  require headers matching each target kernel.

## Update or remove

End active streams first. To update, build and install from the updated checkout
and run `systemctl --user try-restart rubylight.service`. Before uninstalling,
run `systemctl --user disable --now rubylight.service`. Then use the package
manager for your distribution.

```sh
sudo apt remove rubylight  # Debian or Ubuntu
sudo pacman -R rubylight   # Arch Linux or CachyOS
```

The package manager preserves user profiles. Remove the optional virtual
display package separately if it is installed.
