//! Packet framing, FEC-aware size limits and warnings shared by the Vulkan encoders.
use crate::encoded::Encoded;
use crate::{WarningSink, pyrowave, rtsp::Negotiated};
use anyhow::{Context, Result, bail};
use std::time::{Duration, Instant};

pub fn interval(config: &Negotiated) -> pyrowave::Interval {
    // A pause must not buy a larger burst when capture resumes, including for
    // legacy clients without record framing or critical FEC.
    pyrowave::Interval::new(crate::framegen::Rate(config.fps_millihz()).period(), true)
}
/// Lets one line through per period, for the numbers of a warning whose text must stay fixed so
/// `Warnings` keeps it to one log line (a text that changes with every frame never dedups).
#[derive(Default)]
pub struct Notice {
    last: Option<Instant>,
}
impl Notice {
    pub fn due(&mut self, now: Instant, period: Duration) -> bool {
        if self.last.is_some_and(|at| now.duration_since(at) < period) {
            return false;
        }
        self.last = Some(now);
        true
    }
}
/// The text of the warning for a frame sent in index order though row order was asked for.
pub fn row_order_dropped_message(packet_size: usize) -> String {
    format!(
        "PyroWave row order was dropped for frames that do not fit the wire budget at a packet size of {packet_size}. Raise the bitrate or turn the client's beam racing off."
    )
}
/// The text of the warning for a frame over the transport limit.
pub fn frame_size_message(limit: usize) -> String {
    format!(
        "PyroWave frames were dropped: over the transport limit of {limit} bytes. Lower bitrate or resolution."
    )
}
/// What a frame's readout needs from its submission.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Plan {
    /// The bitstream budget the encode was given.
    pub budget: usize,
    pub kbps: u32,
    pub interval: Duration,
}

pub struct Framer<'a> {
    pub config: &'a Negotiated,
    pub critical_fec_percentage: u32,
    pub warnings: &'a dyn WarningSink,
    pub row_order_notice: &'a mut Notice,
    pub size_notice: &'a mut Notice,
}

