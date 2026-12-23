//! Who may open the virtual gamepad device. The host behind the Rubylight
//! service runs as SYSTEM and is the device's only user, so setup limits it to
//! SYSTEM, administrators and the driver's own host process.
//!
//! The list is a property of the installed device. Windows puts it on the
//! device as it starts and takes the driver package's own list back whenever it
//! installs the driver, so setup records it after every driver step and
//! restarts a device that still runs with another one. What counts is the list
//! read back from the running device, not the recorded property.
use super::drivers::{RUBYLIGHT_GAMEPAD_INTERFACE, SettleOutcome};
use crate::{
    device_access::{self, GAMEPAD_ACCESS as ACCESS},
    log::line,
};
use anyhow::Result;

/// What `settled` becomes once the running devices are limited too: those with
/// another list (`open`) are restarted. One that keeps it (a program holds the
/// device, or Windows refused) works as before, and the recorded list applies
/// when Windows restarts next: nothing to ask a person for.
pub(super) fn settle_with(
    settled: SettleOutcome,
    mut open: impl FnMut() -> Option<Vec<String>>,
    restart: impl FnOnce(&[String]) -> SettleOutcome,
) -> SettleOutcome {
    // The device starts with the recorded list as Windows restarts.
    if settled == SettleOutcome::RestartRequired {
        return settled;
    }
    let Some(devices) = open() else {
        return settled;
    };
    line("restarting the virtual gamepad device so its access list applies");
    let restarted = restart(&devices);
    if open().is_none() {
        return restarted;
    }
    line("the virtual gamepad device keeps its earlier access list until Windows restarts");
    if restarted == SettleOutcome::RestartRequired {
        settled
    } else {
        restarted
    }
}

/// Record [`ACCESS`] for the next start of every virtual gamepad device: the one
/// Device Manager shows (`inspected`) and each that has offered the interface.
/// A development build's scripts can leave two. Only the log says when that
/// didn't work: the device works all the same.
pub(super) fn record(inspected: Option<String>) {
    let recorded = record_with(
        inspected,
        device_access::instance_ids(&RUBYLIGHT_GAMEPAD_INTERFACE),
        |device| device_access::record(device, ACCESS),
    );
    if let Err(error) = recorded {
        line(format!(
            "warning: recording who may open a virtual gamepad device: {error:#}"
        ));
    }
}

fn record_with(
    inspected: Option<String>,
    offered: Result<Vec<String>>,
    record: impl FnMut(&str) -> Result<()>,
) -> Result<()> {
    let (mut devices, unknown) = match offered {
        Ok(devices) => (devices, None),
        Err(error) => (Vec::new(), Some(error)),
    };
    if let Some(device) = inspected
        && !devices
            .iter()
            .any(|known| known.eq_ignore_ascii_case(&device))
    {
        devices.push(device);
    }
    let (_, failed) = device_access::record_each(devices, record);
    failed.or(unknown).map_or(Ok(()), Err)
}

/// The running devices that let in somebody besides [`ACCESS`]; None when there
/// is none. If a list cannot be read, every device counts as open.
pub(super) fn open() -> Option<Vec<String>> {
    match device_access::running(&RUBYLIGHT_GAMEPAD_INTERFACE) {
        Ok(devices) => open_among(devices),
        Err(error) => {
            line(format!(
                "warning: the virtual gamepad device's access list could not be read: {error:#}"
            ));
            Some(device_access::instance_ids(&RUBYLIGHT_GAMEPAD_INTERFACE).unwrap_or_default())
        }
    }
}

