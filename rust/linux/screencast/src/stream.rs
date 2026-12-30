//! The PipeWire end of a screen cast.
use crate::{Cast, Options, Way};
use std::{
    ffi::{c_char, c_int, c_void},
    fmt,
    os::fd::{AsRawFd, BorrowedFd, IntoRawFd},
    ptr::NonNull,
    sync::{Arc, Mutex, OnceLock, PoisonError},
};

#[derive(Clone, Debug)]
#[non_exhaustive]
pub enum Error {
    /// The desktop has no such interface.
    Unsupported,
    /// A different or ambiguous display was selected. Retrying with a new format cannot help.
    Selection(&'static str),
    /// It said no, and this is why.
    Refused(String),
    /// The running cast ended.
    Lost(String),
}
impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unsupported => f.write_str("the desktop shares no screen"),
            Self::Selection(why) => f.write_str(why),
            Self::Refused(why) | Self::Lost(why) => f.write_str(why),
        }
    }
}
impl std::error::Error for Error {}
impl From<zbus::Error> for Error {
    fn from(error: zbus::Error) -> Self {
        Self::Refused(error.to_string())
    }
}

const PLANES: usize = 4;
#[repr(C)]
struct Raw {
    width: u32,
    height: u32,
    fourcc: u32,
    dmabuf: u32,
    planes: u32,
    bytes_length: u32,
    fds: [i32; PLANES],
    offsets: [u32; PLANES],
    strides: [u32; PLANES],
    modifier: u64,
    id: u64,
    presented_ns: u64,
    bytes: *const u8,
    buffer: *mut c_void,
    memory: *mut c_void,
}
#[repr(C)]
struct RawCursor {
    position: [i32; 2],
    hotspot: [i32; 2],
    width: u32,
    height: u32,
    provided: bool,
    visible: bool,
    rgba: *mut u8,
}

/// A pointer in the same pixels as the picture. The hotspot is relative to its top left.
pub struct Cursor {
    pub position: [i32; 2],
    pub hotspot: [i32; 2],
    pub width: u32,
    pub height: u32,
    pub rgba: Arc<[u8]>,
}

impl RawCursor {
    fn read(self, cache: &mut Option<Arc<[u8]>>) -> Option<Cursor> {
        if !self.rgba.is_null() {
            // SAFETY: cursor.h bounds the image to 1024x1024, allocates exactly the
            // packed RGBA bytes, and transfers ownership once, even when hidden.
            unsafe {
                let pixels =
                    std::slice::from_raw_parts(self.rgba, (self.width * self.height * 4) as usize);
                if cache.as_deref() != Some(pixels) {
                    *cache = Some(Arc::from(pixels));
                }
                libc::free(self.rgba.cast());
            }
        } else if self.width == 0 {
            *cache = None;
        }
        if !self.visible {
            return None;
        }
        Some(Cursor {
            position: [
                self.position[0] - self.hotspot[0],
                self.position[1] - self.hotspot[1],
            ],
            hotspot: self.hotspot,
            width: self.width,
            height: self.height,
            rgba: cache.clone()?,
        })
    }
}

unsafe extern "C" {
    fn rl_cast_open(
        remote: c_int,
        node: u32,
        cookie: u32,
        serial: u64,
        refresh: u32,
        width: u32,
        height: u32,
        modifiers: *const u64,
        count: u32,
        patience_ms: u32,
        skip_unchanged: bool,
        render_node: c_int,
        hdr: bool,
        metadata: bool,
        on_streaming: Option<extern "C" fn()>,
        message: *mut c_char,
        room: usize,
    ) -> *mut c_void;
    fn rl_cast_acquire(picture: *const Raw) -> c_int;
    fn rl_cast_close(cast: *mut c_void);
    fn rl_cast_fd(cast: *const c_void) -> c_int;
    fn rl_cast_take(
        cast: *mut c_void,
        picture: *mut Raw,
        cursor: *mut RawCursor,
        message: *mut c_char,
        room: usize,
    ) -> c_int;
    fn rl_cast_release(cast: *mut c_void, picture: *mut Raw);
}
const ROOM: usize = 256;
/// How long a compositor may take to start its stream.
const PATIENCE_MS: u32 = 5000;

