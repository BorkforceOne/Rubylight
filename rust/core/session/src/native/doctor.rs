//! Stream Doctor 2.0 (`GET /stream/doctor`, `POST /stream/doctor/apply`): the
//! host's stage attribution and encoder facts as the wire types carry them,
//! and the session-only remedies the host applies and undoes.
//!
//! A remedy is an offer the player accepts, for this stream only: nothing here
//! touches the saved configuration, and a stream's trials end with it. Undo
//! goes back to the value from before the trial only while the trial's value
//! is still the one in force; a manual or automatic change since then wins.
use butterpollo_media_policy::pipeline_rates::PipelineRates as Rates;
use butterpollo_media_policy::stutter_report::{Report, Stage};
use rubylight_native_api::doctor::{
    ActiveTrial, DoctorSnapshot, EligibleRemedy, EncoderFacts, HostProblem, HostStage, HostStages,
    PipelineRates, RemedyId, SCHEMA_VERSION, StageTimes, TRIAL_FLOOR_KBPS, WINDOW_SECONDS,
};
use rubylight_native_api::error::ErrorCode;

use crate::session::Warning;
use butterpollo_media_policy::hdr_picture::Screen;

/// The session warnings a player on the couch notices, with the problem each one is. Only
/// warnings the host clears once their cause is gone, or that last until the device reconnects,
/// are here; the console keeps the full text of all of them. `display_primary_kept` is not: it
/// says what the host does for the rest of the stream, also while the display is the main one.
const PROBLEMS: &[(&str, HostProblem)] = &[
    ("capture_recovery", HostProblem::PictureStopped),
    ("encoder_recovery", HostProblem::PictureStopped),
    ("gpu_recovery", HostProblem::PictureStopped),
    ("capture_display", HostProblem::DisplayLost),
    ("capture_window", HostProblem::WindowLost),
    ("audio_stopped", HostProblem::SoundStopped),
    ("audio_capture", HostProblem::SoundUnavailable),
    ("audio_game_only", HostProblem::AppSoundMissing),
    ("audio_route", HostProblem::SoundUnavailable),
    ("audio_ping", HostProblem::SoundNotConnected),
    ("input_initialization", HostProblem::InputNotReady),
    ("input_injection", HostProblem::InputBlocked),
    ("input_permission_controller", HostProblem::InputNotAllowed),
    ("input_permission_keyboard", HostProblem::InputNotAllowed),
    ("input_permission_mouse", HostProblem::InputNotAllowed),
    ("input_permission_pen", HostProblem::InputNotAllowed),
    ("input_permission_touch", HostProblem::InputNotAllowed),
    ("display_primary", HostProblem::GamesOnMonitor),
    ("input_xinput_full", HostProblem::XboxControllersFull),
    ("hdr_picture_unlabelled", HostProblem::HdrPictureUnlabelled),
    ("hdr_needs_real_display", HostProblem::HdrNeedsRealDisplay),
];

/// What the stream's own warnings mean to its player, each problem once, the most disruptive
/// first.
pub fn problems(warnings: &[Warning]) -> Vec<HostProblem> {
    let mut problems: Vec<_> = PROBLEMS
        .iter()
        .filter(|(code, _)| warnings.iter().any(|warning| warning.code == *code))
        .map(|&(_, problem)| problem)
        .collect();
    // A previous lost handle can still be reported while a new open fails.
    if let Some((_, problem)) = [
        ("input_gamepad_admin", HostProblem::ControllerAdmin),
        ("input_gamepad_repair", HostProblem::ControllerRepair),
        ("input_gamepad_driver", HostProblem::ControllerRepair),
        ("input_gamepad", HostProblem::ControllerDriver),
    ]
    .into_iter()
    .find(|(code, _)| warnings.iter().any(|w| w.code == *code))
    {
        problems.push(problem);
    }
    problems.sort_unstable();
    problems.dedup();
    problems
}

/// The wire's name of a stutter report stage.
pub fn host_stage(stage: Stage) -> HostStage {
    match stage {
        Stage::Capture => HostStage::Capture,
        Stage::Convert => HostStage::Convert,
        Stage::Encode => HostStage::Encode,
        Stage::Packetize => HostStage::Packetize,
        Stage::Send => HostStage::Send,
    }
}

