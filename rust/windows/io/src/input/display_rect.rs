//! Display and streamed-window rectangle lookup and coordinate mapping for [`Injector`].

use super::*;

// A thread that injects input follows a desktop change on a refused SendInput.
// The cursor reader is now a different thread and must follow independently.
fn read_cursor<T>(
    retry: &mut Option<Instant>,
    mut read: impl FnMut() -> Option<T>,
    follow: impl FnOnce(),
) -> Option<T> {
    read().or_else(|| {
        let now = Instant::now();
        if retry.is_some_and(|due| now < due) {
            return None;
        }
        *retry = Some(now + Duration::from_millis(250));
        follow();
        read()
    })
}

/// A display looked up on its own thread.
pub(super) struct Lookup {
    pub(super) output: String,
    pub(super) started: std::time::Instant,
    /// None once its result was used.
    pub(super) thread: Option<std::thread::JoinHandle<Result<RECT>>>,
}

/// How often a display's rectangle is read again, and a missing display
/// looked up again: the lookup enumerates every display.
pub(super) const RECT_INTERVAL: std::time::Duration = std::time::Duration::from_millis(500);
/// How often a streamed window's rectangle is read again: a window is moved
/// and resized far more often than a display, and reading it is cheap.
pub(super) const WINDOW_RECT_INTERVAL: std::time::Duration = std::time::Duration::from_millis(100);
/// The start of a window capture target (`capture::WindowTarget`).
const WINDOW_PREFIX: &str = "window:";
/// How often absolute input ignored for a missing display is reported.
const MISSING_DISPLAY_WARNING: std::time::Duration = std::time::Duration::from_secs(10);

/// How long the rectangle of `output` is used before it is read again.
pub(super) fn rect_interval(output: &str) -> std::time::Duration {
    if output.starts_with(WINDOW_PREFIX) {
        WINDOW_RECT_INTERVAL
    } else {
        RECT_INTERVAL
    }
}

#[derive(Clone, Copy)]
pub struct RectHooks {
    pub window_rect: fn(&str) -> Option<RECT>,
    pub display_name_for_id: fn(&str) -> Option<String>,
}
static RECT_HOOKS: std::sync::OnceLock<RectHooks> = std::sync::OnceLock::new();
pub fn set_rect_hooks(hooks: RectHooks) {
    let _ = RECT_HOOKS.set(hooks);
}

/// The desktop rectangle of `output`: a GDI name, a device ID, or empty for
/// the first display.
pub(super) fn display_rect(output: &str) -> Result<RECT> {
    // The app's window streamed in place of a display: input maps onto the
    // window's captured area, wherever it is (butterpollo_media_policy::app_window).
    if output.starts_with(WINDOW_PREFIX) {
        return RECT_HOOKS
            .get()
            .and_then(|hooks| (hooks.window_rect)(output))
            .ok_or_else(|| anyhow::anyhow!("input window missing"));
    }
    // Before capture publishes its GDI name, the configured display is
    // often a device ID ({...}); input arriving then was dropped.
    let name = RECT_HOOKS
        .get()
        .and_then(|hooks| (hooks.display_name_for_id)(output))
        .unwrap_or_else(|| output.to_owned());
    crate::os_helpers::active_displays_gdi()
        .into_iter()
        .find_map(|(display_name, rect)| {
            (output.is_empty() || display_name.eq_ignore_ascii_case(&name)).then_some(rect)
        })
        .ok_or_else(|| anyhow::anyhow!("input display missing"))
}

/// The rectangle after a periodic re-read (`read`): a display that could not be read keeps its
/// last one (a mode change mid-read), but a streamed window that is closed, minimised or replaced
/// has none, so absolute input waits instead of landing on whatever is there now. Relative input
/// needs no rectangle and goes on.
pub(super) fn reread_rect(output: &str, last: Option<RECT>, read: Option<RECT>) -> Option<RECT> {
    match read {
        Some(rect) => Some(rect),
        None if output.starts_with(WINDOW_PREFIX) => None,
        None => last,
    }
}

