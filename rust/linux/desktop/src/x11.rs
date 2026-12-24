//! An X11 desktop's outputs through RandR.
mod private;
pub use private::PrivateDisplay;

use crate::{Output, RECT, Shared};
use anyhow::{Context, Result, ensure};
use std::sync::Arc;
use x11rb::{
    connection::{Connection, RequestConnection},
    protocol::{
        Event,
        randr::{self, ConnectionExt as _},
        xproto::ConnectionExt as _,
    },
};

// Do not reinterpret a lost Wayland socket as an authoritative X11 session.
pub(crate) fn native() -> bool {
    std::env::var_os("DISPLAY").is_some_and(|s| !s.is_empty())
        && !["WAYLAND_DISPLAY", "WAYLAND_SOCKET"]
            .iter()
            .any(|key| std::env::var_os(key).is_some_and(|s| !s.is_empty()))
        && !std::env::var("XDG_SESSION_TYPE").is_ok_and(|s| s.eq_ignore_ascii_case("wayland"))
        // Its games get an Xwayland, and it calls itself an X11 session for them.
        && !crate::game_mode::active()
}

/// Use a local native server only. Xwayland has neither the desktop nor all its windows.
pub fn connect() -> Result<(x11rb::rust_connection::RustConnection, usize)> {
    let display = std::env::var("DISPLAY").context("DISPLAY is not set")?;
    let (host, number) = display.split_once(':').context("invalid X11 display")?;
    ensure!(
        matches!(host, "" | "unix" | "unix/") && native(),
        "capture requires a local native X11 session"
    );
    // Explicit transport prevents a TCP fallback when the Unix socket is missing.
    let (connection, screen) = x11rb::connect(Some(&format!("unix/:{number}")))?;
    ensure!(
        connection.extension_information("XWAYLAND")?.is_none(),
        "Xwayland is not a native X11 desktop"
    );
    ensure!(
        screen < connection.setup().roots.len(),
        "invalid X11 screen"
    );
    Ok((connection, screen))
}

/// Connect to the native X11 screen and return its root window.
pub fn root_connection() -> Result<(x11rb::rust_connection::RustConnection, u32)> {
    let (connection, screen) = connect()?;
    let root = connection.setup().roots[screen].root;
    Ok((connection, root))
}

/// Current RandR outputs clipped to the drawable root of this connection.
pub fn read(connection: &impl Connection, root: u32) -> Result<Vec<Output>> {
    let geometry = connection.get_geometry(root)?;
    let resources = connection
        .randr_get_screen_resources_current(root)?
        .reply()?;
    let root_size = geometry.reply()?;
    let primary = connection.randr_get_output_primary(root)?.reply()?.output;
    let mut outputs = vec![];
    for &id in &resources.outputs {
        let info = connection
            .randr_get_output_info(id, resources.config_timestamp)?
            .reply()?;
        if info.crtc == 0 {
            continue;
        }
        let crtc = connection
            .randr_get_crtc_info(info.crtc, resources.config_timestamp)?
            .reply()?;
        // A virtual X server or a panning viewport can advertise more
        // pixels than the root window contains. Reading outside it fails.
        let left = i32::from(crtc.x).max(0);
        let top = i32::from(crtc.y).max(0);
        let right = (i32::from(crtc.x) + i32::from(crtc.width)).min(root_size.width.into());
        let bottom = (i32::from(crtc.y) + i32::from(crtc.height)).min(root_size.height.into());
        if right <= left || bottom <= top {
            continue;
        }
        let mode = resources.modes.iter().find(|mode| mode.id == crtc.mode);
        let refresh = mode
            .filter(|mode| mode.htotal > 0 && mode.vtotal > 0)
            .map_or(0, |mode| {
                (u64::from(mode.dot_clock) * 1000
                    / (u64::from(mode.htotal) * u64::from(mode.vtotal))) as u32
            });
        let transform = match u16::from(crtc.rotation) & 0xf {
            2 => 1,
            4 => 2,
            8 => 3,
            _ => 0,
        };
        let name = String::from_utf8_lossy(&info.name).into_owned();
        outputs.push(Output {
            description: name.clone(),
            name,
            rect: RECT {
                left,
                top,
                right,
                bottom,
            },
            mode: if transform & 1 == 0 {
                ((right - left) as u32, (bottom - top) as u32)
            } else {
                ((bottom - top) as u32, (right - left) as u32)
            },
            refresh_mhz: refresh,
            transform,
            scale: 1,
            primary: id == primary,
            ..Default::default()
        });
    }
    Ok(outputs)
}

pub(crate) fn watch(shared: &Arc<Shared>) -> Result<()> {
    let (connection, root) = root_connection()?;
    connection
        .extension_information(randr::X11_EXTENSION_NAME)?
        .context("the X server has no RandR")?;
    connection.randr_select_input(
        root,
        randr::NotifyMask::SCREEN_CHANGE
            | randr::NotifyMask::CRTC_CHANGE
            | randr::NotifyMask::OUTPUT_CHANGE,
    )?;
    connection.get_input_focus()?.reply()?;
    shared.publish(read(&connection, root)?);
    let shared = shared.clone();
    std::thread::Builder::new()
        .name("outputs".into())
        .spawn(move || {
            while let Ok(event) = connection.wait_for_event() {
                if matches!(
                    event,
                    Event::RandrScreenChangeNotify(_) | Event::RandrNotify(_)
                ) {
                    match read(&connection, root) {
                        Ok(outputs) => shared.publish(outputs),
                        Err(_) => break,
                    }
                }
            }
            shared.close();
        })?;
    Ok(())
}
