//! The pages of Chrome, Edge and the programs made with them (Electron, WebView2), which tell UI
//! Automation of a focus only once somebody asked about the page itself.
use super::element::{bounding_rect, cache, describe};
use anyhow::{Context, Result};
use butterpollo_input_policy::text_input;
use std::time::{Duration, Instant};
use windows::{
    Win32::{
        Foundation::{HWND, LPARAM},
        System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance},
        UI::{
            Accessibility::{
                CUIAutomation8, IUIAutomation, IUIAutomation2, IUIAutomationCacheRequest,
                IUIAutomationElement,
            },
            WindowsAndMessaging::{EnumChildWindows, GetClassNameW, IsWindow, IsWindowVisible},
        },
    },
    core::{BOOL, Interface},
};

/// The window Chromium keeps over each page for programs like this one.
const CLASS: &str = "Chrome_RenderWidgetHostHWND";
/// How long a page may take for an answer, in milliseconds: the next focus waits behind it.
const LIMIT: u32 = 1_500;
/// A page that used up the limit hangs, and is left alone for [`PAUSE`]. One without a document
/// yet fails sooner, even in a browser that is just starting on a busy PC, and is asked again at
/// the next focus or tap.
const HANGS: Duration = Duration::from_millis(LIMIT as u64 - 100);
const PAUSE: Duration = Duration::from_secs(10);

/// Reads what has the focus.
pub(super) type Focus =
    fn(&IUIAutomation, &IUIAutomationCacheRequest) -> windows::core::Result<IUIAutomationElement>;

/// The pages in front, asked through UI Automation of their own, which waits only so long.
#[derive(Default)]
pub(super) struct Pages {
    automation: Option<IUIAutomation>,
    /// By window: the pages that answered, and those (or programs) left alone until then.
    pub(super) asked: Vec<(isize, Option<Instant>)>,
}

impl Pages {
    /// Asks the pages `window` shows, each once. Chromium describes a page only from its first
    /// question on, as that costs it some work, and a question about its address bar is not one:
    /// whoever used that first never heard of the page's text fields (Rubylight#338). So this is
    /// only for a watcher that a touch device wants ([`super::Watch::On`]).
    pub(super) unsafe fn ask(&mut self, window: isize) {
        self.forget();
        for page in shown(window) {
            if self.asked.iter().any(|&(asked, _)| asked == page) {
                continue;
            }
            let began = Instant::now();
            // SAFETY: the caller is on the watcher's thread, with COM initialized.
            match unsafe { self.question(page) } {
                Ok(kind) => {
                    tracing::debug!(kind, "asked a browser's page for its text fields");
                    self.asked.push((page, None));
                }
                Err(error) => {
                    let hangs = began.elapsed() >= HANGS;
                    tracing::debug!(error = %format!("{error:#}"), hangs, "a browser's page did not answer");
                    if hangs {
                        self.asked.push((page, Some(Instant::now() + PAUSE)));
                        return;
                    }
                }
            }
        }
    }

    /// Whether a text field at `point` has the focus now, by its place as it is read here. One
    /// without a place is on no point: any tap would open its keyboard. `window`, in front, is
    /// left alone for a while when its program hangs, as a page is.
    pub(super) unsafe fn field_at(
        &mut self,
        focused: Focus,
        window: isize,
        point: [i32; 2],
    ) -> bool {
        self.forget();
        if self.asked.iter().any(|&(asked, _)| asked == window) {
            return false;
        }
        let began = Instant::now();
        // SAFETY: the caller is on the watcher's thread, with COM initialized.
        let element = unsafe {
            self.automation()
                .and_then(|automation| Ok(focused(automation, &cache(automation)?)?))
        };
        match element {
            // SAFETY: `element` was just built with the watcher's cache, on this thread.
            Ok(element) => unsafe {
                bounding_rect(&element).is_some_and(|at| text_input::holds(at, point))
                    && text_input::classify(&describe(&element)).is_some()
            },
            Err(error) => {
                let hangs = began.elapsed() >= HANGS;
                tracing::debug!(error = %format!("{error:#}"), hangs, "a tapped program did not say what has the focus");
                if hangs {
                    self.asked.push((window, Some(Instant::now() + PAUSE)));
                }
                false
            }
        }
    }

    /// Drops the windows that are gone and those left alone for long enough.
    fn forget(&mut self) {
        let now = Instant::now();
        self.asked.retain(|&(page, until)| {
            // SAFETY: only reads whether a window lives; one that is gone fails.
            until.is_none_or(|until| now < until)
                && unsafe { IsWindow(Some(HWND(page as _))) }.as_bool()
        });
    }

    unsafe fn automation(&mut self) -> Result<&IUIAutomation> {
        if self.automation.is_none() {
            // SAFETY: the caller is on the watcher's thread, with COM initialized.
            self.automation = Some(unsafe { limited()? });
        }
        self.automation.as_ref().context("no UI Automation")
    }

    /// The control type of the page in `page`. Its window alone is the browser's own part; the
    /// document in it is what has to be asked.
    unsafe fn question(&mut self, page: isize) -> Result<i32> {
        // SAFETY: the caller is on the watcher's thread, with COM initialized; a window that is
        // gone fails.
        unsafe {
            let automation = self.automation()?;
            let window = automation.ElementFromHandle(HWND(page as _))?;
            let document = automation
                .RawViewWalker()?
                .GetFirstChildElement(&window)
                .context("no document yet")?;
            Ok(document.CurrentControlType()?.0)
        }
    }
}

/// UI Automation that gives up on a program after [`LIMIT`].
unsafe fn limited() -> Result<IUIAutomation> {
    // SAFETY: the caller is on the watcher's thread, with COM initialized.
    unsafe {
        let automation: IUIAutomation2 =
            CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER)
                .context("UI Automation has no time limits")?;
        automation.SetConnectionTimeout(LIMIT)?;
        automation.SetTransactionTimeout(LIMIT)?;
        Ok(automation.cast()?)
    }
}

fn shown(window: isize) -> Vec<isize> {
    unsafe extern "system" fn each(child: HWND, pages: LPARAM) -> BOOL {
        let mut class = [0u16; 32];
        // SAFETY: `pages` is the vector below, alive for the whole enumeration; the rest reads
        // a window into a live local.
        unsafe {
            let len = GetClassNameW(child, &mut class).max(0) as usize;
            if String::from_utf16_lossy(&class[..len]) == CLASS && IsWindowVisible(child).as_bool()
            {
                (*(pages.0 as *mut Vec<isize>)).push(child.0 as isize);
            }
        }
        true.into()
    }
    let mut pages = Vec::new();
    // SAFETY: the callback only uses `pages`, which outlives this synchronous call.
    unsafe {
        let _ = EnumChildWindows(
            Some(HWND(window as _)),
            Some(each),
            LPARAM(&raw mut pages as isize),
        );
    }
    pages
}
