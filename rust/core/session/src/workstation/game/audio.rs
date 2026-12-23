//! Background game sound follows its one approved window. Only the worker
//! can provide an encoded packet. A failed route ends the feed, so there is
//! no opportunity to substitute a desktop mix or restart the RTP counter.
//! Sound that a busy PC delivers late is left out and ends nothing.

use super::{
    AccessUnit, Coordinator, CoordinatorError, GameWindow, ProviderError, Step, WindowSource,
    WorkstationProvider, unavailable,
};
use butterpollo_crypto::aead_media::MediaSuite;
use butterpollo_media_policy::{audio::OpusLayout, packet::AudioPacketizer};
use std::{
    sync::atomic::Ordering,
    time::{Duration, Instant},
};
use zeroize::Zeroizing;

pub(in crate::workstation) const MAX_BYTES: usize = 1276;
/// Older sound is left out.
pub(in crate::workstation) const EXPIRY: Duration = Duration::from_millis(50);

/// The worker receives only these two negotiated stereo Opus settings.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Format {
    packet_ms: u8,
    high_quality: bool,
}

/// One Opus frame from the pinned process. Keep its capture age through
/// worker IPC. No plaintext accessor outside the workstation.
pub struct Packet {
    pub(in crate::workstation) format: Format,
    pub(in crate::workstation) captured: Instant,
    /// How old the oldest sound was that the capture dropped before this packet, or zero.
    pub(in crate::workstation) skipped: Duration,
    pub(in crate::workstation) bytes: Zeroizing<Vec<u8>>,
}

impl Format {
    pub fn new(packet_ms: u8, high_quality: bool) -> Result<Self, ProviderError> {
        if !matches!(packet_ms, 5 | 10 | 20) {
            return Err(ProviderError::Unavailable);
        }
        Ok(Self {
            packet_ms,
            high_quality,
        })
    }

    pub fn packet_ms(self) -> u8 {
        self.packet_ms
    }

    pub fn high_quality(self) -> bool {
        self.high_quality
    }

    pub fn frames(self) -> usize {
        usize::from(self.packet_ms) * 48
    }

    pub fn layout(self) -> Result<OpusLayout, ProviderError> {
        let mut layout = OpusLayout::select(2, self.high_quality, None)
            .map_err(|_| ProviderError::Unavailable)?;
        // At 512 kbit/s a 20 ms CBR packet would need Opus padding and a
        // different frame-count code. Stay within one unpadded frame.
        layout.bitrate = layout
            .bitrate
            .min(MAX_BYTES as i32 * 8000 / i32::from(self.packet_ms));
        Ok(layout)
    }

    /// Sound that is too old to play passes as well. The host leaves it out and logs it.
    pub fn packet(self, captured: Instant, opus: Vec<u8>) -> Result<Packet, ProviderError> {
        let bytes = Zeroizing::new(opus);
        // RFC 6716 §3.1. Require one CELT frame of the negotiated duration.
        // Bandwidth and stereo coding may change with the source material.
        let toc = match self.packet_ms {
            5 => 0x88,
            10 => 0x90,
            20 => 0x98,
            _ => return Err(ProviderError::Unavailable),
        };
        if !(2..=MAX_BYTES).contains(&bytes.len()) || bytes[0] & 0x9b != toc {
            return Err(ProviderError::Unavailable);
        }
        if captured > Instant::now() {
            return Err(ProviderError::Unavailable);
        }
        Ok(Packet {
            format: self,
            captured,
            skipped: Duration::ZERO,
            bytes,
        })
    }
}

impl Packet {
    /// The capture had to drop older sound before this packet, the first of it `skipped` old.
    pub fn after(self, skipped: Duration) -> Self {
        Self { skipped, ..self }
    }
}

pub(super) struct Sender {
    packetizer: AudioPacketizer,
    packets: Vec<Vec<u8>>,
}