/// The current rectangle of a display by GDI name, read cheaply from its mode.
pub(super) fn current_rect(name: &str) -> Option<RECT> {
    if name.starts_with(WINDOW_PREFIX) {
        return RECT_HOOKS.get().and_then(|hooks| (hooks.window_rect)(name));
    }
    crate::os_helpers::current_display_rect_gdi(name)
}

/// The virtual screen, the rectangle around every display.
pub(super) fn virtual_screen() -> RECT {
    // SAFETY: GetSystemMetrics takes an index and touches no memory of ours.
    unsafe {
        let (left, top) = (
            GetSystemMetrics(SM_XVIRTUALSCREEN),
            GetSystemMetrics(SM_YVIRTUALSCREEN),
        );
        RECT {
            left,
            top,
            right: left + GetSystemMetrics(SM_CXVIRTUALSCREEN),
            bottom: top + GetSystemMetrics(SM_CYVIRTUALSCREEN),
        }
    }
}

/// Whether `ClipCursor` confines the cursor: `clip` (from `GetClipCursor`) is not the whole
/// virtual screen `screen`, which is what Windows reports for an unclipped cursor.
pub(super) fn confines(clip: RECT, screen: RECT) -> bool {
    !(clip.left <= screen.left
        && clip.top <= screen.top
        && clip.right >= screen.right
        && clip.bottom >= screen.bottom)
}

/// Windows' cursor as fractions of the stream, for a client that follows it (automatic mouse
/// mode, `butterpollo_input_policy::client_cursor::OsCursor`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OsCursorReading {
    /// Windows visibly shows a cursor: `CURSOR_SHOWING` without `CURSOR_SUPPRESSED`, with a
    /// non-null cursor image.
    pub showing: bool,
    /// Its hotspot as fractions of the whole stream, bars included; None off the streamed
    /// display.
    pub position: Option<(f64, f64)>,
    /// The range `ClipCursor` confines the hotspot to, as the inclusive top-left and
    /// bottom-right points across the stream (`display_policy::clip_in_stream`); None while
    /// it is not confined.
    pub clip: Option<[(f64, f64); 2]>,
}

/// Whether Windows is visibly drawing a cursor (`CURSOR_SHOWING` without `CURSOR_SUPPRESSED`,
/// with a non-null cursor handle). While `CURSOR_SUPPRESSED` is set (touch/pen suppression),
/// Windows does not draw a cursor on screen, so automatic mouse mode must not report a
/// DWM-composited cursor.
pub(super) const fn os_cursor_showing(flags: u32, has_cursor: bool) -> bool {
    has_cursor && (flags & CURSOR_SHOWING.0) != 0 && (flags & CURSOR_SUPPRESSED.0) == 0
}