impl Framer<'_> {
    /// Use the SDK's packet offsets until record mode has sliced out its sole packet.
    /// A repeated picture can then adjust its sequence before any framing is applied.
    pub fn frame(
        self,
        mut bytes: Vec<u8>,
        mut packets: impl ExactSizeIterator<Item = (usize, usize)>,
        plan: Plan,
        begin: Instant,
        captured: Instant,
        adjust_sequence: impl FnOnce(&mut [u8]) -> Result<()>,
    ) -> Result<Option<Encoded>> {
        let Plan {
            budget,
            kbps,
            interval,
        } = plan;
        let header_bytes = pyrowave::frame_header_bytes(self.config.capture_timing);
        let limit = pyrowave::max_frame_bytes_for_header_and_scheme(
            self.config.packet_size,
            self.config.pyrowave_records && self.critical_fec_percentage > 0,
            header_bytes,
            self.config.fec_scheme(),
        );
        let framing = if self.config.pyrowave_records {
            if packets.len() != 1 {
                bail!("record frame must be one codec packet");
            }
            let (offset, size) = packets.next().context("missing codec packet")?;
            let end = offset.checked_add(size).context("packet overflow")?;
            anyhow::ensure!(end <= bytes.len(), "invalid codec record range");
            // The record frame is the codec packet itself.
            if offset > 0 {
                bytes.copy_within(offset..end, 0);
            }
            bytes.truncate(size);
            adjust_sequence(&mut bytes)?;
            let scheme = self.config.fec_scheme();
            // Whole-frame GF(2^16) FEC protects every shard uniformly, so without beam-raced
            // row ordering there is no reason to run per-record segment-tree bin packing on the
            // session thread (sending the raw codec record buffer directly eliminates both the
            // O(N log B) framing pass and piece-by-piece shard copies at 1–8 Gbps).
            if scheme == crate::fec_gf16::FecScheme::Gf16 && !self.config.pyrowave_row_order {
                None
            } else {
                let payload = pyrowave::aligned_payload_for_header_and_scheme(
                    self.config.packet_size,
                    header_bytes,
                    scheme,
                );
                let framing = pyrowave::Framing::records_with_header(
                    &bytes,
                    payload,
                    limit,
                    self.config.pyrowave_row_order,
                    header_bytes,
                )?;
                let chosen = if framing.len() <= budget {
                    Some(framing)
                } else {
                    let minimum = self.config.min_fec.max(pyrowave::MIN_PARITY_SHARDS);
                    let packets = if scheme == crate::fec_gf16::FecScheme::Gf16 {
                        let slice =
                            crate::fec_gf16::slice_bytes(self.config.packet_size).unwrap_or(1);
                        let data = (framing.len() + header_bytes).div_ceil(slice);
                        let pct = pyrowave::gf16_whole_frame_fec_percentage(
                            self.critical_fec_percentage as usize,
                        );
                        let parity = crate::fec_gf16::Gf16Fec {
                            percentage: pct,
                            minimum,
                        }
                        .parity(data);
                        data + parity
                    } else {
                        // The framing pass left the layout; a picture that goes out
                        // whole is parsed.
                        let critical_shards = match framing.layout_for_header(payload, header_bytes)
                        {
                            Some(stored) => stored.critical_shards,
                            None => {
                                pyrowave::layout_with_header(
                                    framing.view(&bytes)?,
                                    payload,
                                    header_bytes,
                                )?
                                .critical_shards
                            }
                        };
                        (framing.len() + header_bytes).div_ceil(self.config.packet_size - 16)
                            + pyrowave::critical_parity_bound(
                                critical_shards,
                                self.critical_fec_percentage as usize,
                                minimum,
                            )
                    };
                    let allowance = (f64::from(kbps) * 125. * interval.as_secs_f64()) as usize;
                    if packets * (self.config.packet_size + pyrowave::WIRE_OVERHEAD) <= allowance {
                        Some(framing)
                    } else {
                        if self.config.pyrowave_row_order {
                            self.warnings.event(
                                "pyrowave_row_order",
                                &row_order_dropped_message(self.config.packet_size),
                                crate::EVENT_PERIOD,
                            );
                            if self
                                .row_order_notice
                                .due(Instant::now(), crate::EVENT_PERIOD)
                            {
                                tracing::warn!(
                                    "PyroWave row order dropped: {} bytes framed ({} unframed) against a budget of {budget} bytes and a wire allowance of {allowance} bytes",
                                    framing.len(),
                                    bytes.len()
                                );
                            }
                        }
                        // The codec's packet as it is.
                        None
                    }
                };
                // Framing that leaves the packet whole sends it as it is.
                chosen.filter(|framing| !framing.is_whole(&bytes))
            }
        } else {
            Some(pyrowave::Framing::container(&bytes, packets)?)
        };
        let encoded = picture(bytes, framing, begin, captured);
        if encoded.wire_len() > limit {
            self.warnings.event(
                "pyrowave_frame_size",
                &frame_size_message(limit),
                crate::EVENT_PERIOD,
            );
            if self.size_notice.due(Instant::now(), crate::EVENT_PERIOD) {
                tracing::warn!(
                    "PyroWave frame of {} bytes dropped over the transport limit of {limit}",
                    encoded.wire_len()
                );
            }
            // Its buffer goes back to the pool as it drops.
            return Ok(None);
        }
        Ok(Some(encoded))
    }
}

/// A PyroWave picture is independently decodable, including a cached repeat.
pub fn picture(
    bytes: Vec<u8>,
    framing: Option<pyrowave::Framing>,
    begin: Instant,
    captured: Instant,
) -> Encoded {
    Encoded {
        bytes,
        framing,
        unit: crate::encoded::Unit::Whole,
        idr: true,
        after_invalidation: false,
        ltr_marked: false,
        frame_cap_bytes: None,
        reencoded: false,
        frame_cap_target: None,
        latency: Some(begin.elapsed()),
        ready_at: Some(Instant::now()),
        presentation: Some(captured),
    }
}
