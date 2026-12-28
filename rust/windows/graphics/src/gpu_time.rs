//! Times a few pictures a second of a pass on the graphics card, with the card's own clock.
//!
//! Two timestamps go into the card's commands around the pass. Before the second, the card copies
//! one pixel of the pass's result, which it can only read once the result is written: that holds
//! for a pass another queue of the card runs, too. Nothing on the host waits for them: the next
//! pictures look whether they are there, without flushing. Where the card has no such clock, or
//! answers with an error, there is no time and the pass runs as ever.

use crate::capture::Device;
use anyhow::{Context, Result};
use std::time::{Duration, Instant};
use windows::Win32::Graphics::{Direct3D11::*, Dxgi::Common::*};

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

    /// The time between the two stamps, once the card has passed them ([`between`]).
    fn took(&self, device: &Device) -> windows::core::Result<Option<Option<Duration>>> {
        Ok(between(
            &Self::read(device, &self.clock)?,
            Self::read(device, &self.start)?,
            Self::read(device, &self.end)?,
        ))
    }
}

/// `None` until all three are written, and `Some(None)` when the clock changed in between.
fn between(
    clock: &D3D11_QUERY_DATA_TIMESTAMP_DISJOINT,
    start: u64,
    end: u64,
) -> Option<Option<Duration>> {
    if clock.Frequency == 0 || start == 0 || end == 0 {
        return None;
    }
    Some(
        (!clock.Disjoint.as_bool() && end >= start)
            .then(|| Duration::from_secs_f64((end - start) as f64 / clock.Frequency as f64)),
    )
}

/// Takes one pixel of a pass's result.
struct Pixel {
    format: DXGI_FORMAT,
    texture: ID3D11Texture2D,
}

