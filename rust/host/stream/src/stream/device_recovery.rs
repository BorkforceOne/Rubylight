//! Bounded GPU device-loss recovery tracking and timeout enforcement for active streams.

use anyhow::Result;
use butterpollo_win_graphics::device_loss::DeviceLost;
use std::time::{Duration, Instant};

pub(super) const TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Default)]
pub(super) struct DeviceRecovery {
    incident: Option<Incident>,
}

struct Incident {
    loss: DeviceLost,
    since: Instant,
    phase: Phase,
}

enum Phase {
    RestartPending,
    AwaitingCapture,
    AwaitingOutput,
}

impl DeviceRecovery {
    pub fn active(&self) -> bool {
        self.incident.is_some()
    }
    pub fn started(&self) -> Option<Instant> {
        self.incident.as_ref().map(|incident| incident.since)
    }
    pub fn lost(&mut self, loss: DeviceLost, now: Instant) -> bool {
        if let Some(incident) = &mut self.incident {
            // Invalidate any accepted picture without resetting the watchdog.
            incident.phase = Phase::RestartPending;
            return false;
        }
        self.incident = Some(Incident {
            loss,
            since: now,
            phase: Phase::RestartPending,
        });
        true
    }
    pub fn take_restart(&mut self) -> bool {
        if let Some(incident) = &mut self.incident
            && matches!(incident.phase, Phase::RestartPending)
        {
            incident.phase = Phase::AwaitingCapture;
            return true;
        }
        false
    }
    /// A loss reported before the new capture opened belonged to the old device.
    pub fn reopened(&mut self) {
        self.take_restart();
    }
    pub fn accept_capture(&mut self) -> bool {
        let Some(incident) = &mut self.incident else {
            return true;
        };
        match incident.phase {
            Phase::RestartPending => return false,
            Phase::AwaitingCapture => incident.phase = Phase::AwaitingOutput,
            Phase::AwaitingOutput => {}
        }
        true
    }
    pub fn check(&self, now: Instant) -> Result<()> {
        if let Some(Incident { loss, since, .. }) = &self.incident
            && now.duration_since(*since) >= TIMEOUT
        {
            return Err(anyhow::Error::new(*loss).context("The GPU did not recover within 30 seconds; the stream has ended. Check Device Manager; if the adapter remains unavailable (Code 31), reboot Windows before reconnecting. The host console and /serverinfo remain available."));
        }
        Ok(())
    }
    pub fn output_ready(&mut self, now: Instant) -> bool {
        if let Some(incident) = &self.incident
            && matches!(incident.phase, Phase::AwaitingOutput)
            && self.check(now).is_ok()
        {
            self.incident = None;
            return true;
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LOSS: DeviceLost = DeviceLost(0x887a0005_u32 as i32);

    #[test]
    fn normal_frames_leave_recovery_idle() {
        let mut recovery = DeviceRecovery::default();
        recovery.reopened();
        for _ in 0..3 {
            assert!(recovery.accept_capture());
            assert!(!recovery.output_ready(Instant::now()));
            assert!(!recovery.take_restart());
            assert!(!recovery.active());
            assert_eq!(recovery.started(), None);
        }
    }

    #[test]
    fn repeated_removal_and_reopening_do_not_extend_the_deadline() -> Result<()> {
        let now = Instant::now();
        let mut recovery = DeviceRecovery::default();
        assert!(recovery.lost(LOSS, now));
        assert!(recovery.take_restart());
        assert!(recovery.accept_capture());
        let later = now + Duration::from_secs(29);
        assert!(!recovery.lost(DeviceLost(0x887a0007_u32 as i32), later));
        assert_eq!(recovery.started(), Some(now));
        assert!(!recovery.output_ready(later));
        assert!(!recovery.accept_capture());
        recovery.reopened();
        assert!(!recovery.take_restart());
        assert!(!recovery.output_ready(later));
        assert!(recovery.accept_capture());
        recovery.check(now + TIMEOUT - Duration::from_nanos(1))?;
        assert!(!recovery.output_ready(now + TIMEOUT));
        let error = recovery.check(now + TIMEOUT).unwrap_err();
        assert_eq!(DeviceLost::from_error(&error), Some(LOSS));
        assert!(error.to_string().contains("Code 31"));
        Ok(())
    }

    #[test]
    fn only_output_after_new_capture_finishes_an_incident() {
        let now = Instant::now();
        let mut recovery = DeviceRecovery::default();
        assert!(recovery.lost(LOSS, now));
        assert!(!recovery.accept_capture());
        assert!(!recovery.output_ready(now));
        assert!(recovery.take_restart());
        assert!(!recovery.take_restart());
        assert!(!recovery.output_ready(now));
        assert!(recovery.accept_capture());
        assert!(recovery.accept_capture());
        let last = now + TIMEOUT - Duration::from_nanos(1);
        assert!(recovery.output_ready(last));
        assert!(!recovery.output_ready(last));
        recovery.check(now + TIMEOUT).unwrap();
        assert!(recovery.lost(LOSS, now + TIMEOUT));
        assert_eq!(recovery.started(), Some(now + TIMEOUT));
    }
}
