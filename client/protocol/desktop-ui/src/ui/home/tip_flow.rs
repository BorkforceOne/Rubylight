//! The stream tips between the launcher and its files, the same for every app that draws this
//! launcher: a stream's record goes into the book, Home gets its tip, and an answer changes the
//! PC's own settings. The apps give what only they know: the PC and the stream that ended.

use rubylight_native_api::advice::{Answer, Finding, Here, Record};

use super::tip::{TipAction, TipSays, TipView};
use super::*;
use crate::config::{HostRecord, Overrides, QualityMode, Store};
use crate::network_types::Network;
use nightjar_desktop_config::tips::{Ran, Tips, codecs, here, now};
use nightjar_policy::choices::LowerBitrate;

/// The PC a tip is about, as the app keeps it.
pub struct TipPc<'a> {
    pub record: &'a mut HostRecord,
    pub name: String,
    /// The codecs it encodes: its `ServerCodecModeSupport`, 0 before it answered.
    pub codec_modes: u32,
    /// It lowers the bitrate by itself when pictures are lost.
    pub lowers_bitrate: bool,
}

/// A stream that ended.
pub struct TipStream<'a> {
    pub record: Record,
    pub decoder: String,
    /// The address it came from.
    pub address: String,
    pub network: Network,
    /// The played game's own settings.
    pub game: Option<&'a Overrides>,
}

impl Launcher {
    /// The settings in force for `pc`, without its games' own.
    fn tip_settings(&self, pc: &HostRecord) -> Settings {
        let kind = self.network.kind(&self.profiles.home_wifi);
        pc.settings(&self.profiles.settings(&self.settings, kind))
    }

    fn tip_display(&self) -> (u32, u32, u32) {
        let display = self.display;
        (
            display.width,
            display.height,
            display.refresh_hz.round().max(0.0) as u32,
        )
    }

    fn tip_here(&self, pc: &TipPc<'_>) -> Here {
        let settings = self.tip_settings(pc.record);
        let automatic = settings.adaptive_quality != QualityMode::Off
            || match settings.lower_bitrate {
                LowerBitrate::Off => pc.lowers_bitrate,
                LowerBitrate::WhenFramesLost => true,
                LowerBitrate::Keep => false,
            };
        here(
            &settings,
            &codecs(pc.codec_modes),
            self.tip_display(),
            automatic,
        )
    }

    /// Keeps a stream that ended. The caller saves nothing: the tips have a file of their own.
    pub fn add_tip_stream(&self, store: &Store, pc: &HostRecord, stream: TipStream<'_>) {
        if !self.settings.stream_tips {
            return;
        }
        let settings = self.tip_settings(pc);
        let ran = Ran {
            record: stream.record,
            decoder: &stream.decoder,
            host: pc,
            address: &stream.address,
            network: &stream.network,
            display: self.tip_display(),
            settings: &settings,
            game: stream.game,
            now: now(),
        };
        if let Err(error) = store.edit_tips(|tips| tips.add(ran)) {
            eprintln!("nightjar: saving the stream tips failed: {error}");
        }
    }

    /// Reads what Home has to say on coming back to it. `pc` is the one `tips` are about
    /// ([`Tips::about`]), if it is still there. The app handles disabling alongside its PC list.
    pub fn refresh_tip(&mut self, tips: &Tips, pc: Option<TipPc<'_>>) {
        if !self.settings.stream_tips {
            self.tip = None;
            return;
        }
        let next = pc.and_then(|pc| self.read_tip(tips, &pc));
        self.tip = match self.tip.take() {
            Some(shown) => shown.replaced_by(next),
            None => next,
        };
    }

    /// [`Self::refresh_tip`] when nothing asked for it: a tip that was not there yet waits until
    /// Home opens again.
    pub fn refresh_tip_late(&mut self, tips: &Tips, pc: Option<TipPc<'_>>) {
        let was_there = self.tip.is_some();
        self.refresh_tip(tips, pc);
        if let Some(tip) = self.tip.as_mut().filter(|_| !was_there) {
            tip.late = self.screen == Screen::Home;
        }
    }

