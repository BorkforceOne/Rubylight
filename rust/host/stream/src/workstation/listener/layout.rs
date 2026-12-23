//! Give Nightjar the windows that are open right now. A window that is still opening or
//! changing gets a moment. Without any window only this request is refused. The connection
//! with its sound, clipboard and files stays.
//!
//! It takes the PC some hundred milliseconds to list its windows and to open a new one. A
//! thread of its own does that, and the windows that stream already go on until it is done.

use super::*;
use std::{
    collections::BTreeMap,
    thread::{Builder, Scope, ScopedJoinHandle},
};

/// How long to wait for a window before a request is refused. A program often closes its
/// splash window a moment before the main one opens.
const WINDOW_SETTLE: Duration = Duration::from_secs(1);
const WINDOW_LOOK_INTERVAL: Duration = Duration::from_millis(50);
/// Nightjar keeps asking while no window is open. After this many refusals in a row, answer
/// at once, because nothing else on the connection is read while a request waits.
const SETTLING_REQUESTS: u8 = 3;

/// Nightjar's request for the current windows, from its arrival to the answer.
#[derive(Default)]
pub(super) struct LayoutRequest {
    waiting: Option<Waiting>,
    refused_in_a_row: u8,
}

struct Waiting {
    until: Instant,
    next_look: Instant,
}

impl LayoutRequest {
    pub(super) fn arrived(&mut self, now: Instant) {
        let settle = if self.refused_in_a_row < SETTLING_REQUESTS {
            WINDOW_SETTLE
        } else {
            Duration::ZERO
        };
        self.waiting = Some(Waiting {
            until: now + settle,
            next_look: now,
        });
    }

    pub(super) fn is_waiting(&self) -> bool {
        self.waiting.is_some()
    }

    pub(super) fn look_due(&self, now: Instant) -> bool {
        self.waiting
            .as_ref()
            .is_some_and(|waiting| now >= waiting.next_look)
    }

    /// A look found no window. True if the request has waited long enough and is refused.
    pub(super) fn found_nothing(&mut self, now: Instant) -> bool {
        match &mut self.waiting {
            Some(waiting) if now < waiting.until => {
                waiting.next_look = now + WINDOW_LOOK_INTERVAL;
                false
            }
            Some(_) => {
                self.refused();
                true
            }
            None => false,
        }
    }

    pub(super) fn refused(&mut self) {
        self.waiting = None;
        self.refused_in_a_row = self.refused_in_a_row.saturating_add(1);
    }

    pub(super) fn answered(&mut self) {
        *self = Self::default();
    }
}

/// Looks for the windows of one member and opens them.
pub(super) struct Finder<'a, D: ChildDesktop, O> {
    pub engine: &'a Engine<D>,
    pub member: &'a Attachment,
    /// Opens one window without holding the coordinator for longer than a moment.
    pub open: &'a O,
}

impl<D: ChildDesktop, O> Clone for Finder<'_, D, O> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<D: ChildDesktop, O> Copy for Finder<'_, D, O> {}

/// What one look at the PC found.
pub(super) struct Found<S: WindowSource> {
    apps: Vec<Application>,
    /// What streamed when the look began.
    streamed: Vec<u64>,
    /// The other listed windows, opened by now.
    windows: BTreeMap<u64, Feed<S>>,
    /// Why one of the listed windows did not open.
    unopened: Option<Cause>,
}

impl<D, O> Finder<'_, D, O>
where
    D: ChildDesktop + Send + 'static,
{
    fn look<S>(&self, streaming: &[u64]) -> Result<Found<S>, Error>
    where
        S: WindowSource<Encoded = AccessUnit>,
        O: Fn(&Mutex<Live<D>>, Application) -> Result<Feed<S>, Cause>,
    {
        // The list can fail as a whole while a window closes or changes.
        let listed = self.engine.windows(self.member).map(|(_, apps)| apps);
        let mut unopened = listed
            .is_none()
            .then(|| "its windows can't be listed or aren't approved".to_owned());
        let apps = listed.unwrap_or_default();
        let mut new = apps.clone();
        new.retain(|app| !streaming.contains(&app.id));
        let mut windows = BTreeMap::new();
        self.open_new(new, &mut windows, &mut unopened)?;
        Ok(Found {
            apps,
            streamed: streaming.to_vec(),
            windows,
            unopened,
        })
    }

    /// Open those of `apps` that aren't in `windows` yet. `unopened` tells why one of them
    /// did not open.
    fn open_new<S>(
        &self,
        apps: Vec<Application>,
        windows: &mut BTreeMap<u64, Feed<S>>,
        unopened: &mut Option<Cause>,
    ) -> Result<(), Error>
    where
        S: WindowSource<Encoded = AccessUnit>,
        O: Fn(&Mutex<Live<D>>, Application) -> Result<Feed<S>, Cause>,
    {
        let live = &*self.engine.live;
        let attached = |live: &Live<D>| {
            let work = live.workstation();
            work.is_some_and(|s| s.validate_attachment(self.member).is_ok())
        };
        if !attached(&*live.lock().map_err(|_| Error::Unavailable)?) {
            return Err(Error::Denied);
        }
        for app in apps {
            if windows.contains_key(&app.id) {
                continue;
            }
            match (self.open)(live, app) {
                Ok(feed) => {
                    windows.insert(app.id, feed);
                }
                Err(cause) => {
                    tracing::debug!(app_id = app.id, cause, "workstation window did not open");
                    let mut live = live.lock().map_err(|_| Error::Unavailable)?;
                    if !session_healthy(&mut live, self.member) {
                        return Err(Error::Unavailable);
                    }
                    *unopened = Some(format!("window {} did not open, {cause}", app.id));
                }
            }
        }
        Ok(())
    }
}

