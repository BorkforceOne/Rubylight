"""Build the pinned ZeroTier Sockets SDK for the current desktop or one Android ABI."""

import argparse
import hashlib
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile

REVISION = "a707ea6ae0910efdc1125d04758c411e2e9ea4f9"
REPO = "https://github.com/zerotier/libzt.git"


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
        "-DCMAKE_CXX_FLAGS=" + ("/FIstdexcept" if windows else "-include stdexcept"),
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

    run("cmake", "-S", ".", "-B", "build", *options)
    run("cmake", "--build", "build", "--config", "Release", "--target", "zt-shared",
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
        for license_file in (
            "LICENSE.txt", "ext/ZeroTierOne/LICENSE.txt",
            "ext/ZeroTierOne/ext/redis-plus-plus-1.3.3/LICENSE",  # Apache 2.0 text
            "ext/ZeroTierOne/ext/prometheus-cpp-lite-1.0/LICENSE",
            "ext/ZeroTierOne/ext/libnatpmp/LICENSE", "ext/ZeroTierOne/ext/miniupnpc/LICENSE",
            "ext/lwip/COPYING",
        ):
            print(f"\n--- {license_file} ---\n", file=notices)
            print((work / license_file).read_text(encoding="utf-8"), file=notices)
        port = "win32" if windows else "unix/port"
        shim = work / "ext/lwip-contrib/ports" / port / "sys_arch.c"
        print(f"\n--- {shim.relative_to(work)} ---\n", file=notices)
        print(shim.read_text(encoding="utf-8").partition("*/")[0] + "*/", file=notices)
    print(destination)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("output", type=Path)
    parser.add_argument("--android-abi", choices=["arm64-v8a", "armeabi-v7a", "x86", "x86_64"])
    args = parser.parse_args()
    args.output.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=args.output, prefix="zt-") as directory:
        build(Path(directory).resolve(), args.output.resolve(), args.android_abi)
