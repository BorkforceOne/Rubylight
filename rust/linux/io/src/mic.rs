//! The host end of a client's microphone: a virtual recording device that plays what arrives.
use crate::pw::{self, Kind, Open, Samples, Stream};
use anyhow::Result;
use butterpollo_session::mic::{Conceal, Playout, RATE};
use std::{
    collections::VecDeque,
    sync::{Arc, Condvar, Mutex, PoisonError},
    time::Duration,
};

/// 10 ms, a Moonlight microphone packet's half.
const PERIOD: usize = RATE / 100;

// A graph can override node.latency. Bound even an unexpected buffer request.
const MAX_PERIOD: usize = 8192;

struct Pending {
    samples: VecDeque<f32>,
    period: usize,
    wanted: bool,
}
impl Default for Pending {
    fn default() -> Self {
        Self {
            samples: VecDeque::with_capacity(2 * MAX_PERIOD),
            period: PERIOD,
            wanted: false,
        }
    }
}

#[derive(Default)]
struct Queue {
    pending: Mutex<Pending>,
    wanted: Condvar,
}
impl Samples for Queue {
    fn process(&self, samples: &mut [f32], channels: usize, _: u64) {
        let mut queue = self.pending.lock().unwrap_or_else(PoisonError::into_inner);
        queue.period = (samples.len() / channels).clamp(PERIOD, MAX_PERIOD);
        for frame in samples.chunks_exact_mut(channels) {
            frame.fill(queue.samples.pop_front().unwrap_or(0.));
        }
        queue.wanted = true;
        drop(queue);
        self.wanted.notify_one();
    }
}

impl Queue {
    fn wait(&self, timeout: Duration) -> bool {
        let queue = self.pending.lock().unwrap_or_else(PoisonError::into_inner);
        let (queue, _) = self
            .wanted
            .wait_timeout_while(queue, timeout, |q| !q.wanted)
            .unwrap_or_else(PoisonError::into_inner);
        queue.wanted
    }

    fn write(
        &self,
        scratch: &mut Vec<f32>,
        pull: impl FnOnce(usize, usize, usize, &mut Vec<f32>) -> usize,
    ) -> usize {
        let (padding, period) = {
            let mut queue = self.pending.lock().unwrap_or_else(PoisonError::into_inner);
            // A cycle during pull must still be visible to the next wait.
            queue.wanted = false;
            (queue.samples.len(), queue.period)
        };
        let silence = pull(2 * period, padding, period, scratch);
        let written = scratch.len();
        scratch.resize(written + silence, 0.);
        // All playout, concealment and allocation stays outside the callback's lock.
        // Publish at most the original two 10 ms periods per critical section.
        for block in scratch.chunks(2 * PERIOD) {
            let mut queue = self.pending.lock().unwrap_or_else(PoisonError::into_inner);
            queue.samples.extend(block);
        }
        written
    }
}

pub struct Render {
    stream: Stream,
    queue: Arc<Queue>,
    scratch: Vec<f32>,
}
impl Render {
    /// Makes the recording device `id`, silent until it is fed.
    pub fn open(id: &str) -> Result<Self> {
        let queue = Arc::new(Queue::default());
        let stream = pw::connect()?.stream(
            Open {
                kind: Kind::Microphone,
                target: Some(id),
                name: "Rubylight Microphone",
                rate: RATE as u32,
                positions: &pw::positions(2),
                latency_frames: PERIOD as u32 / 2,
            },
            queue.clone(),
        )?;
        Ok(Self {
            stream,
            queue,
            scratch: Vec::new(),
        })
    }
    /// Frames played per wake-up.
    pub fn period(&self) -> usize {
        self.queue
            .pending
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .period
    }
    /// Waits for the device to want more, up to `timeout`.
    pub fn wait(&self, timeout: Duration) {
        self.queue
            .wait(timeout.clamp(Duration::from_millis(1), Duration::from_secs(1)));
    }
    /// Moves what the device has room for from `playout`. Returns the samples written.
    pub fn fill(&mut self, playout: &mut Playout) -> Result<usize> {
        self.write(|buffer, padding, period, out| playout.pull(buffer, padding, period, out))
    }
    /// [`Self::fill`] from a playout shared with the thread that feeds it,
    /// with `conceal` filling a dry spell instead of silence.
    pub fn fill_concealing(
        &mut self,
        playout: &Mutex<Playout>,
        conceal: &mut Conceal,
    ) -> Result<usize> {
        self.write(|buffer, padding, period, out| {
            let mut playout = playout.lock().unwrap();
            playout.pull_concealing(buffer, padding, period, out, conceal)
        })
    }
    fn write(
        &mut self,
        pull: impl FnOnce(usize, usize, usize, &mut Vec<f32>) -> usize,
    ) -> Result<usize> {
        self.stream.check()?;
        Ok(self.queue.write(&mut self.scratch, pull))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normal_cycles_keep_the_same_delay_and_large_cycles_are_complete() {
        for frames in [128, 240, 480, 1024, 2048, 4096, MAX_PERIOD] {
            let queue = Queue::default();
            let mut out = vec![0.; frames * 2];
            let mut scratch = Vec::new();
            let mut playout = Playout::default();
            queue.process(&mut out, 2, 0);
            // The first empty wake learns the graph period before audio arrives.
            queue.write(&mut scratch, |buffer, padding, period, samples| {
                playout.pull(buffer, padding, period, samples)
            });
            queue.process(&mut out, 2, 0);
            let mut ahead = frames.max(PERIOD) - frames;
            for cycle in 0..50 + PERIOD.div_ceil(frames) {
                while ahead < frames.max(PERIOD) {
                    playout.push(&[0.5; 960]);
                    ahead += 960;
                }
                queue.write(&mut scratch, |buffer, padding, period, samples| {
                    assert_eq!(period, frames.max(PERIOD));
                    assert_eq!(buffer, 2 * period);
                    playout.pull(buffer, padding, period, samples)
                });
                queue.process(&mut out, 2, 0);
                ahead -= frames;
                // Let the initial silent padding and fade-in leave the queue.
                if cycle >= PERIOD.div_ceil(frames) {
                    assert!(out.iter().all(|&sample| sample == 0.5), "{frames}");
                }
                assert_eq!(playout.trimmed, 0, "{frames}");
            }
        }
    }

    #[test]
    fn a_cycle_during_pull_wakes_the_next_fill() {
        let queue = Queue::default();
        let mut scratch = Vec::new();
        queue.write(&mut scratch, |_, _, _, _| {
            queue.process(&mut [0.; 2048], 2, 0);
            0
        });
        assert!(queue.wait(Duration::ZERO));
        queue.write(&mut scratch, |_, padding, period, _| {
            assert_eq!((padding, period), (0, 1024));
            0
        });
        assert!(!queue.wait(Duration::ZERO));
    }
}