/// The window's stage attribution, `None` before a picture was measured.
pub fn stages(report: &Report, rates: Option<&Rates>) -> Option<HostStages> {
    (report.pictures() > 0).then(|| HostStages {
        pictures: report.pictures(),
        late_pictures: report.late_pictures(),
        dominant_stage: report.dominant().map(host_stage),
        lost_us: StageTimes {
            capture: report.lost_us(Stage::Capture),
            convert: report.lost_us(Stage::Convert),
            encode: report.lost_us(Stage::Encode),
            packetize: report.lost_us(Stage::Packetize),
            send: report.lost_us(Stage::Send),
        },
        pipeline_rates: rates.map(|rates| PipelineRates {
            source_mhz: rates.source_mhz,
            capture_mhz: rates.capture_mhz,
            submit_mhz: rates.submit_mhz,
            output_mhz: rates.output_mhz,
            repeat_mhz: rates.repeat_mhz,
        }),
    })
}

/// Why the host does not apply or undo a remedy.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// The caller has no stream of its own on this host.
    NoSession,
    /// The caller is a guest: only the device playing changes the stream.
    NotOwner,
    /// The encoder runs at [`TRIAL_FLOOR_KBPS`] or below.
    AtMinimum,
    /// A step-down is already being tried.
    TrialActive,
    /// The host does not know the encoder's live bitrate.
    BitrateUnknown,
    /// No trial of that remedy and ID is in force.
    NoTrial,
    /// Something else changed the bitrate since the trial; undo would undo that.
    Replaced,
    /// A remedy this host does not apply.
    UnknownRemedy,
    /// The caller may watch but not change streams (no Launch permission).
    NoPermission,
    /// The PC's bitrate limit is now below the bitrate an undo returns to.
    Capped,
    /// The bitrate moved between reading it and setting it.
    Moved,
    /// Wi-Fi keep-awake is already active on this stream.
    AlreadyActive,
    /// The remedy changes a game's saved settings, which takes the Host control permission.
    HostControl,
    /// The PC has no real HDR display, or the game's settings changed since the click.
    NoDisplay,
    Changed,
}

impl Refusal {
    /// The stable name in [`EligibleRemedy::reason`] and error messages.
    pub fn reason(self) -> &'static str {
        match self {
            Refusal::NoSession => "no_session",
            Refusal::NotOwner => "not_owner",
            Refusal::AtMinimum => "at_minimum",
            Refusal::TrialActive => "trial_active",
            Refusal::BitrateUnknown => "bitrate_unknown",
            Refusal::NoTrial => "no_trial",
            Refusal::Replaced => "trial_replaced",
            Refusal::UnknownRemedy => "unknown_remedy",
            Refusal::NoPermission => "permission_required",
            Refusal::Capped => "capped",
            Refusal::Moved => "bitrate_changed",
            Refusal::AlreadyActive => "already_active",
            Refusal::HostControl => "host_control_required",
            Refusal::NoDisplay => "no_hdr_display",
            Refusal::Changed => "settings_changed",
        }
    }

    pub fn message(self) -> &'static str {
        match self {
            Refusal::NoSession => "This device has no stream on this PC.",
            Refusal::NotOwner => "Only the device playing the game changes the stream.",
            Refusal::AtMinimum => "The encoder is already at the lowest bitrate a trial uses.",
            Refusal::TrialActive => "A lower bitrate is already being tried. Undo it first.",
            Refusal::BitrateUnknown => "The PC does not know the encoder's current bitrate yet.",
            Refusal::NoTrial => "There is no such trial to undo on this stream.",
            Refusal::Replaced => {
                "The bitrate changed since the trial, so undo was cancelled to keep that change."
            }
            Refusal::UnknownRemedy => "This PC does not offer that remedy.",
            Refusal::NoPermission => {
                "This device may watch streams on this PC but not change them."
            }
            Refusal::Capped => {
                "The PC's bitrate limit is now below the bitrate from before the trial, so it cannot go back."
            }
            Refusal::Moved => "The bitrate changed just now. Look again and retry.",
            Refusal::AlreadyActive => "This is already active on this stream.",
            Refusal::HostControl => {
                "This changes the game's settings on the PC, which this device may not do. Allow it Host control in the console."
            }
            Refusal::NoDisplay => "No real HDR display is connected to this PC's graphics card.",
            Refusal::Changed => {
                "The game's settings changed since, so undo was cancelled to keep that change."
            }
        }
    }

    pub fn code(self) -> ErrorCode {
        match self {
            Refusal::NoSession => ErrorCode::NoSession,
            Refusal::NotOwner => ErrorCode::NotSessionOwner,
            Refusal::NoPermission => ErrorCode::PermissionRequired,
            Refusal::HostControl => ErrorCode::HostControlRequired,
            Refusal::UnknownRemedy | Refusal::NoTrial => ErrorCode::InvalidValue,
            Refusal::AtMinimum
            | Refusal::TrialActive
            | Refusal::BitrateUnknown
            | Refusal::Replaced
            | Refusal::Capped
            | Refusal::Moved
            | Refusal::AlreadyActive
            | Refusal::NoDisplay
            | Refusal::Changed => ErrorCode::NotWritable,
        }
    }
}

