//! The process and display identities of a Work desktop. Each stands for something checked in a
//! running desktop, so with none on macOS no value of these types can exist.
use super::{Never, unsupported};
use anyhow::Result;
use butterpollo_session::workstation::{
    presentation::feed::{
        input::{Endpoint, Event},
        video::Topology,
    },
    provider::ProviderError,
    supervisor::{InputStop, approved::Image},
};
use std::{path::Path, time::Instant};

/// A program Work may start, held so that nothing can take its place.
#[derive(Clone)]
pub struct ApprovedExecutable(pub(super) Never);
impl ApprovedExecutable {
    pub fn terminal_available() -> bool {
        false
    }
    pub fn pin(_path: &Path) -> Result<Self> {
        Err(unsupported())
    }
    pub fn same_file(&self, _other: &Self) -> bool {
        match self.0 {}
    }
    pub fn verify_instance(&self, _process: &BoundProcess) -> Result<()> {
        match self.0 {}
    }
}
impl Image<[u8; 32]> for ApprovedExecutable {
    fn describe(&self) -> Result<(&Path, [u8; 32])> {
        match self.0 {}
    }
    fn reopen(path: &Path, _: Instant) -> Result<Self> {
        Self::pin(path)
    }
    fn same_file(a: &[u8; 32], b: &[u8; 32]) -> bool {
        a == b
    }
}

/// A program of the desktop.
#[derive(Clone)]
pub struct BoundProcess(Never);
impl BoundProcess {
    pub fn creation_stamp(&self) -> u64 {
        match self.0 {}
    }
    pub fn pid(&self) -> u32 {
        match self.0 {}
    }
    pub fn exited(&self) -> Result<bool> {
        match self.0 {}
    }
}

/// A program of the desktop whose sound the host may hear.
#[derive(Clone, PartialEq)]
pub struct PlaybackSource(Never);
impl PlaybackSource {
    pub fn approved(_app: u64, process: &BoundProcess, _program: &ApprovedExecutable) -> Self {
        match process.0 {}
    }
}

/// A program that waits for its last check.
pub struct PreparedApplication(Never);
impl PreparedApplication {
    pub fn process(&self) -> &BoundProcess {
        match self.0 {}
    }
    pub fn start(self, _until: Instant) -> Result<BoundProcess> {
        match self.0 {}
    }
    pub fn start_terminal(self, _until: Instant) -> Result<BoundProcess> {
        match self.0 {}
    }
}

/// The desktop itself.
#[derive(Clone)]
pub struct WorkerIdentity(Never);
impl WorkerIdentity {
    pub fn recheck(&self) -> Result<()> {
        match self.0 {}
    }
    pub fn bind_process(&self, _pid: u32) -> Result<BoundProcess> {
        match self.0 {}
    }
    pub fn recheck_process(&self, _process: &BoundProcess) -> Result<()> {
        match self.0 {}
    }
    pub fn prepare_application(&self, _image: &ApprovedExecutable) -> Result<PreparedApplication> {
        match self.0 {}
    }
    pub fn prepare_terminal(&self) -> Result<(ApprovedExecutable, PreparedApplication)> {
        match self.0 {}
    }
    pub fn application_windows(&self, _process: &BoundProcess) -> Result<ApplicationWindows> {
        match self.0 {}
    }
    pub fn application_window(&self, _process: &BoundProcess) -> Result<BoundWindow> {
        match self.0 {}
    }
    pub fn bind_window(&self, _process: &BoundProcess, _handle: usize) -> Result<BoundWindow> {
        match self.0 {}
    }
    pub fn desktop_foreground(&self) -> Result<BoundWindow> {
        match self.0 {}
    }
    pub fn terminal_window(
        &self,
        _host: &BoundProcess,
        _shell: &BoundProcess,
    ) -> Result<BoundWindow> {
        match self.0 {}
    }
    pub fn pin_desktop_input(&self) -> Result<FocusPin> {
        match self.0 {}
    }
    pub fn desktop_input(&self) -> Result<WindowInput> {
        match self.0 {}
    }
    pub fn refusal(_error: &anyhow::Error) -> Option<&'static str> {
        None
    }
}

#[derive(Default)]
pub struct ApplicationWindows {
    pub main: Vec<BoundWindow>,
    pub dialogs: Vec<BoundWindow>,
    pub unproven: Vec<usize>,
}

