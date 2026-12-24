//! Services owned by the limited worker. The private bus has no activation
//! directories, and the graph has neither hardware factories nor a fallback sink.
use crate::{ipc, process, pw};
use anyhow::{Context, Result, ensure};
use rustix::{
    event::{PollFd, PollFlags, poll},
    fs::inotify::{self, CreateFlags, WatchFlags},
    process::geteuid,
};
use std::{
    fs,
    os::{
        fd::OwnedFd,
        unix::{fs::MetadataExt, net::UnixStream},
    },
    path::Path,
    process::{Child, Command, Stdio},
    sync::Arc,
    time::{Duration, Instant},
};

const RUN: &str = "/run/work";
// Directory moves can switch a service without moving the socket itself.
const WATCH: WatchFlags = WatchFlags::MOVE_SELF.union(WatchFlags::DELETE_SELF);
const BUS: &str = "unix:path=/run/work/bus";
const PULSE: &str = "unix:/run/work/pulse/native";

pub(super) struct Server {
    children: Vec<(&'static str, Child, OwnedFd)>,
    sockets: OwnedFd,
    config: tempfile::TempDir,
}

impl Server {
    pub fn open() -> Result<Self> {
        let runtime = fs::symlink_metadata(RUN)?;
        let uid = geteuid().as_raw();
        ensure!(
            uid != 0
                && runtime.is_dir()
                && runtime.uid() == uid
                && runtime.mode() & 0o077 == 0
                && std::env::var("XDG_RUNTIME_DIR").as_deref() == Ok(RUN)
                && std::env::var("PIPEWIRE_REMOTE").as_deref() == Ok("pipewire-0")
                && std::env::var("PULSE_SERVER").as_deref() == Ok(PULSE)
                && std::env::var("DBUS_SESSION_BUS_ADDRESS").as_deref() == Ok(BUS),
            "Work requires its private runtime"
        );
        for name in ["bus", "pipewire-0", "pulse/native"] {
            ensure!(
                !Path::new(RUN).join(name).try_exists()?,
                "Work runtime is already in use"
            );
        }
        let mut server = Self {
            children: Vec::new(),
            sockets: inotify::init(CreateFlags::NONBLOCK | CreateFlags::CLOEXEC)?,
            config: tempfile::tempdir_in(RUN)?,
        };
        inotify::add_watch(&server.sockets, RUN, WATCH)?;
        let file = server.config.path().join("bus.conf");
        fs::write(
            &file,
            r#"<busconfig>
  <type>session</type><listen>unix:path=/run/work/bus</listen><auth>EXTERNAL</auth>
  <policy context="default"><allow send_destination="*"/><allow receive_sender="*"/><allow own="*"/></policy>
</busconfig>"#,
        )?;
        let bus = server.start(
            "dbus-daemon",
            &[
                "--nofork",
                "--nopidfile",
                "--nosyslog",
                &format!("--config-file={}", file.display()),
            ],
        )?;
        server.socket("/run/work/bus", bus)?;
        Ok(server)
    }

    pub fn audio(&mut self) -> Result<(Arc<pw::Connection>, u32)> {
        let path = self.config.path();
        let core = path.join("server.conf");
        let pulse = path.join("pulse.conf");
        fs::write(&core, CORE)?;
        fs::write(&pulse, PULSE_CONFIG)?;
        // 0.5 selects components by profile. Ubuntu 24.04's 0.4 must load
        // the Lua settings *before* its 90-enable-all.lua starts monitors.
        for (file, contents) in [
            ("wireplumber.conf.d/90-private.conf", POLICY),
            (
                "main.lua.d/80-private.lua",
                "alsa_monitor.enabled = false\nlibcamera_monitor.enabled = false\nv4l2_monitor.enabled = false\ndefault_access.properties['enable-flatpak-portal'] = false\n",
            ),
            (
                "bluetooth.lua.d/80-private.lua",
                "bluez_monitor.enabled = false\nif bluez_midi_monitor then bluez_midi_monitor.enabled = false end\n",
            ),
        ] {
            let file = path.join("wireplumber").join(file);
            fs::create_dir_all(file.parent().unwrap())?;
            fs::write(file, contents)?;
        }
        let daemon = self.start("pipewire", &["-c", core.to_str().unwrap()])?;
        let graph = pw::Connection::isolated(self.socket("/run/work/pipewire-0", daemon)?)?;
        self.start("wireplumber", &[])?;
        let pid = self.start("pipewire-pulse", &["-c", pulse.to_str().unwrap()])?;
        self.socket("/run/work/pulse/native", pid)?;
        inotify::add_watch(&self.sockets, "/run/work/pulse", WATCH)?;
        Ok((graph, pid))
    }

