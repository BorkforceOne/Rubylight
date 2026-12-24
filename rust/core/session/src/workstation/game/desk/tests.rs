//! How a game's Windows session ends when its worker does not answer.
use super::*;
use crate::workstation::test_provider::{FakeProvider, SharedProvider};

type Fake = Arc<Mutex<FakeProvider>>;

fn open() -> (Coordinator<SharedProvider>, Fake) {
    let provider = Arc::new(Mutex::new(FakeProvider::new()));
    let mut host = Coordinator::new(SharedProvider(provider.clone()));
    let presentation = PresentationId::new();
    let attempt = host
        .begin_start(StartRequest {
            device: DeviceSession::new("tablet", true, true),
            role: Role::Control,
            path: AccessPath::Lan,
            presentation,
            grant: Permissions {
                viewer: Some(presentation),
                control: true,
                ..Default::default()
            },
            lock_policy: LockPolicy::Continue,
        })
        .unwrap();
    host.complete_start(attempt).unwrap();
    (host, provider)
}

#[test]
fn a_session_whose_stream_was_cleaned_up_late_is_still_signed_out() {
    let (mut host, provider) = open();
    locked(&provider).fail_effects = 1;
    assert!(host.detach().is_err());
    assert!(host.has_pending_cleanup());
    assert_eq!(locked(&provider).shutdown_successes, [] as [u64; 0]);
    // The late clean-up works now, and says nothing about the session.
    assert!(signed_out(&mut host));
    assert_eq!(locked(&provider).shutdown_successes.len(), 1);
    assert_eq!(host.phase(), CoordinatorPhase::Ended);
    // Asked again, there is nothing left to end.
    assert!(signed_out(&mut host));
    assert_eq!(locked(&provider).shutdown_attempts.len(), 1);
}

#[test]
fn a_session_counts_as_open_until_its_sign_out_is_confirmed() {
    let (mut host, provider) = open();
    locked(&provider).fail_effects = 2;
    assert!(host.detach().is_err());
    assert!(!signed_out(&mut host), "the worker still hangs");
    assert!(locked(&provider).shutdown_attempts.is_empty());
    locked(&provider).fail_shutdown = 2;
    assert!(!signed_out(&mut host));
    assert!(!signed_out(&mut host));
    assert!(signed_out(&mut host));
    assert_eq!(locked(&provider).shutdown_successes.len(), 1);
}

/// The device hears what was lost, whichever side of the session noticed it first.
#[test]
fn what_was_lost_is_known_from_the_worker_and_from_the_hosts_own_look() {
    let step = |step: RefusalStep| {
        CoordinatorError::Provider(RefusalReason::Application.at(step).into_error())
    };
    let reason = |reason: RefusalReason| CoordinatorError::Provider(reason.into_error());
    for (error, refusal, end) in [
        (
            step(RefusalStep::FeedDeviceCame),
            Refusal::ControllerCame,
            End::ControllerCame,
        ),
        (
            step(RefusalStep::FeedDeviceGone),
            Refusal::ControllersChanged,
            End::ControllersChanged,
        ),
        (
            step(RefusalStep::FeedControllers),
            Refusal::ControllersChanged,
            End::ControllersChanged,
        ),
        (
            step(RefusalStep::FeedSpeakers),
            Refusal::SoundChanged,
            End::SoundLost,
        ),
        (
            reason(RefusalReason::OwnerPlayback),
            Refusal::SoundChanged,
            End::SoundLost,
        ),
        (
            reason(RefusalReason::ChildAudio),
            Refusal::SoundChanged,
            End::SoundLost,
        ),
        (
            step(RefusalStep::FeedEncode),
            Refusal::Session,
            End::SessionLost,
        ),
        (
            CoordinatorError::Provider(ProviderError::Unavailable),
            Refusal::Session,
            End::SessionLost,
        ),
    ] {
        assert_eq!(stopped(&error, Refusal::Session), refusal, "{error:?}");
        if refusal != Refusal::Session {
            assert_eq!(Some(refusal.text()), end.text());
        }
        let routes = Routes::default();
        let mut looks = 0;
        routes.begin(
            1,
            Box::new(move |_| {
                looks += 1;
                if looks == 1 {
                    return Ok(());
                }
                Err(stopped(&error, Refusal::Session))
            }),
        );
        assert!(routes.hold(1) && !routes.hold(2), "of another start");
        assert!(!routes.hold(1));
        assert_eq!(routes.lost(), end);
        // Whoever carried the stream may ask after its session was closed.
        routes.end();
        assert!(!routes.hold(1));
        assert_eq!(routes.lost(), end);
        routes.begin(2, Box::new(|_| Ok(())));
        assert_eq!(routes.lost(), End::SessionLost, "nothing of the last start");
    }
}