/// A window of one of its programs.
pub struct BoundWindow(Never);
impl BoundWindow {
    pub fn worker(&self) -> &WorkerIdentity {
        match self.0 {}
    }
    pub fn recheck_application(&self, _worker: &WorkerIdentity) -> Result<()> {
        match self.0 {}
    }
    pub fn recheck_worker(&self, _worker: &WorkerIdentity) -> Result<()> {
        match self.0 {}
    }
    pub fn recheck(&self) -> Result<()> {
        match self.0 {}
    }
    pub fn follow_dialogs(&self, _known: impl FnOnce(Option<usize>) -> Option<usize>) {
        match self.0 {}
    }
    pub fn instance(&self) -> [u64; 3] {
        match self.0 {}
    }
    pub fn handle(&self) -> usize {
        match self.0 {}
    }
    pub fn pid(&self) -> u32 {
        match self.0 {}
    }
    pub fn audio_process(&self) -> Result<crate::process::AudioProcess> {
        match self.0 {}
    }
    pub fn client_origin(&self) -> (i32, i32) {
        match self.0 {}
    }
    pub fn dpi(&self) -> u32 {
        match self.0 {}
    }
    pub fn size(&self) -> (u32, u32) {
        match self.0 {}
    }
    pub fn request_close(&self) -> Result<()> {
        match self.0 {}
    }
    pub fn check_keyboard_target(&self) -> Result<()> {
        match self.0 {}
    }
    pub fn pin_keyboard_target(&self) -> Result<FocusPin> {
        match self.0 {}
    }
    pub fn pin_pointer_target(&self, _x: u32, _y: u32) -> Result<FocusPin> {
        match self.0 {}
    }
    pub fn pin_desktop_pointer(&self, _origin: (i32, i32), _x: u32, _y: u32) -> Result<FocusPin> {
        match self.0 {}
    }
    pub fn activate_for_control(&self) -> Result<()> {
        match self.0 {}
    }
    pub fn private_input(&self) -> Result<WindowInput> {
        match self.0 {}
    }
}

pub struct FocusPin(Never);
impl FocusPin {
    pub fn recheck(&self) -> Result<()> {
        match self.0 {}
    }
    pub fn recheck_pointer(&self, _x: u32, _y: u32) -> Result<()> {
        match self.0 {}
    }
}

pub struct WindowInput(Never);
impl WindowInput {
    pub fn for_monitor(self, _origin: (i32, i32)) -> Self {
        match self.0 {}
    }
    pub fn current(&self) -> bool {
        match self.0 {}
    }
    pub fn wheel(&mut self, _x: u32, _y: u32, _delta: i16, _horizontal: bool) -> Result<()> {
        match self.0 {}
    }
    pub fn send(&mut self, _event: Event) -> Result<()> {
        match self.0 {}
    }
    pub fn release(&mut self) -> Result<()> {
        match self.0 {}
    }
}

impl Endpoint for WindowInput {
    fn recheck_input(&mut self) -> Result<bool, ProviderError> {
        match self.0 {}
    }
    fn deliver(&mut self, _event: Event) -> Result<bool, ProviderError> {
        match self.0 {}
    }
}

/// Why input stopped, where the error says.
pub fn stop_of(error: &anyhow::Error) -> Option<InputStop> {
    error.downcast_ref().copied()
}

pub enum ResizeDesktopObservation {
    Pinned(Box<ChildDisplayPin>),
    TransientGeometryChange,
}
#[derive(PartialEq)]
pub struct ChildDisplayPin(Never);
impl ChildDisplayPin {
    pub fn desktop(worker: &WorkerIdentity) -> Result<Self> {
        match worker.0 {}
    }
    pub fn supports(_next: &Topology) -> bool {
        false
    }
    pub fn resize(
        &mut self,
        _worker: &WorkerIdentity,
        _previous: &[u8],
        _desired: &[u8],
        _preflight: bool,
        _before_apply: impl FnOnce() -> Result<bool>,
    ) -> Result<bool> {
        match self.0 {}
    }
    pub fn observe_desktop_for_resize(
        worker: &WorkerIdentity,
        _expected_slot: u64,
    ) -> Result<ResizeDesktopObservation> {
        match worker.0 {}
    }
    pub fn acquire(target: &BoundWindow) -> Result<Self> {
        match target.0 {}
    }
    pub fn check_desktop(&self, _worker: &WorkerIdentity) -> Result<()> {
        match self.0 {}
    }
    pub fn recheck(&self, _target: &BoundWindow) -> Result<()> {
        match self.0 {}
    }
    pub fn topology(&self) -> &Topology {
        match self.0 {}
    }
    pub fn monitor(&self, _worker: &WorkerIdentity) -> Result<(&str, usize, u32)> {
        match self.0 {}
    }
}