/// When the host asks for sound again. The worker has one thread for the pictures and for these
/// questions, and it checks its routes around each of them. So ask when Windows has delivered
/// the next sound, not all the time.
pub(super) struct Rhythm {
    due: Instant,
    heard: Option<Instant>,
}

impl Rhythm {
    /// Windows delivers a process's sound this often.
    const PERIOD: Duration = Duration::from_millis(10);
    /// The worker looks for it every 2 ms and then encodes it.
    const READY: Duration = Duration::from_millis(3);
    /// It was not there yet.
    const AGAIN: Duration = Duration::from_millis(2);
    /// Nothing plays. The first sound may come this much later.
    const QUIET: Duration = Duration::from_millis(10);

    pub(super) fn new(now: Instant) -> Self {
        Self {
            due: now,
            heard: None,
        }
    }

    pub(super) fn due(&self) -> Instant {
        self.due
    }

    /// `first` is when the first packet of the answer was captured, `packet` how long one is.
    pub(super) fn answered(&mut self, now: Instant, first: Option<Instant>, packet: Duration) {
        if let Some(first) = first {
            self.heard = Some(now);
            // A packet longer than the period is whole only after a later delivery.
            let whole = first + packet.saturating_sub(Self::PERIOD);
            let next = whole + packet.max(Self::PERIOD) + Self::READY;
            self.due = next.max(now + Self::AGAIN);
            return;
        }
        let plays = self
            .heard
            .is_some_and(|heard| now.duration_since(heard) < (packet + Self::PERIOD) * 2);
        self.due = now + if plays { Self::AGAIN } else { Self::QUIET };
    }
}

impl<S: WindowSource<Encoded = AccessUnit>, P, A> GameWindow<S, P, A> {
    /// How old the first sound was that this stream left out, if it left any out.
    pub fn late_sound(&self) -> Option<Duration> {
        self.late_sound
    }

    /// When to ask for sound again. Asking earlier is allowed and takes time from the pictures.
    pub fn sound_due(&self) -> Instant {
        self.rhythm.due()
    }

    /// Poll the same authenticated worker as video. An idle source, late sound
    /// or a missing first picture emits nothing. No microphone or Work audio
    /// permission is implied. The caller must enqueue the whole batch, which is
    /// all the sound that was ready.
    pub fn poll_audio<H: WorkstationProvider>(
        &mut self,
        host: &mut Coordinator<H>,
        send: impl FnOnce(&[Vec<u8>]) -> bool,
    ) -> Result<bool, CoordinatorError> {
        let result = self.audio_live(host, send);
        self.finish_poll(result)
    }