/// The look that runs beside the pictures. There is one at a time.
pub(super) struct Looking<'scope, 'env, D: ChildDesktop, S: WindowSource, O> {
    scope: &'scope Scope<'scope, 'env>,
    pub finder: Finder<'scope, D, O>,
    look: Option<ScopedJoinHandle<'scope, Result<Found<S>, Error>>>,
}

impl<'scope, 'env, D, S, O> Looking<'scope, 'env, D, S, O>
where
    D: ChildDesktop + Send + 'static,
    S: WindowSource<Encoded = AccessUnit> + Send + 'static,
    O: Fn(&Mutex<Live<D>>, Application) -> Result<Feed<S>, Cause> + Sync,
{
    pub(super) fn new(scope: &'scope Scope<'scope, 'env>, finder: Finder<'scope, D, O>) -> Self {
        Self {
            scope,
            finder,
            look: None,
        }
    }

    /// Look for the windows now, unless a look runs already.
    pub(super) fn start(&mut self, streaming: &[u64]) -> Result<(), Error> {
        if self.look.is_none() {
            let (finder, streaming) = (self.finder, streaming.to_vec());
            let look = Builder::new()
                .name("work-windows".into())
                .spawn_scoped(self.scope, move || finder.look(&streaming))
                .map_err(|_| Error::Unavailable)?;
            self.look = Some(look);
        }
        Ok(())
    }

    /// What the look found, once it is over.
    pub(super) fn finished(&mut self) -> Option<Result<Found<S>, Error>> {
        let look = self.look.take_if(|look| look.is_finished())?;
        Some(look.join().unwrap_or(Err(Error::Unavailable)))
    }

    /// The connection is over. A window that is just being opened is let go of again, and no
    /// other one is opened, because every opening begins by asking whether the device is there.
    pub(super) fn end(self) {
        if let Some(look) = self.look {
            let _ = look.join();
        }
    }
}

/// What the connection streams: one worker, application and sender for each window.
pub(super) struct Streams<'a, S: WindowSource<Encoded = AccessUnit> + Send + 'static> {
    pub workers: &'a mut Vec<FeedWorker<S>>,
    pub ids: &'a mut Vec<u64>,
    pub senders: &'a mut Vec<video::Sender>,
    pub audience: &'a mut Vec<(Viewer, Vec<video::Sender>)>,
}

/// What became of the streams after a look at the open windows.
pub(super) struct Arranged {
    /// There is a window to show.
    pub open: bool,
    /// Applications were added, removed or put in another order.
    pub changed: bool,
    /// Viewers have to subscribe again.
    pub viewers_cleared: bool,
    /// Why one of the listed windows did not open.
    pub unopened: Option<Cause>,
    /// Listed windows that aren't in the answer because they closed at both looks.
    pub left_out: Vec<u64>,
}

