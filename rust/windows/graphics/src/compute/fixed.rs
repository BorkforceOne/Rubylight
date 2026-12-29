//! Optional Radeon pipelines. A cold driver can spend hundreds of milliseconds translating
//! the bytecode. Keep converting on the general pipeline until the new one is ready.

use super::*;
use std::sync::{
    atomic::AtomicBool,
    mpsc::{Receiver, TryRecvError, sync_channel},
};

pub(super) enum Selection {
    General,
    Select,
    Building(&'static [u8], Receiver<Result<ID3D12PipelineState>>),
    Ready(&'static [u8], ID3D12PipelineState),
}

// Limit compilation across concurrent streams and rapid rebuilds. Dropping a converter
// closes the reply channel without waiting on the driver. Its worker owns only the two
// device objects needed to create the pipeline, never the converter or its queue.
static BUSY: AtomicBool = AtomicBool::new(false);
struct Permit;
impl Drop for Permit {
    fn drop(&mut self) {
        BUSY.store(false, Ordering::Release);
    }
}

impl Converter {
    pub(crate) fn prefer_fixed_shader(&mut self) {
        if butterpollo_media_policy::encoder_gpu::is_amd(self.compute.vendor_id)
            && !matches!(
                self.layout,
                OutputLayout::Ayuv | OutputLayout::Planes444 | OutputLayout::Linear444
            )
            && !self.packs_chroma
            && matches!(self.fixed, Selection::General)
        {
            self.fixed = Selection::Select;
        }
    }

    /// The shader name includes native versus scaled, so two different resizes can
    /// share a pipeline. Use the general one whenever the capture no longer matches.
    pub(crate) fn fixed_shader(&self, planar: bool) -> Option<&ID3D12PipelineState> {
        let Selection::Ready(entry, pso) = &self.fixed else {
            return None;
        };
        (!self.packs_chroma
            && crate::gpu_color::radeon_shader(&self.values, planar) == Some(*entry))
        .then_some(pso)
    }

    pub(super) fn poll_shader(&mut self, planar: bool) -> Result<()> {
        match &self.fixed {
            Selection::General | Selection::Ready(..) => {}
            Selection::Select => self.start_shader(planar)?,
            Selection::Building(entry, reply) => match reply.try_recv() {
                Ok(Ok(pso)) => self.fixed = Selection::Ready(entry, pso),
                Ok(Err(error)) => {
                    self.fixed = Selection::General;
                    use crate::device_loss::DeviceLost;
                    if let Some(loss) = DeviceLost::from_error(&error)
                        .or_else(|| DeviceLost::d3d12(&self.compute.device))
                    {
                        self.compute.retire();
                        return Err(error.context(loss));
                    }
                    tracing::warn!(%error, "D3D12 refused the specialized colour shader, using the general shader");
                }
                Err(TryRecvError::Disconnected) => {
                    self.fixed = Selection::General;
                    tracing::warn!("D3D12 shader worker stopped, using the general shader");
                }
                Err(TryRecvError::Empty) => {}
            },
        }
        Ok(())
    }

    fn start_shader(&mut self, planar: bool) -> Result<()> {
        let Some(entry) = crate::gpu_color::radeon_shader(&self.values, planar) else {
            self.fixed = Selection::General;
            tracing::debug!("using the general D3D12 colour shader for this stream");
            return Ok(());
        };
        let pipeline_pair = if planar { &self.planar } else { &self.yuv };
        let (root, _) = pipeline_pair
            .as_ref()
            .context("missing conversion pipeline")?;
        if BUSY.swap(true, Ordering::Acquire) {
            return Ok(());
        }
        let permit = Permit;
        let device = self.compute.device.clone();
        let root = root.clone();
        let (send, reply) = sync_channel(1);
        // Counts as an older device until it is done, so a launch that makes a display and a
        // capture that opens again after a lost card wait for it.
        let started = crate::capture::ahead::on_the_side("colour-shader", move || {
            let start = std::time::Instant::now();
            let result = pipeline(&device, &root, entry);
            let setup_us = start.elapsed().as_micros() as u64;
            drop(permit);
            let shader = String::from_utf8_lossy(entry.strip_suffix(b"\0").unwrap_or(entry));
            if result.is_ok() {
                tracing::info!(%shader, setup_us, "prepared the stream's D3D12 colour shader");
            }
            let _ = send.try_send(result);
        });
        self.fixed = match started {
            Ok(()) => Selection::Building(entry, reply),
            Err(error) => {
                tracing::warn!(%error, "could not start D3D12 shader worker, using the general shader");
                Selection::General
            }
        };
        Ok(())
    }

    #[cfg(test)]
    pub(crate) fn wait_for_fixed_shader(&mut self, planar: bool) -> Result<()> {
        let start = std::time::Instant::now();
        while matches!(self.fixed, Selection::Select | Selection::Building(..)) {
            anyhow::ensure!(
                start.elapsed().as_secs() < 15,
                "D3D12 shader worker timed out"
            );
            std::thread::sleep(std::time::Duration::from_millis(1));
            self.poll_shader(planar)?;
        }
        anyhow::ensure!(
            self.fixed_shader(planar).is_some(),
            "expected a specialized pipeline"
        );
        Ok(())
    }
}
