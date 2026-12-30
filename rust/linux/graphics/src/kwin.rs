//! KWin's windows. KWin answers no questions about them, but runs scripts: a small one reports the
//! windows to an object of this process on the session bus whenever something about them changes.
use anyhow::{Context, Result, ensure};
use rubylight_linux_desktop::{
    RECT,
    windows::{self, Snapshot, Source, Window},
};
use rubylight_linux_io::dbus;
use serde::Deserialize;
use std::sync::{Mutex, Once, PoisonError};
use zbus::blocking::Connection;

const KWIN: &str = "org.kde.KWin";
const PATH: &str = "/org/rubylight/Windows";
const INTERFACE: &str = "org.rubylight.Windows";

#[derive(Deserialize)]
struct Told {
    #[serde(default)]
    uuid: String,
    pid: u32,
    class: String,
    title: String,
    rect: [f64; 4],
    active: bool,
    full: bool,
    min: bool,
}
#[derive(Default)]
struct Reports {
    kwin: Option<String>,
    windows: Option<Snapshot>,
}
impl Reports {
    fn replace(&mut self, kwin: Option<String>) -> bool {
        if self.kwin == kwin {
            return false;
        }
        self.kwin = kwin;
        self.windows = None;
        true
    }
    fn report(&mut self, sender: &str, windows: &str) {
        if self.kwin.as_deref() != Some(sender) {
            return;
        }
        let report = parse(windows);
        if let Err(error) = &report {
            tracing::debug!(%error, "KWin's window report cannot be read");
        }
        self.windows = report.ok().map(Snapshot::from);
    }
}
static TOLD: Mutex<Reports> = Mutex::new(Reports {
    kwin: None,
    windows: None,
});

fn parse(report: &str) -> Result<Vec<Window>> {
    let told: Vec<Told> = serde_json::from_str(report)?;
    Ok(told
        .into_iter()
        .map(|w| {
            let [left, top, width, height] = w.rect;
            let source = (!w.uuid.is_empty()).then_some(Source::Kwin(w.uuid));
            Window {
                id: source.as_ref().map_or(0, Source::id),
                source,
                pid: w.pid,
                app_id: w.class,
                title: w.title,
                rect: RECT {
                    left: left.round() as i32,
                    top: top.round() as i32,
                    right: (left + width).round() as i32,
                    bottom: (top + height).round() as i32,
                },
                focused: w.active && !w.min,
                fullscreen: w.full,
                minimized: w.min,
            }
        })
        .collect())
}

struct Object;
// Check the sender and publish under the same lock as owner changes. A
// queued report from the previous KWin can never restore its window IDs.
#[zbus::interface(name = "org.rubylight.Windows", spawn = false)]
impl Object {
    fn report(&self, #[zbus(header)] header: zbus::message::Header<'_>, windows: String) {
        if let Some(sender) = header.sender() {
            TOLD.lock()
                .unwrap_or_else(PoisonError::into_inner)
                .report(sender.as_str(), &windows);
        }
    }
}

/// Plasma 6 and 5 name the same things differently.
const SCRIPT: &str = r#"
const all = () => workspace.stackingOrder || workspace.clientList();
const active = () => workspace.activeWindow !== undefined ? workspace.activeWindow : workspace.activeClient;
function shown(w) {
    const current = workspace.currentDesktopForScreen
        ? workspace.currentDesktopForScreen(w.output) : workspace.currentDesktop;
    if (w.activities && w.activities.length && w.activities.indexOf(workspace.currentActivity) < 0)
        return false;
    return w.onAllDesktops || (w.desktops
        ? !w.desktops.length || w.desktops.indexOf(current) >= 0 : w.desktop === current);
}
function report() {
    const front = active();
    const list = Array.from(all()).filter(w => w.normalWindow || w.dialog).reverse().map(w => ({
        uuid: String(w.internalId || ""), pid: w.pid, class: String(w.resourceClass), title: String(w.caption),
        rect: [w.frameGeometry.x, w.frameGeometry.y, w.frameGeometry.width, w.frameGeometry.height],
        active: w === front, full: w.fullScreen, min: w.minimized || !shown(w) }));
    list.sort((a, b) => a.min - b.min || b.active - a.active);
    callDBus("SERVICE", "PATH", "INTERFACE", "Report", JSON.stringify(list));
}
function watch(w) {
    for (const name of ["frameGeometryChanged", "fullScreenChanged", "minimizedChanged",
                        "desktopsChanged", "desktopChanged", "activitiesChanged", "outputChanged"])
        if (w[name]) w[name].connect(report);
}
for (const w of all()) watch(w);
const added = workspace.windowAdded || workspace.clientAdded;
added.connect(w => { watch(w); report(); });
for (const signal of [workspace.windowRemoved || workspace.clientRemoved,
                      workspace.windowActivated || workspace.clientActivated,
                      workspace.currentDesktopChanged, workspace.currentActivityChanged])
    if (signal) signal.connect(report);