/// The bitrate a step-down asks for: a fifth lower, not below the floor.
pub fn stepdown_kbps(live_kbps: u32) -> u32 {
    (u64::from(live_kbps) * 4 / 5).max(u64::from(TRIAL_FLOOR_KBPS)) as u32
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct BitrateTrial {
    id: String,
    previous_kbps: u32,
    /// The launch's FEC share inside `previous_kbps` (`Session::client_bitrate`).
    previous_share: u32,
    applied_kbps: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct KeepAwakeTrial {
    id: String,
    previous_ms: u16,
    applied_ms: u16,
}

/// A game set to play on a real HDR display ([`crate::card_hdr`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DisplayTrial {
    pub id: String,
    /// The game's `uuid`, and the display it plays on.
    pub app: String,
    pub screen: Screen,
}

/// A stream's trials. It lives in the session, so they end with the stream.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Trials {
    issued: u32,
    bitrate: Option<BitrateTrial>,
    wifi_keepawake: Option<KeepAwakeTrial>,
    /// The ID of the trial that has the picture read as HDR10.
    hdr10: Option<String>,
    display: Option<DisplayTrial>,
}

/// What the host knows about the two HDR remedies.
#[derive(Clone, Debug, Default)]
pub struct HdrFacts {
    /// The stream reads the game's picture as HDR10 now.
    pub reads_hdr10: bool,
    /// The caller may change the PC's settings.
    pub host_control: bool,
    /// The real HDR display the running game could play on.
    pub display: Option<Screen>,
    /// The settings a [`DisplayTrial`] wrote still stand.
    pub display_stands: bool,
}

impl Trials {
    fn next_id(&mut self) -> String {
        self.issued += 1;
        format!("t-{}", self.issued)
    }

    /// Whether the picture can be read as HDR10 for the caller now.
    pub fn check_apply_hdr10(&self, owner: bool, reads_hdr10: bool) -> Result<(), Refusal> {
        if !owner {
            Err(Refusal::NotOwner)
        } else if reads_hdr10 {
            Err(Refusal::AlreadyActive)
        } else {
            Ok(())
        }
    }

    pub fn applied_hdr10(&mut self) -> String {
        let id = self.next_id();
        self.hdr10 = Some(id.clone());
        id
    }

    /// Ends the HDR10 trial; refused when the picture is read another way since.
    pub fn undo_hdr10(
        &mut self,
        owner: bool,
        trial_id: Option<&str>,
        reads_hdr10: bool,
    ) -> Result<(), Refusal> {
        if !owner {
            return Err(Refusal::NotOwner);
        }
        self.hdr10
            .take_if(|id| trial_id.is_none_or(|asked| asked == id.as_str()))
            .ok_or(Refusal::NoTrial)?;
        reads_hdr10.then_some(()).ok_or(Refusal::Replaced)
    }

    /// The display the running game can be set to play on for the caller now.
    pub fn check_apply_display(&self, owner: bool, hdr: &HdrFacts) -> Result<Screen, Refusal> {
        if !owner {
            Err(Refusal::NotOwner)
        } else if !hdr.host_control {
            Err(Refusal::HostControl)
        } else if self.display.is_some() && hdr.display_stands {
            Err(Refusal::AlreadyActive)
        } else {
            hdr.display.clone().ok_or(Refusal::NoDisplay)
        }
    }

    pub fn applied_display(&mut self, app: String, screen: Screen) -> String {
        let id = self.next_id();
        self.display = Some(DisplayTrial {
            id: id.clone(),
            app,
            screen,
        });
        id
    }

