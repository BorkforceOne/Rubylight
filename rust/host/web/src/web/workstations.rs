//! Signed-in console setup and Work permissions. Discovery has no path to a
//! Windows settings write, a sign-in prompt, or a workstation attachment.
use super::{error, response};
use axum::{
    body::Bytes,
    http::{Method, StatusCode},
    response::Response,
};
use butterpollo_session::nucleus::mode::{self, Mode};
use butterpollo_session::workstation::access::{AccessChange, AccessError, Update};
use butterpollo_stream::{state::Shared, workstation::runtime::Management};
use butterpollo_win_io::{
    audio_route::workstation::{PinRefusal, RouteChecks},
    workstation::{
        self, ConnectionStatus, SessionProtocol,
        controllers::{self, Exposure},
    },
};
use serde::Serialize;
use serde_json::{Value, json};
use std::sync::atomic::Ordering;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
enum State {
    Pass,
    Blocked,
    Unknown,
    Pending,
}

#[derive(Serialize)]
struct Check {
    id: &'static str,
    state: State,
    title: &'static str,
    detail: String,
}

impl Check {
    fn new(id: &'static str, state: State, title: &'static str, detail: impl Into<String>) -> Self {
        Self {
            id,
            state,
            title,
            detail: detail.into(),
        }
    }
}

/// No WTS IDs, account names, COM error strings, GPU identifiers or endpoint
/// names cross the console boundary. Never infer isolation from discovery.
struct Discovery {
    build: Option<u32>,
    edition: Option<workstation::Edition>,
    console: Option<bool>,
    children: Option<bool>,
    child_busy: Option<bool>,
    listener: Option<bool>,
    routes: RouteChecks,
    controllers: Exposure,
    encoder: Option<&'static str>,
}

impl Discovery {
    fn read(h: &Shared) -> Self {
        let session = workstation::inventory().ok();
        let console = session.as_ref().map(|snapshot| {
            snapshot.console_session_id == Some(snapshot.current_session_id)
                && snapshot.sessions.iter().any(|entry| {
                    entry.is_console_session
                        && entry.session_id == snapshot.current_session_id
                        && entry.connection_status == ConnectionStatus::Active
                        && entry.protocol == SessionProtocol::Console
                        && entry.belongs_to_console_account == Some(true)
                })
        });
        let children = session.as_ref().and_then(|s| s.child_sessions_enabled);
        let child_busy = session
            .as_ref()
            .filter(|s| s.child_session_id_known)
            .map(|s| s.child_session_id.is_some());
        // Avoid inspecting the listener at all when Windows cannot supply a child.
        let listener = (children == Some(true)).then(|| workstation::rdp::check().is_ok());
        let routes = RouteChecks::observe();
        // Take the last completed probe result. Opening the page must never
        // start an encoder, steal capacity from a game, or wait for a probe.
        let encoder = if h.probing_codecs.load(Ordering::Acquire) {
            None
        } else if h
            .encoder_probe_error
            .lock()
            .is_ok_and(|result| result.is_none())
        {
            h.probed_encoder.lock().ok().map(|encoder| *encoder)
        } else {
            Some("")
        };
        Self {
            build: workstation::windows_build(),
            edition: workstation::windows_edition(),
            console,
            children,
            child_busy,
            listener,
            routes,
            controllers: if console == Some(true) {
                controllers::observe()
            } else {
                Exposure::Unknown
            },
            encoder,
        }
    }

