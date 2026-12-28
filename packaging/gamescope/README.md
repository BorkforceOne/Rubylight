# Optional Gamescope for Rubylight

Build on the target distribution, with Gamescope's build dependencies installed.
Use a recent Linux builder with Git, Meson, Ninja, Python 3, C++20, glslang,
Vulkan headers 1.4.335 or newer, PipeWire 1.x, libei, Wayland, X11/XCB,
libdecor, libinput, libdrm, pixman, libxkbcommon, libseat, udev, hwdata and
LuaJIT development files. The build downloads pinned source dependencies.
Use a new directory for the checkout and an empty staging directory.

```sh
DESTDIR="$PWD/pkg" PREFIX=/usr bash packaging/gamescope/build.sh "$PWD/gs-source"
tar -C pkg -czf rubylight-gamescope.tar.gz usr
```

Package the staged tree together, preserving the relative symlink. For a local
build, set PREFIX to "$HOME/.local" and stage before copying into that prefix.
Keep the distribution's Gamescope installed for fallback and scripts. 32-bit
Vulkan applications can use Xwayland without the private layer, which is
built for the native architecture only. Layer pacing and HDR need that layer
and Vulkan loader 1.3.296 or newer for games that use the system's loader;
Steam games in a current Steam container bring their own. The launcher
recognises the v1 directory and enables its layer only for private sessions.
See [Linux setup](../../docs/linux.md#gamescope).

## Release packages

Each release run calls the **Optional Linux Gamescope** reusable workflow. A
separate `gamescope-assets` job attaches the packages that built to the GitHub
release, with their checksums listed in `SHA256SUMS-gamescope`; anyone can
download them from the release page without a GitHub account, and they do not
expire. The release never waits for them or fails with them: if one is missing,
`gamescope-assets` turns red and re-running failed jobs builds and attaches it.
Start **Optional Linux Gamescope** by hand on the release commit before tagging
and require all five builds to pass. On Ubuntu 24.04, HDR and frame pacing need
Vulkan loader 1.3.296 or newer, and its 1.3.275 loader is older, so Vulkan
games that use the system's loader get neither; Steam games in a current Steam
container bring their own.

To reproduce a matrix build, start at the repository root. Replace the image
with another matrix entry for Debian 13, Fedora, openSUSE Tumbleweed or Arch.
Only run the dependency installer in a disposable container.

```sh
version=$(python3 -c 'import tomllib; print(tomllib.load(open("Cargo.toml","rb"))["workspace"]["package"]["version"])')
mkdir -p dist
docker run --rm -v "$PWD/packaging/gamescope:/src/packaging/gamescope:ro" \
  -v "$PWD/third-party/licenses:/src/third-party/licenses:ro" -v "$PWD/dist:/out" \
  -w /work ubuntu:24.04 bash -ec 'bash /src/packaging/gamescope/dependencies.sh
  bash /src/packaging/gamescope/package.sh "$1"' bash "$version"
```

The build pins newer Wayland, libdrm, xkbcommon and Pixman for distributions
that need them. Their shared objects live beside the private executable and
use a relative loader path. The system linker configuration stays unchanged.
Install system Gamescope separately for automatic fallback on distributions
where it is unavailable in the default repository.

## Sources

[Gamescope 3.17.3](https://github.com/ValveSoftware/gamescope/tree/87b52b06af91aaf5339264a437ea97f070793c7e)
is BSD-2-Clause, Valve Corporation and NVIDIA Corporation. The package includes
its LICENSE and notices for bundled dependencies under share/licenses/rubylight-gamescope.

The numbered files adapt [Punktfunk](https://github.com/punktfunk/punktfunk)
packaging/gamescope/patches at b8dac8a8a10f92b58c87123c403045c456b096d6,
Copyright (c) 2026 unom - Enrico Bühler, under the
[MIT licence](../../third-party/licenses/punktfunk-LICENSE-MIT.txt).
[RamazanKara's Rubylight](https://github.com/RamazanKara/Rubylight)
(formerly Butterpollo, GPL-3.0-only) adapted them on 2026-12-27.

* 0001, 0016, 0018 and 0019 offer packed 10-bit PQ, expose HDR to games and
  map SDR colours into the HDR output. Rubylight takes RGB, so planar capture
  and chroma conversion patches are unnecessary.
* 0003, 0011, 0012 and 0041 advertise the virtual mode, paint on commit and
  preserve refresh fractions and Steam's frame limit controls.
* 0014 and 0061 pace one capture stream from the requested display rate in
  millihertz. This avoids rounding the PipeWire consumer's whole-Hz limit.
* 0059 moves the wait to the game's presentation calls. The layer locks
  refresh timing while reading the current period.
* The session patches 0007, 0009, 0021 and 0068 clear detached buffers,
  free textures on the compositor thread, recycle displaced frames and
  send the first picture again on reconnect. These include work by luxus
  (0009) and Maxime Imperatori (0068).

The build checks the full patched Git tree against a fixed hash. On an update,
rebase the numbered patches in order, review the result and record the new
`git write-tree` value before running the headless checks again.
