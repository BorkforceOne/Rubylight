//! The second thread of a background game's worker, see [`Beside`]. It has pins of its own of what
//! the first one watches as well: each belongs to the thread that made it.

use super::*;
use crate::workstation::identity::ChildDisplayPin;

struct Pins {
    identity: WorkerIdentity,
    speakers: ChildPlaybackPin,
    controllers: WorkerDevices,
    displays: ChildDisplayPin,
}

impl Pins {
    fn new(identity: WorkerIdentity, sound: &Sound) -> Result<Self> {
        Ok(Self {
            speakers: sound.pin(&identity)?,
            controllers: WorkerDevices::acquire(true)
                .map_err(|_| anyhow::anyhow!("controller routes uncertain"))?,
            displays: ChildDisplayPin::desktop(&identity)?,
            identity,
        })
    }

    fn recheck(&self) -> Result<()> {
        self.speakers.recheck()?;
        self.controllers
            .recheck()
            .map_err(|_| anyhow::anyhow!("device boundary lost"))?;
        self.displays.check_desktop(&self.identity)
    }
}

/// Until it has its pins, and also if it never gets them, the worker's first thread asks all of
/// this itself.
pub(super) fn start(worker: &PrivateWorker) -> Result<()> {
    let beside = worker.beside.get_or_init(Arc::default);
    let beside = Arc::downgrade(beside);
    let (identity, sound) = (worker.identity.clone(), worker.sound.clone());
    std::thread::Builder::new()
        .name("game-checks".into())
        .spawn(move || {
            let pins = match Pins::new(identity, &sound) {
                Ok(pins) => pins,
                Err(error) => {
                    tracing::warn!(
                        error = format!("{error:#}"),
                        "a background game's checks stay on the thread of its pictures"
                    );
                    return;
                }
            };
            let _ = Beside::keep(&beside, || {
                let asked = pins.recheck();
                if let Err(error) = &asked {
                    tracing::warn!(
                        error = format!("{error:#}"),
                        "a check beside a background game's pictures failed, so the game ends"
                    );
                }
                asked.is_ok()
            });
        })?;
    Ok(())
}
