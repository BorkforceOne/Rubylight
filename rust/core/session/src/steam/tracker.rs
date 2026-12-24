//! Which process tree is the game Steam launched.
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// A process as the Steam tracker sees it.
#[derive(Clone, Debug)]
pub struct Process {
    pub pid: u32,
    pub parent: u32,
    /// Creation time, which tells a reused process ID apart.
    pub started: u64,
    pub name: String,
}
/// What the tracker knows about a game started through Steam.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tracked {
    /// No game process yet.
    Waiting,
    Running,
    /// Its processes have all exited.
    Exited,
    /// None appeared in time; the stream stays until the user ends it.
    Unknown,
}
/// Finds the processes of a game Steam starts: new processes whose program
/// lies in the game's install folder, and their children.
pub struct Tracker {
    baseline: HashMap<u32, u64>,
    install_dir: String,
    deadline: std::time::Instant,
    /// pid → creation time.
    pub tracked: BTreeMap<u32, u64>,
    checked: BTreeSet<(u32, u64)>,
    seen: bool,
    /// Since when no tracked process is left, and how long that may last:
    /// a game that restarts itself through Steam has none for a moment.
    empty_since: Option<std::time::Instant>,
    pub(super) grace: std::time::Duration,
}
/// Children a game starts that are not the game: a browser it opens, a store
/// client. Following them kept the app running after the game, and quitting
/// the app closed them.
const NOT_THE_GAME: &[&str] = &[
    "chrome.exe",
    "msedge.exe",
    "firefox.exe",
    "opera.exe",
    "brave.exe",
    "iexplore.exe",
    "upc.exe",
    "ubisoftconnect.exe",
    "epicgameslauncher.exe",
    "eadesktop.exe",
    "battle.net.exe",
    "battle.net launcher.exe",
    "agent.exe",
    "ealauncher.exe",
    "eabackgroundservice.exe",
    "galaxyclientservice.exe",
    "galaxycommunication.exe",
    "upcwebcore.exe",
    "epicwebhelper.exe",
    "origin.exe",
    "galaxyclient.exe",
    "werfault.exe",
];
const STEAM_PROCESSES: &[&str] = &[
    "steam.exe",
    "steamwebhelper.exe",
    "steamservice.exe",
    "steamerrorreporter.exe",
    "steamerrorreporter64.exe",
    "gameoverlayui.exe",
    "gameoverlayui64.exe",
];

