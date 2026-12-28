"""Build the pinned ZeroTier Sockets SDK for the current desktop or one Android ABI."""

import argparse
import hashlib
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile

REVISION = "a707ea6ae0910efdc1125d04758c411e2e9ea4f9"
REPO = "https://github.com/zerotier/libzt.git"


def write_licenses(work, windows, notices):
    for license_file in (
        "LICENSE.txt", "ext/ZeroTierOne/LICENSE.txt", "ext/ZeroTierOne/COPYING",
        "ext/ZeroTierOne/ext/redis-plus-plus-1.3.3/LICENSE",  # Full Apache 2.0 text
        "ext/ZeroTierOne/ext/prometheus-cpp-lite-1.0/LICENSE",
        "ext/ZeroTierOne/ext/nlohmann/LICENSE.MIT",
        "ext/ZeroTierOne/ext/libnatpmp/LICENSE", "ext/ZeroTierOne/ext/miniupnpc/LICENSE",
        "ext/concurrentqueue/LICENSE.md", "ext/lwip/COPYING",
    ):
        print(f"\n--- {license_file} ---\n", file=notices)
        print((work / license_file).read_text(encoding="utf-8"), file=notices)

    # LZ4 is embedded in Packet.cpp. lwIP has individual contributor notices
    # in addition to the project COPYING file, including platform-specific ports.
    port = "win32" if windows else "unix/port"
    port_root = f"ext/lwip-contrib/ports/{port}"
    seen = set()
    for pattern in (
        "ext/ZeroTierOne/node/Packet.cpp", "src/lwipopts.h", f"{port_root}/sys_arch.c",
        f"{port_root}/include/**/*.h", "ext/lwip/src/core/**/*.c", "ext/lwip/src/api/*.c",
        "ext/lwip/src/netif/*.c", "ext/lwip/src/include/lwip/*.h",
        "ext/lwip/src/include/lwip/priv/*.h", "ext/lwip/src/include/lwip/prot/*.h",
        "ext/lwip/src/include/netif/*.h",
    ):
        for source in sorted(work.glob(pattern)):
            text = source.read_text(encoding="utf-8")
            for block in re.findall(r"/\*.*?\*/", text, re.S):
                key = " ".join(block.split())
                if "Redistribution" in block and "Copyright" in block and key not in seen:
                    seen.add(key)
                    print(f"\n--- {source.relative_to(work).as_posix()} ---\n", file=notices)
                    print(block, file=notices)
    if not any("Yann Collet" in key for key in seen) or not any("Swedish Institute" in key for key in seen):
        raise SystemExit("Missing LZ4 or lwIP source notices")


def build(work, output, android_abi):
    def run(*args):
        subprocess.run(args, cwd=work, check=True)

    run("git", "init", "--quiet")
    run("git", "fetch", "--depth=1", REPO, REVISION)
    run("git", "checkout", "--detach", REVISION)
    run("git", "submodule", "update", "--init", "--depth=1", "--jobs=3")

    # The SDK stops asynchronously. Observe teardown under the same lock as
    # _runNodeService, before accepting another start in this process.
    with (work / "src/Controls.cpp").open("a", encoding="utf-8") as controls:
        controls.write("""
namespace ZeroTier {
extern "C" ZTS_API int ZTCALL rubylight_zt_idle() {
    Mutex::Lock lock(service_m);
    return zts_service == nullptr;
}
}
""")

    windows = sys.platform == "win32" and not android_abi
    options = [
        "-DCMAKE_BUILD_TYPE=Release", "-DCMAKE_POLICY_VERSION_MINIMUM=3.5",
        "-DALLOW_INSTALL_TARGET=OFF", "-DBUILD_STATIC_LIB=OFF",
        "-DBUILD_HOST_SELFTEST=OFF", "-DZTS_DISABLE_CENTRAL_API=ON",
        # The bundled prometheus-cpp-lite needs this header on new compilers.
        # Upstream sets OMIT_JSON_SUPPORT only for non-Windows builds. This SDK
        # omits the controller on all targets and has no nlohmann include path.
        "-DCMAKE_CXX_FLAGS=" + ("/FIstdexcept /DOMIT_JSON_SUPPORT=1" if windows else "-include stdexcept"),
    ]
    cmake = work / "CMakeLists.txt"
    source = cmake.read_text(encoding="utf-8")
    arch = os.getenv("GOARCH")
    if sys.platform == "darwin" and not android_abi and arch:
        target = {"amd64": "x86_64", "arm64": "arm64"}[arch]
        options.append(f"-DCMAKE_OSX_ARCHITECTURES={target}")
    if windows:
        if arch == "arm64":
            options.extend(["-A", "ARM64"])
        # Use the selected Windows SDK instead of hard-coded 10.0.16299.0 paths.
        for lib in ("ws2_32", "shlwapi", "iphlpapi"):
            source = source.replace("${" + lib + "_LIBRARY_PATH}", lib)
    if android_abi:
        ndk = Path(os.environ["ANDROID_NDK_HOME"]).resolve()
        options.extend([
            f"-DCMAKE_TOOLCHAIN_FILE={ndk}/build/cmake/android.toolchain.cmake",
            f"-DANDROID_ABI={android_abi}", "-DANDROID_PLATFORM=android-25",
            "-DZTS_NDK_ONLY=ON", "-DANDROID_STL=c++_static",
        ])
        # Upstream also enables Java callbacks on NDK-only builds.
        source = source.replace("set(LANG_WRAPPER_FILE ${LIBZT_SRC_DIR}/bindings/java/*.cxx)", "")
        source = source.replace("-DZTS_ENABLE_JAVA=1", "")
    cmake.write_text(source, encoding="utf-8")

    # The packaging scripts put MSYS2 first for Rust and cgo. libzt uses MSVC.
    cmake_exe = os.environ.get("NETWORK_CMAKE", "cmake") if windows else "cmake"
    run(cmake_exe, "-S", ".", "-B", "build", *options)
    run(cmake_exe, "--build", "build", "--config", "Release", "--target", "zt-shared",
        "--parallel", os.getenv("CMAKE_BUILD_PARALLEL_LEVEL", "4"))
    name = "libzt.so"
    if windows:
        name = "zt-shared.dll"
    elif sys.platform == "darwin" and not android_abi:
        name = "libzt.dylib"
    (library,) = (work / "build").rglob(name)
    destination = output / ("libzt-shared.dll" if windows else name)
    shutil.copy2(library, destination)
    with (output / (destination.name + ".notices.txt")).open("w", encoding="utf-8") as notices:
        print(destination.name, "SHA256", hashlib.sha256(destination.read_bytes()).hexdigest(),
              file=notices)
        print(REPO, REVISION, file=notices)
        notices.flush()
        subprocess.run(["git", "submodule", "status"], cwd=work, stdout=notices, check=True)
        print("Rubylight changes, 2026-12-28: build flags and service teardown query.",
              file=notices)
        write_licenses(work, windows, notices)
    print(destination)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("output", type=Path)
    parser.add_argument("--android-abi", choices=["arm64-v8a", "armeabi-v7a", "x86", "x86_64"])
    args = parser.parse_args()
    args.output.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=args.output, prefix="zt-") as directory:
        build(Path(directory).resolve(), args.output.resolve(), args.android_abi)
