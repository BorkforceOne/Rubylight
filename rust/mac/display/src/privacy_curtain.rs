//! On a virtual stream the local displays can be covered without covering the picture.
//! Only a disposable process owns the windows. Its private stdin closes if the host dies.

use crate::{
    display,
    helper::{self, Helper},
};
use anyhow::{Context, Result, ensure};
use butterpollo_config::config::PrivacyCurtainMode;
use std::{
    io::Read,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

#[derive(Clone)]
pub struct PosterBitmap {
    pub width: u32,
    pub height: u32,
    pub bgra: Vec<u8>,
}

pub struct CurtainSpec {
    pub mode: PrivacyCurtainMode,
    pub captured_output: Option<String>,
    pub poster: Option<PosterBitmap>,
}

pub struct CurtainHandle {
    count: u32,
    stop: Arc<AtomicBool>,
    worker: Option<thread::JoinHandle<()>>,
}
impl Drop for CurtainHandle {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(worker) = self.worker.take() {
            worker.thread().unpark();
            let _ = worker.join();
        }
    }
}

fn targets(captured: u32, displays: &[(u32, bool)]) -> Result<Vec<u32>> {
    ensure!(
        displays.contains(&(captured, true)),
        "Choose a separate Rubylight virtual display to hide local screens on a Mac"
    );
    let ids: Vec<_> = displays
        .iter()
        .filter_map(|&(id, virt)| (!virt).then_some(id))
        .collect();
    ensure!(!ids.is_empty(), "No separate local display is awake");
    Ok(ids)
}

fn screens(captured: u32) -> Result<Vec<u32>> {
    let mut ids = targets(
        captured,
        &display::monitors()?
            .iter()
            .filter(|m| m.info.active)
            .map(|m| (m.core_graphics_id(), m.is_rubylight()))
            .collect::<Vec<_>>(),
    )?;
    ids.sort_unstable();
    Ok(ids)
}

impl CurtainHandle {
    pub fn monitors_covered(&self) -> u32 {
        self.count
    }
    pub fn dismiss_signal(&self) -> Option<impl Fn() + Send + 'static> {
        let stop = self.stop.clone();
        Some(move || stop.store(true, Ordering::Release))
    }
    pub fn show(spec: CurtainSpec, on_emergency: impl Fn() + Send + 'static) -> Result<Self> {
        ensure!(
            spec.mode == PrivacyCurtainMode::Blank,
            "Choose Black screen for the Mac privacy curtain"
        );
        let output = spec.captured_output.context("No stream display")?;
        let captured = display::monitors()?
            .iter()
            .find(|m| m.matches(&output))
            .context("Stream display disconnected")?
            .core_graphics_id();
        let count = screens(captured)?.len() as u32;
        let mut helper = Helper::of_host(
            "--cover-mac-screens",
            &[captured],
            Instant::now() + Duration::from_secs(3),
        )?;
        let stop = Arc::new(AtomicBool::new(false));
        let done = stop.clone();
        let worker = thread::Builder::new()
            .name("privacy curtain".into())
            .spawn(move || {
                while !done.load(Ordering::Acquire) {
                    if helper.ended() {
                        on_emergency();
                        break;
                    }
                    thread::park_timeout(Duration::from_millis(100));
                }
            })?;
        Ok(Self {
            count,
            stop,
            worker: Some(worker),
        })
    }
}

#[link(name = "AppKit", kind = "framework")]
unsafe extern "C" {}

/// Runs on the main thread of the display helper. A click on a black panel
/// dismisses all of them. Never change display settings or take keyboard focus.
pub fn cover_screens(captured: u32) -> Result<()> {
    use objc2::{
        class, msg_send,
        rc::{Retained, autoreleasepool},
        runtime::AnyObject,
    };
    use objc2_foundation::{NSArray, NSDate, NSRect, ns_string};
    // An independent exit path even when WindowServer stops answering.
    thread::spawn(|| {
        let _ = std::io::stdin().read(&mut [0]);
        std::process::exit(0)
    });
    let local = screens(captured)?;
    // SAFETY: All AppKit messages run on this process's main thread. The array
    // retains its screens and the panels live until this process exits.
    unsafe {
        let app: Retained<AnyObject> = msg_send![class!(NSApplication), sharedApplication];
        let _: bool = msg_send![&*app,setActivationPolicy:2isize];
        let _: () = msg_send![&*app, finishLaunching];
        let available: Retained<NSArray<AnyObject>> = msg_send![class!(NSScreen), screens];
        let mut panels = Vec::new();
        for screen in available.iter() {
            let desc: Retained<AnyObject> = msg_send![&*screen, deviceDescription];
            let number: Retained<AnyObject> =
                msg_send![&*desc,objectForKey:ns_string!("NSScreenNumber")];
            let id: u32 = msg_send![&*number, unsignedIntValue];
            if !local.contains(&id) {
                continue;
            }
            let bounds: NSRect = msg_send![&*screen, frame];
            let panel: objc2::rc::Allocated<AnyObject> = msg_send![class!(NSPanel), alloc];
            let panel: Retained<AnyObject> = msg_send![panel,initWithContentRect:bounds,styleMask:128usize,backing:2usize,defer:false];
            let black: Retained<AnyObject> = msg_send![class!(NSColor), blackColor];
            let _: () = msg_send![&*panel,setBackgroundColor:&*black];
            let _: () = msg_send![&*panel,setHidesOnDeactivate:false];
            let _: () = msg_send![&*panel,setLevel:1000isize];
            let _: () = msg_send![&*panel,setCollectionBehavior:(1usize|16|64|256)];
            let _: () = msg_send![&*panel, orderFrontRegardless];
            let _: () = msg_send![&*panel, display];
            let visible: bool = msg_send![&*panel, isVisible];
            ensure!(visible, "A local screen could not be covered");
            panels.push((panel, screen));
        }
        ensure!(panels.len() == local.len(), "Local display layout changed");
        helper::answer(Ok(()))?;
        let mut next = Instant::now();
        loop {
            let clicked = autoreleasepool(|_| {
                let until = NSDate::dateWithTimeIntervalSinceNow(0.1);
                let event: Option<Retained<AnyObject>> = msg_send![&*app,nextEventMatchingMask:usize::MAX,untilDate:&*until,inMode:ns_string!("kCFRunLoopDefaultMode"),dequeue:true];
                if let Some(event) = event {
                    let kind: usize = msg_send![&*event, type];
                    if matches!(kind, 1 | 3) {
                        return true;
                    }
                    let _: () = msg_send![&*app,sendEvent:&*event];
                }
                false
            });
            if clicked {
                return Ok(());
            }
            if Instant::now() >= next {
                if screens(captured)? != local {
                    return Ok(());
                }
                for (panel, screen) in &panels {
                    let bounds: NSRect = msg_send![&**screen, frame];
                    let previous: NSRect = msg_send![&**panel, frame];
                    if bounds != previous {
                        let _: () = msg_send![&**panel,setFrame:bounds,display:true];
                    }
                }
                next = Instant::now() + Duration::from_secs(1);
            }
        }
    }
}

#[test]
fn curtain_never_covers_a_stream_display_or_another_virtual_desktop() {
    let screens = [(1, false), (2, true), (3, false), (4, true)];
    assert_eq!(targets(2, &screens).unwrap(), [1, 3]);
    assert!(targets(1, &screens).is_err());
    assert!(targets(5, &screens).is_err());
    assert!(targets(2, &[(2, true)]).is_err());
}
