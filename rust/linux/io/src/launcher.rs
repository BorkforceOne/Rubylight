//! `butterpollo-start`: starts the host, or opens the console of the one that runs.
use anyhow::{Context, Result};
use std::{
    net::{SocketAddr, TcpStream},
    time::{Duration, Instant},
};

pub fn show_error(error: &str) {
    if crate::tray::try_notify("Rubylight could not start", error).is_err() {
        use std::io::Write;
        let _ = writeln!(std::io::stderr(), "Rubylight could not start: {error}");
    }
}

fn answers(port: u16) -> bool {
    TcpStream::connect_timeout(
        &SocketAddr::from(([127, 0, 0, 1], port)),
        Duration::from_millis(300),
    )
    .is_ok()
}

/// Starts the installed service. The `first` time it also turns on its start with the desktop,
/// as the Windows setup does; whoever turns that off keeps it off.
fn start_service(first: bool) -> bool {
    let systemctl = |arguments: &[&str]| {
        std::process::Command::new("systemctl")
            .arg("--user")
            .args(arguments)
            .status()
            .is_ok_and(|status| status.success())
    };
    // The package may be newer than this desktop session, which then doesn't know the unit yet.
    systemctl(&["daemon-reload"]);
    if first {
        systemctl(&["enable", "rubylight.service"]);
    }
    systemctl(&["start", "rubylight.service"])
}

pub fn run() -> Result<()> {
    let config = butterpollo_session::paths::portable_profile()?;
    let port = butterpollo_config::config::Config::load(&config.join("sunshine.conf"))
        .and_then(|c| c.port())
        .unwrap_or(47989);
    let console = port.checked_add(1).context("invalid console port")?;
    if !answers(console) {
        let program = std::env::current_exe()?.with_file_name("butterpollo");
        // A portable copy with its own profile must never start the installed service.
        let unit = crate::service::is_installed_host(&config) && start_service(!config.exists());
        if !unit {
            crate::process::Process::spawn_detached(
                &program,
                &["--config-dir".into(), config.clone().into_os_string()],
                crate::process::Target::User { elevated: false },
            )
            .context("start butterpollo")?;
        }
        let end = Instant::now() + Duration::from_secs(20);
        while !answers(console) {
            anyhow::ensure!(
                Instant::now() < end,
                "the host did not answer on port {console}; see its log in {}",
                config.display()
            );
            std::thread::sleep(Duration::from_millis(100));
        }
    }
    crate::tray::open_web(console)
}