    fn read_tip(&self, tips: &Tips, pc: &TipPc<'_>) -> Option<TipView> {
        let says = match tips.peek(&self.tip_here(pc), now()) {
            Some(finding) if finding.missed && tips.undoable(pc.record).is_none() => return None,
            Some(finding) => TipSays::Finding(Box::new(finding)),
            None => TipSays::Done(tips.just_changed(pc.record)?),
        };
        let mut view = TipView::new(pc.name.clone(), says);
        if let TipSays::Finding(finding) = &view.says {
            view.automatic = Tips::automatic(&self.tip_settings(pc.record), finding);
        }
        Some(view)
    }

    /// True when a new choice still needs a PC save. Restores write the PC directly before the
    /// answer, so a failed write leaves Home's Undo available for another attempt.
    pub fn tip_action(
        &mut self,
        store: &Store,
        action: TipAction,
        pc: Option<TipPc<'_>>,
    ) -> std::io::Result<bool> {
        if !self.settings.stream_tips {
            self.tip = None;
            return Ok(false);
        }
        let Some(tip) = self.tip.clone() else {
            return Ok(false);
        };
        let Some(pc) = pc else {
            // The PC was removed meanwhile: there is nothing left to say about it.
            self.tip = None;
            return Ok(false);
        };
        let (here, now) = (self.tip_here(&pc), now());
        let answered = |tips: &mut Tips, finding: &Finding, answer, pc: &mut HostRecord| {
            // The tip is on the screen; a book saved by another window may not know that yet.
            tips.show(&here, now)
                .is_some_and(|shown| shown.id == finding.id)
                && tips.answer(finding, answer, pc, now)
        };
        let restoring = action == TipAction::Undo
            || matches!((action, &tip.says), (TipAction::Accept, TipSays::Finding(f)) if f.missed);
        if restoring {
            store.restore_tip(pc.record, |tips, host| match (action, &tip.says) {
                (TipAction::Undo, TipSays::Done(change)) => {
                    tips.just_changed(host) == Some(*change) && tips.undo(host, now)
                }
                (TipAction::Accept, TipSays::Finding(finding)) if finding.missed => {
                    answered(tips, finding, Answer::Accept, host)
                }
                _ => false,
            })?;
            self.tip = tip.replaced_by(self.read_tip(&store.tips(), &pc));
            return Ok(false);
        }
        if store.is_read_only()
            || matches!((action, &tip.says), (TipAction::Seen, TipSays::Done(_)))
        {
            return Ok(false);
        }
        // Applying a change has the opposite order to undoing it. Publish the PC's new
        // setting only after its Undo was saved successfully.
        let mut next = pc.record.clone();
        let (tips, changed) = store.edit_tips(|tips| match (action, &tip.says) {
            (TipAction::Seen, TipSays::Finding(finding)) if tip.automatic => {
                let settings = self.tip_settings(pc.record);
                tips.show(&here, now).is_some_and(|shown| {
                    shown.id == finding.id
                        && tips.apply_automatic(&shown, &settings, &mut next, now)
                })
            }
            (TipAction::Seen, TipSays::Finding(_)) => {
                tips.show(&here, now);
                false
            }
            (TipAction::Accept, TipSays::Finding(finding)) => {
                answered(tips, finding, Answer::Accept, &mut next)
            }
            (TipAction::Dismiss, TipSays::Finding(finding)) => {
                answered(tips, finding, Answer::Dismiss, &mut next)
            }
            (TipAction::Close, TipSays::Done(change)) => {
                if tips.just_changed(pc.record) == Some(*change) {
                    tips.close();
                }
                false
            }
            _ => false,
        })?;
        if changed {
            pc.record.settings = next.settings;
        }
        self.tip = tip.replaced_by(self.read_tip(&tips, &pc));
        Ok(changed)
    }
}
