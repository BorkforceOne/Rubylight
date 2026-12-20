//! Keep live view-only transports on their exact pinned sources across a
//! publisher disconnect. No new source or controller authority is created.

use super::*;

pub(super) struct Audience {
    pub members: Vec<(Viewer, Vec<video::Sender>)>,
    pub started: Instant,
}

pub(super) struct SharedFeeds<S: WindowSource> {
    pub feeds: Vec<Feed<S>>,
    pub ids: Vec<u64>,
    pub audience: Audience,
}

/// Keep the same sender (including its original encrypted track index) for
/// each surviving window. The next negotiated layout assigns fresh indices.
pub(super) fn retire_window<S: WindowSource>(
    feeds: &mut Vec<Feed<S>>,
    ids: &mut Vec<u64>,
    members: &mut [(Viewer, Vec<video::Sender>)],
    index: usize,
) {
    feeds.remove(index).retire();
    ids.remove(index);
    for (_, outputs) in members {
        if index < outputs.len() {
            outputs.remove(index);
        }
    }
}

pub(super) struct ViewerRelay<'a, D: ChildDesktop> {
    pub live: &'a Mutex<Live<D>>,
    pub h: &'a Shared,
    pub services: &'a dyn Services,
    pub publisher: &'a Attachment,
}

impl<D: ChildDesktop> ViewerRelay<'_, D> {
    fn stopping(&self) -> bool {
        self.h.stop.load(Ordering::Acquire)
            || self.h.restart.load(Ordering::Acquire)
            || self.h.work_access.disconnect_pending()
    }

    /// The socket write is outside the coordinator lock. Check the original
    /// publisher, the recipient and its exact encrypted route before each
    /// packet, including packets from the middle of a large keyframe.
    pub(super) fn deliver<S: WindowSource<Encoded = AccessUnit>>(
        &self,
        members: &mut Vec<(Viewer, Vec<video::Sender>)>,
        feed: &mut Feed<S>,
        index: usize,
        timestamp: u32,
    ) -> Result<(), Error> {
        if members.is_empty() {
            return Ok(());
        }
        let mut current = 0;
        while current < members.len() {
            if self.stopping()
                || !self
                    .live
                    .lock()
                    .is_ok_and(|live| live.publisher_surface_live(self.publisher))
            {
                return Err(Error::Denied);
            }
            let (viewer, senders) = &mut members[current];
            if senders.is_empty() {
                current += 1;
                continue;
            }
            let Some(sender) = senders.get_mut(index) else {
                members.remove(current);
                continue;
            };
            let staged = stage_video_packets_unlocked(feed, self.live, sender, timestamp);
            let keep = match staged {
                Ok(Some((owner, track, packets))) => {
                    let expected = &viewer.member;
                    let authorized = || {
                        !self.stopping()
                            && self.live.lock().is_ok_and(|live| {
                                live.publisher_surface_live(self.publisher)
                                    && live.allows_video_packet(expected, track)
                            })
                    };
                    deliver_staged_video(
                        self.services,
                        authorized,
                        expected,
                        &owner,
                        track,
                        &packets,
                        Instant::now() + VIDEO_PICTURE_SEND_BUDGET,
                        |record, limit| viewer.socket.send_until(record, limit),
                    )
                    .is_ok()
                }
                Ok(None) => true,
                Err(_) => false,
            };
            if keep {
                current += 1;
            } else {
                members.remove(current);
            }
        }
        Ok(())
    }
}

