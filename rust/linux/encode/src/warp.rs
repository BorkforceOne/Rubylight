//! A Frame Warp worker owns the GPU history and the DMA-BUF import cache for one stream.
use super::{DmaBuf, Encoder, Error, ROOM, View, ffi, text};
use std::{ffi::CString, ptr::NonNull};

pub struct Warp(NonNull<ffi::Av>);
impl Warp {
    pub fn open(node: &str) -> Result<Self, Error> {
        let node = CString::new(node).map_err(|_| Error("invalid render node".into()))?;
        // SAFETY: the name is live and copied by the native side.
        let handle = unsafe { ffi::rl_warp_open(node.as_ptr()) };
        NonNull::new(handle)
            .map(Self)
            .ok_or_else(|| Error("no memory for Frame Warp".into()))
    }
    /// Push the same constants as Direct3D. A fixed prefix for the thumbnail leaves the
    /// history at a stable address when a pass takes only a thumbnail or changes its size.
    pub fn run(
        &mut self,
        image: &DmaBuf,
        constants: [u32; 16],
        history_words: u64,
        thumbnail: &mut [u8],
        mask: &mut [u32],
    ) -> Result<(), Error> {
        const MAX_WORDS: u64 = 128 * 1024 * 1024 / 4;
        let [w, h, tw, th, gx, gy, ..] = constants;
        if (w, h) != (image.width, image.height)
            || w == 0
            || h == 0
            || gx > w
            || gy > h
            || tw == 0
            || tw % 4 != 0
            || tw > 256
            || th == 0
            || th > 256
            || thumbnail.len() != (tw * th) as usize
            || history_words > MAX_WORDS
            || history_words * 4 < thumbnail.len() as u64
            || (!mask.is_empty() && (mask.len() as u64 + u64::from(constants[12]) != history_words))
        {
            return Err(Error("invalid Frame Warp buffer layout".into()));
        }
        let raw = Encoder::dma(image, &View::default())?;
        let pass = ffi::Warp {
            constants,
            history_bytes: history_words as usize * 4,
            thumbnail_bytes: thumbnail.len(),
            mask_bytes: std::mem::size_of_val(mask),
            thumbnail: thumbnail.as_mut_ptr(),
            mask: mask.as_mut_ptr(),
        };
        let mut error = [0; ROOM];
        // SAFETY: the worker owns the live context and this synchronous call reads
        // only the borrowed descriptors and copies exactly the supplied slice lengths.
        match unsafe { ffi::rl_warp_run(self.0.as_ptr(), &raw, &pass, error.as_mut_ptr(), ROOM) } {
            0.. => Ok(()),
            _ => Err(text(&error)),
        }
    }
}
impl Drop for Warp {
    fn drop(&mut self) {
        // SAFETY: the unique owner closes the idle command context on its own thread.
        unsafe { ffi::rl_av_close(self.0.as_ptr()) };
    }
}