    fn start(&mut self, program: &'static str, args: &[&str]) -> Result<u32> {
        let mut child = Command::new(Path::new("/usr/bin").join(program))
            .args(args)
            .env_clear()
            .env("PATH", "/usr/bin")
            .env("HOME", self.config.path())
            .env("XDG_CONFIG_HOME", self.config.path())
            .env("XDG_STATE_HOME", self.config.path())
            .env("XDG_RUNTIME_DIR", RUN)
            .env("PIPEWIRE_RUNTIME_DIR", RUN)
            .env("PIPEWIRE_REMOTE", "pipewire-0")
            .env("DBUS_SESSION_BUS_ADDRESS", BUS)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .with_context(|| format!("starting the private {program} service"))?;
        let pid = child.id();
        let pin = process::pidfd(pid).inspect_err(|_| {
            let _ = child.kill();
            let _ = child.wait();
        })?;
        self.children.push((program, child, pin));
        Ok(pid)
    }

    fn socket(&self, path: &str, pid: u32) -> Result<OwnedFd> {
        let end = Instant::now() + Duration::from_secs(3);
        loop {
            self.check()?;
            if let Ok(stream) = UnixStream::connect(path) {
                stream.set_nonblocking(true)?;
                let socket: OwnedFd = stream.into();
                let peer = ipc::credentials(&socket)?;
                ensure!(
                    peer.uid == geteuid().as_raw() && peer.pid as u32 == pid,
                    "Work service socket changed"
                );
                inotify::add_watch(&self.sockets, path, WATCH | WatchFlags::ATTRIB)?;
                return Ok(socket);
            }
            ensure!(Instant::now() < end, "Work service did not open {path}");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    pub fn check(&self) -> Result<()> {
        // One nonblocking check for all services. Leaving the socket watch
        // unread keeps even a transient replacement permanently revoked.
        let mut fds = smallvec::SmallVec::<[PollFd<'_>; 5]>::new();
        fds.push(PollFd::new(&self.sockets, PollFlags::IN));
        fds.extend(
            self.children
                .iter()
                .map(|(_, _, pin)| PollFd::new(pin, PollFlags::IN)),
        );
        if poll(&mut fds, Some(&Default::default()))? != 0 {
            if let Some(i) = fds[1..].iter().position(|fd| !fd.revents().is_empty()) {
                anyhow::bail!("the private Work {} service stopped", self.children[i].0);
            }
            anyhow::bail!("a private Work service socket changed");
        }
        Ok(())
    }
}
impl Drop for Server {
    fn drop(&mut self) {
        for (_, child, _) in self.children.iter_mut().rev() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

const CORE: &str = r#"
context.properties = { core.daemon = true core.name = pipewire-0
    clock.power-of-two-quantum = false
    default.clock.rate = 48000 default.clock.allowed-rates = [ 48000 ]
    default.clock.quantum = 240 default.clock.min-quantum = 240 default.clock.max-quantum = 240 }
context.spa-libs = { audio.convert.* = audioconvert/libspa-audioconvert support.* = support/libspa-support }
context.modules = [
    { name = libpipewire-module-protocol-native }
    { name = libpipewire-module-metadata }
    { name = libpipewire-module-spa-node-factory }
    { name = libpipewire-module-client-node }
    { name = libpipewire-module-access }
    { name = libpipewire-module-adapter }
    { name = libpipewire-module-link-factory }
    { name = libpipewire-module-session-manager }
]
context.objects = [
    { factory = spa-node-factory args = { factory.name = support.node.driver
        node.name = Dummy-Driver node.group = pipewire.dummy priority.driver = 200000 } }
]
"#;
const PULSE_CONFIG: &str = r#"
context.spa-libs = { audio.convert.* = audioconvert/libspa-audioconvert support.* = support/libspa-support }
context.modules = [
    { name = libpipewire-module-protocol-native }
    { name = libpipewire-module-client-node }
    { name = libpipewire-module-adapter }
    { name = libpipewire-module-metadata }
    { name = libpipewire-module-protocol-pulse }
]
pulse.properties = { server.address = [ "unix:native" ] pulse.allow-module-loading = false }
"#;
const POLICY: &str = r#"
wireplumber.profiles = { main = {
    hardware.audio = disabled hardware.bluetooth = disabled hardware.video-capture = disabled
    support.logind = disabled support.system-dbus = disabled support.modem-manager = disabled
    support.reserve-device = disabled support.portal-permissionstore = disabled
    script.client.access-portal = disabled hooks.device.profile.find-voice-call = disabled
    hooks.device.profile.state = disabled hooks.device.routes.state = disabled
    hooks.default-nodes.state = disabled hooks.stream.state = disabled
} }
"#;
