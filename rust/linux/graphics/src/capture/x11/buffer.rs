//! XShm writes straight into a reusable frame. Only the producer has a writable view.
use super::{Connection, Cursor, Result, RustConnection, Target, ensure, x11rb};
use anyhow::{Context, bail};
use rubylight_linux_convert::{XBGR8888, XBGR2101010, XRGB8888, XRGB2101010};
use std::{fs::File, os::fd::AsRawFd, ptr::NonNull, sync::Arc};
use x11rb::protocol::{
    shm::ConnectionExt,
    xproto::{ImageFormat, ImageOrder, VisualClass},
};

pub(super) fn format(c: &RustConnection, visual: u32) -> Result<u32> {
    let setup = c.setup();
    let (depth, v) = setup
        .roots
        .iter()
        .flat_map(|s| &s.allowed_depths)
        .find_map(|d| {
            d.visuals
                .iter()
                .find(|v| v.visual_id == visual)
                .map(|v| (d.depth, v))
        })
        .context("missing X11 visual")?;
    ensure!(
        v.class == VisualClass::TRUE_COLOR
            && setup.image_byte_order == ImageOrder::LSB_FIRST
            && setup
                .pixmap_formats
                .iter()
                .any(|f| f.depth == depth && f.bits_per_pixel == 32),
        "X11 capture requires a 32-bit TrueColor pixel layout"
    );
    Ok(match (v.red_mask, v.green_mask, v.blue_mask) {
        (0xff0000, 0xff00, 0xff) => XRGB8888,
        (0xff, 0xff00, 0xff0000) => XBGR8888,
        (0x3ff00000, 0xffc00, 0x3ff) => XRGB2101010,
        (0x3ff, 0xffc00, 0x3ff00000) => XBGR2101010,
        _ => bail!("unsupported X11 color masks"),
    })
}

pub(super) struct Buffer {
    segment: u32,
    data: NonNull<u8>,
    len: usize,
    width: u32,
    height: u32,
    fourcc: u32,
}

// SAFETY: the mapping is independent of the creating thread and lives until the final Arc drops.
unsafe impl Send for Buffer {}
// SAFETY: only snapshot(), with unique access, requests a server write and waits for its
// completion before sharing the bytes with readers.
unsafe impl Sync for Buffer {}

impl Buffer {
    pub(super) fn new(c: &RustConnection, target: &Target) -> Result<Self> {
        let width = u32::from(target.rect.width);
        let height = u32::from(target.rect.height);
        ensure!(
            (1..=16_384).contains(&width) && (1..=16_384).contains(&height),
            "invalid X11 frame size"
        );
        let size = width * height * 4;
        let segment = c.generate_id()?;
        let fd = File::from(c.shm_create_segment(segment, size, false)?.reply()?.shm_fd);
        ensure!(
            fd.metadata()?.len() >= u64::from(size),
            "short XShm segment"
        );
        let len = size as usize;
        // SAFETY: a new nonempty shared mapping within the verified file length.
        let ptr = unsafe {
            libc::mmap(
                std::ptr::null_mut(),
                len,
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_SHARED,
                fd.as_raw_fd(),
                0,
            )
        };
        ensure!(ptr != libc::MAP_FAILED, std::io::Error::last_os_error());
        let data = NonNull::new(ptr.cast()).context("null XShm mapping")?;
        Ok(Self {
            segment,
            data,
            len,
            width,
            height,
            fourcc: target.fourcc,
        })
    }

    pub(super) fn snapshot(
        slot: &mut Arc<Self>,
        c: &RustConnection,
        target: &Target,
        mut cursor: Option<&mut Cursor>,
    ) -> Result<Frame> {
        let b = Arc::get_mut(slot).context("XShm frame still in use")?;
        let r = target.rect;
        let copy = c.shm_get_image(
            target.drawable,
            r.x,
            r.y,
            r.width,
            r.height,
            u32::MAX,
            ImageFormat::Z_PIXMAP.into(),
            b.segment,
            0,
        )?;
        if let Some(cursor) = cursor.as_deref_mut() {
            cursor.update(c, target)?;
        }
        ensure!(
            copy.reply()?.size as usize == b.len,
            "incomplete XShm image"
        );
        let stamp = rubylight_linux_wlcapture::monotonic_ns();
        if let Some(cursor) = cursor {
            // SAFETY: the server's write completed and get_mut guarantees there are no readers.
            let bytes = unsafe { std::slice::from_raw_parts_mut(b.data.as_ptr(), b.len) };
            cursor.paint(bytes, b.width, b.fourcc);
        }
        Ok(Frame {
            buffer: slot.clone(),
            stamp,
        })
    }
}

impl Drop for Buffer {
    fn drop(&mut self) {
        // SAFETY: this is the last reference to the original mapping.
        unsafe { libc::munmap(self.data.as_ptr().cast(), self.len) };
    }
}

pub(in super::super) struct Frame {
    buffer: Arc<Buffer>,
    stamp: u64,
}

impl Frame {
    pub fn width(&self) -> u32 {
        self.buffer.width
    }
    pub fn height(&self) -> u32 {
        self.buffer.height
    }
    pub fn stride(&self) -> u32 {
        self.buffer.width * 4
    }
    pub fn fourcc(&self) -> u32 {
        self.buffer.fourcc
    }
    pub fn presented_ns(&self) -> u64 {
        self.stamp
    }
    pub fn bytes(&self) -> Option<&[u8]> {
        let b = &self.buffer;
        // SAFETY: the Arc keeps the completed frame mapped and excludes a subsequent capture.
        Some(unsafe { std::slice::from_raw_parts(b.data.as_ptr(), b.len) })
    }
}
