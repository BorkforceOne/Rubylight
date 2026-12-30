//! Builds the Vulkan compute shaders and the C side against the system's x264 and FFmpeg, or against
//! the ones in `RUBYLIGHT_CODECS` (rust/tools/build_codecs_linux.sh), which then become part of the host.
use std::{path::Path, process::Command};

fn shaders(out: &Path) {
    const COLOR: &str = "../../windows/abi/src/shaders/color.hlsl";
    println!("cargo:rerun-if-changed={COLOR}");
    let compile = |name: &str, source: &str, hlsl: bool| {
        let mut compiler = Command::new("glslangValidator");
        compiler.args(["-V", "--target-env", "vulkan1.1"]);
        if hlsl {
            compiler.args(["-D", "-DRUBYLIGHT_VULKAN", "-S", "comp", "-e", name]);
        }
        let status = compiler
            .args(["--vn", &format!("rl_{name}_code"), "-o"])
            .arg(out.join(format!("{name}.spv.h")))
            .arg(source)
            .status()
            .expect("install glslangValidator to build the Linux video shaders");
        assert!(status.success(), "compiling {name} with glslangValidator");
    };
    compile("convert", "csrc/convert.comp", false);
    compile("convert_buffer", "csrc/convert_buffer.comp", false);
    for pass in ["thumb", "hud", "score", "bits"] {
        compile(&format!("frame_warp_{pass}_cs"), COLOR, true);
    }
}

fn main() {
    println!("cargo:rerun-if-changed=csrc");
    println!(
        "cargo:rerun-if-changed=../../../client/app/src/main/jni/pyrowave-renderer/prebuilt/include/pyrowave/pyrowave.h"
    );
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("linux") {
        return;
    }
    let out = std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
    shaders(&out);
    let mut build = cc::Build::new();
    build.include(out);
    build
        .files([
            "csrc/x264.c",
            "csrc/qp.c",
            "csrc/av.c",
            "csrc/vaapi.c",
            "csrc/pipeline.c",
            "csrc/pipeline_test.c",
            "csrc/priority.c",
            "csrc/worker.c",
            "csrc/worker_main.c",
            "csrc/convert.c",
            "csrc/surfaces.c",
            "csrc/wave.c",
            "csrc/import.c",
            "csrc/audio.c",
        ])
        // CUDA's types, the only part of it that is needed to build
        .include("../../windows/abi/include")
        // The SDK's 1.0 header, pinned to the same revision as the host.
        .include("../../../client/app/src/main/jni/pyrowave-renderer/prebuilt/include")
        .flag("-std=gnu11")
        .warnings(true)
        .extra_warnings(true)
        .flag("-Wno-unused-parameter");
    for (library, version, package) in [
        ("x264", "0.155", "x264"),
        ("libavcodec", "60", "ffmpeg"),
        ("libavfilter", "9", "ffmpeg"),
        ("libavutil", "58", "ffmpeg"),
        ("libdrm", "2.4", "libdrm"),
        ("libva", "1.8", "libva"),
    ] {
        let found = pkg_config::Config::new()
            .atleast_version(version)
            .cargo_metadata(false)
            .probe(library)
            .unwrap_or_else(|e| panic!("{library} is needed (Arch: pacman -S {package}): {e}"));
        build.includes(&found.include_paths);
    }
    build.compile("rubylight_encode");
    // After the static library, so that the linker still looks for what it uses.
    println!("cargo:rerun-if-env-changed=RUBYLIGHT_CODECS");
    let (kind, system): (_, &[_]) = match std::env::var("RUBYLIGHT_CODECS") {
        Ok(prefix) => {
            println!("cargo:rustc-link-search=native={prefix}/lib");
            ("static", &["va", "va-drm", "drm", "m", "pthread"])
        }
        Err(_) => ("dylib", &["va", "pthread"]),
    };
    for library in ["x264", "avfilter", "avcodec", "avutil"] {
        println!("cargo:rustc-link-lib={kind}={library}");
    }
    for library in system {
        println!("cargo:rustc-link-lib=dylib={library}");
    }
}
