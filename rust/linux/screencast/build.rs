//! Build the native PipeWire screen capture bindings on Linux.
fn main() {
    println!("cargo:rerun-if-changed=csrc");
    #[cfg(target_os = "linux")]
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("linux") {
        let pipewire = pkg_config::Config::new()
            .atleast_version("0.3.65")
            .probe("libpipewire-0.3")
            .expect("libpipewire-0.3 development files are needed for screen sharing");
        let drm = pkg_config::Config::new()
            .cargo_metadata(false)
            .probe("libdrm")
            .expect("libdrm development files are needed for GPU buffer synchronization");
        cc::Build::new()
            .file("csrc/cast.c")
            .file("csrc/early.c")
            .includes(&pipewire.include_paths)
            .includes(&drm.include_paths)
            .flag("-std=gnu11")
            .warnings(true)
            // PipeWire's own headers.
            .flag_if_supported("-Wno-missing-field-initializers")
            .flag_if_supported("-Wno-pedantic")
            .compile("rubylight_cast");
        println!("cargo:rustc-link-lib=dylib=drm");
    }
}
