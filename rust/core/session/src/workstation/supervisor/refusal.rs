//! What a helper may say about a refusal: a fixed reason, the fixed step that
//! failed and one Windows status number. Never text, paths or identities.

use super::ProviderError;
use serde::{Deserialize, Serialize};
use std::fmt;

/// Name every value once. The code is the wire name, the log name and the
/// only text accepted back from a helper.
macro_rules! codes {
    ($(#[$meta:meta])* $name:ident { $($(#[$note:meta])* $value:ident = $code:literal,)+ }) => {
        $(#[$meta])*
        #[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
        pub enum $name {
            $($(#[$note])* #[serde(rename = $code)] $value,)+
        }

        impl $name {
            pub const ALL: &[Self] = &[$(Self::$value),+];

            pub const fn code(self) -> &'static str {
                match self {
                    $(Self::$value => $code,)+
                }
            }

            pub fn from_code(code: &str) -> Option<Self> {
                Self::ALL.iter().copied().find(|value| value.code() == code)
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(self.code())
            }
        }
    };
}

codes! {
    RefusalReason {
        OwnerConsole = "owner_console",
        OwnerControl = "owner_control",
        OwnerSignIn = "owner_sign_in",
        OwnerIdentity = "owner_identity",
        OwnerRedirection = "owner_redirection",
        OwnerPlayback = "owner_playback",
        OwnerMicrophone = "owner_microphone",
        OwnerSecurityKey = "owner_security_key",
        ChildDesktop = "child_desktop",
        ClipboardHistory = "clipboard_history",
        ClipboardRoaming = "clipboard_roaming",
        ClipboardPrivacy = "clipboard_privacy",
        ChildAudio = "child_audio",
        ChildMicrophone = "child_microphone",
        WorkerCheck = "worker_check",
        /// One approved program. The worker itself is fine.
        Application = "application",
    }
}

codes! {
    /// The step within a reason. Only the host log shows it.
    RefusalStep {
        AlreadyOpen = "already_open",
        LimitedUser = "limited_user",
        InputDesktop = "input_desktop",
        ConsoleSignIn = "console_sign_in",
        ChildSessionsOff = "child_sessions_off",
        /// A child session is open already, or somebody else is signed in.
        ChildSlot = "child_slot",
        RemoteDesktopOff = "remote_desktop_off",
        RemoteDesktopPort = "remote_desktop_port",
        RemoteDesktopNla = "remote_desktop_nla",
        RemoteDesktopService = "remote_desktop_service",
        RemoteDesktopListener = "remote_desktop_listener",
        ConsoleChanged = "console_changed",
        ControlCreate = "control_create",
        ControlSettings = "control_settings",
        ControlWindow = "control_window",
        /// The number can be the count of recording functions found.
        MicrophoneHook = "microphone_hook",
        CompanionLoad = "companion_load",
        CompanionRegister = "companion_register",
        CompanionChannel = "companion_channel",
        Connect = "connect",
        /// The number is the reason in the control's disconnect event.
        Disconnected = "disconnected",
        /// The event never came. The number is the control's extended
        /// disconnect reason, which counts differently.
        ExtendedDisconnect = "extended_disconnect",
        /// The number is the control's last connection state.
        ConnectTimeout = "connect_timeout",
        ConnectionLost = "connection_lost",
        ChildMissing = "child_missing",
        ChildLogon = "child_logon",
        PlaybackInventory = "playback_inventory",
        PlaybackMissing = "playback_missing",
        PlaybackDefault = "playback_default",
        PlaybackShared = "playback_shared",
        PlaybackChanged = "playback_changed",
        PlaybackWatch = "playback_watch",
        OpenTimeout = "open_timeout",
        /// The desktop thread ended without an answer.
        DesktopThread = "desktop_thread",
    }
}

impl RefusalReason {
    pub fn from_error(error: &ProviderError) -> Option<Self> {
        Refusal::from_error(error).map(|refusal| refusal.reason)
    }

    pub fn into_error(self) -> ProviderError {
        Refusal::from(self).into_error()
    }

    pub fn at(self, step: RefusalStep) -> Refusal {
        Refusal {
            step: Some(step),
            ..self.into()
        }
    }
}

/// One refusal as it crosses the helper pipe.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Refusal {
    pub reason: RefusalReason,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step: Option<RefusalStep>,
    /// An HRESULT, a Win32 error or the number named at the step.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<i32>,
}

impl From<RefusalReason> for Refusal {
    fn from(reason: RefusalReason) -> Self {
        Self {
            reason,
            step: None,
            status: None,
        }
    }
}

/// `reason`, `reason/step`, `reason//status` or `reason/step/status`.
impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.reason)?;
        if self.step.is_some() || self.status.is_some() {
            write!(f, "/{}", self.step.map_or("", RefusalStep::code))?;
        }
        if let Some(status) = self.status {
            write!(f, "/{status}")?;
        }
        Ok(())
    }
}

impl Refusal {
    /// Accept nothing but the exact text this type writes.
    pub fn from_error(error: &ProviderError) -> Option<Self> {
        let ProviderError::Failed(text) = error else {
            return None;
        };
        let mut parts = text.split('/');
        let refusal = Self {
            reason: RefusalReason::from_code(parts.next()?)?,
            step: parts.next().and_then(RefusalStep::from_code),
            status: parts.next().and_then(|status| status.parse().ok()),
        };
        (refusal.to_string() == *text).then_some(refusal)
    }

    pub fn into_error(self) -> ProviderError {
        ProviderError::failed(self.to_string())
    }
}