/// Of running devices, each with its list, those of [`open`].
fn open_among(devices: Vec<(String, String)>) -> Option<Vec<String>> {
    let open: Vec<String> = devices
        .into_iter()
        .filter(|(_, list)| device_access::others(list, ACCESS).is_some())
        .map(|(device, _)| device)
        .collect();
    (!open.is_empty()).then_some(open)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_driver_packages_name_the_same_accounts() {
        let gamepad = include_str!("../../../drivers/rubylight-vgamepad/rubylight_vgamepad.inx");
        // The XInput pads beside it have a list of their own.
        let list = gamepad
            .lines()
            .skip_while(|line| *line != "[RubylightVhfGamepad_Install.AddReg]")
            .find_map(|line| line.strip_prefix("HKR,,Security,,"))
            .unwrap();
        assert_eq!(list.trim(), format!("\"{ACCESS}\""));
        let display = include_str!("../../../drivers/rubylight-vdisplay/rubylight_vdisplay.inx");
        let list = display
            .lines()
            .find(|line| line.starts_with("HKR, , \"Security\""))
            .unwrap();
        assert_eq!(device_access::others(list, ACCESS), None);
    }

    /// [`settle_with`] on a device that is open or not, one of `lists` per look,
    /// and whether it was restarted.
    fn settle(
        settled: SettleOutcome,
        lists: &[Option<&str>],
        restarted: SettleOutcome,
    ) -> (SettleOutcome, bool) {
        let mut lists = lists.iter();
        let mut restarts = 0;
        let outcome = settle_with(
            settled,
            || lists.next().copied().flatten().map(|id| vec![id.into()]),
            |_| {
                restarts += 1;
                restarted
            },
        );
        assert!(restarts <= 1);
        (outcome, restarts == 1)
    }

    #[test]
    fn a_device_running_with_another_list_is_restarted() {
        use SettleOutcome::{Ready, RestartRequired, Unconfirmed};
        // Limited already, or not running: left alone.
        assert_eq!(settle(Ready, &[None], Ready), (Ready, false));
        assert_eq!(settle(Unconfirmed, &[None], Ready), (Unconfirmed, false));
        // Open: restarted, also after a driver step that failed.
        for settled in [Ready, Unconfirmed] {
            assert_eq!(settle(settled, &[Some("0001"), None], Ready), (Ready, true));
        }
        // Still open afterwards, or held by a program: it works as before.
        let open = [Some("0001"), Some("0001")];
        for (settled, restarted, outcome) in [
            (Ready, Ready, Ready),
            (Ready, Unconfirmed, Unconfirmed),
            (Ready, RestartRequired, Ready),
            (Unconfirmed, RestartRequired, Unconfirmed),
        ] {
            assert_eq!(settle(settled, &open, restarted), (outcome, true));
        }
        // It doesn't run until Windows restarts.
        assert_eq!(
            settle(Ready, &[Some("0001"), None], RestartRequired),
            (RestartRequired, true)
        );
        // Windows restarts anyway.
        assert_eq!(
            settle(RestartRequired, &[Some("0001")], Ready),
            (RestartRequired, false)
        );
    }

    /// `inspect_gamepad_device` sees the first of two devices only.
    #[test]
    fn a_second_device_is_recorded_and_restarted_too() {
        let ids = ["ROOT\\SYSTEM\\0001", "ROOT\\SYSTEM\\0002"].map(str::to_owned);
        for (inspected, offered) in [
            (Some("root\\system\\0001".to_owned()), Ok(ids.to_vec())),
            // Not started yet, so it has offered nothing.
            (Some(ids[1].clone()), Ok(vec![ids[0].clone()])),
        ] {
            let mut tried = Vec::new();
            let result = record_with(inspected, offered, |device| {
                tried.push(device.to_owned());
                anyhow::ensure!(device != ids[0], "gone");
                Ok(())
            });
            assert_eq!(tried, ids);
            assert_eq!(result.unwrap_err().to_string(), "gone");
        }
        // Without the list of devices, the one that is known counts, and it is said.
        let mut tried = 0;
        let unknown = record_with(Some(ids[0].clone()), Err(anyhow::anyhow!("busy")), |_| {
            tried += 1;
            Ok(())
        });
        assert!(unknown.is_err() && tried == 1);

        let earlier = "D:P(A;;GA;;;SY)(A;;GRGW;;;LS)".to_owned();
        let running = vec![
            (ids[0].clone(), ACCESS.to_owned()),
            (ids[1].clone(), earlier),
        ];
        let mut looks = [open_among(running), None].into_iter();
        let mut restarted = Vec::new();
        let outcome = settle_with(
            SettleOutcome::Ready,
            || looks.next().flatten(),
            |devices| {
                restarted = devices.to_vec();
                SettleOutcome::Ready
            },
        );
        assert_eq!(outcome, SettleOutcome::Ready);
        assert_eq!(restarted, ids[1..]);
        let limited = ids.map(|id| (id, ACCESS.to_owned()));
        assert!(open_among(limited.into()).is_none());
    }

    /// The driver step records the list before it restarts the device, and
    /// looks at the running device last.
    #[test]
    fn every_gamepad_step_limits_the_device() {
        let source = include_str!("drivers.rs").replace("\r\n", "\n");
        let step = source
            .split("fn gamepad_step_outcome(")
            .nth(1)
            .and_then(|rest| rest.split("\n}\n").next())
            .unwrap();
        let at = |text: &str| step.find(text).unwrap_or_else(|| panic!("{text}"));
        let recorded = step.rfind("record_gamepad_access()").unwrap();
        assert!(at("rubylight_gamepad_driver(") < recorded);
        assert!(recorded < at("settle_gamepad_device_after_install("));
        assert!(at("settle_gamepad_device_after_install(") < at("limit_gamepad_device("));
        // A device that is turned off is left alone, but starts limited later.
        let left = &step[at("left_off(")..at("return outcome;")];
        assert!(left.contains("record_gamepad_access()"));
        let run = source
            .split("fn run_drivers(")
            .nth(1)
            .and_then(|rest| rest.split("\n}\n").next())
            .unwrap();
        assert!(run.contains("limit_gamepad_device("));
    }
}