    /// The display trial in force, whose settings the host puts back before [`Self::undone_display`].
    pub fn display_trial(&self) -> Option<&DisplayTrial> {
        self.display.as_ref()
    }

    pub fn check_undo_display(
        &self,
        owner: bool,
        trial_id: Option<&str>,
        hdr: &HdrFacts,
    ) -> Result<&DisplayTrial, Refusal> {
        if !owner {
            return Err(Refusal::NotOwner);
        }
        if !hdr.host_control {
            return Err(Refusal::HostControl);
        }
        let trial = self
            .display
            .as_ref()
            .filter(|trial| trial_id.is_none_or(|id| id == trial.id))
            .ok_or(Refusal::NoTrial)?;
        if hdr.display_stands {
            Ok(trial)
        } else {
            Err(Refusal::Changed)
        }
    }

    pub fn undone_display(&mut self) {
        self.display = None;
    }

    fn active_hdr(&self, hdr: &HdrFacts) -> Vec<ActiveTrial> {
        let trial = |id: &str, remedy, can_undo| ActiveTrial {
            trial_id: id.into(),
            remedy,
            applied_value: 1,
            previous_value: 0,
            can_undo,
        };
        let picture = self
            .hdr10
            .as_deref()
            .map(|id| trial(id, RemedyId::Hdr10Picture, hdr.reads_hdr10));
        let display = self.display.as_ref().map(|display| {
            trial(
                &display.id,
                RemedyId::HdrDisplay,
                hdr.display_stands && hdr.host_control,
            )
        });
        picture.into_iter().chain(display).collect()
    }

    /// The HDR remedies on offer, each only beside the problem it answers.
    fn eligible_hdr(
        &self,
        may_change: bool,
        owner: bool,
        problems: &[HostProblem],
        hdr: &HdrFacts,
    ) -> Vec<EligibleRemedy> {
        let offer = |id, display, answer: Result<(), Refusal>| {
            let answer = if may_change {
                answer
            } else {
                Err(Refusal::NoPermission)
            };
            let refusal = answer.err();
            EligibleRemedy {
                id,
                configurable: refusal.is_none(),
                target_kbps: None,
                display,
                reason: refusal.map(|refusal| refusal.reason().into()),
                message: refusal.map(|refusal| refusal.message().into()),
            }
        };
        let mut remedies = Vec::new();
        if problems.contains(&HostProblem::HdrPictureUnlabelled) {
            let answer = self.check_apply_hdr10(owner, hdr.reads_hdr10);
            remedies.push(offer(RemedyId::Hdr10Picture, None, answer));
        }
        // Without a real HDR display there is nothing to click; the problem's text says what to
        // connect.
        if problems.contains(&HostProblem::HdrNeedsRealDisplay)
            && let Some(screen) = &hdr.display
        {
            // A refused one names it too: the client says who can do this, and where to.
            remedies.push(offer(
                RemedyId::HdrDisplay,
                Some(screen.name.clone()),
                self.check_apply_display(owner, hdr).map(|_| ()),
            ));
        }
        remedies
    }

    /// The trial while its bitrate is still the one in force.
    fn live_trial(&self, live_kbps: u32) -> Option<&BitrateTrial> {
        self.bitrate
            .as_ref()
            .filter(|trial| trial.applied_kbps == live_kbps)
    }

    fn live_keepawake_trial(&self, live_keepawake_ms: u16) -> Option<&KeepAwakeTrial> {
        self.wifi_keepawake
            .as_ref()
            .filter(|trial| trial.applied_ms == live_keepawake_ms)
    }

    pub fn active(&self, live_kbps: u32, live_keepawake_ms: u16) -> Vec<ActiveTrial> {
        let mut trials = Vec::new();
        if let Some(trial) = &self.bitrate {
            trials.push(ActiveTrial {
                trial_id: trial.id.clone(),
                remedy: RemedyId::BitrateStepdown,
                applied_value: trial.applied_kbps,
                previous_value: trial.previous_kbps,
                can_undo: trial.applied_kbps == live_kbps,
            });
        }
        if let Some(trial) = &self.wifi_keepawake {
            trials.push(ActiveTrial {
                trial_id: trial.id.clone(),
                remedy: RemedyId::WifiKeepAwake,
                applied_value: u32::from(trial.applied_ms),
                previous_value: u32::from(trial.previous_ms),
                can_undo: trial.applied_ms == live_keepawake_ms,
            });
        }
        trials
    }