impl Injector {
    /// The stream's size, so absolute input skips the bars around a display of
    /// another shape, as the encoder adds them.
    pub fn set_stream_size(&mut self, width: u32, height: u32) {
        let size = (width > 0 && height > 0).then_some((width, height));
        if self.stream != size
            && let Some(worker) = &self.desktop
        {
            worker.update(move |i| i.set_stream_size(width, height));
        }
        self.stream = size;
    }
    /// Where the display's picture sits in the stream, when it does not fill it.
    pub(super) fn picture(&self) -> Option<(Size, Picture)> {
        bounds(self.rect?).picture(self.stream)
    }
    pub(super) fn on_display(&self, x: f32, y: f32) -> (f32, f32) {
        input_dispatch::on_display(x, y, self.picture())
    }
    /// The host cursor as fractions of the whole stream, bars included, or
    /// None off the stream's display or before it is known. The couch menu
    /// reads it only when a relative mouse's hold or click needs a position
    /// (docs/couch-menu-design.md 3.2).
    pub fn pointer_in_stream(&mut self) -> Option<(f32, f32)> {
        self.settle_lookup(false);
        let rect = self.rect?;
        let mut point = POINT::default();
        read_cursor(
            &mut self.cursor_retry,
            || {
                // SAFETY: Windows writes to a live POINT.
                unsafe { GetCursorPos(&mut point) }.ok()
            },
            keep_on_input_desktop,
        )?;
        bounds(rect).cursor([point.x, point.y], self.picture())
    }
    /// Windows' cursor on the stream's display, read on the control thread once a pass for a
    /// client that follows it: whether it shows, where its hotspot is and its clip, all in
    /// physical pixels (the process is per-monitor DPI aware). None before the display is
    /// known, or when Windows refuses a read (another input desktop, such as UAC's): the
    /// caller keeps the last reading.
    pub fn os_cursor(&mut self) -> Option<OsCursorReading> {
        if self.resizing {
            return None;
        }
        self.settle_lookup(false);
        let rect = self.rect?;
        let mut info = CURSORINFO {
            cbSize: size_of::<CURSORINFO>() as u32,
            ..Default::default()
        };
        let mut clip = RECT::default();
        read_cursor(
            &mut self.cursor_retry,
            || {
                // SAFETY: Both outputs are live and CURSORINFO has the required size.
                unsafe {
                    GetCursorInfo(&mut info).ok()?;
                    GetClipCursor(&mut clip).ok()
                }
            },
            keep_on_input_desktop,
        )?;
        // Read again only after the display's rectangle was (`refresh`, `found`).
        let screen = *self.virtual_screen.get_or_insert_with(virtual_screen);
        let showing = os_cursor_showing(info.flags.0, !info.hCursor.0.is_null());
        let position = bounds(rect)
            .cursor([info.ptScreenPos.x, info.ptScreenPos.y], self.picture())
            .map(|(x, y)| (f64::from(x), f64::from(y)));
        let clip = if confines(clip, screen) {
            let stream = self.stream.unwrap_or((0, 0));
            butterpollo_media_policy::display_policy::clip_in_stream(
                (clip.left, clip.top, clip.right, clip.bottom),
                (rect.left, rect.top, rect.right, rect.bottom),
                stream,
            )
        } else {
            None
        };
        Some(OsCursorReading {
            showing,
            position,
            clip,
        })
    }
    /// Map absolute input onto `output` from now on: the stream's display can
    /// be created, recreated or renamed after input began.
    pub fn set_output(&mut self, output: &str) {
        if let Some(worker) = &self.desktop {
            let output = output.to_owned();
            worker.update(move |i| i.set_output(&output));
        }
        if output.is_empty() {
            return;
        }
        if self
            .lookup
            .as_ref()
            .is_some_and(|lookup| !lookup.output.eq_ignore_ascii_case(output))
        {
            self.lookup = None;
        }
        self.settle_lookup(false);
        let renamed = !output.eq_ignore_ascii_case(&self.output);
        if self.rect.is_none() {
            // Until the display exists, follow the session's name, and look
            // the same name up again only every RECT_INTERVAL.
            if renamed || self.rect_read.elapsed() >= RECT_INTERVAL {
                self.output = output.to_owned();
                self.resolve_rect();
            }
            return;
        }
        // The rectangle and the name change together once it is found; a
        // name not found is looked up again every RECT_INTERVAL.
        if renamed
            && self.lookup.as_ref().is_none_or(|lookup| {
                !lookup.output.eq_ignore_ascii_case(output)
                    || lookup.started.elapsed() >= RECT_INTERVAL
            })
        {
            self.look_up(output);
        }
    }
    /// While the display changes its size, a position on it means nothing: lets go of the mouse
    /// buttons, touches and pen, and drops what comes with a position until the change is over.
    /// Keys, relative movement and controllers go on. Then the rectangle is read anew, as the
    /// display keeps its name.
    pub fn hold_positions(&mut self, hold: bool) {
        if hold == self.resizing {
            return;
        }
        if let Some(worker) = &self.desktop {
            worker.update(move |i| i.hold_positions(hold));
        }
        if hold {
            if self.desktop.is_none() {
                self.release_mouse();
            }
            self.resizing = true;
            return;
        }
        self.resizing = false;
        // A lookup from before may have read the earlier size.
        if let Some(lookup) = self.lookup.take().filter(|l| l.thread.is_some()) {
            self.look_up(&lookup.output);
        }
        self.rect_read = std::time::Instant::now();
        self.rect = reread_rect(&self.output, self.rect, current_rect(&self.output));
        self.virtual_screen = None;
    }
    /// Look up a display that did not exist yet.
    pub(super) fn resolve_rect(&mut self) {
        self.rect_read = std::time::Instant::now();
        let output = self.output.clone();
        self.look_up(&output);
    }
    /// Look `output` up on another thread, unless it is being looked up: the
    /// lookup enumerates every display, which took 1.5-2.5 ms and once 18 ms
    /// on the input thread.
    pub(super) fn look_up(&mut self, output: &str) {
        if self.lookup.as_ref().is_some_and(|lookup| {
            lookup.thread.is_some() && lookup.output.eq_ignore_ascii_case(output)
        }) {
            return;
        }
        let name = output.to_owned();
        let thread = std::thread::Builder::new()
            .name("display lookup".into())
            .spawn(move || display_rect(&name));
        self.lookup = Some(Lookup {
            output: output.to_owned(),
            started: std::time::Instant::now(),
            thread: None,
        });
        match thread {
            Ok(thread) => self.lookup.as_mut().unwrap().thread = Some(thread),
            Err(_) => self.found(output.to_owned(), display_rect(output)),
        }
    }
    /// Use the result of a lookup that finished; with `wait`, of one still
    /// running.
    pub(super) fn settle_lookup(&mut self, wait: bool) {
        let Some(lookup) = &mut self.lookup else {
            return;
        };
        let Some(thread) = lookup.thread.take_if(|thread| wait || thread.is_finished()) else {
            return;
        };
        let output = lookup.output.clone();
        if let Ok(rect) = thread.join() {
            self.found(output, rect);
        }
    }
    fn found(&mut self, output: String, rect: Result<RECT>) {
        match rect {
            Ok(rect) => {
                tracing::debug!(output, "input display found");
                self.rect = Some(rect);
                self.output = output;
                self.rect_read = std::time::Instant::now();
                // Displays came or went: `os_cursor` reads the virtual screen again.
                self.virtual_screen = None;
            }
            Err(error) => tracing::debug!(%error, output, "input display unavailable"),
        }
    }
    /// The display's rectangle. Until the display exists, absolute mouse,
    /// touch and pen input is ignored, and that is reported now and then.
    pub(super) fn display(&mut self) -> Option<RECT> {
        if self.resizing {
            return None;
        }
        // Wait only for the initial display lookup; once a display rectangle is
        // known, rename/refresh lookups settle asynchronously so they never block
        // the ENet control thread.
        self.settle_lookup(self.rect.is_none());
        if self.rect.is_none()
            && self
                .display_warned
                .is_none_or(|at| at.elapsed() >= MISSING_DISPLAY_WARNING)
        {
            self.display_warned = Some(std::time::Instant::now());
            tracing::warn!(
                output = %self.output,
                "input display not found yet; absolute mouse, touch and pen input is ignored"
            );
        }
        self.rect
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refused_cursor_read_follows_the_desktop_and_throttles_retries() {
        let moved = std::cell::Cell::new(false);
        let mut retry = None;
        assert_eq!(
            read_cursor(&mut retry, || moved.get().then_some(42), || moved.set(true)),
            Some(42)
        );
        assert_eq!(
            read_cursor(&mut retry, || None::<u8>, || unreachable!()),
            None
        );
        retry = Some(Instant::now());
        assert_eq!(
            read_cursor(
                &mut retry,
                || (!moved.get()).then_some(1),
                || moved.set(false)
            ),
            Some(1)
        );
    }

    #[test]
    fn cursor_suppressed_is_not_classified_as_showing() {
        assert!(os_cursor_showing(CURSOR_SHOWING.0, true));
        assert!(!os_cursor_showing(CURSOR_SHOWING.0, false));
        assert!(!os_cursor_showing(0, true));
        // `CURSOR_SUPPRESSED` (touch/pen suppression) hides the cursor in Windows: DWM is not
        // drawing a software-composited cursor even when `hCursor` is non-null.
        assert!(!os_cursor_showing(CURSOR_SUPPRESSED.0, true));
        assert!(!os_cursor_showing(
            CURSOR_SHOWING.0 | CURSOR_SUPPRESSED.0,
            true
        ));
    }
}
