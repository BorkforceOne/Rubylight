//! Counts changes of the settings and apps, and tells whoever waits for the next one.

use std::sync::atomic::{AtomicU64, Ordering};
use tokio::sync::watch;

/// Reads cost one atomic load, so streams compare it as often as they like. A task that only
/// has to follow changes sleeps on [`Self::changes`].
#[derive(Default)]
pub struct ConfigVersion {
    value: AtomicU64,
    changed: watch::Sender<()>,
}

impl ConfigVersion {
    pub fn load(&self, order: Ordering) -> u64 {
        self.value.load(order)
    }

    /// As [`AtomicU64::fetch_add`]. Call it once the new settings can be read.
    pub fn fetch_add(&self, by: u64, order: Ordering) -> u64 {
        let before = self.value.fetch_add(by, order);
        self.changed.send_replace(());
        before
    }

    /// Sees every change from now on. Several before the next look count as one.
    pub fn changes(&self) -> watch::Receiver<()> {
        self.changed.subscribe()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_task_hears_of_changes_it_was_too_busy_to_wait_for_once() {
        let version = ConfigVersion::default();
        let mut changes = version.changes();
        assert!(!changes.has_changed().unwrap());

        assert_eq!(version.fetch_add(1, Ordering::Release), 0);
        assert_eq!(version.fetch_add(1, Ordering::Release), 1);
        changes.changed().await.unwrap();
        assert_eq!(version.load(Ordering::Acquire), 2);
        assert!(!changes.has_changed().unwrap(), "both were one wake");
    }
}