/// The stream while it is open. Pictures outlive it.
struct Open(Mutex<Option<NonNull<c_void>>>);
// SAFETY: the C side takes PipeWire's lock in every call, and the mutex keeps close apart.
unsafe impl Send for Open {}
// SAFETY: as above.
unsafe impl Sync for Open {}
impl Open {
    fn with<R>(&self, run: impl FnOnce(*mut c_void) -> R) -> R {
        let cast = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        run(cast.map_or(std::ptr::null_mut(), NonNull::as_ptr))
    }
}
pub(crate) struct Stream {
    open: Arc<Open>,
    fd: c_int,
    last: Option<Arc<Buffer>>,
    shape: Option<Arc<[u8]>>,
}
fn text(message: &[u8]) -> String {
    let end = message
        .iter()
        .position(|b| *b == 0)
        .unwrap_or(message.len());
    String::from_utf8_lossy(&message[..end]).into_owned()
}
impl Stream {
    /// KWin takes 0 for "as they are drawn" and marks unchanged pictures.
    pub(super) fn open(cast: &mut Cast, options: &Options, way: Way) -> Result<Self, Error> {
        // Portal casts identify their producer on the restricted PipeWire socket.
        let unpaced = way == Way::Kwin;
        let (cookie, serial) = match way {
            Way::Gamescope { serial: 0, .. } => {
                return Err(Error::Refused("Missing Gamescope stream serial".into()));
            }
            Way::Gamescope { cookie, serial, .. } => (cookie, serial),
            _ => (
                0,
                cast.remote
                    .as_ref()
                    .and_then(|(_, serial)| *serial)
                    .unwrap_or_default(),
            ),
        };
        let (width, height) = cast.size.unwrap_or_default();
        let node_file = options
            .render_node
            .as_ref()
            .filter(|_| !options.modifiers.is_empty())
            .and_then(|path| {
                std::fs::OpenOptions::new()
                    .read(true)
                    .write(true)
                    .open(path)
                    .ok()
            });
        let mut message = [0u8; ROOM];
        // SAFETY: the list and the buffer are live and passed with their sizes; the descriptor
        // is given away.
        let cast = unsafe {
            rl_cast_open(
                cast.remote.take().map_or(-1, |(fd, _)| fd.into_raw_fd()),
                cast.node,
                cookie,
                serial,
                if unpaced {
                    0
                } else {
                    options.refresh_mhz.div_ceil(1000).max(1)
                },
                width,
                height,
                options.modifiers.as_ptr(),
                options.modifiers.len() as u32,
                PATIENCE_MS,
                // KWin reliably signals empty desktop damage.
                unpaced,
                node_file.as_ref().map_or(-1, AsRawFd::as_raw_fd),
                options.hdr,
                cast.metadata,
                options.on_streaming,
                message.as_mut_ptr().cast(),
                ROOM,
            )
        };
        let cast = NonNull::new(cast).ok_or_else(|| Error::Refused(text(&message)))?;
        // SAFETY: a live cast; its descriptor lives as long.
        let fd = unsafe { rl_cast_fd(cast.as_ptr()) };
        Ok(Self {
            open: Arc::new(Open(Mutex::new(Some(cast)))),
            fd,
            last: None,
            shape: None,
        })
    }
    pub fn poll_fd(&self) -> BorrowedFd<'_> {
        // SAFETY: open until this is dropped.
        unsafe { BorrowedFd::borrow_raw(self.fd) }
    }
    pub fn take(&mut self) -> Result<Option<Frame>, Error> {
        let mut raw = std::mem::MaybeUninit::<Raw>::uninit();
        let mut pointer = std::mem::MaybeUninit::<RawCursor>::uninit();
        let mut message = [0u8; ROOM];
        let result = self.open.with(|cast| {
            // SAFETY: open while this lives. All outputs have their declared sizes.
            unsafe {
                rl_cast_take(
                    cast,
                    raw.as_mut_ptr(),
                    pointer.as_mut_ptr(),
                    message.as_mut_ptr().cast(),
                    ROOM,
                )
            }
        });
        if result < 0 {
            return Err(Error::Lost(text(&message)));
        }
        if result == 0 {
            return Ok(None);
        }
        // SAFETY: each positive result transfers a cursor, possibly without a new bitmap.
        let pointer = unsafe { pointer.assume_init() };
        let separated = pointer.provided;
        let cursor = pointer.read(&mut self.shape);
        let desktop_updated = result == 1;
        let data = if desktop_updated {
            Arc::new(Buffer {
                // SAFETY: a result of one transfers a picture.
                raw: unsafe { raw.assume_init() },
                open: self.open.clone(),
                drawn: OnceLock::new(),
            })
        } else {
            // A cursor update can reach the encoder before the desktop it
            // refers to. Both own the same acquire point and its result.
            let Some(data) = self.last.clone() else {
                return Ok(None);
            };
            data
        };
        let frame = Frame {
            data,
            cursor,
            separated,
            desktop_updated,
        };
        if desktop_updated {
            self.last = separated.then(|| frame.data.clone());
        }
        Ok(Some(frame))
    }
}
impl Drop for Stream {
    fn drop(&mut self) {
        self.last = None;
        let mut open = self.open.0.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(cast) = open.take() {
            // SAFETY: closed once; pictures find it gone and keep their own memory.
            unsafe { rl_cast_close(cast.as_ptr()) };
        }
    }
}
/// Sleeps until `fd` can be read, at most `timeout` milliseconds; -1 for ever.
pub(crate) fn wait(fd: BorrowedFd<'_>, timeout: i32) -> bool {
    let mut poll = libc::pollfd {
        fd: fd.as_raw_fd(),
        events: libc::POLLIN,
        revents: 0,
    };
    loop {
        // SAFETY: one live entry.
        let result = unsafe { libc::poll(&mut poll, 1, timeout) };
        if result >= 0 || std::io::Error::last_os_error().kind() != std::io::ErrorKind::Interrupted
        {
            return result > 0 && poll.revents & libc::POLLIN != 0;
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PlaneLayout {
    pub offset: u32,
    pub stride: u32,
}
/// The compositor gets its buffer back when the last picture using it is dropped.
struct Buffer {
    raw: Raw,
    open: Arc<Open>,
    drawn: OnceLock<Result<(), Error>>,
}
// SAFETY: the memory is read only, belongs to the picture, and the C side locks.
unsafe impl Send for Buffer {}
// SAFETY: as above.
unsafe impl Sync for Buffer {}

pub struct Frame {
    data: Arc<Buffer>,
    pub cursor: Option<Cursor>,
    pub desktop_updated: bool,
    separated: bool,
}
impl Frame {
    pub fn cursor_separated(&self) -> bool {
        self.separated
    }
    pub fn width(&self) -> u32 {
        self.data.raw.width
    }
    pub fn height(&self) -> u32 {
        self.data.raw.height
    }
    pub fn fourcc(&self) -> u32 {
        self.data.raw.fourcc
    }
    pub fn stride(&self) -> u32 {
        self.data.raw.strides[0]
    }
    pub fn modifier(&self) -> u64 {
        self.data.raw.modifier
    }
    /// CLOCK_MONOTONIC in nanoseconds, or 0 when the compositor gives none.
    pub fn presented_ns(&self) -> u64 {
        if self.desktop_updated {
            self.data.raw.presented_ns
        } else {
            0
        }
    }
    pub fn bytes(&self) -> Option<&[u8]> {
        (self.data.raw.dmabuf == 0 && !self.data.raw.bytes.is_null()).then(|| {
            // SAFETY: a mapping of at least this length that the picture owns a share of.
            unsafe {
                std::slice::from_raw_parts(self.data.raw.bytes, self.data.raw.bytes_length as usize)
            }
        })
    }
    /// Layout only. Call [`Self::wait_drawn`] before reading any pixels.
    pub fn dmabuf(&self) -> Option<impl Iterator<Item = (BorrowedFd<'_>, PlaneLayout)>> {
        (self.data.raw.dmabuf != 0).then(|| {
            (0..self.data.raw.planes as usize).map(|plane| {
                // SAFETY: open while the picture lives.
                let fd = unsafe { BorrowedFd::borrow_raw(self.data.raw.fds[plane]) };
                let layout = PlaneLayout {
                    offset: self.data.raw.offsets[plane],
                    stride: self.data.raw.strides[plane],
                };
                (fd, layout)
            })
        })
    }
    /// Wait once per dequeue, on the reader. A skipped picture retains
    /// UNSCHEDULED_RELEASE. It never has a reader to signal a release for.
    pub fn wait_drawn(&self) -> Result<(), Error> {
        self.data.drawn.get_or_init(|| self.acquire()).clone()
    }

    fn acquire(&self) -> Result<(), Error> {
        if let Some((fd, _)) = self.dmabuf().and_then(|mut planes| planes.next()) {
            // SAFETY: this is the sole acquire and the frame owns the imported sync objects.
            match unsafe { rl_cast_acquire(&self.data.raw) } {
                0 if !wait(fd, 1000) => {
                    return Err(Error::Lost(
                        "the compositor's GPU fence did not signal".into(),
                    ));
                }
                0 | 1 => {}
                code => {
                    return Err(Error::Lost(format!(
                        "the compositor's GPU did not finish drawing ({code})"
                    )));
                }
            }
        }
        Ok(())
    }
}
impl Drop for Buffer {
    fn drop(&mut self) {
        // SAFETY: released once; without its stream only the memory is given up.
        self.open
            .with(|cast| unsafe { rl_cast_release(cast, &mut self.raw) });
    }
}

#[test]
fn only_a_kwin_video_producer_gets_the_portal_exception() {
    unsafe extern "C" {
        fn rl_cast_is_kwin(name: *const c_char, kind: *const c_char) -> bool;
    }
    let output = c"Stream/Output/Video".as_ptr();
    // SAFETY: the two properties are either null or live C strings.
    unsafe {
        assert!(rl_cast_is_kwin(c"kwin_wayland".as_ptr(), output));
        for other in [
            c"gnome-shell".as_ptr(),
            c"kwin_wayland_test".as_ptr(),
            std::ptr::null(),
        ] {
            assert!(!rl_cast_is_kwin(other, output));
        }
        assert!(!rl_cast_is_kwin(
            c"kwin_wayland".as_ptr(),
            c"Video/Source".as_ptr()
        ));
        assert!(!rl_cast_is_kwin(c"kwin_wayland".as_ptr(), std::ptr::null()));
    }
}

#[test]
fn the_cursor_can_be_first_to_read_a_replaced_picture_and_only_waits_once() {
    use std::{
        io::{Read, Write},
        os::unix::net::UnixStream,
    };
    let (mut signal, mut fence) = UnixStream::pair().unwrap();
    // SAFETY: Raw contains only integers and nullable pointers. No PipeWire
    // memory means implicit sync, and the fixture keeps its own fd open.
    let mut raw: Raw = unsafe { std::mem::zeroed() };
    raw.dmabuf = 1;
    raw.planes = 1;
    raw.fds[0] = fence.as_raw_fd();
    let data = Arc::new(Buffer {
        raw,
        open: Arc::new(Open(Mutex::new(None))),
        drawn: OnceLock::new(),
    });
    let cursor = Frame {
        data: data.clone(),
        cursor: None,
        separated: true,
        desktop_updated: false,
    };
    drop(data);
    assert!(cursor.data.drawn.get().is_none());
    signal.write_all(&[1]).unwrap();
    cursor.wait_drawn().unwrap();
    fence.read_exact(&mut [0]).unwrap();
    assert!(!wait(cursor.dmabuf().unwrap().next().unwrap().0, 0));
    cursor.wait_drawn().unwrap();
}
