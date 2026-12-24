//! What the host asks a workstation's worker.
use crate::workstation::unsupported;
use anyhow::Result;
use bulk::{Kind, Payload};
use butterpollo_session::workstation::{IsolationEvidence, provider::ProviderSession};
use serde::{Deserialize, Serialize};
use std::{sync::Arc, time::Instant};

pub mod bulk;

#[derive(Serialize, Deserialize)]
pub enum Operation {
    Observe,
    Inventory,
    Resize {
        previous: Vec<u8>,
        desired: Vec<u8>,
    },
    First,
    Desktop {
        app: u64,
        generation: u64,
    },
    Terminal {
        app: u64,
        generation: u64,
    },
    Restart {
        generation: u64,
    },
    Clipboard,
    ClearClipboard {
        pending: Option<u32>,
    },
    Read(u32, Kind),
    Write(u32, Payload),
    Playback {
        route: u64,
        limit: u8,
    },
    StopPlayback(u64),
    Close {
        app: u64,
        pid: u32,
        created: u64,
        wait: bool,
    },
    Browser {
        visit: u64,
        app: u64,
        event: [u8; 16],
        wheel: Option<(i16, bool)>,
    },
    ReleaseBrowser(u64),
    Release {
        input: bool,
        media: bool,
    },
    GameProbe {
        generation: u64,
    },
    GameVideo {
        app: u32,
        video: Box<butterpollo_media_policy::workstation::app_video::AppVideo>,
    },
    GamePad,
}
#[derive(Serialize, Deserialize)]
pub struct Process {
    pub app: u64,
    pub pid: u32,
    pub created: u64,
    pub size: Option<(u32, u32)>,
    pub additional: Vec<u64>,
}
/// One 5 ms stereo block from a pinned child process mix. The age is
/// measured relative to the start of the worker call, never a wall clock.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PlaybackPacket {
    pub age_us: u32,
    pub samples: Vec<i16>,
}
impl Drop for PlaybackPacket {
    fn drop(&mut self) {
        zeroize::Zeroize::zeroize(&mut self.samples);
    }
}
#[derive(Serialize, Deserialize)]
pub enum Answer {
    Sample {
        leases: [u64; 5],
        n: u64,
    },
    Inventory {
        displays: Vec<u8>,
        processes: Vec<Process>,
    },
    Frame(u64),
    Revision(u32, Option<Kind>),
    Data(Payload),
    Audio(Vec<PlaybackPacket>),
    Pad(Option<butterpollo_session::workstation::game::pad::State>),
    Done,
    Denied,
    NoPicture(LastWords),
    Authorize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum HelperStep {
    Worker,
    FirstProgram,
    FirstWindow,
    FirstCapture,
    FirstPicture,
    FirstEncoder,
}
impl std::fmt::Display for HelperStep {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{self:?}")
    }
}
pub fn during<T>(step: HelperStep, result: Result<T>) -> Result<T> {
    result.map_err(|error| {
        if error.is::<HelperStep>() {
            error
        } else {
            error.context(step)
        }
    })
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LastWords {
    pub step: HelperStep,
    pub status: Option<i32>,
}

pub fn fenced() -> bool {
    false
}

/// A link no worker is ever at the end of.
#[derive(Clone, Default)]
pub struct WorkerLink(Arc<std::sync::Mutex<Vec<u64>>>);
impl WorkerLink {
    pub fn for_game(self, _app: u32) -> Self {
        self
    }
    pub fn left_out(&self) -> Vec<u64> {
        self.0.lock().unwrap().clone()
    }
    pub fn leave_out(&self, ids: &[u64]) {
        *self.0.lock().unwrap() = ids.to_owned();
    }
    pub fn with_video(
        self,
        _video: butterpollo_media_policy::workstation::app_video::AppVideo,
    ) -> Self {
        self
    }
    pub fn security_keys(
        &self,
        _session: &ProviderSession,
    ) -> Option<Arc<crate::workstation::webauthn::Bridge>> {
        None
    }
    pub fn console_user(
        &self,
        _session: &ProviderSession,
    ) -> Option<crate::user_folder::ExpectedUser> {
        None
    }
    pub fn interrupt_keys(&self) {}
    pub fn confirm_exit(&self, _session: &ProviderSession) -> Result<bool> {
        Err(unsupported())
    }
    pub fn interrupt(&self) {}
    pub fn call_playback(
        &self,
        _session: &ProviderSession,
        _op: Operation,
        _allowed: &dyn Fn() -> bool,
    ) -> Result<Answer> {
        Err(unsupported())
    }
    pub fn call_microphone(
        &self,
        _session: &ProviderSession,
        _samples: &[i16],
        _started: Instant,
        _allowed: &dyn Fn() -> bool,
    ) -> Result<bool> {
        Err(unsupported())
    }
    pub fn call(
        &self,
        _session: &ProviderSession,
        _op: Operation,
        _allowed: &dyn Fn() -> bool,
    ) -> Result<Answer> {
        Err(unsupported())
    }
    pub fn observe(&self, _session: &ProviderSession) -> Result<IsolationEvidence> {
        Err(unsupported())
    }
    pub fn call_ref(
        &self,
        _session: &ProviderSession,
        _op: &Operation,
        _allowed: &dyn Fn() -> bool,
    ) -> Result<Answer> {
        Err(unsupported())
    }
}
