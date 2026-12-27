//! Stream tips in the app (`ui::home`'s card): each video stream leaves its numbers when it ends,
//! and Home reads its tip on coming back. Never from the second screen, whose process shares this
//! one's files, and never after a stream that failed: its own card says what to do.

use nightjar_desktop_config::tips;
use ui::{TipAction, TipPc, TipStream};

use super::*;

const _: () = assert!(
    tips::HEVC_MODE == nightjar_core::sdp::SCM_HEVC
        && tips::AV1_MODE == nightjar_core::sdp::SCM_AV1_MAIN8
);

fn tip_pc(host: &mut hosts::Host) -> TipPc<'_> {
    let info = host.info.as_ref();
    TipPc {
        codec_modes: info.map_or(0, |info| info.trusted_codec_mode_support()),
        lowers_bitrate: info.is_some_and(|info| {
            info.capabilities
                .has(nightjar_core::http::Feature::RuntimeBitrate)
        }),
        name: host.display_name().to_owned(),
        record: &mut host.record,
    }
}

fn about(tips: &tips::Tips, host: &hosts::Host) -> bool {
    host.paired() && tips.about(&host.record)
}

impl App {
    /// Both a failed start and a running stream use a fresh, resume-only connection.
    /// This runs on the app thread, never the decoder, and only after a local failure.
    pub(super) fn recover_video(&mut self, plan: LaunchPlan) -> Option<LaunchPlan> {
        if self.split.is_some() || second_screen::this_process() {
            return None;
        }
        plan.recover_video(|retry| {
            if self.store.is_read_only()
                || !self.launcher.settings.stream_tips
                || retry.bitrate_before_manual.is_some()
                || self.cli.is_some()
            {
                return false;
            }
            let tips = self.store.tips();
            let Some(host) = self
                .hosts
                .get_mut(retry.host_id)
                .filter(|pc| about(&tips, pc))
            else {
                return false;
            };
            let base = self.launcher.profiles.settings(
                &self.launcher.settings,
                self.launcher
                    .network
                    .kind(&self.launcher.profiles.home_wifi),
            );
            match self.store.undo_failed_stream_tip(
                &mut host.record,
                (&retry.app.uuid, retry.app.id),
                &base,
                retry.trial_bitrate_kbps(),
                &mut retry.settings,
                tips::now(),
            ) {
                Ok(true) => {
                    retry.record.settings = host.record.settings.clone();
                    self.launcher.tip = None;
                    true
                }
                Ok(false) => false,
                Err(error) => {
                    eprintln!("nightjar: could not undo a failed stream tip: {error}");
                    false
                }
            }
        })
    }

    /// Connection test may be the only measurement before the first stream on this PC.
    pub(super) fn keep_connection_speed(
        &self,
        host: u64,
        result: &network_test::Connection,
        path: Option<(String, crate::network::Network)>,
    ) {
        use nightjar_policy::connection_test::Speed;
        if !second_screen::this_process()
            && self.launcher.settings.stream_tips
            && let Some(Speed::Measured { mbps, .. }) = &result.speed
            && let Some((address, network)) = path
            && (!network.wifi || network.ssid == self.launcher.network.ssid)
            && let Some(host) = self.hosts.get(host).filter(|pc| pc.paired())
        {
            let saved = self.store.edit_tips(|tips| {
                tips.tested(&host.record, &address, &network, *mbps, tips::now());
            });
            if let Err(error) = saved {
                eprintln!("nightjar: saving connection speed failed: {error}");
            }
        }
    }

    /// The numbers of a stream that is about to end.
    pub(super) fn keep_tip_stream(&mut self, streaming: &mut Streaming) {
        // Half a screen at a share of a bitrate says nothing about the settings of a stream alone.
        if second_screen::this_process() || streaming.split_view().is_some() {
            return;
        }
        let Some((record, decoder)) = streaming.take_tips_record() else {
            return;
        };
        let (Some(host), Some(address)) = (
            self.hosts.get(streaming.host_id),
            streaming.session.remote_address(),
        ) else {
            return;
        };
        let address = address.ip().to_string();
        let app = streaming.app();
        let stream = TipStream {
            record,
            decoder,
            network: self
                .launcher
                .network
                .toward(crate::network::toward(&address)),
            address,
            game: host.record.app_settings(&app.uuid, app.id),
        };
        self.launcher
            .add_tip_stream(&self.store, &host.record, stream);
    }

    /// Home's tip as it stands now: after a stream and after a settings change.
    pub(crate) fn refresh_tip(&mut self) {
        if second_screen::this_process() {
            return;
        }
        if !self.launcher.settings.stream_tips {
            self.launcher.tip = None;
            let records = self.hosts.list.iter_mut().map(|host| &mut host.record);
            if let Err(error) = self.store.disable_tips(records) {
                eprintln!("nightjar: disabling stream tips failed: {error}");
                self.save_failed();
            }
            return;
        }
        let tips = self.store.tips();
        let host = self.hosts.list.iter_mut().find(|host| about(&tips, host));
        self.launcher.refresh_tip(&tips, host.map(tip_pc));
    }

    /// The same when nothing asked for it: Home is on the screen, and its tip waits until it opens
    /// again.
    fn refresh_tip_late(&mut self) {
        if second_screen::this_process() || !self.launcher.settings.stream_tips {
            return;
        }
        let tips = self.store.tips();
        let host = self.hosts.list.iter_mut().find(|host| about(&tips, host));
        self.launcher.refresh_tip_late(&tips, host.map(tip_pc));
    }

    /// The start's tip needs its PC's answer, which says what the PC can do: reads the tip again
    /// each time one more PC answered, until there is one.
    pub(super) fn tip_step(&mut self) {
        let answered = self.hosts.list.iter().filter(|h| h.info.is_some()).count();
        if answered <= self.tip_pcs {
            return;
        }
        self.tip_pcs = answered;
        if self.launcher.tip.is_none() {
            self.refresh_tip_late();
        }
    }

    /// The player's answer to the tip.
    pub(super) fn tip_action(&mut self, action: TipAction) {
        let tips = self.store.tips();
        let host = self.hosts.list.iter_mut().find(|host| about(&tips, host));
        match self
            .launcher
            .tip_action(&self.store, action, host.map(tip_pc))
        {
            Ok(true) => self.save_hosts(),
            Ok(false) => {}
            Err(error) => {
                eprintln!("nightjar: could not restore a stream tip: {error}");
                self.save_failed();
            }
        }
    }
}
