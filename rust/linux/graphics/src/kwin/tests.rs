//! Window reports and KWin replacement on an isolated bus.
use super::*;

#[test]
fn replacement_forgets_old_window_ids_and_ignores_late_reports() {
    let mut reports = Reports::default();
    assert!(reports.replace(Some(":1.2".into())));
    reports.report(":1.2", "[]");
    assert!(reports.windows.is_some());
    assert!(reports.replace(None));
    reports.report(":1.2", "[]");
    assert!(reports.windows.is_none());
    assert!(reports.replace(Some(":1.3".into())));
    reports.report(":1.2", "[]");
    assert!(reports.windows.is_none());
    reports.report(":1.3", "[]");
    assert!(!reports.replace(Some(":1.3".into())));
    assert!(reports.windows.is_some());
    assert!(reports.replace(Some(":1.4".into())));
    assert!(reports.windows.is_none());
}

#[test]
fn a_report_becomes_windows() {
    let windows = parse(
            r#"[{"pid":5,"class":"steam_app_1","title":"Game","rect":[0,0,1536.4,864],"active":true,"full":true,"min":false}]"#,
        )
        .unwrap();
    assert_eq!(windows[0].rect.right, 1536);
    assert!(windows[0].focused && windows[0].fullscreen);
    assert!(parse("{}").is_err());
}

#[test]
fn two_compositors_in_succession_on_a_private_bus() -> Result<()> {
    use std::{
        io::{BufRead, BufReader},
        process::{Child, Command, Stdio},
        sync::mpsc,
        time::Duration,
    };
    struct Bus(Child);
    impl Drop for Bus {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
    let mut daemon = match Command::new("dbus-daemon")
        .args(["--session", "--nofork", "--print-address=1", "--nopidfile"])
        .stdout(Stdio::piped())
        .spawn()
    {
        Ok(child) => Bus(child),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            eprintln!("no dbus-daemon for a private test bus");
            return Ok(());
        }
        Err(error) => return Err(error.into()),
    };
    let mut address = String::new();
    BufReader::new(daemon.0.stdout.take().unwrap()).read_line(&mut address)?;
    let connect = || zbus::blocking::connection::Builder::address(address.trim())?.build();
    let host = connect()?;
    let (sent, received) = mpsc::channel();
    follow(host.clone(), move |_, owner, _| {
        sent.send(owner.to_string())?;
        Ok(())
    })?;
    let report = |bus: &Connection| -> Result<()> {
        bus.call_method(
            Some(host.unique_name().unwrap().as_str()),
            PATH,
            Some(INTERFACE),
            "Report",
            &("[]",),
        )?;
        Ok(())
    };
    let loaded = |bus: &Connection| -> Result<()> {
        bus.request_name(KWIN)?;
        assert_eq!(
            received.recv_timeout(Duration::from_secs(2))?,
            bus.unique_name().unwrap().as_str()
        );
        Ok(())
    };
    let reported = || TOLD.lock().unwrap().windows.is_some();
    let first = connect()?;
    loaded(&first)?;
    report(&first)?;
    assert!(reported());
    first.release_name(KWIN)?;
    let second = connect()?;
    loaded(&second)?;
    assert!(!reported());
    report(&first)?;
    assert!(!reported());
    report(&second)?;
    assert!(reported());
    Ok(())
}