/// A persistent launcher or a browser opened by the game outlives that game.
fn ignored(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    #[cfg(target_os = "linux")]
    if matches!(
        name.as_str(),
        "steam"
            | "steam.sh"
            | "steamwebhelper"
            | "steam-runtime-launcher-service"
            | "steam-launch-wrapper"
            | "pressure-vessel-wrap"
            | "pressure-vessel-adverb"
            | "pv-adverb"
            | "srt-bwrap"
            | "srt-logger"
            | "bwrap"
            | "flatpak"
            | "xdg-dbus-proxy"
            | "reaper"
            | "fossilize_replay"
            | "gameoverlayui"
            | "heroic"
            | "lutris"
            | "lutris-wrapper"
            | "bottles"
            | "firefox"
            | "firefox-bin"
            | "firefox-esr"
            | "chrome"
            | "chromium"
            | "brave"
            | "msedge"
            | "xdg-open"
            | "gamescope"
            | "gamescope-wl"
            | "gamescopereaper"
            | "xwayland"
            | "wineserver"
            | "wineboot.exe"
            | "services.exe"
            | "winedevice.exe"
            | "plugplay.exe"
            | "svchost.exe"
            | "rpcss.exe"
            | "explorer.exe"
            | "conhost.exe"
            | "start.exe"
    ) {
        return true;
    }
    STEAM_PROCESSES.contains(&name.as_str()) || NOT_THE_GAME.contains(&name.as_str())
}
/// Folders of a game with the installers Steam runs before the game's first start. Taken for the
/// game, their end ended the stream before the game was there.
const INSTALLERS: &[&str] = &[
    "_commonredist",
    "_redist",
    "commonredist",
    "redist",
    "redistributables",
    "redists",
];
impl Tracker {
    /// `before` is the process list taken just before the launch.
    pub fn new(before: &[Process], install_dir: &str, wait: std::time::Duration) -> Self {
        Self {
            baseline: before.iter().map(|p| (p.pid, p.started)).collect(),
            install_dir: normalized(install_dir),
            deadline: std::time::Instant::now() + wait,
            tracked: BTreeMap::new(),
            checked: BTreeSet::new(),
            seen: false,
            empty_since: None,
            grace: std::time::Duration::from_secs(10),
        }
    }
    /// How long the game may have no process before it counts as exited.
    pub fn with_exit_grace(mut self, grace: std::time::Duration) -> Self {
        self.grace = grace;
        self
    }
    /// Record a direct game or emulator process started by the host (for example a ROM or local
    /// game folder launch) before the first process poll, ignoring store clients and launchers.
    /// Does not set `seen` yet so a fast-exiting bootstrapper still gets the full discovery
    /// deadline before being treated as exited.
    pub fn seed(&mut self, pid: u32, started: u64, program: &str) {
        let name = program.rsplit(['/', '\\']).next().unwrap_or(program);
        if pid == 0 || started == 0 || ignored(name) {
            return;
        }
        self.tracked.insert(pid, started);
    }
    /// The processes in `now` whose program path the next [`Self::update`]
    /// may ask for: new ones that are not Steam's and not looked at yet. A
    /// caller reads their paths before it takes whatever guards the tracker.
    pub fn unchecked(&self, now: &[Process]) -> Vec<u32> {
        now.iter()
            .filter(|process| {
                if process.pid == 0 || process.started == 0 {
                    return false;
                }
                self.tracked.get(&process.pid) != Some(&process.started)
                    && self.baseline.get(&process.pid) != Some(&process.started)
                    && !self.checked.contains(&(process.pid, process.started))
                    && !ignored(&process.name)
            })
            .map(|process| process.pid)
            .collect()
    }
    /// Update from the current process list; `image` gives a process's full
    /// program path (asked once per new process).
    pub fn update(
        &mut self,
        now: &[Process],
        mut image: impl FnMut(u32) -> Option<String>,
    ) -> Tracked {
        let alive: HashMap<u32, u64> = now
            .iter()
            .filter(|p| p.pid != 0 && p.started != 0)
            .map(|p| (p.pid, p.started))
            .collect();
        self.tracked
            .retain(|pid, started| alive.get(pid) == Some(started));
        loop {
            let mut added = false;
            for process in now {
                if process.pid == 0 || process.started == 0 {
                    continue;
                }
                let key = (process.pid, process.started);
                if self.tracked.contains_key(&process.pid)
                    || self.baseline.get(&process.pid) == Some(&process.started)
                    || ignored(&process.name)
                {
                    continue;
                }
                let child = self
                    .tracked
                    .get(&process.parent)
                    .is_some_and(|&parent_started| process.started >= parent_started);
                let inside = !child && !self.checked.contains(&key) && {
                    self.checked.insert(key);
                    image(process.pid).is_some_and(|path| {
                        let path = normalized(&path);
                        let separator = if self.install_dir.starts_with('/') {
                            '/'
                        } else {
                            '\\'
                        };
                        !self.install_dir.is_empty()
                            && path
                                .strip_prefix(&self.install_dir)
                                .and_then(|tail| tail.strip_prefix(separator))
                                .is_some_and(|tail| {
                                    !tail.is_empty()
                                        && !tail.split(separator).any(|folder| {
                                            folder == ".."
                                                || INSTALLERS
                                                    .iter()
                                                    .any(|skip| folder.eq_ignore_ascii_case(skip))
                                        })
                                })
                    })
                };
                if child || inside {
                    self.tracked.insert(process.pid, process.started);
                    added = true;
                }
            }
            if !added {
                break;
            }
        }
        if !self.tracked.is_empty() {
            self.seen = true;
            self.empty_since = None;
            Tracked::Running
        } else if self.seen {
            let since = *self.empty_since.get_or_insert_with(std::time::Instant::now);
            if since.elapsed() >= self.grace {
                Tracked::Exited
            } else {
                Tracked::Running
            }
        } else if std::time::Instant::now() >= self.deadline {
            Tracked::Unknown
        } else {
            Tracked::Waiting
        }
    }
}
fn normalized(path: &str) -> String {
    // Two games can be installed in distinct Linux folders differing only in case.
    // Keep Windows paths (including UNC) on their own case-insensitive rules.
    #[cfg(target_os = "linux")]
    if crate::network_path::posix_absolute(path) {
        return path.trim_end_matches('/').to_owned();
    }
    path.replace('/', "\\")
        .trim_end_matches('\\')
        .to_ascii_lowercase()
}