report();
"#;
const ACTIVATE: &str = r#"
for (const w of (workspace.stackingOrder || workspace.clientList()))
    if (w.pid === PID && w.normalWindow) {
        w.minimized = false;
        if (workspace.activeWindow !== undefined) workspace.activeWindow = w; else workspace.activeClient = w;
    }
"#;

/// Runs a script under `name`, in the place of the last one of that name.
fn run(bus: &Connection, destination: &str, name: &str, script: &str) -> Result<()> {
    let runtime = std::env::var_os("XDG_RUNTIME_DIR").context("XDG_RUNTIME_DIR is not set")?;
    // The runtime directory is the user's alone, so nobody else can put another script there.
    let path = std::path::Path::new(&runtime).join(format!("{name}.js"));
    std::fs::write(&path, script)?;
    let scripting = |method: &str, body: &[&str]| {
        let (at, on) = ("/Scripting", Some("org.kde.kwin.Scripting"));
        match body {
            [one] => bus.call_method(Some(destination), at, on, method, &(one,)),
            [one, two] => bus.call_method(Some(destination), at, on, method, &(one, two)),
            _ => bus.call_method(Some(destination), at, on, method, &()),
        }
    };
    let result = (|| {
        scripting("unloadScript", &[name])?;
        let id: i32 = scripting("loadScript", &[&path.to_string_lossy(), name])?
            .body()
            .deserialize()?;
        ensure!(id >= 0, "KWin did not load the script");
        // `start` runs every loaded script that does not run yet, in all versions.
        scripting("start", &[])?;
        Ok(())
    })();
    // KWin has read the file by the time `start` returns; a failed one is no use either.
    let _ = std::fs::remove_file(&path);
    result
}
fn start() -> Result<()> {
    follow(dbus::session()?, |bus, owner, script| {
        run(bus, owner, "rubylight-windows", script)
    })?;
    windows::set_source(|| {
        TOLD.lock()
            .unwrap_or_else(PoisonError::into_inner)
            .windows
            .clone()
    });
    Ok(())
}

fn follow(
    bus: Connection,
    load: impl Fn(&Connection, &str, &str) -> Result<()> + Send + 'static,
) -> Result<()> {
    let names = zbus::blocking::fdo::DBusProxy::new(&bus)?;
    let mut changes = names.receive_name_owner_changed_with_args(&[(0, KWIN)])?;
    let service = bus.unique_name().context("no name on the bus")?.to_string();
    bus.object_server().at(PATH, Object)?;
    let script = SCRIPT
        .replace("SERVICE", &service)
        .replace("PATH", PATH)
        .replace("INTERFACE", INTERFACE);
    // Subscribe before the first lookup. Recheck the current owner after
    // each change, including when several changes arrived during a reload.
    let name: zbus::names::BusName<'static> = KWIN.try_into()?;
    std::thread::Builder::new()
        .name("KWin owner".into())
        .spawn(move || {
            loop {
                let owner = names
                    .get_name_owner(name.clone())
                    .ok()
                    .map(|n| n.to_string());
                let changed = TOLD
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .replace(owner.clone());
                if changed && let Some(owner) = owner {
                    // KWin may own its name before it exports /Scripting.
                    for delay in [0, 100, 250, 500] {
                        std::thread::sleep(std::time::Duration::from_millis(delay));
                        match load(&bus, &owner, &script) {
                            Ok(()) => break,
                            Err(error) if delay == 500 => {
                                tracing::warn!(%error, "KWin does not report its windows")
                            }
                            Err(_) => {}
                        }
                    }
                }
                if changes.next().is_none() {
                    TOLD.lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .replace(None);
                    break;
                }
            }
        })?;
    Ok(())
}
/// Starts the reports once, on a KDE desktop.
pub(crate) fn watch() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        if (rubylight_linux_desktop::is_wayland()
            || std::env::var("XDG_SESSION_TYPE").is_ok_and(|s| s.eq_ignore_ascii_case("wayland")))
            && rubylight_linux_desktop::desktop_names()
                .iter()
                .any(|name| name == "kde")
            && let Err(error) = start()
        {
            tracing::warn!(error = %format!("{error:#}"), "KWin does not report its windows");
        }
    });
}
/// Gives a process' window the focus.
pub fn activate(pid: u32) -> Result<()> {
    let bus = dbus::session()?;
    run(
        &bus,
        KWIN,
        "rubylight-activate",
        &ACTIVATE.replace("PID", &pid.to_string()),
    )
}

#[cfg(test)]
mod tests;