impl<S: WindowSource<Encoded = AccessUnit> + Send + 'static> Streams<'_, S> {
    /// Stream the windows that were found. One that closed since is left out, because in the
    /// answer it would take the pictures of the others along. One that streamed before and
    /// stopped since, for example with another size, begins again.
    pub(super) fn arrange_open<D: ChildDesktop + Send + 'static>(
        &mut self,
        finder: &Finder<'_, D, impl Fn(&Mutex<Live<D>>, Application) -> Result<Feed<S>, Cause>>,
        found: Found<S>,
    ) -> Result<Arranged, Error> {
        let listed = |id: &&u64| found.apps.iter().any(|app| app.id == **id);
        let stopped = found
            .streamed
            .iter()
            .filter(listed)
            .any(|id| !self.ids.contains(id));
        let first = self.arrange(finder, found)?;
        if !first.open || (self.drop_closed(finder.engine).is_empty() && !stopped) {
            return Ok(first);
        }
        // It may be open again by now, or another window took its place. The others wait for
        // their pictures, so there is no third look.
        let found = finder.look(self.ids)?;
        let second = self.arrange(finder, found)?;
        let left_out = self.drop_closed(finder.engine);
        // A viewer must explicitly subscribe to the new layout.
        self.audience.clear();
        Ok(Arranged {
            open: !self.workers.is_empty(),
            changed: true,
            viewers_cleared: true,
            unopened: second.unopened,
            left_out,
        })
    }

    /// Let go of every window that closed or isn't allowed any more, and tell which ones.
    fn drop_closed<D: ChildDesktop>(&mut self, engine: &Engine<D>) -> Vec<u64> {
        let mut closed = Vec::new();
        for index in (0..self.workers.len()).rev() {
            let open = self.workers[index]
                .feed_mut()
                .is_some_and(|feed| feed.still_open(&*engine.live));
            if !open {
                closed.push(self.ids[index]);
                retire_worker(self.workers, self.ids, self.audience, index);
            }
        }
        if self.workers.is_empty() {
            self.senders.clear();
        }
        closed
    }

    /// Stream exactly the listed windows, in that order. A window that already streams is
    /// kept. One that closes or changes while it is opened is left out, and the next layout
    /// tries it again. If none is open, the current streams go on as they are.
    fn arrange<D: ChildDesktop + Send + 'static>(
        &mut self,
        finder: &Finder<'_, D, impl Fn(&Mutex<Live<D>>, Application) -> Result<Feed<S>, Cause>>,
        found: Found<S>,
    ) -> Result<Arranged, Error> {
        let Found {
            apps,
            mut windows,
            mut unopened,
            ..
        } = found;
        let before = self.ids.clone();
        if windows.is_empty() && !apps.iter().any(|app| before.contains(&app.id)) {
            return Ok(Arranged {
                open: false,
                changed: false,
                viewers_cleared: false,
                unopened,
                left_out: Vec::new(),
            });
        }
        let mut feeds = Vec::with_capacity(self.workers.len());
        let stalled = drain_workers(self.workers, &mut feeds, self.ids, self.audience);
        windows.extend(std::mem::take(self.ids).into_iter().zip(feeds));
        if stalled {
            unopened = None;
            finder.open_new(apps.clone(), &mut windows, &mut unopened)?;
        }
        for app in &apps {
            if let Some(feed) = windows.remove(&app.id) {
                self.workers.push(FeedWorker::new(feed));
                self.ids.push(app.id);
            }
        }
        let removed = !windows.is_empty();
        for mut closed in windows.into_values() {
            closed.retire();
        }
        let changed = *self.ids != before;
        let viewers_cleared = stalled || removed || (changed && !self.senders.is_empty());
        if viewers_cleared {
            // A viewer must explicitly subscribe to the new layout.
            self.audience.clear();
        }
        if self.workers.is_empty() {
            self.senders.clear();
        }
        Ok(Arranged {
            open: !self.workers.is_empty(),
            changed: changed || stalled,
            viewers_cleared,
            unopened,
            left_out: Vec::new(),
        })
    }

    /// Stop every window, so the next request opens them all again.
    pub(super) fn retire_all(&mut self) {
        self.senders.clear();
        for index in (0..self.workers.len()).rev() {
            retire_worker(self.workers, self.ids, self.audience, index);
        }
    }
}

/// Refuse the waiting request and nothing else.
pub(super) fn refuse(socket: &mut ServerTransport, m: &Attachment) {
    let _ = socket.respond(|tls, r, _| {
        // Only an authenticated request gets a refusal.
        tls.receive(&m.workspace_token(), m.generation, r)?;
        Err::<(), Error>(Error::Unavailable)
    });
}

/// Whether a refused request left the connection as it was. The transport closes on any
/// failure other than a refusal.
pub(super) fn survived<D: ChildDesktop>(
    engine: &Engine<D>,
    socket: &ServerTransport,
    m: &Attachment,
) -> bool {
    socket.connection_id().strong_count() > 0
        && engine
            .live
            .lock()
            .is_ok_and(|mut live| session_healthy(&mut live, m))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_request_gives_windows_time_to_open_until_it_was_refused_a_few_times() {
        let start = Instant::now();
        let mut request = LayoutRequest::default();
        assert!(!request.is_waiting() && !request.look_due(start));
        for _ in 0..SETTLING_REQUESTS {
            request.arrived(start);
            assert!(request.look_due(start));
            assert!(!request.found_nothing(start));
            assert!(request.is_waiting() && !request.look_due(start));
            assert!(request.look_due(start + WINDOW_LOOK_INTERVAL));
            assert!(request.found_nothing(start + WINDOW_SETTLE));
            assert!(!request.is_waiting());
        }
        request.arrived(start);
        assert!(request.found_nothing(start));

        // A window opened in the meantime, so the next change gets time again.
        request.arrived(start);
        request.answered();
        assert!(!request.is_waiting());
        request.arrived(start);
        assert!(!request.found_nothing(start));
    }
}
