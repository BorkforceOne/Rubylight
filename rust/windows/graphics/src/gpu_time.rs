//! Times a few pictures a second of a pass on the graphics card, with the card's own clock.
//!
//! Two timestamps go into the card's commands around the pass. Nothing waits for them: the next
//! pictures look whether they are there, without flushing. Where the card has no such clock, or
//! answers with an error, there is no time and the pass runs as ever.

use crate::capture::Device;
use anyhow::{Context, Result};
use std::time::{Duration, Instant};
use windows::Win32::Graphics::Direct3D11::*;

/// Four pictures a second say enough.
const EVERY: Duration = Duration::from_millis(250);
/// A pass that is not done after this long is not timed.
const PATIENCE: Duration = Duration::from_secs(1);

struct Queries {
    clock: ID3D11Query,
    start: ID3D11Query,
    end: ID3D11Query,
}

impl Queries {
    fn new(device: &Device) -> Result<Self> {
        let query = |kind| -> Result<ID3D11Query> {
            let mut query = None;
            let desc = D3D11_QUERY_DESC {
                Query: kind,
                MiscFlags: 0,
            };
            // SAFETY: `device` is live, and the descriptor and the out-slot are live locals.
            unsafe { device.device.CreateQuery(&desc, Some(&mut query))? };
            query.context("D3D11 returned no query")
        };
        Ok(Self {
            clock: query(D3D11_QUERY_TIMESTAMP_DISJOINT)?,
            start: query(D3D11_QUERY_TIMESTAMP)?,
            end: query(D3D11_QUERY_TIMESTAMP)?,
        })
    }

    /// `T` is all zero until the card has written it.
    fn read<T: Default>(device: &Device, query: &ID3D11Query) -> windows::core::Result<T> {
        let mut value = T::default();
        // SAFETY: `query` is live on `device`, and `value` is a live local of the size passed. The
        // callers ask for the type their query writes.
        unsafe {
            device.context.GetData(
                query,
                Some((&raw mut value).cast()),
                std::mem::size_of::<T>() as u32,
                D3D11_ASYNC_GETDATA_DONOTFLUSH.0 as u32,
            )?;
        }
        Ok(value)
    }

    /// The time between the two stamps, once the card has passed them; `Some(None)` when its clock
    /// changed in between.
    fn took(&self, device: &Device) -> windows::core::Result<Option<Option<Duration>>> {
        let clock: D3D11_QUERY_DATA_TIMESTAMP_DISJOINT = Self::read(device, &self.clock)?;
        if clock.Frequency == 0 {
            return Ok(None);
        }
        let start: u64 = Self::read(device, &self.start)?;
        let end: u64 = Self::read(device, &self.end)?;
        if start == 0 || end == 0 {
            return Ok(None);
        }
        Ok(Some((!clock.Disjoint.as_bool() && end >= start).then(
            || Duration::from_secs_f64((end - start) as f64 / clock.Frequency as f64),
        )))
    }
}

#[derive(Default)]
enum State {
    #[default]
    Idle,
    /// The pass being recorded now is timed.
    Open,
    /// The card has yet to reach the stamps, sent at this time.
    Sent(Instant),
    /// The card can't be asked.
    Off,
}

/// The timer of one pass on one device. Its calls may be made with the device's lock held or not.
#[derive(Default)]
pub(crate) struct GpuTime {
    queries: Option<Queries>,
    state: State,
    due: Option<Instant>,
    took: Option<Duration>,
}

impl GpuTime {
    /// Before the pass, after what it waits for.
    pub(crate) fn begin(&mut self, device: &Device) {
        if let State::Sent(at) = self.state {
            self.state = match self.queries.as_ref().map(|queries| queries.took(device)) {
                Some(Ok(Some(took))) => {
                    self.took = took.or(self.took);
                    State::Idle
                }
                Some(Ok(None)) if at.elapsed() < PATIENCE => return,
                Some(Ok(None)) => {
                    self.queries = None;
                    State::Idle
                }
                Some(Err(_)) | None => State::Off,
            };
        }
        let now = Instant::now();
        if !matches!(self.state, State::Idle) || self.due.is_some_and(|due| now < due) {
            return;
        }
        self.due = Some(now + EVERY);
        if self.queries.is_none() {
            match Queries::new(device) {
                Ok(queries) => self.queries = Some(queries),
                Err(error) => {
                    tracing::debug!(%error, "the graphics card's passes are not timed");
                    self.state = State::Off;
                    return;
                }
            }
        }
        if let Some(queries) = &self.queries {
            // SAFETY: the queries are live on this device's context.
            unsafe {
                device.context.Begin(&queries.clock);
                device.context.End(&queries.start);
            }
            self.state = State::Open;
        }
    }

    /// After the pass, before the caller sends its commands to the card.
    pub(crate) fn end(&mut self, device: &Device) {
        if let (State::Open, Some(queries)) = (&self.state, &self.queries) {
            // SAFETY: as in `begin`, which opened the clock's query.
            unsafe {
                device.context.End(&queries.end);
                device.context.End(&queries.clock);
            }
            self.state = State::Sent(Instant::now());
        }
    }

    /// How long the card took for the last timed picture, once for each.
    pub(crate) fn take(&mut self) -> Option<Duration> {
        self.took.take()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Windows' own software device has the same queries as a card.
    #[test]
    fn a_pass_is_timed_without_a_wait_and_not_every_picture() -> Result<()> {
        let device = Device::warp_for_test()?;
        let mut time = GpuTime::default();
        time.end(&device);
        assert_eq!(time.take(), None, "nothing began");
        time.begin(&device);
        assert!(matches!(time.state, State::Open));
        time.end(&device);
        assert!(matches!(time.state, State::Sent(_)));
        // SAFETY: the context is live.
        unsafe { device.context.Flush() };
        let started = Instant::now();
        let took = loop {
            time.begin(&device);
            if let Some(took) = time.take() {
                break took;
            }
            assert!(!matches!(time.state, State::Off));
            time.end(&device);
            // SAFETY: the context is live.
            unsafe { device.context.Flush() };
            assert!(started.elapsed() < Duration::from_secs(20), "never timed");
            std::thread::sleep(Duration::from_millis(1));
        };
        assert!(took < Duration::from_secs(20), "{took:?}");
        assert_eq!(time.take(), None, "once for each");
        // The next picture is not timed before its turn.
        time.state = State::Idle;
        time.due = Some(Instant::now() + Duration::from_secs(60));
        time.begin(&device);
        assert!(matches!(time.state, State::Idle));
        Ok(())
    }
}
