//! Work-only WebRTC. Every visit owns its own ICE credentials, UDP socket,
//! DTLS state and ordered channels. There is deliberately no game session,
//! guest registry, physical input sink, or host audio route in this module.
use crate::{
    ice_resilience::{TrickleCandidate, collect_local_candidates, parse_trickle_candidate},
    sdp,
};
use anyhow::{Context, Result, bail, ensure};
use butterpollo_session::workstation::{
    Attachment,
    presentation::{bridge::AccessUnit, feed::input::Event as Key},
};
use butterpollo_stream::workstation::services::{BrowserPeers, BrowserSession, browser_addresses};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    net::{IpAddr, SocketAddr, UdpSocket},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, SyncSender},
    },
    time::{Duration, Instant},
};
use str0m::{
    Event, IceConnectionState, Input, Output, Rtc,
    change::{SdpAnswer, SdpPendingOffer},
    channel::{ChannelConfig, ChannelId, Reliability},
    media::{Direction, Frequency, MediaKind, MediaTime, Mid, Pt},
    net::{Protocol, Receive},
};

const CONTROL: &str = "work-control";
pub struct Peers {
    bind: IpAddr,
    visits: Mutex<HashMap<u64, Peer>>,
}
impl Peers {
    pub fn new(bind: IpAddr) -> Self {
        Self {
            bind,
            visits: Mutex::default(),
        }
    }
}
struct Peer {
    session: BrowserSession,
    signals: SyncSender<Value>,
    video: SyncSender<Arc<[u8]>>,
    ready: Arc<AtomicBool>,
    need_idr: Arc<AtomicBool>,
}
impl Drop for Peer {
    fn drop(&mut self) {
        self.session.connected.store(false, Ordering::Release);
    }
}

impl BrowserPeers for Peers {
    fn signal(
        &self,
        visit: u64,
        session: BrowserSession,
        message: &Value,
    ) -> Result<Option<Value>> {
        let visits = self
            .visits
            .lock()
            .map_err(|_| anyhow::anyhow!("peer registry unavailable"))?;
        ensure!(visit != 0 && (session.current)());
        let kind = message["type"].as_str().context("missing Work signal")?;
        if kind == "work-attach" {
            ensure!(visits.len() < 32 && !visits.contains_key(&visit));
            drop(visits);
            let (mut driver, offer) = Driver::open(self.bind)?;
            let (signals, rx) = mpsc::sync_channel(64);
            let (video, frames) = mpsc::sync_channel(3);
            let ready = Arc::new(AtomicBool::new(false));
            let need_idr = Arc::new(AtomicBool::new(true));
            let peer = Peer {
                session: session.clone(),
                signals,
                video,
                ready: ready.clone(),
                need_idr: need_idr.clone(),
            };
            std::thread::Builder::new()
                .name("work-webrtc".into())
                .spawn(move || {
                    let _ = driver.run(&session, rx, frames, &ready, &need_idr);
                    session.connected.store(false, Ordering::Release);
                    (session.release)();
                })?;
            let mut visits = self
                .visits
                .lock()
                .map_err(|_| anyhow::anyhow!("peer registry unavailable"))?;
            ensure!(visits.len() < 32 && !visits.contains_key(&visit) && (peer.session.current)());
            visits.insert(visit, peer);
            return Ok(Some(json!({"type":"offer","sdp":offer})));
        }
        let peer = visits.get(&visit).context("unknown Work visit")?;
        ensure!(
            peer.session.member == session.member
                && peer.session.control == session.control
                && (peer.session.current)()
        );
        match kind {
            "answer" | "ice-candidate" => peer
                .signals
                .try_send(message.clone())
                .map_err(|_| anyhow::anyhow!("Work signalling stopped"))?,
            "work-switch-presentation" if message["presentation_id"] == "apps" => {}
            _ => bail!("unsupported Work signal"),
        }
        Ok(None)
    }
    fn alive(&self, visit: u64) -> bool {
        self.visits.lock().is_ok_and(|peers| {
            peers.get(&visit).is_some_and(|p| {
                p.session.connected.load(Ordering::Acquire) && (p.session.current)()
            })
        })
    }
    fn pending(&self, member: &Attachment) -> bool {
        self.visits.lock().is_ok_and(|peers| {
            peers
                .values()
                .any(|p| &p.session.member == member && p.session.connected.load(Ordering::Acquire))
        })
    }
    fn video(&self, member: &Attachment, unit: &AccessUnit) -> bool {
        let Ok(peers) = self.visits.lock() else {
            return false;
        };
        let mut request = false;
        let mut data = None;
        for peer in peers.values().filter(|p| {
            &p.session.member == member && p.ready.load(Ordering::Acquire) && (p.session.current)()
        }) {
            if !unit.idr && peer.need_idr.load(Ordering::Acquire) {
                request = true;
                continue;
            }
            let bytes = data.get_or_insert_with(|| Arc::<[u8]>::from(unit.bytes.as_slice()));
            if unit.idr {
                peer.need_idr.store(false, Ordering::Release);
            }
            if peer.video.try_send(bytes.clone()).is_err() {
                peer.need_idr.store(true, Ordering::Release);
                request = true;
            }
        }
        request
    }
    fn close(&self, visit: u64) {
        self.visits
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&visit);
    }
    fn interrupt(&self) {
        self.visits
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clear();
    }
}