    fn checks(&self) -> Vec<Check> {
        use State::*;
        let (os, build) = match self.build {
            Some(n) if n >= 10240 => match self.edition {
                Some(workstation::Edition::Home) => (
                    Blocked,
                    format!(
                        "Windows Home, build {n}. Workstation support on Home has not been verified. Keep using Games on this PC."
                    ),
                ),
                Some(edition) => {
                    let name = if edition == workstation::Edition::Pro {
                        "Pro"
                    } else {
                        "Enterprise"
                    };
                    (
                        Pass,
                        format!(
                            "Windows {name}, build {n}. Sign-in and isolation are checked separately."
                        ),
                    )
                }
                None => (
                    Unknown,
                    format!("Windows build {n}. Compatibility with this edition is unconfirmed."),
                ),
            },
            Some(_) => (
                Blocked,
                "This feature targets Windows 10 and 11.".to_owned(),
            ),
            None => (Unknown, "The Windows build could not be read.".to_owned()),
        };
        let (console, sign_in) = match self.console {
            Some(true) => (Pass, "Rubylight is running in the active physical session."),
            Some(false) => (
                Blocked,
                "Sign in at the PC and open Rubylight in that session.",
            ),
            None => (
                Unknown,
                "Windows could not confirm the active sign-in. Check again at the PC.",
            ),
        };
        let (provider, reason) = match (self.children, self.child_busy, self.listener) {
            (Some(false), _, _) => (
                Blocked,
                "Windows child sessions are disabled. Automatic sign-in requires them to be enabled before you sign in at the PC. Keep your current Windows and firewall settings while support is being verified.",
            ),
            (Some(true), Some(true), _) => (
                Blocked,
                "A child session is already in use. Rubylight will leave it running.",
            ),
            (Some(true), Some(false), Some(true)) => (
                Pass,
                "The child session slot is free and the local Windows listener passed its checks. Windows may ask you to sign in at the PC if you used a smart card or signed in before child sessions were enabled.",
            ),
            (Some(true), Some(false), Some(false)) => (
                Blocked,
                "The local Windows listener could not be verified. Keep Network Level Authentication enabled.",
            ),
            _ => (
                Unknown,
                "Windows did not report whether an independent child session is available.",
            ),
        };
        let default_output = "Windows uses the virtual output as a default sound or communications device. Work needs a dedicated output. Check the Windows sound defaults after other sessions end, then refresh.";
        let (playback, output) = match self.routes.playback {
            Ok(()) => (
                Pending,
                "A separate virtual output is available. Playback and device removal still need testing. This check does not require a microphone.",
            ),
            Err(
                PinRefusal::SharedEndpoint
                | PinRefusal::SharedContainer
                | PinRefusal::DefaultContainer,
            ) => (
                Blocked,
                "The virtual output shares a device with another audio endpoint. Playback needs a dedicated output.",
            ),
            Err(PinRefusal::Notification | PinRefusal::UnstableInventory) => (
                Blocked,
                "Audio devices changed during the check. Refresh after Windows finishes switching devices.",
            ),
            Err(PinRefusal::DefaultOutput) => (Blocked, default_output),
            Err(PinRefusal::RenderCandidate) => (
                Blocked,
                "Work needs one identifiable virtual output separate from the PC’s default speakers.",
            ),
            Err(_) => (
                Unknown,
                "Windows could not confirm a separate virtual output. Playback stays off.",
            ),
        };
        let (audio, route) = match self.routes.duplex {
            Ok(()) => (
                Pending,
                "A separate virtual output and microphone are available. Routing and device removal still need verification.",
            ),
            Err(PinRefusal::SharedContainer | PinRefusal::SharedEndpoint) => (
                Blocked,
                "A virtual audio device shares hardware or an endpoint with another audio route. Work needs two independent devices.",
            ),
            Err(PinRefusal::DefaultContainer) => (
                Blocked,
                "A virtual audio device also serves the local desktop. Work needs devices separate from the PC’s defaults.",
            ),
            Err(PinRefusal::DefaultOutput) => (Blocked, default_output),
            Err(PinRefusal::DefaultMicrophone) => (
                Blocked,
                "Windows uses the virtual microphone as a default recording or communications device. Work needs a dedicated microphone. Check the Windows recording defaults after other sessions end, then refresh.",
            ),
            Err(PinRefusal::RenderCandidate) => (
                Blocked,
                "Work needs one identifiable virtual output separate from the PC’s default speakers.",
            ),
            Err(PinRefusal::CaptureCandidate) => (
                Blocked,
                "Work needs one identifiable virtual microphone separate from the PC’s default microphone.",
            ),
            Err(PinRefusal::Notification | PinRefusal::UnstableInventory) => (
                Blocked,
                "Audio devices changed during the check. Refresh after Windows finishes switching devices.",
            ),
            Err(
                PinRefusal::Com | PinRefusal::Watch | PinRefusal::Inventory | PinRefusal::Unknown,
            ) => (
                Blocked,
                "A dedicated pair of virtual audio devices could not be confirmed. Work will never switch to the PC’s speakers or microphone.",
            ),
        };
        let (controllers, guidance) = match self.controllers {
            Exposure::Unrestricted => (
                Blocked,
                "A game controller on this PC has no Windows session restriction. An isolated background game could respond to local input.",
            ),
            Exposure::OtherSession => (
                Blocked,
                "Windows lists a game controller assigned to a different session. Rubylight cannot confirm who receives its input.",
            ),
            Exposure::UnmappedXinput => (
                Blocked,
                "Windows reports an Xbox-compatible controller. Rubylight cannot verify which session receives its input.",
            ),
            Exposure::Changed => (
                Blocked,
                "The controller list changed during the check. Refresh once the devices have settled.",
            ),
            Exposure::SessionScoped => (
                Pending,
                "Windows restricts the detected controllers to this session. The game still needs a separate controller check in its own session.",
            ),
            Exposure::NoneVisible => (
                Pending,
                "No controller was detected locally. A background game still needs a verified input route in its own session.",
            ),
            Exposure::Unknown => (
                Unknown,
                "Rubylight could not check controller access on the local Windows desktop.",
            ),
        };
        let (gpu, codec) = match self.encoder {
            Some("qsv") => (Pass, "Intel Quick Sync passed the host’s codec probe."),
            Some("amf") => (Pass, "AMD AMF passed the host’s codec probe."),
            Some("nvenc") => (Pass, "NVIDIA NVENC passed the host’s codec probe."),
            Some(_) => (
                Blocked,
                "No supported hardware encoder passed the host probe. Check the GPU driver and encoder settings.",
            ),
            None => (
                Unknown,
                "A finished hardware encoder probe is unavailable. Check again after startup.",
            ),
        };
        vec![
            Check::new("windows", os, "Windows build", build),
            Check::new("console", console, "Local sign-in", sign_in),
            Check::new("provider", provider, "Independent desktop", reason),
            Check::new("encoder", gpu, "Hardware encoding", codec),
            Check::new("playback", playback, "Playback only", output),
            Check::new("audio", audio, "Playback and microphone", route),
            Check::new(
                "controllers",
                controllers,
                "Background game controllers",
                guidance,
            ),
            Check::new(
                "isolation",
                Pending,
                "Display and input isolation",
                "The worker must verify its desktop, keyboard focus, pointer target and devices before a stream can start.",
            ),
            Check::new(
                "clipboard",
                Pending,
                "Clipboard privacy",
                "The worker checks that clipboard history and sync across devices are off in the remote session. The check reads settings only.",
            ),
        ]
    }
}

