//! Workstation Mode's surface. The mode runs a second Windows session of one account over the
//! system's own remote desktop, which Linux has no counterpart for. Everything here says so: no
//! session is made, so the types that stand for one ([`Never`]) have no values.
use anyhow::{Result, anyhow};
use serde::Serialize;

pub mod approval;
pub mod controllers;
#[path = "../../../windows/io/src/workstation/readback.rs"]
mod readback;
pub use readback::Readback;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SignedIn {
    pub since: i64,
    pub locked: bool,
}

/// Logind's monotonic start stamp distinguishes successive logins of the same user.
pub fn signed_in_at_the_screen() -> Option<SignedIn> {
    let session = crate::process::login_session().ok()?;
    if !session.get_property::<bool>("Active").ok()? {
        return None;
    }
    Some(SignedIn {
        since: session
            .get_property::<u64>("TimestampMonotonic")
            .ok()?
            .try_into()
            .ok()?,
        locked: session.get_property("LockedHint").unwrap_or(true),
    })
}
pub mod desktop;
pub mod identity;
pub mod rdp {
    //! Windows' own remote desktop service.
    pub fn check() -> anyhow::Result<()> {
        Err(super::unsupported())
    }
}
pub mod supervisor;
pub mod webauthn;
pub mod refusal {
    //! Typed diagnostics from the shared session policy.
    use butterpollo_session::workstation::supervisor::{Refusal, RefusalReason, RefusalStep};

    pub fn classify(error: &anyhow::Error, fallback: RefusalReason) -> Refusal {
        error.downcast_ref().copied().unwrap_or_else(|| Refusal {
            reason: error
                .downcast_ref::<RefusalReason>()
                .copied()
                .unwrap_or(fallback),
            step: error.downcast_ref::<RefusalStep>().copied(),
            status: error
                .downcast_ref::<std::io::Error>()
                .and_then(std::io::Error::raw_os_error),
        })
    }
}

pub(crate) use std::convert::Infallible as Never;

pub(crate) fn unsupported() -> anyhow::Error {
    anyhow!("Workstation Mode needs Windows and is not available on Linux")
}

/// No Windows build: every check of one fails.
pub fn windows_build() -> Option<u32> {
    None
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Edition {
    Home,
    Pro,
    Education,
    Enterprise,
}
pub fn windows_edition() -> Option<Edition> {
    None
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ConnectionStatus {
    Active,
    Connected,
    ConnectQuery,
    Shadow,
    Disconnected,
    Idle,
    Listen,
    Reset,
    Down,
    Init,
    Unknown,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SessionProtocol {
    Console,
    RemoteDesktop,
    Other,
    Unknown,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SessionInfo {
    pub session_id: u32,
    pub connection_status: ConnectionStatus,
    pub connection_status_code: i32,
    pub protocol: SessionProtocol,
    pub protocol_type: Option<u16>,
    pub is_console_session: bool,
    pub belongs_to_console_account: Option<bool>,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Inventory {
    pub console_session_id: Option<u32>,
    pub current_session_id: u32,
    pub child_sessions_enabled: Option<bool>,
    pub child_session_id: Option<u32>,
    pub child_session_id_known: bool,
    pub sessions: Vec<SessionInfo>,
}
pub fn inventory() -> Result<Inventory> {
    Err(unsupported())
}
impl Inventory {
    pub fn check_child_parent(&self) -> Result<()> {
        Err(unsupported())
    }
}
