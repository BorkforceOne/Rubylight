//! `rubylight-update <version>`: installs that release's package as root (Linux only).
//! The host starts it through polkit with the downloaded package on stdin.
#[cfg(target_os = "linux")]
fn main() {
    let version = std::env::args().nth(1).unwrap_or_default();
    if let Err(error) = butterpollo_stream::updater::install_as_root(&version) {
        eprintln!("{error:#}");
        std::process::exit(1);
    }
}
#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn main() {}

#[cfg(target_os = "macos")]
fn main() -> anyhow::Result<()> {
    anyhow::bail!("Use the Updates page in Rubylight.app on macOS");
}
