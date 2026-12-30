//! Shared, bounded driver discovery. Never hold the cache lock across SetupAPI,
//! CreateFile, an IOCTL, or CloseHandle. A stalled driver gets one worker.

use super::rubylight_vdd::Control;
use rubylight_vdisplay_proto::control::InfoReply;
use std::sync::{Arc, Condvar, LazyLock, Mutex};
use std::time::{Duration, Instant};

type Answer = Result<InfoReply, Arc<anyhow::Error>>;

#[derive(Default)]
struct State {
    last: Option<(Instant, Answer)>,
    busy: bool,
}

#[derive(Default)]
struct Probe {
    state: Mutex<State>,
    changed: Condvar,
}

impl Probe {
    fn read(
        self: &Arc<Self>,
        launch: bool,
        wait: Duration,
        query: impl FnOnce() -> Answer + Send + 'static,
    ) -> Option<Answer> {
        let mut state = self.state.lock().unwrap();
        if !launch
            && let Some((at, answer)) = &state.last
            && at.elapsed() < Duration::from_secs(2)
        {
            return Some(answer.clone());
        }
        if !state.busy {
            state.busy = true;
            let probe = self.clone();
            if std::thread::Builder::new()
                .name("display-probe".into())
                .spawn(move || {
                    let result = query();
                    let mut state = probe.state.lock().unwrap();
                    state.last = Some((Instant::now(), result));
                    state.busy = false;
                    probe.changed.notify_all();
                })
                .is_err()
            {
                state.busy = false;
                return None;
            }
        }
        // Discovery can use the previous answer. Creating a display needs
        // a current response, or the next open could block the launch again.
        if launch || state.last.is_none() {
            state = self
                .changed
                .wait_timeout_while(state, wait, |s| s.busy)
                .unwrap()
                .0;
        }
        if launch && state.busy {
            return None;
        }
        state.last.as_ref().map(|(_, answer)| answer.clone())
    }
}

pub(super) fn read(launch: bool) -> Option<Answer> {
    static PROBE: LazyLock<Arc<Probe>> = LazyLock::new(Arc::default);
    PROBE.read(launch, Duration::from_millis(150), move || {
        let open = if launch {
            Control::open_recovering
        } else {
            Control::open
        };
        open().map(|c| c.info).map_err(Arc::new)
    })
}

#[test]
fn stalled_refresh_keeps_the_last_answer_without_launching_more_workers() {
    let probe = Arc::new(Probe::default());
    let (release, blocked) = std::sync::mpsc::channel();
    probe.state.lock().unwrap().last = Some((
        Instant::now() - Duration::from_secs(3),
        Err(Arc::new(anyhow::anyhow!("previous"))),
    ));
    let last = probe.read(false, Duration::ZERO, move || {
        blocked.recv().unwrap();
        Err(Arc::new(anyhow::anyhow!("new")))
    });
    assert_eq!(last.unwrap().unwrap_err().to_string(), "previous");
    for _ in 0..100 {
        assert!(
            probe
                .read(true, Duration::ZERO, || panic!("duplicate"))
                .is_none()
        );
    }
    release.send(()).unwrap();
    let state = probe
        .changed
        .wait_timeout_while(probe.state.lock().unwrap(), Duration::from_secs(2), |s| {
            s.busy
        })
        .unwrap()
        .0;
    assert_eq!(
        state
            .last
            .as_ref()
            .unwrap()
            .1
            .as_ref()
            .unwrap_err()
            .to_string(),
        "new"
    );
}
