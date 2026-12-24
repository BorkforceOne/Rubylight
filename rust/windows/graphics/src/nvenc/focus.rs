//! Encoder focus (ROI QP delta map) control, per-block QP verification,
//! and startup focus probe for NVENC.

use super::*;
pub(super) use butterpollo_media_policy::encoder_focus::feedback::probe_verdict;

/// A map's mode belongs to the session's first configuration, as in OBS. With
/// the mode switched on by a reconfigure, one PC's driver crashed around the
/// first pictures with a map (Rubylight #340): likely the cause, not proven
/// (docs/nvenc.md, "Encoder focus").
pub(super) const NO_MAP_SESSION: &str =
    "encoder focus: this NVENC session was opened without the QP delta map";

// Encoder focus (docs/encoder-focus-design.md) through NVENC's QP delta
// map, with AMF's rules for which frames carry a map.
impl Encoder {
    /// Focus on with `settings`, or off. On needs the D3D12 conversion and
    /// non-packed chroma (4:2:0 or 8-bit native 4:4:4), and fails loudly
    /// without them, as on AMF.
    pub fn set_focus(&mut self, settings: Option<crate::compute::FocusSettings>) -> Result<()> {
        if settings.is_some() {
            anyhow::ensure!(
                self.config.chroma_packing == 0,
                "encoder focus: {}",
                Reason::Packed444.message()
            );
            let converter = self.compute.as_deref_mut().with_context(|| {
                format!(
                    "encoder focus: {}",
                    Reason::D3d12ConversionUnavailable.message()
                )
            })?;
            anyhow::ensure!(self.session.qp_map, NO_MAP_SESSION);
            converter.enable_focus(encoder_focus::block(self.config.codec))?;
        }
        if let Some(converter) = self.compute.as_deref_mut() {
            converter.set_focus(settings)?;
        }
        self.focus.settings = settings;
        self.last_converted = None;
        Ok(())
    }
    /// Whether focus needs another encoder, made with `encoder_focus` on: this
    /// one could carry a map, but its session was opened without the mode.
    pub fn focus_needs_new_encoder(&self) -> bool {
        self.compute.is_some() && self.config.chroma_packing == 0 && !self.session.qp_map
    }
    /// Read block QP statistics on one frame in `every` that carries a map,
    /// for [`encoder_focus::Stats::qp_delta`]. Needs `encoder_focus_verify`
    /// when the encoder is made, since NVENC turns statistics on only then.
    pub fn set_focus_verify(&mut self, every: Option<u32>) {
        self.focus.verify = every.map(|every| every.max(1));
    }
    pub fn focus_stats(&self) -> encoder_focus::Stats {
        let mut stats = self.focus.stats;
        stats.qp_delta = (self.focus.qp_count > 0)
            .then(|| (self.focus.qp_sum / f64::from(self.focus.qp_count)) as f32);
        stats
    }
    /// Why a map failed on a frame since the last call. Focus is then off in
    /// this encoder; the stream turns it off for the session and says why.
    pub fn take_focus_failure(&mut self) -> Option<anyhow::Error> {
        self.focus.failure.take()
    }
    /// Before a submission asked as `idr`: the newest finished map from a
    /// conversion up to this frame's (`conversion`) as the frame's delta map,
    /// unless the frame is a keyframe, a recovery picture or the encoder's
    /// first, or one of the frames settling after them. A map that fails
    /// turns focus off and leaves the error for [`Self::take_focus_failure`];
    /// the frame goes on without it.
    pub(super) fn attach_focus(&mut self, idr: bool, conversion: Option<u64>) {
        let idr = self.session.keyframe(idr);
        let recover = self.session.references.confirming(idr);
        let first = self.last_submitted.is_none();
        if self.focus.fixed.is_none() && self.focus.settings.is_some() {
            if let Err(error) = self.attach_converted(idr, recover, first, conversion) {
                tracing::warn!(error = %format!("{error:#}"), "encoder focus failed on a frame, so it is off");
                self.focus.fail(error);
            }
            return;
        }
        self.focus.frame(idr, recover, first, None);
        let frame = self.session.next;
        if let Some(fixed) = &self.focus.fixed
            && encoder_focus::attach_for(idr, recover, first, false)
        {
            // The last map's buffer, refilled.
            let mut deltas = std::mem::take(&mut self.session.map_scratch);
            match butterpollo_media_policy::nvenc::focus_deltas(
                self.config.codec,
                (self.session.stream.width, self.session.stream.height),
                &fixed.values,
                (fixed.width, fixed.height),
                &mut deltas,
            ) {
                Ok(()) => self.session.next_map = Some(deltas),
                Err(error) => {
                    self.session.map_scratch = deltas;
                    tracing::warn!(%error, "encoder focus probe map refused");
                }
            }
        }
        if self.probing {
            self.session.measure_next = true;
            self.asked.push_back(Ask {
                frame,
                importance: self.focus.fixed.clone(),
                keep: true,
            });
        }
    }
    /// [`Self::attach_focus`] with focus on.
    fn attach_converted(
        &mut self,
        idr: bool,
        recover: bool,
        first: bool,
        conversion: Option<u64>,
    ) -> Result<()> {
        let converter = self
            .compute
            .as_deref()
            .context("encoder focus is on without the D3D12 conversion")?;
        let view = conversion.and_then(|conversion| {
            converter
                .latest_map(self.focus.last)
                .filter(|view| view.value <= conversion)
        });
        let picked = self.focus.frame(
            idr,
            recover,
            first,
            Some(view.as_ref().map(|view| (view.value, view.uniform))),
        );
        let Some(view) = view.filter(|_| picked == Some(crate::amf::focus::Pick::Attach)) else {
            return Ok(());
        };
        // The last map's buffer, refilled.
        let mut deltas = std::mem::take(&mut self.session.map_scratch);
        match butterpollo_media_policy::nvenc::focus_deltas(
            self.config.codec,
            (self.session.stream.width, self.session.stream.height),
            view.rows,
            (view.width, view.height),
            &mut deltas,
        ) {
            Ok(()) => self.session.next_map = Some(deltas),
            Err(error) => {
                self.session.map_scratch = deltas;
                return Err(anyhow::Error::msg(error));
            }
        }
        let Some(every) = self.focus.verify.filter(|_| self.session.block_stats) else {
            return Ok(());
        };
        self.focus.since_verify += 1;
        if self.focus.since_verify < every {
            return Ok(());
        }
        self.focus.since_verify = 0;
        self.session.measure_next = true;
        self.asked.push_back(Ask {
            frame: self.session.next,
            importance: Some(crate::amf::focus::Grid {
                width: view.width,
                height: view.height,
                values: view.rows.to_vec(),
            }),
            keep: false,
        });
        Ok(())
    }
    /// Pair the block QP grids the session read with the frames that asked.
    pub(super) fn focus_feedback(&mut self) {
        while let Some((frame, qp)) = self.session.qp_grids.pop_front() {
            // Asks older than this frame belong to frames that were lost.
            while self.asked.front().is_some_and(|ask| ask.frame < frame) {
                self.asked.pop_front();
            }
            if self.asked.front().is_none_or(|ask| ask.frame != frame) {
                continue;
            }
            let ask = self.asked.pop_front().expect("checked above");
            if let Some(importance) = &ask.importance
                && let Some(delta) = crate::amf::focus::importance_delta(&qp, importance)
            {
                self.focus.qp_sum += f64::from(delta);
                self.focus.qp_count += 1;
            }
            if ask.keep {
                self.answers.push(qp);
            }
        }
    }
    /// The startup check, as AMF's: frames with the left half at 10 and the
    /// right at 0, and as many the other way round, each read back as block
    /// QP. It runs on a session of its own with the delta map and block
    /// statistics, so the codec check never depends on either. NVENC caps
    /// the sessions open at once (GeForce drivers allow a few), so that
    /// session takes the stream session's place rather than opening beside
    /// it, and the stream session opens again after. An encoder failure is
    /// an error; a driver that ignores the map, or returns no statistics, is
    /// `Unsupported`.
    ///
    /// Only for an encoder no stream uses, the startup check's or
    /// [`crate::encoder::Encoder::check_stream_focus`]'s: the session that
    /// opens again keeps the HDR metadata, but not what a stream sets on it
    /// (frame cap, scene-cut limit, joined slices, the delta map), so an
    /// encoder with any of those is refused.
    pub fn probe_focus(&mut self) -> Result<crate::amf::focus::Probe> {
        use crate::amf::focus::Probe;
        if self.config.chroma_packing != 0 {
            return Ok(Probe::unsupported(
                Reason::Packed444,
                Reason::Packed444.message(),
            ));
        }
        if self.session.cuda.is_some() || !supports_compute(&self.config) {
            return Ok(Probe::unsupported(
                Reason::D3d12ConversionUnavailable,
                Reason::D3d12ConversionUnavailable.message(),
            ));
        }
        let mut tuning = self.tuning.clone();
        tuning.qp_map = true;
        tuning.block_stats = true;
        self.session.startup_only()?;
        let stream = self.session.stream.clone();
        let metadata = std::mem::take(&mut self.session.metadata);
        let hdr_metadata = self.session.hdr_metadata;
        let last_submitted = self.last_submitted.take();
        self.close_session();
        let probed = self.probe_session(&stream, &tuning);
        self.close_session();
        let tuning = self.tuning.clone();
        self.session = self
            .open_session(&stream, &tuning)
            .context("NVENC could not open the stream session again after the focus probe")?;
        if let Err(error) = self.session.start_output_thread() {
            tracing::warn!(
                %error,
                "NVENC output thread unavailable after focus probe; collecting async bitstreams on the stream thread"
            );
        }
        self.session.metadata = metadata;
        self.session.hdr_metadata = hdr_metadata;
        self.session.dynamic_headroom = if self.dynamic.is_some() {
            DYNAMIC_HEADROOM
        } else {
            super::encoder::static_hdr_headroom(&stream)
        };
        // The new session's first picture is a keyframe the stream asks for.
        self.session.force_idr = true;
        self.last_submitted = last_submitted;
        probed
    }
    /// A session on the stream session's device, so the probe's frames take
    /// the same conversion.
    fn open_session(&self, stream: &Negotiated, tuning: &Tuning) -> Result<Session> {
        let runtime = Runtime::load()?;
        let (device, fence) = directx_device(self.compute.as_deref(), &self.gpu)?;
        let mut session = Session::open(
            runtime,
            device,
            _NV_ENC_DEVICE_TYPE_NV_ENC_DEVICE_TYPE_DIRECTX,
            None,
            fence,
            stream,
            self.config.chroma_packing,
            tuning,
        )?;
        session.watch_device(lost::probe(self.compute.as_deref(), &self.gpu));
        Ok(session)
    }
    /// [`Self::probe_focus`] once the stream session is closed: the probe
    /// session is left in its place.
    fn probe_session(
        &mut self,
        stream: &Negotiated,
        tuning: &Tuning,
    ) -> Result<crate::amf::focus::Probe> {
        use crate::amf::focus::Probe;
        let session = match self.open_session(stream, tuning) {
            Ok(session) if session.block_stats => session,
            Ok(session) => {
                return Ok(Probe::unsupported(
                    Reason::CodecUnsupported,
                    no_block_stats(session.api),
                ));
            }
            Err(error) => {
                return Ok(Probe::unsupported(
                    Reason::CodecUnsupported,
                    format!("NVENC refused a session with the QP delta map: {error:#}"),
                ));
            }
        };
        let (columns, rows) = encoder_focus::grid(
            self.config.codec,
            self.session.stream.width,
            self.session.stream.height,
        );
        self.session = session;
        self.answers.clear();
        let measured = self.probe_frames((columns, rows));
        self.focus.fixed = None;
        self.probing = false;
        self.asked.clear();
        measured?;
        Ok(probe_verdict(
            self.config.codec,
            std::mem::take(&mut self.answers),
        ))
    }
    fn probe_frames(&mut self, blocks: (u32, u32)) -> Result<()> {
        use crate::amf::focus::{PROBE_FRAMES, PROBE_WARMUP};
        let bitrate = self.config.bitrate_kbps;
        for frame in 0..PROBE_WARMUP + 2 * PROBE_FRAMES {
            self.focus.fixed = encoder_focus::feedback::probe_map(blocks, frame);
            self.probing = self.focus.fixed.is_some();
            let image = crate::amf::focus::probe_picture(
                &self.gpu,
                self.config.width,
                self.config.height,
                frame,
            )?;
            let started = Instant::now();
            let mut idr = self
                .encode_gpu(&image, frame == 0, bitrate)?
                .iter()
                .any(|encoded| encoded.idr);
            while self.pending() {
                anyhow::ensure!(
                    started.elapsed() < Duration::from_secs(2),
                    "focus probe frame {frame} was not encoded within two seconds"
                );
                let polled = self.poll()?;
                idr |= polled.iter().any(|encoded| encoded.idr);
                if polled.is_empty() && self.pending() {
                    std::thread::sleep(Duration::from_millis(1));
                }
            }
            anyhow::ensure!(
                !idr || frame == 0,
                "focus probe frame {frame} came out as a keyframe"
            );
        }
        Ok(())
    }
}

/// Why the probe has no block QP statistics to read: a driver too old for
/// them, or a GPU that has none under any driver (an RTX 2070 SUPER reports
/// `NV_ENC_CAPS_OUTPUT_BLOCK_STATS` 0 on driver 621.24).
pub(super) fn no_block_stats(api: ApiVersion) -> &'static str {
    if api.block_stats() {
        "this NVIDIA GPU's NVENC reports no block QP statistics, so ROI cannot be verified"
    } else {
        "this NVENC driver returns no block QP statistics (API 12.1, NVIDIA driver 531.61 or newer), so ROI cannot be verified"
    }
}
