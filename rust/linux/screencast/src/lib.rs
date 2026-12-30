//! Captures an output through the desktop's own screen cast, for desktops without the capture
//! protocols of wlroots: GNOME through Mutter's interface, KDE through KWin's, and any other
//! through the screen-sharing portal, where the user approves it once. The pictures come from
//! PipeWire, in the compositor's GPU buffers or in shared memory.
#![cfg(target_os = "linux")]

#[cfg(test)]
mod early_tests;
mod kwin;
mod layouts;
mod mutter;
mod portal;
mod stream;

pub use kwin::VirtualOutput;
use std::{
    os::fd::{BorrowedFd, OwnedFd},
    path::PathBuf,
    time::{Duration, Instant},
};
pub use stream::{Cursor, Error, Frame, PlaneLayout};

#[derive(Clone, Debug, Default)]
pub struct Options {
    /// Called once on the PipeWire loop before it delivers pictures.
    pub on_streaming: Option<extern "C" fn()>,
    /// The compositor's connection; `None` on X11.
    pub connection: Option<wayland_client::Connection>,
    /// The connector's name, such as `DP-1`. The first output, or the one the user picks, when
    /// `None`.
    pub output: Option<String>,
    /// Include the pointer. A snapshot needs it drawn in the picture.
    pub cursor: bool,
    /// The caller can draw a separate pointer or send it to the client.
    pub cursor_metadata: bool,
    /// The most pictures the desktop may send. KWin sends each as it is drawn.
    pub refresh_mhz: u32,
    /// Take GPU buffers of these layouts. Shared memory when empty.
    pub modifiers: Vec<u64>,
    /// Render device selected for this cast, to import explicit synchronization points.
    pub render_node: Option<PathBuf>,
    /// Prefer a 10-bit BT.2020 PQ buffer when available.
    pub hdr: bool,
    /// Where the portal's permission is kept, so that it asks only once.
    pub permission: Option<PathBuf>,
}

impl Options {
    fn metadata(&self) -> bool {
        self.cursor && self.cursor_metadata
    }
}

/// What the desktop answered: where its pictures are, and what keeps them coming.
struct Cast {
    /// The portal's restricted connection and, since v6, the stream's stable object serial.
    remote: Option<(OwnedFd, Option<u64>)>,
    node: u32,
    metadata: bool,
    /// The size the stream has to have, where asking for another would change the display.
    size: Option<(u32, u32)>,
    /// Dropping it ends the cast.
    _session: Box<dyn Send>,
}

/// Which way a capture takes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Way {
    Mutter,
    Kwin,
    Portal,
    /// The display of SteamOS' Game Mode.
    GameMode,
    /// An already owned PipeWire stream. Never consult another desktop if it closes.
    Gamescope {
        node: u32,
        cookie: u32,
        serial: u64,
        width: u32,
        height: u32,
    },
}
impl Way {
    pub fn name(self) -> &'static str {
        match self {
            Self::Mutter => "org.gnome.Mutter.ScreenCast",
            Self::Kwin => "zkde_screencast_unstable_v1",
            Self::Portal => "org.freedesktop.portal.ScreenCast",
            Self::GameMode | Self::Gamescope { .. } => "gamescope",
        }
    }
}

