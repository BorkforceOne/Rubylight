//! A window opens beside the pictures of the others, and what changed meanwhile still counts.
use super::{
    handoff::Desk,
    watching::{Moving, PICTURE, Pc, until, watched},
    *,
};
use crate::workstation::presentation::{Surface, feed::Feed};
use std::{
    sync::{
        Arc, Barrier, Mutex,
        atomic::{AtomicBool, Ordering::SeqCst},
    },
    thread,
};

/// About what the worker of a real PC needs to start a window's video.
const OPENING: Duration = Duration::from_millis(100);

fn window(surface: Surface) -> Result<Feed<Moving>, ProviderError> {
    Ok(Feed::new(surface, Moving(Arc::default())))
}

fn over() -> CoordinatorError {
    CoordinatorError::Policy(Refusal::StaleAttachment)
}

#[test]
fn pictures_go_on_while_another_window_opens() {
    let Pc {
        mut host, owner, ..
    } = watched();
    let surface = Surface::open(&mut host, &owner, owner.presentation).unwrap();
    let mut feed = window(surface).unwrap();
    let mut receiver = feed.subscribe(&mut host, &owner).unwrap();
    let host = Mutex::new(host);
    let [opening, done] = [false; 2].map(AtomicBool::new);
    let mut shown = 0;
    thread::scope(|scope| {
        scope.spawn(|| {
            let opened = Coordinator::open_beside(&host, &owner, None, |_, _, surface| {
                opening.store(true, SeqCst);
                thread::sleep(OPENING);
                opening.store(false, SeqCst);
                window(surface)
            });
            done.store(true, SeqCst);
            assert!(opened.is_ok());
        });
        while !done.load(SeqCst) {
            let before = opening.load(SeqCst);
            if feed.advance_unlocked(&host, 6000).unwrap() {
                let sent = feed.deliver_unlocked(&host, &mut receiver, |_, _, ()| true);
                assert!(sent.unwrap());
                shown += usize::from(before && opening.load(SeqCst));
            }
            thread::sleep(PICTURE);
        }
    });
    assert!(shown >= 3, "{shown} while it opened");
}

/// Pictures go on for 250 ms after a good check, and the opening needs most of that.
#[test]
fn a_window_opens_soon_after_a_good_check() {
    let Pc {
        host, owner, seen, ..
    } = watched();
    let host = Mutex::new(host);
    let mut called = Instant::now();
    until("the last check is a while ago", || {
        called = Instant::now();
        seen.last_end() + Duration::from_millis(40) < called
    });
    let opened = Coordinator::open_beside(&host, &owner, None, |_, _, surface| {
        assert!(seen.last_end() > called, "it waits for the next one");
        window(surface)
    });
    assert!(opened.is_ok());
}

#[test]
fn a_window_that_does_not_open_stops_nothing() {
    let Pc { host, owner, .. } = watched();
    let host = Mutex::new(host);
    let refused = ProviderError::failed("no picture");
    let opened = Coordinator::open_beside(&host, &owner, None, |_, _, _| {
        Err::<Feed<Moving>, _>(refused.clone())
    });
    assert_eq!(opened.err(), Some(CoordinatorError::Provider(refused)));
    let mut host = host.into_inner().unwrap();
    assert_eq!(host.phase(), CoordinatorPhase::Active);
    host.recent_isolation().unwrap();
}

#[test]
fn a_pc_that_changed_while_a_window_opened_stops_everything_at_once() {
    let Pc {
        host,
        owner,
        provider,
        ..
    } = watched();
    let taken_back = host.taken_back();
    let host = Mutex::new(host);
    let meet = Barrier::new(2);
    let opened = thread::scope(|scope| {
        let opens = scope.spawn(|| {
            Coordinator::open_beside(&host, &owner, None, |_, _, surface| {
                let failed = Err(ProviderError::Unavailable);
                provider.lock().unwrap().push_observe(failed);
                meet.wait();
                meet.wait();
                window(surface)
            })
        });
        meet.wait();
        let held = host.lock().unwrap();
        meet.wait();
        until(
            "no other picture passes, before anybody is told",
            taken_back,
        );
        drop(held);
        opens.join().unwrap()
    });
    let changed = CoordinatorError::Provider(ProviderError::Unavailable);
    assert_eq!(opened.err(), Some(changed));
    assert_eq!(
        host.into_inner().unwrap().phase(),
        CoordinatorPhase::Blocked
    );
}

#[test]
fn a_window_of_a_session_that_ended_meanwhile_is_no_matter_to_the_next_one() {
    let Pc {
        host,
        owner,
        provider,
        ..
    } = watched();
    let host = Mutex::new(host);
    let meet = Barrier::new(2);
    let opened = thread::scope(|scope| {
        let opens = scope.spawn(|| {
            Coordinator::open_beside(&host, &owner, None, |_, _, surface| {
                // The check after this finds the session gone.
                let failed = Err(ProviderError::Unavailable);
                provider.lock().unwrap().push_observe(failed);
                meet.wait();
                meet.wait();
                window(surface)
            })
        });
        meet.wait();
        let mut host = host.lock().unwrap();
        meet.wait();
        host.end_locally(owner.generation).unwrap();
        host.start(start_request(LockPolicy::Continue)).unwrap();
        drop(host);
        opens.join().unwrap()
    });
    assert_eq!(opened.err(), Some(over()));
    let mut host = host.into_inner().unwrap();
    assert_eq!(host.phase(), CoordinatorPhase::Active);
    host.recheck_isolation().unwrap();
}

#[test]
fn what_was_chosen_for_a_device_that_left_meanwhile_is_dropped() {
    let Pc { host, owner, .. } = watched();
    let host = Mutex::new(host);
    let meet = Barrier::new(2);
    let chosen = thread::scope(|scope| {
        let chooses = scope.spawn(|| {
            let chosen = Coordinator::beside(&host, &owner, |_, _| {
                meet.wait();
                meet.wait();
                Ok(())
            });
            chosen.map(|_| ())
        });
        meet.wait();
        let mut host = host.lock().unwrap();
        meet.wait();
        host.disconnect(&owner.device).unwrap();
        drop(host);
        chooses.join().unwrap()
    });
    assert_eq!(chosen, Err(over()));
}

#[test]
fn a_window_goes_to_nobody_who_handed_work_over_meanwhile() {
    let desk = Desk::new();
    let (mut host, owner) = desk.start();
    let attempt = desk.request(&mut host, &owner).unwrap();
    let host = Mutex::new(host);
    let meet = Barrier::new(2);
    let opened = thread::scope(|scope| {
        let opens = scope.spawn(|| {
            Coordinator::open_beside(&host, &owner, None, |_, _, surface| {
                meet.wait();
                meet.wait();
                window(surface)
            })
        });
        meet.wait();
        let mut host = host.lock().unwrap();
        meet.wait();
        desk.approve(&mut host, attempt).unwrap();
        drop(host);
        opens.join().unwrap()
    });
    assert_eq!(opened.err(), Some(over()));
    assert_eq!(host.into_inner().unwrap().phase(), CoordinatorPhase::Active);
}