fn refused(reason: AccessError) -> Response {
    match reason {
        AccessError::Conflict => error(
            StatusCode::CONFLICT,
            "Workstation access changed. Refresh before saving again.",
        ),
        AccessError::Invalid => error(
            StatusCode::BAD_REQUEST,
            "Check the device and its Work permissions.",
        ),
        AccessError::Unavailable => error(
            StatusCode::SERVICE_UNAVAILABLE,
            "Workstation permissions are unavailable. Check the host profile and try again.",
        ),
    }
}

pub(super) async fn handle(h: Shared, method: Method, body: Bytes) -> Response {
    if let Some(runtime) = h.work_runtime.get().cloned() {
        let op = match method {
            Method::GET if body.is_empty() => Management::Status,
            Method::GET => return refused(AccessError::Invalid),
            Method::POST if body.len() > 16 * 1024 => {
                return error(
                    StatusCode::PAYLOAD_TOO_LARGE,
                    "The Work request is too large.",
                );
            }
            Method::POST => match serde_json::from_slice(&body) {
                Ok(Management::Grant { grant, .. }) if grant.security_key && !grant.control => {
                    return refused(AccessError::Invalid);
                }
                Ok(op) => op,
                Err(_) => return refused(AccessError::Invalid),
            },
            _ => return error(StatusCode::METHOD_NOT_ALLOWED, "Use GET or POST."),
        };
        let status = matches!(op, Management::Status);
        let result = tokio::task::spawn_blocking(move || {
            let mut value = runtime.management(&h, op)?;
            if status {
                value["checks"] = json!(Discovery::read(&h).checks());
                let config = h
                    .config
                    .read()
                    .map_err(|_| rubylight_native_api::error::ErrorCode::Internal)?;
                value["background_mode"] = json!(match mode::parse(config.get(mode::KEY, "")) {
                    Ok(Mode::Workstation) => "workstation",
                    Ok(Mode::Nucleus) => "coop_helper",
                    Err(_) => "invalid",
                });
            }
            Ok::<_, rubylight_native_api::error::ErrorCode>(value)
        })
        .await;
        use rubylight_native_api::error::ErrorCode;
        return match result {
            Ok(Ok(value)) => response(StatusCode::OK, value),
            Ok(Err(ErrorCode::RevisionConflict | ErrorCode::NotSessionOwner)) => {
                refused(AccessError::Conflict)
            }
            Ok(Err(ErrorCode::InvalidRequest | ErrorCode::InvalidValue)) => {
                refused(AccessError::Invalid)
            }
            Ok(Err(ErrorCode::PermissionRequired)) => {
                error(StatusCode::FORBIDDEN, "Work access denied.")
            }
            _ => refused(AccessError::Unavailable),
        };
    }
    let update = match method {
        Method::GET if body.is_empty() => None,
        Method::GET => return error(StatusCode::BAD_REQUEST, "The setup check takes no body."),
        Method::POST if body.len() > 16 * 1024 => {
            return error(
                StatusCode::PAYLOAD_TOO_LARGE,
                "The Work permissions request is too large.",
            );
        }
        Method::POST => match serde_json::from_slice::<Update>(&body) {
            Ok(Update::Grant { grant, .. }) if grant.security_key && !grant.control => {
                return refused(AccessError::Invalid);
            }
            Ok(request) => Some(request),
            Err(_) => return error(StatusCode::BAD_REQUEST, "Invalid Work permissions request."),
        },
        _ => return error(StatusCode::METHOD_NOT_ALLOWED, "Use GET or POST."),
    };
    let result = tokio::task::spawn_blocking(move || -> Result<Value, AccessError> {
        let Some(request) = update else {
            let mut checks = Discovery::read(&h).checks();
            if let Some(provider) = checks.iter_mut().find(|c| c.id == "provider") {
                provider.state = State::Blocked;
                provider.detail = format!(
                    "{} {}",
                    butterpollo_stream::workstation::services::readiness(&h.directory),
                    provider.detail
                );
            }
            let background_mode = {
                let config = h.config.read().map_err(|_| AccessError::Unavailable)?;
                match mode::parse(config.get(mode::KEY, "")) {
                    Ok(Mode::Workstation) => "workstation",
                    Ok(Mode::Nucleus) => "coop_helper",
                    Err(_) => "invalid",
                }
            };
            let paired = h.paired.read().map_err(|_| AccessError::Unavailable)?;
            let access = h.work_access.snapshot(&paired.clients)?;
            // The installed provider has not completed verification.
            return Ok(json!({
                "enabled": false, "checks": checks, "access": access,
                "background_mode": background_mode,
            }));
        };
        // Keep the pairing list stable through the compare-and-swap. Never
        // hold the pairing lock during provider teardown.
        let paired = h.paired.read().map_err(|_| AccessError::Unavailable)?;
        let (access, change) = h.work_access.update_with_target(&paired.clients, request)?;
        drop(paired);
        if let Some(live) = h.workspaces.get()
            && !match change {
                AccessChange::Device(device) => live.invalidate(Some(&device)),
                AccessChange::All => live.invalidate(None),
                AccessChange::Profile => true,
            }
        {
            // The grant is already saved. Never replay a mutation or claim
            // that an interrupted cleanup succeeded.
            return Err(AccessError::Unavailable);
        }
        Ok(json!(access))
    })
    .await;
    match result {
        Ok(Ok(value)) => response(StatusCode::OK, value),
        Ok(Err(reason)) => refused(reason),
        Err(_) => refused(AccessError::Unavailable),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unavailable() -> Discovery {
        Discovery {
            build: None,
            edition: None,
            console: None,
            children: None,
            child_busy: None,
            listener: None,
            routes: RouteChecks {
                playback: Err(PinRefusal::Unknown),
                duplex: Err(PinRefusal::Unknown),
            },
            controllers: Exposure::Unknown,
            encoder: None,
        }
    }

    #[test]
    fn windows_build_alone_never_confirms_edition_compatibility() {
        let mut d = unavailable();
        d.build = Some(26100);
        assert_eq!(d.checks()[0].state, State::Unknown);
        d.edition = Some(workstation::Edition::Home);
        assert_eq!(d.checks()[0].state, State::Blocked);
        assert!(d.checks()[0].detail.contains("Windows Home"));
        d.edition = Some(workstation::Edition::Enterprise);
        assert_eq!(d.checks()[0].state, State::Pass);
        d.build = Some(9600);
        assert_eq!(d.checks()[0].state, State::Blocked);
    }

    #[test]
    fn controller_discovery_explains_blockers_without_claiming_private_input() {
        for (exposure, state, detail) in [
            (Exposure::Unknown, State::Unknown, "could not check"),
            (Exposure::Changed, State::Blocked, "changed"),
            (Exposure::Unrestricted, State::Blocked, "local input"),
            (Exposure::OtherSession, State::Blocked, "different session"),
            (Exposure::UnmappedXinput, State::Blocked, "which session"),
            (Exposure::NoneVisible, State::Pending, "No controller"),
            (
                Exposure::SessionScoped,
                State::Pending,
                "separate controller check",
            ),
        ] {
            let mut d = unavailable();
            d.controllers = exposure;
            let row = d
                .checks()
                .into_iter()
                .find(|c| c.id == "controllers")
                .unwrap();
            assert_eq!(row.state, state);
            assert!(row.detail.contains(detail));
        }
    }

    #[test]
    fn shared_or_uncertain_audio_blocks_work_with_specific_guidance() {
        let mut d = unavailable();
        for (refusal, guidance) in [
            (PinRefusal::SharedContainer, "independent devices"),
            (PinRefusal::SharedEndpoint, "independent devices"),
            (PinRefusal::DefaultContainer, "local desktop"),
            (
                PinRefusal::DefaultOutput,
                "default sound or communications device",
            ),
            (
                PinRefusal::DefaultMicrophone,
                "default recording or communications device",
            ),
            (PinRefusal::RenderCandidate, "virtual output"),
            (PinRefusal::CaptureCandidate, "virtual microphone"),
            (PinRefusal::Notification, "Refresh"),
            (PinRefusal::UnstableInventory, "Refresh"),
            (PinRefusal::Unknown, "could not be confirmed"),
        ] {
            d.routes.duplex = Err(refusal);
            let checks = d.checks();
            let audio = checks.iter().find(|c| c.id == "audio").unwrap();
            assert_eq!(audio.state, State::Blocked);
            assert!(audio.detail.contains(guidance));
            assert!(!audio.detail.contains(&format!("{refusal:?}")));
        }
    }

    #[test]
    fn a_default_output_explains_both_blocked_routes_without_changing_the_device() {
        let mut d = unavailable();
        d.routes.playback = Err(PinRefusal::DefaultOutput);
        d.routes.duplex = Err(PinRefusal::DefaultOutput);
        let checks = d.checks();
        for id in ["playback", "audio"] {
            let row = checks.iter().find(|row| row.id == id).unwrap();
            assert_eq!(row.state, State::Blocked);
            assert!(row.detail.contains("Windows uses the virtual output"));
            assert!(row.detail.contains("refresh"));
        }
    }

    #[test]
    fn output_only_is_independent_of_microphone_and_never_approves_routing() {
        let mut d = unavailable();
        d.routes.duplex = Err(PinRefusal::CaptureCandidate);
        for (result, state) in [
            (Ok(()), State::Pending),
            (Err(PinRefusal::SharedContainer), State::Blocked),
            (Err(PinRefusal::Notification), State::Blocked),
            (Err(PinRefusal::Inventory), State::Unknown),
        ] {
            d.routes.playback = result;
            let checks = d.checks();
            let check = |id| checks.iter().find(|row| row.id == id).unwrap();
            assert_eq!(check("playback").state, state);
            assert_eq!(check("audio").state, State::Blocked);
            assert_eq!(check("clipboard").state, State::Pending);
            assert!(check("clipboard").detail.contains("settings only"));
        }
    }

    #[test]
    fn disabled_unknown_and_occupied_providers_are_distinct() {
        let mut d = unavailable();
        assert_eq!(d.checks()[2].state, State::Unknown);
        d.children = Some(false);
        assert_eq!(d.checks()[2].state, State::Blocked);
        assert!(d.checks()[2].detail.contains("before you sign in"));
        d.children = Some(true);
        d.child_busy = Some(true);
        d.listener = Some(true);
        assert!(d.checks()[2].detail.contains("already in use"));
        d.child_busy = Some(false);
        d.listener = Some(false);
        assert_eq!(d.checks()[2].state, State::Blocked);
    }

    #[test]
    fn successful_discovery_never_promotes_audio_or_input_to_verified() {
        for encoder in ["amf", "nvenc", "qsv"] {
            let d = Discovery {
                build: Some(26100),
                edition: Some(workstation::Edition::Pro),
                console: Some(true),
                children: Some(true),
                child_busy: Some(false),
                listener: Some(true),
                routes: RouteChecks {
                    playback: Ok(()),
                    duplex: Ok(()),
                },
                controllers: Exposure::NoneVisible,
                encoder: Some(encoder),
            };
            let checks = d.checks();
            assert!(checks[..4].iter().all(|c| c.state == State::Pass));
            assert!(checks[2].detail.contains("smart card"));
            assert!(
                checks[2]
                    .detail
                    .contains("before child sessions were enabled")
            );
            assert!(checks[4..].iter().all(|c| c.state == State::Pending));
        }
        let d = Discovery {
            encoder: Some("unknown-secret-adapter"),
            ..unavailable()
        };
        assert!(
            !serde_json::to_string(&d.checks())
                .unwrap()
                .contains("secret-adapter")
        );
    }
}