struct Driver {
    rtc: Rtc,
    socket: UdpSocket,
    local: SocketAddr,
    pending: Option<SdpPendingOffer>,
    video: Mid,
    input: Option<ChannelId>,
    controls: Vec<ChannelId>,
    cursor: (u32, u32),
}
impl Driver {
    fn open(bind: IpAddr) -> Result<(Self, String)> {
        let socket = UdpSocket::bind((bind, 0))?;
        socket.set_nonblocking(true)?;
        let port = socket.local_addr()?.port();
        let ips = browser_addresses(bind);
        let local = SocketAddr::new(*ips.first().context("no Work media interface")?, port);
        let mut rtc = sdp::rtc_config(&sdp::OfferSpec {
            video: sdp::VideoMode {
                codec: sdp::VideoCodec::H264,
                width: 1280,
                height: 720,
                fps: 30,
                hdr: false,
                bitrate_kbps: 8000,
            },
            audio: sdp::AudioMode::stereo(),
            rtx: true,
        })?
        .build(Instant::now());
        let candidates = collect_local_candidates(local, &ips);
        ensure!(!candidates.is_empty());
        for c in candidates {
            rtc.add_local_candidate(c);
        }
        let mut api = rtc.sdp_api();
        let video = api.add_media(
            MediaKind::Video,
            Direction::SendOnly,
            Some("work-video".into()),
            Some("video".into()),
            None,
        );
        api.add_channel_with_config(ChannelConfig {
            label: CONTROL.into(),
            ordered: true,
            reliability: Reliability::Reliable,
            ..Default::default()
        });
        let (offer, pending) = api.apply().context("Work negotiation unavailable")?;
        Ok((
            Self {
                rtc,
                socket,
                local,
                pending: Some(pending),
                video,
                input: None,
                controls: vec![],
                cursor: (0, 0),
            },
            offer.to_sdp_string(),
        ))
    }
    fn signal(&mut self, message: &Value) -> Result<()> {
        match message["type"].as_str() {
            Some("answer") => {
                let pending = self.pending.take().context("repeated Work answer")?;
                let answer =
                    SdpAnswer::from_sdp_string(message["sdp"].as_str().context("missing answer")?)?;
                self.rtc.sdp_api().accept_answer(pending, answer)?;
            }
            Some("ice-candidate") => {
                let raw = message["candidate"]["candidate"]
                    .as_str()
                    .context("missing candidate")?;
                if let TrickleCandidate::Candidate(c) = parse_trickle_candidate(raw) {
                    self.rtc.add_remote_candidate(c);
                }
            }
            _ => bail!("invalid Work signal"),
        }
        Ok(())
    }
    fn run(
        &mut self,
        s: &BrowserSession,
        signals: mpsc::Receiver<Value>,
        frames: mpsc::Receiver<Arc<[u8]>>,
        ready: &AtomicBool,
        key: &AtomicBool,
    ) -> Result<()> {
        let start = Instant::now();
        let mut buf = vec![0u8; 65536];
        self.cursor = (s.size.0 / 2, s.size.1 / 2);
        while self.rtc.is_alive() && s.connected.load(Ordering::Acquire) && (s.current)() {
            ensure!(ready.load(Ordering::Acquire) || start.elapsed() < Duration::from_secs(30));
            for msg in signals.try_iter().take(16) {
                self.signal(&msg)?;
            }
            for _ in 0..32 {
                let (n, from) = match self.socket.recv_from(&mut buf) {
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => break,
                    other => other?,
                };
                if let Ok(receive) = Receive::new(Protocol::Udp, from, self.local, &buf[..n]) {
                    let input = Input::Receive(Instant::now(), receive);
                    if self.rtc.accepts(&input) {
                        self.rtc.handle_input(input)?;
                    }
                }
            }
            let now = Instant::now();
            self.rtc.handle_input(Input::Timeout(now))?;
            if let Ok(bytes) = frames.try_recv() {
                ensure!((s.current)());
                let time = MediaTime::new(
                    (now.duration_since(start).as_micros() * 90 / 1000) as u64,
                    Frequency::NINETY_KHZ,
                );
                self.rtc
                    .writer(self.video)
                    .context("missing Work video")?
                    .write(Pt::new_with_value(sdp::VIDEO_PT), now, time, bytes)?;
            }
            loop {
                match self.rtc.poll_output()? {
                    Output::Timeout(_) => break,
                    Output::Transmit(packet) => {
                        ensure!(s.connected.load(Ordering::Acquire) && (s.current)());
                        self.socket.send_to(&packet.contents, packet.destination)?;
                    }
                    Output::Event(Event::Connected) => ready.store(true, Ordering::Release),
                    Output::Event(Event::KeyframeRequest(_)) => key.store(true, Ordering::Release),
                    Output::Event(Event::ChannelOpen(id, label)) => {
                        let mut channel = self.rtc.channel(id).context("missing channel")?;
                        ensure!(channel.config().is_some_and(
                            |c| c.ordered && matches!(c.reliability, Reliability::Reliable)
                        ));
                        match label.as_str() {
                            CONTROL if self.controls.len() < 2 => {
                                self.controls.push(id);
                                ensure!(channel.write(false, br#"{"type":"work-ready"}"#)?);
                            }
                            "input" if s.control && self.input.is_none() => self.input = Some(id),
                            _ => bail!("unapproved Work channel"),
                        }
                    }
                    Output::Event(Event::ChannelData(d)) => {
                        ensure!(!d.binary && d.data.len() <= 4096 && (s.current)());
                        let text = std::str::from_utf8(&d.data)?;
                        if s.control && self.input == Some(d.id) {
                            self.input(s, text)?;
                        } else {
                            ensure!(self.controls.contains(&d.id));
                            let msg: Value = serde_json::from_str(text)?;
                            match msg["type"].as_str() {
                                Some("request-keyframe") => key.store(true, Ordering::Release),
                                Some("release-input") if s.control => {
                                    ensure!((s.input)(Key::Release, None))
                                }
                                _ => bail!("unsupported Work control"),
                            }
                        }
                    }
                    Output::Event(
                        Event::ChannelClose(_)
                        | Event::IceConnectionStateChange(IceConnectionState::Disconnected),
                    ) => return Ok(()),
                    _ => {}
                }
            }
            std::thread::sleep(Duration::from_millis(3));
        }
        Ok(())
    }
    fn input(&mut self, s: &BrowserSession, text: &str) -> Result<()> {
        use butterpollo_session::webrtc::input::{InputMessage as Msg, parse};
        let (w, h) = (s.size.0 - 1, s.size.1 - 1);
        let (x, y) = self.cursor;
        let event = match parse(text)? {
            Msg::Key { code, down } => Key::Key {
                code: usage(&code).context("unsupported key")?,
                down,
            },
            Msg::MouseMove { dx, dy } => {
                self.cursor = (
                    (f64::from(x) + dx).round().clamp(0., w.into()) as u32,
                    (f64::from(y) + dy).round().clamp(0., h.into()) as u32,
                );
                Key::Move {
                    x: self.cursor.0,
                    y: self.cursor.1,
                }
            }
            Msg::MousePosition { x, y } => {
                ensure!((0.0..=1.0).contains(&x) && (0.0..=1.0).contains(&y));
                self.cursor = (
                    (x * f64::from(w)).round() as u32,
                    (y * f64::from(h)).round() as u32,
                );
                Key::Move {
                    x: self.cursor.0,
                    y: self.cursor.1,
                }
            }
            Msg::MouseButton { button, down } => Key::Button {
                x,
                y,
                button: button as u16 + 1,
                down,
            },
            Msg::Wheel { dx, dy } => {
                for (delta, horizontal) in [(dx, true), (-dy, false)] {
                    let delta = delta.round().clamp(-32767., 32767.) as i16;
                    if delta != 0 {
                        ensure!((s.input)(Key::Move { x, y }, Some((delta, horizontal))));
                    }
                }
                return Ok(());
            }
            Msg::Text { .. } => bail!("text injection unavailable"),
        };
        ensure!((s.input)(event, None));
        Ok(())
    }
}

fn usage(code: &str) -> Option<u16> {
    use butterpollo_input_policy::hid_keymap::{HidKey, resolve};
    let (vk, ext) = butterpollo_session::webrtc::input::virtual_key(code)?;
    if let Some(HidKey::Keyboard(k)) = resolve(vk, 0, ext) {
        return Some(k.into());
    }
    match code.as_bytes() {
        [b'K', b'e', b'y', c @ b'A'..=b'Z'] => Some(u16::from(c - b'A') + 4),
        [b'D', b'i', b'g', b'i', b't', c @ b'1'..=b'9'] => Some(u16::from(c - b'1') + 0x1e),
        b"Digit0" => Some(0x27),
        _ => [
            "Minus",
            "Equal",
            "BracketLeft",
            "BracketRight",
            "Backslash",
            "IntlHash",
            "Semicolon",
            "Quote",
            "Backquote",
            "Comma",
            "Period",
            "Slash",
        ]
        .iter()
        .position(|k| *k == code)
        .map(|p| 0x2d + p as u16),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn workstation_offer_negotiates_only_video_and_sctp_and_rejects_replay() {
        use sdp::testing::{answer, client, spec};
        let spec = spec(sdp::VideoCodec::H264, false);
        let mut browser = client(&spec, "127.0.0.1:56000".parse().unwrap());
        let (mut driver, offer) = Driver::open("127.0.0.1".parse().unwrap()).unwrap();
        assert!(
            offer.contains("m=video")
                && offer.contains("m=application")
                && !offer.contains("m=audio")
        );
        let msg = json!({"type":"answer","sdp":answer(&mut browser,&offer)});
        driver.signal(&msg).unwrap();
        assert!(driver.signal(&msg).is_err());
        assert!(driver.signal(&json!({"type":"launch"})).is_err());
        let addr = driver.local;
        drop(driver);
        assert!(UdpSocket::bind(addr).is_ok());
    }
    #[test]
    fn workstation_input_is_keyboard_page_only() {
        assert_eq!(usage("KeyA"), Some(4));
        assert_eq!(usage("Digit1"), Some(30));
        assert_eq!(usage("AudioVolumeMute"), None);
        assert_eq!(usage("Unknown"), None);
    }
}