    /// What a step-down would ask for, or why not. `ceiling_kbps` is the most
    /// a client may set now (`max_bitrate` and the codec's runtime cap).
    pub fn check_apply(
        &self,
        owner: bool,
        remedy: RemedyId,
        live_kbps: u32,
        ceiling_kbps: u32,
    ) -> Result<u32, Refusal> {
        if remedy != RemedyId::BitrateStepdown {
            return Err(Refusal::UnknownRemedy);
        }
        if !owner {
            return Err(Refusal::NotOwner);
        }
        if live_kbps == 0 {
            return Err(Refusal::BitrateUnknown);
        }
        if self.live_trial(live_kbps).is_some() {
            return Err(Refusal::TrialActive);
        }
        if live_kbps <= TRIAL_FLOOR_KBPS {
            return Err(Refusal::AtMinimum);
        }
        Ok(stepdown_kbps(live_kbps).min(ceiling_kbps))
    }

    /// Whether the Wi-Fi keep-awake trial can be applied now, returning its target interval in ms.
    pub fn check_apply_keepawake(
        &self,
        owner: bool,
        live_keepawake_ms: u16,
    ) -> Result<u16, Refusal> {
        if !owner {
            return Err(Refusal::NotOwner);
        }
        if self.live_keepawake_trial(live_keepawake_ms).is_some() {
            return Err(Refusal::TrialActive);
        }
        if live_keepawake_ms > 0 {
            return Err(Refusal::AlreadyActive);
        }
        Ok(rubylight_protocol::wifi_keepawake::DEFAULT_INTERVAL_MS)
    }

    /// The remedies on offer; `may_change` is the caller's Launch permission.
    pub fn eligible(
        &self,
        may_change: bool,
        owner: bool,
        live_kbps: u32,
        ceiling_kbps: u32,
        live_keepawake_ms: u16,
    ) -> Vec<EligibleRemedy> {
        let offer = if may_change {
            self.check_apply(owner, RemedyId::BitrateStepdown, live_kbps, ceiling_kbps)
        } else {
            Err(Refusal::NoPermission)
        };
        let bitrate = match offer {
            Ok(target) => EligibleRemedy {
                id: RemedyId::BitrateStepdown,
                configurable: true,
                target_kbps: Some(target),
                display: None,
                reason: None,
                message: None,
            },
            Err(refusal) => EligibleRemedy {
                id: RemedyId::BitrateStepdown,
                configurable: false,
                target_kbps: None,
                display: None,
                reason: Some(refusal.reason().into()),
                message: Some(refusal.message().into()),
            },
        };
        let keepawake_offer = if may_change {
            self.check_apply_keepawake(owner, live_keepawake_ms)
        } else {
            Err(Refusal::NoPermission)
        };
        let keepawake = match keepawake_offer {
            Ok(_) => EligibleRemedy {
                id: RemedyId::WifiKeepAwake,
                configurable: true,
                target_kbps: None,
                display: None,
                reason: None,
                message: None,
            },
            Err(refusal) => EligibleRemedy {
                id: RemedyId::WifiKeepAwake,
                configurable: false,
                target_kbps: None,
                display: None,
                reason: Some(refusal.reason().into()),
                message: Some(refusal.message().into()),
            },
        };
        vec![bitrate, keepawake]
    }

    /// Records the step-down the host applied, from `previous_kbps` with the
    /// launch's FEC share `previous_share` inside it; a trial something else
    /// replaced is forgotten. Returns its ID.
    pub fn applied(
        &mut self,
        previous_kbps: u32,
        previous_share: u32,
        applied_kbps: u32,
    ) -> String {
        self.issued += 1;
        let id = format!("t-{}", self.issued);
        self.bitrate = Some(BitrateTrial {
            id: id.clone(),
            previous_kbps,
            previous_share,
            applied_kbps,
        });
        id
    }

    /// Records the Wi-Fi keep-awake trial the host applied. Returns its ID.
    pub fn applied_keepawake(&mut self, previous_ms: u16, applied_ms: u16) -> String {
        self.issued += 1;
        let id = format!("t-{}", self.issued);
        self.wifi_keepawake = Some(KeepAwakeTrial {
            id: id.clone(),
            previous_ms,
            applied_ms,
        });
        id
    }

