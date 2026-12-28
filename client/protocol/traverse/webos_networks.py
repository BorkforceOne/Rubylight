"""Build both webOS network libraries on Linux and test the packaged app under QEMU."""

import argparse
from pathlib import Path
import shutil
import subprocess
import tempfile

from build_networks import WEBOS_TAGS, stage

# Match build-webos.sh. GOARM selects VFP instructions, gnueabi selects the
# soft-float calling convention. Zig links its C++ runtime into libzt.
TARGET = "-target arm-linux-gnueabi.2.24 -mcpu=cortex_a9"


def build(output):
    output = output.resolve()
    output.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=output) as temp:
        toolchain = Path(temp) / "webos.cmake"
        # Zig's linker doesn't accept CMake's --dependency-file. Strip at
        # link time so the SDK notices cover the exact bytes in the package.
        toolchain.write_text(f"""set(CMAKE_SYSTEM_NAME Linux)
set(CMAKE_SYSTEM_PROCESSOR arm)
set(CMAKE_C_COMPILER zig cc {TARGET})
set(CMAKE_CXX_COMPILER zig c++ {TARGET})
set(CMAKE_LINK_DEPENDS_USE_LINKER FALSE)
set(CMAKE_SHARED_LINKER_FLAGS_INIT "-s -Wl,-z,defs")
""", encoding="utf-8")
        # netgo avoids a runtime dependency on libresolv.so.2 on TVs.
        stage(output, go_env=dict(GOOS="linux", GOARCH="arm", GOARM="7", CC=f"zig cc {TARGET}"),
              tags=WEBOS_TAGS, ldflags="-s -w -extldflags=-Wl,-soname,librltsnet.so",
              toolchain=toolchain)


def check_load(app_dir, sysroot):
    """Run the actual ARM loader and SDK calls from an unpacked Nightjar .ipk."""
    app_dir = Path(app_dir).resolve()
    sysroot = Path(sysroot).resolve()
    if not (sysroot / "lib/ld-linux.so.3").is_file():
        raise ValueError(f"Missing ARM soft-float loader in {sysroot}")
    qemu = shutil.which("qemu-arm") or shutil.which("qemu-arm-static")
    if not qemu:
        raise FileNotFoundError("Install qemu-user for the webOS network check")
    subprocess.run([qemu, "-cpu", "cortex-a9", "-L", sysroot, app_dir / "nightjar",
                    "--check-private-networks"], cwd=app_dir, check=True, timeout=90)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("output", type=Path)
    build(parser.parse_args().output)
