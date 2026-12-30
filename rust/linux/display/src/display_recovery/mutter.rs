//! Exercise the real recovery path on a private session bus.
use super::*;
use std::{collections::HashMap, process::Command, sync::Arc};
use zbus::zvariant::OwnedValue;

type Properties = HashMap<String, OwnedValue>;
type Spec = (String, String, String, String);
type MonitorMode = (String, i32, i32, f64, f64, Vec<f64>, Properties);
type Physical = (Spec, Vec<MonitorMode>, Properties);
type Logical = (i32, i32, f64, u32, bool, Vec<Spec>, Properties);
type Layout = Vec<(i32, i32, f64, u32, bool, Vec<(String, String, Properties)>)>;

struct Mutter {
    serial: u32,
    attempts: Arc<Mutex<Vec<u32>>>,
}

#[zbus::interface(name = "org.gnome.Mutter.DisplayConfig")]
impl Mutter {
    fn get_current_state(&mut self) -> (u32, Vec<Physical>, Vec<Logical>, Properties) {
        let serial = self.serial;
        let monitor = if serial == 1 { "B" } else { "A" };
        let spec: Spec = ("DP-1".into(), "Make".into(), "Model".into(), monitor.into());
        let target: MonitorMode = (
            "target".into(),
            1920,
            1080,
            60.,
            1.,
            vec![1.],
            Properties::new(),
        );
        // Swap immediately after answering. A accepts exactly the same mode.
        self.serial = 2;
        (
            serial,
            vec![(spec.clone(), vec![target], Properties::new())],
            vec![(0, 0, 1., 0, true, vec![spec], Properties::new())],
            Properties::new(),
        )
    }

    fn apply_monitors_config(
        &self,
        serial: u32,
        _method: u32,
        _layout: Layout,
        _properties: Properties,
    ) -> zbus::fdo::Result<()> {
        self.attempts.lock().unwrap().push(serial);
        if serial != self.serial {
            return Err(zbus::fdo::Error::Failed("stale serial".into()));
        }
        Ok(())
    }
}

#[test]
fn replacement_keeps_the_original_journal_entry() -> Result<()> {
    const CHILD: &str = "RUBYLIGHT_TEST_PRIVATE_MUTTER";
    if std::env::var_os(CHILD).is_none() {
        let status = Command::new("dbus-run-session")
            .arg("--")
            .arg(std::env::current_exe()?)
            .arg("replacement_keeps_the_original_journal_entry")
            .env(CHILD, "1")
            .env("XDG_CURRENT_DESKTOP", "GNOME")
            .status()?;
        anyhow::ensure!(status.success());
        return Ok(());
    }
    let attempts = Arc::new(Mutex::new(Vec::new()));
    let _server = zbus::blocking::connection::Builder::session()?
        .name("org.gnome.Mutter.DisplayConfig")?
        .serve_at(
            "/org/gnome/Mutter/DisplayConfig",
            Mutter {
                serial: 1,
                attempts: attempts.clone(),
            },
        )?
        .build()?;
    let original = Head {
        name: "DP-1".into(),
        make: "Make".into(),
        model: "Model".into(),
        serial: "B".into(),
        mode: Some(Mode {
            width: 1920,
            height: 1080,
            refresh_mhz: 60000,
        }),
        scale: 1.,
        ..Head::default()
    };
    let id = Monitor::of(&original).device_id;
    let mut left = Journal::default();
    left.displays.insert(id.clone(), Settings::of(&original));
    let directory = tempfile::tempdir()?;
    // The first attempt must use B's stale serial. A retry sees A and must stop before writing.
    for expected in ["stale serial", "cannot confirm the original monitor"] {
        let error = undo(&mut left, directory.path(), None).unwrap_err();
        assert!(format!("{error:#}").contains(expected), "{error:#}");
        assert!(left.displays.contains_key(&id));
        assert_eq!(*attempts.lock().unwrap(), [1]);
    }
    Ok(())
}
