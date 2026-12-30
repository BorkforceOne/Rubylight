//! Keep a one-shot window snapshot with the game across virtual monitor removal.
use super::{Prepared, Ready};
use crate::state::{Launch, Shared};
use butterpollo_session::background::Rect;
use butterpollo_win_display::display;
use butterpollo_win_io::window_placement::Displaced;

fn target(output: &str) -> Option<Rect> {
    let monitor = display::monitors()
        .ok()?
        .into_iter()
        .find(|m| m.is_rubylight() && m.matches(output))?;
    let g = display::geometry(&monitor)?;
    Some(Rect {
        x: g.x,
        y: g.y,
        width: g.width.try_into().ok()?,
        height: g.height.try_into().ok()?,
    })
}

pub(super) fn remember(prepared: &Prepared) -> Option<()> {
    if !prepared.virtual_mode || prepared.joined {
        return None;
    }
    let identity = prepared.identity.as_ref()?;
    let h = prepared.host.upgrade()?;
    // A final lease can drop while another operation holds current_app.
    // Never block teardown on it or do desktop I/O under it.
    let generation = {
        let guard = h.current_app.try_lock().ok()?;
        let app = guard.as_ref()?;
        if app.background || !app.has_game_process() || app.display.as_ref() != Some(identity) {
            return None;
        }
        app.generation.clone()
    };
    let processes = crate::process::session_processes().ok()?;
    let pids = h
        .current_app
        .try_lock()
        .ok()?
        .as_ref()
        .filter(|a| a.generation == generation)?
        .window_processes_in(&processes)
        .ok()?;
    let windows = Displaced::capture(&pids, target(&prepared.output)?)?;
    let mut guard = h.current_app.try_lock().ok()?;
    let app = guard
        .as_mut()
        .filter(|a| a.generation == generation && a.display.as_ref() == Some(identity))?;
    app.displaced = Some((identity.clone(), windows));
    Some(())
}

pub(super) fn resume(h: &Shared, launch: &Launch, display: &Ready) -> Option<()> {
    if display.joined {
        return None;
    }
    let (generation, saved) = {
        let mut guard = h.current_app.lock().unwrap();
        let app = guard
            .as_mut()
            .filter(|a| a.id == launch.app_id && a.owner == launch.client.uuid && !a.background)?;
        let (identity, saved) = app.displaced.take()?;
        if display.identity.as_ref() != Some(&identity) {
            return None;
        }
        (app.generation.clone(), saved)
    };
    let processes = crate::process::session_processes().ok()?;
    let pids = h
        .current_app
        .lock()
        .unwrap()
        .as_ref()
        .filter(|a| a.generation == generation)?
        .window_processes_in(&processes)
        .ok()?;
    let output = display.output();
    butterpollo_win_io::input::on_input_desktop(|| {
        saved.restore(&pids, target(&output)?);
        Some(())
    })
}