    /// The bitrate an undo returns to, with the launch's FEC share inside it.
    /// A trial something else replaced is dropped and refused, so the change
    /// that replaced it stays; one the PC's limit (`ceiling_kbps`) now holds
    /// below its old bitrate is refused and kept.
    pub fn begin_undo(
        &mut self,
        owner: bool,
        remedy: RemedyId,
        trial_id: Option<&str>,
        live_kbps: u32,
        ceiling_kbps: u32,
    ) -> Result<(u32, u32), Refusal> {
        if remedy != RemedyId::BitrateStepdown {
            return Err(Refusal::UnknownRemedy);
        }
        if !owner {
            return Err(Refusal::NotOwner);
        }
        let trial = self
            .bitrate
            .as_ref()
            .filter(|trial| trial_id.is_none_or(|id| id == trial.id))
            .ok_or(Refusal::NoTrial)?;
        if trial.applied_kbps != live_kbps {
            self.bitrate = None;
            return Err(Refusal::Replaced);
        }
        if trial.previous_kbps > ceiling_kbps {
            return Err(Refusal::Capped);
        }
        Ok((trial.previous_kbps, trial.previous_share))
    }

    /// The keep-awake interval an undo returns to (0 when it was off before the trial).
    pub fn begin_undo_keepawake(
        &mut self,
        owner: bool,
        trial_id: Option<&str>,
        live_keepawake_ms: u16,
    ) -> Result<u16, Refusal> {
        if !owner {
            return Err(Refusal::NotOwner);
        }
        let trial = self
            .wifi_keepawake
            .as_ref()
            .filter(|trial| trial_id.is_none_or(|id| id == trial.id))
            .ok_or(Refusal::NoTrial)?;
        if trial.applied_ms != live_keepawake_ms {
            self.wifi_keepawake = None;
            return Err(Refusal::Replaced);
        }
        Ok(trial.previous_ms)
    }

    /// The bitrate undo went through.
    pub fn undone(&mut self) {
        self.bitrate = None;
    }

    /// The keep-awake undo went through.
    pub fn undone_keepawake(&mut self) {
        self.wifi_keepawake = None;
    }
}

/// What the host knows about the caller's stream.
pub struct Facts {
    pub session_active: bool,
    pub owner: bool,
    /// The caller has the Launch permission, which a remedy needs.
    pub may_change: bool,
    /// The most a client may set now (`max_bitrate` and the codec's runtime cap).
    pub ceiling_kbps: u32,
    /// Active Wi-Fi keep-awake gap-fill interval in milliseconds (`0` when off).
    pub live_keepawake_ms: u16,
    pub encoder: Option<EncoderFacts>,
    pub stages: Option<HostStages>,
    /// [`problems`] of the stream's warnings.
    pub problems: Vec<HostProblem>,
    pub hdr: HdrFacts,
}

/// `GET /stream/doctor`'s answer.
pub fn snapshot(facts: Facts, trials: &Trials) -> DoctorSnapshot {
    let live = facts
        .encoder
        .as_ref()
        .map_or(0, |encoder| encoder.live_bitrate_kbps);
    let streaming = facts.session_active && facts.encoder.is_some();
    // A guest's grant leaves out Launch too, but whose game it is says more than the missing switch.
    let may_change = facts.may_change || !facts.owner;
    DoctorSnapshot {
        schema_version: SCHEMA_VERSION,
        session_active: facts.session_active,
        caller_is_owner: facts.owner,
        window_seconds: WINDOW_SECONDS,
        encoder: facts.encoder,
        host_stages: facts.stages,
        active_trials: if streaming {
            let mut active = trials.active(live, facts.live_keepawake_ms);
            active.extend(trials.active_hdr(&facts.hdr));
            active
        } else {
            Vec::new()
        },
        eligible_remedies: if streaming {
            let mut remedies = trials.eligible(
                may_change,
                facts.owner,
                live,
                facts.ceiling_kbps,
                facts.live_keepawake_ms,
            );
            remedies.extend(trials.eligible_hdr(
                may_change,
                facts.owner,
                &facts.problems,
                &facts.hdr,
            ));
            remedies
        } else {
            Vec::new()
        },
        problems: facts.problems,
    }
}

#[cfg(test)]
mod tests;
