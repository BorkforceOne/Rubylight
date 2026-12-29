//! Which display a stream shows together with others: the scope a monitor switch reaches, whose
//! stream steers it, and the guests of a game, who see the display of the device that plays it.
use super::*;
use crate::display_session::{MonitorOverride, Ready};

impl Media {
    pub(super) fn switch_scope(
        h: &Shared,
        s: &Session,
        c: &Config,
        prepared: &Ready,
    ) -> Option<String> {
        (s.launch.role == Role::Stream
            && s.launch.nucleus.is_none()
            && !prepared.is_game_window()
            && !crate::display_session::window_capture(c)
            && !butterpollo_session::background::enabled(c))
        .then(|| {
            // Virtual displays are keyed by their lease identity so streams sharing one
            // virtual display (shared mode, Stream here too on a running game, or guests)
            // share one capture worker and direct driver frame push instead of colliding on
            // the exclusive frame ring, while independent per-client displays stay isolated.
            if let Some(identity) = prepared.display_identity() {
                identity.to_owned()
            } else if s.launch.guest().is_some() {
                h.current_app
                    .lock()
                    .unwrap()
                    .as_ref()
                    .filter(|app| !app.background)
                    .map(|app| butterpollo_session::state::device_uuid(&app.owner).to_owned())
                    .filter(|uuid| !uuid.is_empty())
                    .unwrap_or_else(|| s.launch.id.clone())
            } else {
                s.launch.client.uuid.clone()
            }
        })
    }
    /// Whether session `s` owns monitor-switching authority for its bound switch scope.
    /// Non-joined streams (standalone, per-client Desktop, shared virtual displays) and a
    /// returning owner reattaching to the live display of its own running app keep authority;
    /// guests and non-owner joined streams follow the scope's override without steering it.
    pub(super) fn is_monitor_switch_owner(h: &Shared, s: &Session, prepared: &Ready) -> bool {
        if s.launch.guest().is_some() {
            return false;
        }
        if !prepared.is_joined() {
            return true;
        }
        h.current_app.lock().unwrap().as_ref().is_some_and(|app| {
            !app.background
                && !app.owner.is_empty()
                && butterpollo_session::state::device_uuid(&app.owner) == s.launch.client.uuid
        })
    }
    /// Puts the stream of `s` on `prepared` into its switch scope: it steers the scope's display or
    /// follows it, and takes along the guests of its game who still followed somebody else.
    pub(super) fn share_display(h: &Shared, s: &Session, c: &Config, prepared: &Arc<Ready>) {
        let Some(scope) = Self::switch_scope(h, s, c, prepared) else {
            *s.switch_scope.write().unwrap() = None;
            s.monitor_switch_generation.store(0, Ordering::Release);
            s.monitor_switch_eligible.store(false, Ordering::Release);
            return;
        };
        *s.switch_scope.write().unwrap() = Some(scope.clone());
        let shared = {
            let mut overrides = h.monitor_overrides.lock().unwrap();
            overrides.retain(|_, state| state.strong_count() > 0);
            if let Some(existing) = overrides.get(&scope).and_then(Weak::upgrade) {
                existing
            } else {
                let fresh = Arc::new(MonitorOverride::default());
                overrides.insert(scope.clone(), Arc::downgrade(&fresh));
                fresh
            }
        };
        let steers = Self::is_monitor_switch_owner(h, s, prepared) && !s.stopping();
        let generation = prepared.bind_monitor_override(shared.clone(), steers);
        let registered = generation.is_some_and(|generation| {
            let mut targets = h.monitor_targets.lock().unwrap();
            targets.retain(|_, target| target.strong_count() > 0);
            if s.stopping() {
                return false;
            }
            s.monitor_switch_generation
                .store(generation, Ordering::Release);
            targets.insert(s.launch.id.clone(), Arc::downgrade(prepared));
            true
        });
        if !registered {
            s.monitor_switch_generation.store(0, Ordering::Release);
        }
        s.monitor_switch_eligible
            .store(registered, Ordering::Release);
        if steers {
            Self::gather_guests(h, s, &scope, &shared);
        }
    }

    /// The guests of the game `s` plays follow its stream. After Continue here they were still in
    /// the scope of the device that played before.
    fn gather_guests(h: &Shared, s: &Session, scope: &str, shared: &Arc<MonitorOverride>) {
        let plays = h.current_app.lock().unwrap().as_ref().is_some_and(|app| {
            !app.background
                && butterpollo_session::state::device_uuid(&app.owner) == s.launch.client.uuid
        });
        if !plays {
            return;
        }
        let guests: Vec<Arc<Session>> = h
            .sessions
            .lock()
            .unwrap()
            .active
            .values()
            .filter(|other| other.launch.guest().is_some() && !other.stopping())
            .cloned()
            .collect();
        // A guest that is away for a moment goes along too: a capture its display shares with the
        // others' asks it where the game is.
        let away: Vec<Arc<Ready>> = h
            .app_display
            .lock()
            .unwrap()
            .iter()
            .filter(|(device, (display, _))| {
                display.follows_a_monitor()
                    && guests.iter().all(|g| g.launch.client.uuid != **device)
            })
            .map(|(_, (display, _))| display.clone())
            .collect();
        for display in away {
            display.bind_monitor_override(shared.clone(), false);
        }
        for guest in guests {
            let display = h
                .app_display
                .lock()
                .unwrap()
                .get(&guest.launch.client.uuid)
                .map(|(display, _)| display.clone())
                .filter(|display| display.follows_a_monitor());
            let mut followed = guest.switch_scope.write().unwrap();
            if let Some(display) = display
                && followed.as_deref().is_some_and(|before| before != scope)
            {
                display.bind_monitor_override(shared.clone(), false);
                *followed = Some(scope.to_owned());
            }
        }
    }
}
