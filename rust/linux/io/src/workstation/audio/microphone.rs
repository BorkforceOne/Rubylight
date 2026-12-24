//! Synchronous delivery of one 5 ms controller block to the private source.
//! A clear, expiry or missed cycle leaves silence, never deferred microphone data.
use super::{Connection, FRAMES, MIC, RATE, WorkstationMedia, pw};
use anyhow::{Result, ensure};
use butterpollo_media_policy::workstation::playback::BLOCK_EXPIRY;
use rustix::event::{PollFd, PollFlags, poll};
use std::{
    sync::{Arc, Condvar, Mutex, PoisonError},
    time::{Duration, Instant},
};
use zeroize::Zeroize;

pub(super) struct Microphone {
    stream: pw::Stream,
    voice: Arc<Voice>,
}
struct Voice {
    connection: Arc<Connection>,
    block: Mutex<Block>,
    consumed: Condvar,
}
struct Block {
    pcm: [i16; FRAMES],
    pending: bool,
    delivered: bool,
    deadline: Instant,
    topology: u64,
    fence: Option<Arc<WorkstationMedia>>,
}
impl Block {
    fn clear(&mut self) {
        self.pcm.zeroize();
        self.pending = false;
    }
    // The calling worker waits for us, so it cannot drain a revocation
    // until this exact block is either consumed or cancelled.
    fn permitted(&self) -> bool {
        self.fence.as_ref().is_some_and(|fence| {
            let mut fd = [PollFd::new(fence.as_ref(), PollFlags::IN)];
            matches!(poll(&mut fd, Some(&Default::default())), Ok(0))
        })
    }
}
impl Drop for Block {
    fn drop(&mut self) {
        self.clear();
    }
}

impl pw::Samples for Voice {
    fn process(&self, out: &mut [f32], _: usize, _: u64) {
        out.fill(0.);
        let Ok(mut block) = self.block.try_lock() else {
            return;
        };
        if !block.pending {
            return;
        }
        if out.len() == FRAMES
            && Instant::now() < block.deadline
            && self.connection.topology() == block.topology
            && !self.connection.broken()
            && block.permitted()
        {
            for (to, &from) in out.iter_mut().zip(&block.pcm) {
                *to = f32::from(from) / 32768.;
            }
            block.delivered = true;
        }
        block.clear();
        self.consumed.notify_one();
    }
}
impl Microphone {
    pub fn open(connection: &Arc<Connection>) -> Result<Self> {
        let voice = Arc::new(Voice {
            connection: connection.clone(),
            block: Mutex::new(Block {
                pcm: [0; FRAMES],
                pending: false,
                delivered: false,
                deadline: Instant::now(),
                topology: 0,
                fence: None,
            }),
            consumed: Condvar::new(),
        });
        let stream = connection.stream(
            pw::Open {
                kind: pw::Kind::Microphone,
                target: Some(MIC),
                name: "Work microphone",
                rate: RATE,
                positions: &[2],
                latency_frames: FRAMES as u32,
            },
            voice.clone(),
        )?;
        Ok(Self { stream, voice })
    }
    pub fn check(&self) -> Result<()> {
        self.stream.check()
    }
    pub fn send(
        &self,
        samples: &[i16],
        started: Instant,
        allowed: &dyn Fn() -> bool,
        fence: &Arc<WorkstationMedia>,
    ) -> Result<bool> {
        let mut block = self
            .voice
            .block
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if samples.is_empty() {
            block.clear();
            return Ok(true);
        }
        ensure!(samples.len() == FRAMES, "invalid Work microphone block");
        let now = Instant::now();
        if started > now || now.duration_since(started) >= BLOCK_EXPIRY || !self.stream.streaming()
        {
            return Ok(false);
        }
        block.topology = self.voice.connection.topology();
        if !allowed() {
            return Ok(false);
        }
        let bound = block.fence.get_or_insert_with(|| fence.clone());
        ensure!(
            Arc::ptr_eq(bound, fence),
            "Work microphone authority changed"
        );
        // A scheduled wake and the graph can both arrive just after the
        // nominal cycle boundary. The caller cancels an unclaimed block
        // under this lock, and the callback enforces the original expiry.
        block.deadline = started + BLOCK_EXPIRY;
        let deadline = block.deadline.min(now + Duration::from_millis(5));
        block.pcm.copy_from_slice(samples);
        block.pending = true;
        block.delivered = false;
        let (mut block, _) = self
            .voice
            .consumed
            .wait_timeout_while(
                block,
                deadline.saturating_duration_since(Instant::now()),
                |b| b.pending,
            )
            .unwrap_or_else(PoisonError::into_inner);
        block.clear();
        Ok(block.delivered && allowed())
    }
}
