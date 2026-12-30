//! `butterpollo-start`: starts the host, or opens the console of the one that runs.
use anyhow::{Context, Result};
use std::{
    net::{SocketAddr, TcpStream},
    time::{Duration, Instant},
};

pub fn show_error(error: &str) {
    if crate::tray::try_notify("Rubylight setup", error).is_err() {
        use std::io::Write;
        let _ = writeln!(std::io::stderr(), "Rubylight setup failed. {error}");
    }
}

fn answers(port: u16) -> bool {
    TcpStream::connect_timeout(
        &SocketAddr::from(([127, 0, 0, 1], port)),
        Duration::from_millis(300),
    )
    .is_ok()
}

fn check_available(ports: &butterpollo_config::config::Ports) -> Result<()> {
    for busy in [ports.web, ports.https, ports.http, ports.rtsp] {
        anyhow::ensure!(
            !answers(busy),
            "TCP port {busy} is already in use. Run ss -ltnp 'sport = :{busy}', stop the other host, then run rubylight-start."
        );
    }
    Ok(())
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
    let first = !config.exists();
    // On first use a listener cannot be ours. Opening another host's setup
    // page would ask the user to set a password on the wrong service.
    if first {
        check_available(&butterpollo_config::config::Ports::from_base(port))?;
    }
    if first || !answers(console) {
        let program = std::env::current_exe()?.with_file_name("butterpollo");
        // A portable copy with its own profile must never start the installed service.
        let unit = crate::service::is_installed_host(&config) && start_service(first);
        if !unit {
            crate::process::Process::spawn_detached(
                &program,
                &["--config-dir".into(), config.clone().into_os_string()],
                crate::process::Target::User { elevated: false },
            )
            .context(
                "Rubylight could not start. Run rubylight in a terminal on this desktop to see why",
            )?;
        }
        let end = Instant::now() + Duration::from_secs(20);
        while !answers(console) {
            if Instant::now() >= end {
                if unit {
                    anyhow::bail!(
                        "The host did not answer on port {console}. Run journalctl --user -u rubylight.service -b -n 30 to see why."
                    );
                }
                anyhow::bail!(
                    "The host did not answer on port {console}. Check {}/logs/butterpollo.log.",
                    config.display()
                );
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }
    crate::tray::open_web(console).with_context(|| {
        format!("Rubylight is running. Open https://localhost:{console}/ in a browser on this PC")
    })
}

#[test]
fn first_start_reports_the_occupied_console_before_opening_a_browser() {
    let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let port = listener.local_addr().unwrap().port();
    let mut ports = butterpollo_config::config::Ports::from_base(47989);
    ports.web = port;
    let message = check_available(&ports).unwrap_err().to_string();
    assert!(message.contains(&format!("ss -ltnp 'sport = :{port}'")));
}