pub struct Capture {
    // Before the cast: the stream ends first.
    stream: stream::Stream,
    _cast: Cast,
    way: Way,
    embedded: Option<Box<dyn FnOnce() -> Result<Self, Error> + Send>>,
}
impl Capture {
    /// Opens the first way that works. Only the portal asks the user.
    pub fn open(options: &Options) -> Result<Self, Error> {
        let mut refused = Vec::new();
        for way in [Way::Mutter, Way::Kwin, Way::Portal] {
            match Self::open_way(way, options) {
                Ok(capture) => return Ok(capture),
                Err(error @ Error::Selection(_)) => return Err(error),
                Err(Error::Unsupported) => {}
                Err(error) => refused.push(format!("{}: {error}", way.name())),
            }
        }
        Err(match refused.is_empty() {
            true => Error::Unsupported,
            false => Error::Refused(refused.join("; ")),
        })
    }
    pub fn open_way(way: Way, options: &Options) -> Result<Self, Error> {
        let cast = match way {
            Way::Mutter => return Self::native(way, options, mutter::cast),
            Way::Kwin => return Self::native(way, options, kwin::cast),
            Way::Portal => return portal::open(options),
            Way::GameMode => Cast {
                remote: None,
                node: options
                    .connection
                    .as_ref()
                    .ok_or(Error::Unsupported)
                    .and_then(|connection| {
                        rubylight_linux_desktop::game_mode::video_node(connection)
                            .map_err(|error| Error::Refused(format!("{error:#}")))
                    })?,
                metadata: false,
                size: None,
                _session: Box::new(()),
            },
            Way::Gamescope {
                node,
                width,
                height,
                ..
            } => Cast {
                remote: None,
                node,
                metadata: false,
                size: Some((width, height)),
                _session: Box::new(()),
            },
        };
        Self::from_cast(way, options, cast)
    }
    /// A specific KWin window. Failure must not try a monitor or ask for another source.
    pub fn open_kwin_window(options: &Options, uuid: &str) -> Result<Self, Error> {
        let uuid = uuid.to_owned();
        Self::native(Way::Kwin, options, move |options| {
            kwin::window(options, &uuid)
        })
    }
    /// Open only the GNOME window the local Shell reported for this session.
    pub fn open_mutter_window(options: &Options, token: u64) -> Result<Self, Error> {
        Self::native(Way::Mutter, options, move |options| {
            mutter::window(options, token)
        })
    }
    /// A native compositor can reject separate pointers or omit the requested
    /// PipeWire metadata. Retry only the same output or window, never a picker.
    fn native(
        way: Way,
        options: &Options,
        open: impl Fn(&Options) -> Result<Cast, Error> + Send + 'static,
    ) -> Result<Self, Error> {
        let cast = open(options);
        if !options.metadata() {
            return Self::from_cast(way, options, cast?);
        }
        let mut fallback = options.clone();
        fallback.cursor_metadata = false;
        let embedded = move || Self::from_cast(way, &fallback, open(&fallback)?);
        if matches!(cast, Err(Error::Refused(_))) {
            return embedded();
        }
        let mut capture = Self::from_cast(way, options, cast?)?;
        capture.embedded = Some(Box::new(embedded));
        Ok(capture)
    }
    fn from_cast(way: Way, options: &Options, mut cast: Cast) -> Result<Self, Error> {
        let stream = stream::Stream::open(&mut cast, options, way)?;
        Ok(Self {
            stream,
            _cast: cast,
            way,
            embedded: None,
        })
    }
    pub fn protocol(&self) -> &'static str {
        self.way.name()
    }
    /// The newest picture, or `None` when there is no new one by `deadline`.
    pub fn next(&mut self, deadline: Option<Instant>) -> Result<Option<Frame>, Error> {
        loop {
            if let Some(frame) = self.stream.take()? {
                if let Some(embedded) = self.embedded.take()
                    && !frame.cursor_separated()
                {
                    drop(frame);
                    *self = embedded()?;
                    continue;
                }
                return Ok(Some(frame));
            }
            let timeout = match deadline.map(|end| end.saturating_duration_since(Instant::now())) {
                Some(Duration::ZERO) => return Ok(None),
                Some(left) => left.as_micros().div_ceil(1000).min(i32::MAX as u128) as i32,
                None => -1,
            };
            stream::wait(self.stream.poll_fd(), timeout);
        }
    }
    /// Readable when [`Self::next`] has something to do.
    pub fn poll_fd(&self) -> BorrowedFd<'_> {
        self.stream.poll_fd()
    }
}
pub use layouts::{Gpu, gpu};