    fn audio_live<H: WorkstationProvider>(
        &mut self,
        host: &mut Coordinator<H>,
        send: impl FnOnce(&[Vec<u8>]) -> bool,
    ) -> Result<bool, CoordinatorError> {
        let session = &self.session;
        let n = &session.config;
        if session.stopping() || session.roams() != 0 {
            return Err(CoordinatorError::NotOwned);
        }
        if n.encryption & 4 == 0 || !n.audio_aead || n.audio_channels != 2 || n.audio_codec > 1 {
            return Err(unavailable());
        }
        let format =
            Format::new(n.audio_packet_ms, n.audio_quality).map_err(CoordinatorError::Provider)?;
        let mut sound = self.feed.game_audio(host, &self.receiver, format)?;
        self.rhythm.answered(
            Instant::now(),
            sound.first().map(|packet| packet.captured),
            Duration::from_millis(format.packet_ms().into()),
        );
        if sound.iter().any(|packet| packet.format != format) {
            return Err(unavailable());
        }
        // Before it takes a place in the RTP count.
        sound.retain(|packet| {
            let age = packet.captured.elapsed();
            let late = age >= EXPIRY;
            let left_out = packet.skipped.max(if late { age } else { Duration::ZERO });
            if !left_out.is_zero() {
                self.late_sound.get_or_insert(left_out);
            }
            !late
        });
        if sound.is_empty() {
            return Ok(false);
        }
        let sender = self.audio.get_or_insert_with(|| {
            let suite = if n.uses_chacha20() {
                MediaSuite::ChaCha20Poly1305
            } else {
                MediaSuite::Aes128Gcm
            };
            let mut packetizer = AudioPacketizer::with_aead(
                session.launch.key,
                session.launch.key_id,
                suite,
                u32::from(format.packet_ms()),
            );
            // The AEAD sealer has its own key schedule.
            packetizer.key.fill(0);
            Sender {
                packetizer,
                packets: Vec::new(),
            }
        });
        sender.packetizer.set_redundant(
            n.audio_redundancy && session.audio_redundancy_active.load(Ordering::Relaxed),
        );
        // One packet's room is reused for the next batch.
        let mut sealed = std::mem::take(&mut sender.packets);
        let mut ends = Vec::with_capacity(sound.len());
        for packet in &sound {
            sender
                .packetizer
                .encode_into(&packet.bytes, &mut sealed)
                .map_err(|_| unavailable())?;
            sender.packets.append(&mut sealed);
            ends.push(sender.packets.len());
        }
        self.feed.recheck_game_audio(host, &self.receiver)?;
        if session.stopping() || session.roams() != 0 {
            return Err(unavailable());
        }
        // Lost on the way like any packet. The picture goes on.
        let late = sound.iter().take_while(|packet| packet.late()).count();
        let in_time = &sender.packets[late.checked_sub(1).map_or(0, |last| ends[last])..];
        if in_time.is_empty() {
            return Ok(false);
        }
        if !send(in_time) {
            return Err(unavailable());
        }
        self.feed.opening.sent(Step::Sound);
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_fresh_single_negotiated_opus_frame_can_cross_the_worker_pipe() {
        let format = Format::new(5, false).unwrap();
        let now = Instant::now();
        for bytes in [
            vec![],
            vec![0xec],
            vec![0xf4, 1],
            vec![0x84, 1],
            vec![0xed, 1, 2],
            vec![0xee, 1, 2],
            vec![0xef, 1, 2],
            vec![0xec; MAX_BYTES + 1],
        ] {
            assert!(format.packet(now, bytes).is_err());
        }
        assert!(
            format
                .packet(now + Duration::from_secs(5), vec![0xec, 1])
                .is_err()
        );
        assert!(
            format.packet(now - EXPIRY, vec![0xec, 1]).is_ok(),
            "late sound is no fault"
        );
        assert!(format.packet(now - EXPIRY, vec![0xf4, 1]).is_err());
        for toc in [0x88, 0x8c, 0xa8, 0xcc, 0xe8, 0xec] {
            assert!(format.packet(Instant::now(), vec![toc; MAX_BYTES]).is_ok());
        }
    }

    #[test]
    fn stereo_frames_match_the_request_across_all_opus_toc_values() {
        for ms in 0..=u8::MAX {
            if !matches!(ms, 5 | 10 | 20) {
                assert!(Format::new(ms, false).is_err());
                continue;
            }
            for quality in [false, true] {
                let format = Format::new(ms, quality).unwrap();
                let layout = format.layout().unwrap();
                assert_eq!((layout.channels, layout.streams, layout.coupled), (2, 1, 1));
                assert_eq!(format.frames(), usize::from(ms) * 48);
                assert_eq!(
                    layout.bitrate,
                    match (quality, ms) {
                        (false, _) => 96_000,
                        (true, 20) => 510_400,
                        _ => 512_000,
                    }
                );
                for toc in 0..=u8::MAX {
                    let config = toc >> 3;
                    let expected = config >= 16
                        && toc & 3 == 0
                        && [0, 5, 10, 20][usize::from(config % 4)] == ms;
                    assert_eq!(
                        format.packet(Instant::now(), vec![toc, 1]).is_ok(),
                        expected,
                        "duration {ms} toc {toc}"
                    );
                }
            }
        }
    }

    /// A question holds up the pictures for about this long, in microseconds.
    const QUESTION: u64 = 1000;

    /// One second of a game's sound on its way from Windows to the host.
    #[derive(Default)]
    struct Second {
        questions: u32,
        packets: u32,
        /// How long the first sound after silence waited after it was whole, in microseconds.
        first: u64,
        /// The same for the slowest packet after it.
        waited: u64,
    }

    /// Windows delivers every 10 ms, `phase` microseconds after the host's first question.
    fn second(packet: u64, plays: bool, phase: u64) -> Second {
        let start = Instant::now();
        let at = |us| start + Duration::from_micros(us);
        let mut rhythm = Rhythm::new(start);
        let mut heard = Second::default();
        let (mut buffered, mut oldest, mut busy) = (0, 0, 0);
        let mut ready: Vec<(u64, u64)> = Vec::new();
        for now in (0..1_000_000).step_by(100) {
            if plays && now % 10_000 == phase {
                buffered += 10_000;
            }
            // The sound's own thread.
            if now % 2_000 == 0 {
                while buffered >= packet {
                    buffered -= packet;
                    ready.push((oldest, now));
                    oldest = (oldest + packet).min(now);
                }
                if buffered == 0 {
                    oldest = now;
                }
            }
            if now < busy || at(now) < rhythm.due() {
                continue;
            }
            heard.questions += 1;
            busy = now + QUESTION;
            let first = ready.first().map(|&(captured, _)| at(captured));
            rhythm.answered(at(now), first, Duration::from_micros(packet));
            let silent = heard.packets == 0;
            for (_, whole) in ready.drain(..) {
                heard.packets += 1;
                let slowest = if silent {
                    &mut heard.first
                } else {
                    &mut heard.waited
                };
                *slowest = (*slowest).max(now - whole);
                // The route is checked once more before they go out.
                busy = now + 2 * QUESTION;
            }
        }
        heard
    }

    #[test]
    fn sound_costs_one_question_for_each_delivery_and_comes_at_once() {
        for (packet, came) in [(5_000, 200), (10_000, 100), (20_000, 50)] {
            for phase in (0..10_000).step_by(100) {
                let heard = second(packet, true, phase);
                let seen = format!(
                    "{packet} us from {phase} us on: {} questions, {} packets, first {} us, \
                     waited {} us",
                    heard.questions, heard.packets, heard.first, heard.waited
                );
                assert!(heard.packets + 2 >= came, "{seen}");
                assert!(heard.questions <= 101, "{seen}");
                let within = |us, limit| Duration::from_micros(us) <= limit;
                assert!(within(heard.waited, Rhythm::READY), "{seen}");
                // Nobody knows when silence ends, so only the first sound may take a pause.
                assert!(within(heard.first, Rhythm::QUIET), "{seen}");
            }
        }
    }

    #[test]
    fn silence_is_asked_about_less_often_than_pictures_are_due() {
        let heard = second(5_000, false, 0);
        assert_eq!(heard.packets, 0);
        assert!(heard.questions <= 101, "{} questions", heard.questions);
    }

    #[test]
    fn a_late_packet_is_looked_for_again_soon_and_a_pause_ends_that() {
        let ms = Duration::from_millis;
        let start = Instant::now();
        let mut rhythm = Rhythm::new(start);
        rhythm.answered(start, Some(start), ms(5));
        let expected = rhythm.due();
        assert_eq!(expected, start + ms(13));
        rhythm.answered(expected, None, ms(5));
        assert_eq!(rhythm.due(), expected + ms(2));
        let later = start + ms(30);
        rhythm.answered(later, None, ms(5));
        assert_eq!(rhythm.due(), later + ms(10));
        // A host that was busy asks again at once, and not in the same moment.
        rhythm.answered(later, Some(start), ms(5));
        assert_eq!(rhythm.due(), later + ms(2));
    }
}