impl Pixel {
    fn new(device: &Device, format: DXGI_FORMAT) -> Result<Self> {
        let desc = D3D11_TEXTURE2D_DESC {
            Width: 1,
            Height: 1,
            MipLevels: 1,
            ArraySize: 1,
            Format: format,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
            ..Default::default()
        };
        let mut texture = None;
        // SAFETY: `device` is live, and the descriptor and the out-slot are live locals.
        unsafe {
            device
                .device
                .CreateTexture2D(&desc, None, Some(&mut texture))?
        };
        Ok(Self {
            format,
            texture: texture.context("D3D11 returned no texture")?,
        })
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
    pixel: Option<Pixel>,
    state: State,
    due: Option<Instant>,
    took: Option<Duration>,
}

impl GpuTime {
    /// Before the pass, after what it waits for.
    pub(crate) fn begin(&mut self, device: &Device) {
        if let (State::Sent(at), Some(queries)) = (&self.state, &self.queries) {
            let (answer, waited) = (queries.took(device), at.elapsed());
            self.settle(answer, waited);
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

    /// What the card said about the pass it got `waited` ago.
    fn settle(
        &mut self,
        answer: windows::core::Result<Option<Option<Duration>>>,
        waited: Duration,
    ) {
        match answer {
            Ok(Some(took)) => {
                self.took = took.or(self.took);
                self.state = State::Idle;
            }
            Ok(None) if waited < PATIENCE => {}
            Ok(None) => {
                self.queries = None;
                self.state = State::Idle;
            }
            Err(_) => self.state = State::Off,
        }
    }

    /// After the pass that wrote `result`, before the caller sends its commands to the card.
    pub(crate) fn end(&mut self, device: &Device, result: &ID3D11Texture2D) {
        if !matches!(self.state, State::Open) {
            return;
        }
        let read = self.read_pixel(device, result);
        let Some(queries) = &self.queries else { return };
        // SAFETY: as in `begin`, which opened the clock's query.
        unsafe {
            if read.is_ok() {
                device.context.End(&queries.end);
            }
            device.context.End(&queries.clock);
        }
        self.state = match read {
            Ok(()) => State::Sent(Instant::now()),
            Err(error) => {
                tracing::debug!(%error, "a pass of the graphics card is not timed");
                State::Idle
            }
        };
    }

    /// Abort an open timing interval when the timed pass fails before [`Self::end`],
    /// closing the disjoint timestamp query so subsequent frames do not measure across
    /// the failure or leave a D3D11 query unclosed.
    pub(crate) fn cancel(&mut self, device: &Device) {
        if !matches!(self.state, State::Open) {
            return;
        }
        if let Some(queries) = &self.queries {
            // SAFETY: `begin` opened `queries.clock` on this device's context.
            unsafe {
                device.context.End(&queries.clock);
            }
        }
        self.state = State::Idle;
    }

    /// Has the card read a pixel of `result`, which orders what follows behind the pass.
    fn read_pixel(&mut self, device: &Device, result: &ID3D11Texture2D) -> Result<()> {
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        // SAFETY: `result` is a live texture and `desc` a live local.
        unsafe { result.GetDesc(&mut desc) };
        anyhow::ensure!(
            desc.SampleDesc.Count == 1,
            "a multisampled texture has no single pixel to copy"
        );
        if self.pixel.as_ref().is_none_or(|p| p.format != desc.Format) {
            self.pixel = Some(Pixel::new(device, desc.Format)?);
        }
        let pixel = self.pixel.as_ref().context("no texture for the pixel")?;
        let one = D3D11_BOX {
            left: 0,
            top: 0,
            front: 0,
            right: 1,
            bottom: 1,
            back: 1,
        };
        // SAFETY: both textures are live on `device` in one format, and each holds the box.
        unsafe {
            device
                .context
                .CopySubresourceRegion(&pixel.texture, 0, 0, 0, 0, result, 0, Some(&one));
        }
        Ok(())
    }

    /// How long the card took for the last timed picture, once for each.
    pub(crate) fn take(&mut self) -> Option<Duration> {
        self.took.take()
    }
}

#[cfg(test)]
impl GpuTime {
    /// A pass was timed and is on its way to the card.
    pub(crate) fn sent(&self) -> bool {
        matches!(self.state, State::Sent(_))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn texture(device: &Device, format: DXGI_FORMAT, samples: u32) -> Result<ID3D11Texture2D> {
        let desc = D3D11_TEXTURE2D_DESC {
            Width: 16,
            Height: 16,
            MipLevels: 1,
            ArraySize: 1,
            Format: format,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: samples,
                Quality: 0,
            },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: D3D11_BIND_RENDER_TARGET.0 as u32,
            ..Default::default()
        };
        let mut texture = None;
        // SAFETY: the device is live, and the descriptor and the out-slot are live locals.
        unsafe {
            device
                .device
                .CreateTexture2D(&desc, None, Some(&mut texture))?
        };
        texture.context("no texture")
    }

    /// Windows' own software device has the same queries as a card.
    #[test]
    fn a_pass_is_timed_without_a_wait_and_not_every_picture() -> Result<()> {
        let device = Device::warp_for_test()?;
        let result = texture(&device, DXGI_FORMAT_B8G8R8A8_UNORM, 1)?;
        let mut time = GpuTime::default();
        time.end(&device, &result);
        assert!(time.pixel.is_none() && time.take().is_none(), "none began");
        let started = Instant::now();
        let took = loop {
            time.begin(&device);
            if let Some(took) = time.take() {
                break took;
            }
            time.end(&device, &result);
            assert!(time.sent());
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

    #[test]
    fn the_pixels_texture_is_made_once_for_each_format() -> Result<()> {
        let device = Device::warp_for_test()?;
        let mut time = GpuTime::default();
        let mut pass = |format, samples| -> Result<_> {
            (time.state, time.due) = (State::Idle, None);
            time.begin(&device);
            assert!(matches!(time.state, State::Open));
            time.end(&device, &texture(&device, format, samples)?);
            let kept = time.pixel.as_ref().map(|pixel| pixel.texture.clone());
            Ok((time.sent(), kept))
        };
        let sdr = pass(DXGI_FORMAT_B8G8R8A8_UNORM, 1)?;
        assert!(sdr.0);
        assert_eq!(pass(DXGI_FORMAT_B8G8R8A8_UNORM, 1)?, sdr);
        let hdr = pass(DXGI_FORMAT_R16G16B16A16_FLOAT, 1)?;
        assert!(hdr.0 && hdr.1 != sdr.1);
        // A result without a pixel to copy is not timed, and the next one is again.
        assert_eq!(
            pass(DXGI_FORMAT_R16G16B16A16_FLOAT, 4)?,
            (false, hdr.1.clone())
        );
        assert_eq!(pass(DXGI_FORMAT_R16G16B16A16_FLOAT, 1)?, hdr);
        Ok(())
    }

    #[test]
    fn a_time_needs_all_three_answers_and_a_steady_clock() {
        let clock = |frequency, disjoint: bool| D3D11_QUERY_DATA_TIMESTAMP_DISJOINT {
            Frequency: frequency,
            Disjoint: disjoint.into(),
        };
        let ms = Duration::from_millis;
        assert_eq!(between(&clock(0, false), 5, 9), None);
        assert_eq!(between(&clock(1000, false), 0, 9), None);
        assert_eq!(between(&clock(1000, false), 5, 0), None);
        assert_eq!(between(&clock(1000, false), 5, 18), Some(Some(ms(13))));
        assert_eq!(between(&clock(1000, true), 5, 18), Some(None));
        assert_eq!(between(&clock(1000, false), 18, 5), Some(None));
    }

    #[test]
    fn a_changed_clock_and_a_late_answer_cost_one_time_and_an_error_ends_them() -> Result<()> {
        let device = Device::warp_for_test()?;
        let sent = || -> Result<GpuTime> {
            Ok(GpuTime {
                queries: Some(Queries::new(&device)?),
                state: State::Sent(Instant::now()),
                ..Default::default()
            })
        };
        let begins = |time: &mut GpuTime| {
            time.begin(&device);
            matches!(time.state, State::Open)
        };

        let mut time = sent()?;
        time.settle(Ok(Some(None)), Duration::ZERO);
        assert_eq!(time.take(), None, "the clock changed");
        assert!(begins(&mut time));

        let mut time = sent()?;
        time.settle(Ok(None), PATIENCE - Duration::from_millis(1));
        assert!(time.sent() && time.queries.is_some(), "still waiting");
        time.settle(Ok(None), PATIENCE);
        assert!(time.queries.is_none() && time.take().is_none(), "given up");
        assert!(begins(&mut time), "with new queries");

        let mut time = sent()?;
        let error = windows::core::Error::from(windows::Win32::Foundation::E_FAIL);
        time.settle(Err(error), Duration::ZERO);
        assert_eq!(time.take(), None);
        assert!(!begins(&mut time) && matches!(time.state, State::Off));
        Ok(())
    }

    #[test]
    fn cancelling_an_open_pass_closes_the_query_and_allows_the_next_timing() -> Result<()> {
        let device = Device::warp_for_test()?;
        let result = texture(&device, DXGI_FORMAT_B8G8R8A8_UNORM, 1)?;
        let mut time = GpuTime::default();
        time.begin(&device);
        assert!(matches!(time.state, State::Open));
        time.cancel(&device);
        assert!(matches!(time.state, State::Idle));
        assert!(!time.sent() && time.take().is_none());
        // After the throttle window, a new pass opens and completes cleanly.
        time.due = None;
        time.begin(&device);
        assert!(matches!(time.state, State::Open));
        time.end(&device, &result);
        assert!(time.sent());
        Ok(())
    }
}