/// Move the actual feeds, signed senders, sockets and timestamp origin together.
/// The native publisher loop has already discharged its controller pin.
/// WebRTC peers can share one selected track with the surviving paired viewers.
pub(super) fn continue_viewers<D, S>(
    coordinator: Arc<Mutex<Live<D>>>,
    services: Arc<dyn Services>,
    h: Shared,
    owner: Attachment,
    token: u64,
    mut shared: SharedFeeds<S>,
) where
    D: ChildDesktop + Send + 'static,
    S: WindowSource<Encoded = AccessUnit> + Send + 'static,
{
    let mut claim = BrowserClaim::new(services.clone(), owner.clone(), token);
    let relay = ViewerRelay {
        live: &coordinator,
        h: &h,
        services: services.as_ref(),
        publisher: &owner,
    };
    let mut browser: Option<(usize, Attachment, Receiver)> = None;
    loop {
        let exit = 'stream: loop {
            if relay.stopping() || services.browser_driver_stop_requested(&owner, token) {
                break BrowserExit::Stopped;
            }
            let subscriber = {
                let Ok(live) = coordinator.lock() else {
                    break BrowserExit::Failed;
                };
                if !live.publisher_surface_live(&owner) {
                    break BrowserExit::Closed;
                }
                // A stale WebRTC membership cannot revoke a native viewer.
                services
                    .browser_viewer_member(&owner)
                    .filter(|viewer| source_member_live(&*live, &owner, Some(viewer)).1)
            };
            let SharedFeeds {
                feeds,
                ids,
                audience,
            } = &mut shared;
            audience
                .members
                .retain_mut(|(viewer, outputs)| viewer.poll(&coordinator, feeds, outputs).is_ok());
            let native = !audience.members.is_empty();
            let pending = services.browser_pending(&owner);
            if !native && subscriber.is_none() {
                break if pending {
                    BrowserExit::Failed
                } else {
                    BrowserExit::Idle
                };
            }
            let target = services.browser_video_app();
            // The grant may already be exchanged before work-attach resolves
            // the selected application. Keep pins but perform no idle capture.
            if !native && !pending {
                butterpollo_win_graphics::timing::wait(Duration::from_millis(15));
                continue;
            }
            if !native && (ids.len() != 1 || ids.first().copied() != target) {
                prune_browser_feeds(feeds, ids, target, false);
            }
            let selected = browser_track(ids, target);
            if !pending
                || browser.as_ref().is_some_and(|(index, member, _)| {
                    Some(*index) != selected || Some(member) != subscriber.as_ref()
                })
            {
                browser = None;
            }
            if pending && browser.is_none() {
                if let (Some(index), Some(viewer)) = (selected, subscriber) {
                    let Ok(mut live) = coordinator.lock() else {
                        break BrowserExit::Failed;
                    };
                    if let Ok(receiver) = feeds[index].subscribe(&mut *live, &viewer) {
                        browser = Some((index, viewer, receiver));
                    } else if !native {
                        break BrowserExit::Failed;
                    }
                } else if !native {
                    break BrowserExit::Failed;
                }
            }
            if feeds.is_empty() {
                break BrowserExit::Failed;
            }
            let mut failed = None;
            for (index, feed) in feeds.iter_mut().enumerate() {
                if relay.stopping() || services.browser_driver_stop_requested(&owner, token) {
                    break 'stream BrowserExit::Stopped;
                }
                match feed.advance_unlocked(&*coordinator, u32::MAX) {
                    Ok(false) => continue,
                    Ok(true) => {}
                    Err(_) => {
                        failed = Some(index);
                        break;
                    }
                }
                if let Some((track, _, receiver)) = &mut browser
                    && *track == index
                {
                    let mut key = false;
                    if feed
                        .deliver_unlocked(&*coordinator, receiver, |m, _, unit| {
                            key = services.browser_video(m, ids[index], unit);
                            true
                        })
                        .is_err()
                    {
                        browser = None;
                    } else if key {
                        feed.request_keyframe();
                    }
                }
                let timestamp = (audience.started.elapsed().as_micros() * 90 / 1000) as u32;
                if relay
                    .deliver(&mut audience.members, feed, index, timestamp)
                    .is_err()
                {
                    break 'stream BrowserExit::Closed;
                }
            }
            if let Some(index) = failed {
                // A failed isolation check stops the whole stream. Losing
                // one capture target must not revoke healthy sibling tracks.
                let affected = {
                    let Ok(mut live) = coordinator.lock() else {
                        break BrowserExit::Failed;
                    };
                    if live.recheck_isolation().is_err() || !live.publisher_surface_live(&owner) {
                        break BrowserExit::Failed;
                    }
                    if services.browser_video_app() == Some(ids[index]) {
                        services.browser_pending_visits(&owner)
                    } else {
                        Vec::new()
                    }
                };
                retire_window(feeds, ids, &mut audience.members, index);
                services.publisher_pinned(&owner, ids);
                if let Some((track, _, _)) = &mut browser {
                    if *track == index {
                        browser = None;
                    } else if *track > index {
                        *track -= 1;
                    }
                }
                close_pending_visits(services.as_ref(), affected);
                if feeds.is_empty() {
                    break BrowserExit::Failed;
                }
            }
            butterpollo_win_graphics::timing::wait(Duration::from_millis(4));
        };
        let finish = {
            let _live = coordinator.lock();
            finish_browser_driver(&mut claim, services.as_ref(), &owner, exit)
        };
        let failed = match finish {
            BrowserDriverFinish::Keep => continue,
            BrowserDriverFinish::Release => Vec::new(),
            BrowserDriverFinish::Failed(visits) => visits,
        };
        drop(browser);
        for feed in &mut shared.feeds {
            feed.retire();
        }
        drop(shared);
        claim.release();
        close_pending_visits(services.as_ref(), failed);
        break;
    }
}
