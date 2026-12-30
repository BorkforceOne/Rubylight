//! Frame Warp GPU analysis isn't available on macOS yet.

use crate::capture::GpuImage;
use anyhow::{Result, bail};

pub use butterpollo_media_policy::frame_warp::compute::{
    HUD_SCORE, Hud, MAX_GRID_EDGE, MaskReadout, Pass, THUMBNAIL_EDGE, ThumbnailReadout, hud_grid,
};

pub struct FrameWarpGpu(std::convert::Infallible);

impl FrameWarpGpu {
    pub fn for_image(_image: &GpuImage) -> Result<Self> {
        bail!("Frame Warp isn't available on macOS yet")
    }

    pub fn for_image_beside(image: &GpuImage) -> Result<Option<Self>> {
        Self::for_image(image).map(Some)
    }

    pub fn runs_beside(&self) -> bool {
        match self.0 {}
    }

    pub fn leave(self) -> Result<()> {
        match self.0 {}
    }

    pub fn accepts(&self, _image: &GpuImage) -> bool {
        match self.0 {}
    }

    pub fn can_read(&self, _image: &GpuImage) -> bool {
        match self.0 {}
    }

    pub fn pending(&self) -> bool {
        match self.0 {}
    }

    pub fn submit(&mut self, _image: &GpuImage, _pass: &Pass, _at: u64) -> Result<Option<bool>> {
        match self.0 {}
    }

    pub fn poll(&mut self) -> Result<(Vec<ThumbnailReadout>, Option<MaskReadout>)> {
        match self.0 {}
    }
}
