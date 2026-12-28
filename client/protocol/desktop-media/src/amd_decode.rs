//! Mesa's low-latency VCN decode on AMD (`lowlatencydec` in radeonsi's `AMD_DEBUG` and RADV's
//! `RADV_PERFTEST`), asked for before SDL and the decoders load Mesa, as Nonary's moonlight-qt
//! fork does (`app/main.cpp`, `amddecodepolicy.h`). Drivers without the flag ignore it.
//!
//! Under `AmdLowLatencyDecode::Automatic` (the default), Nightjar skips `lowlatencydec` when a
//! system battery is present because it pins memory clocks and keeps VCN in a high-power state
//! (measured +4.3 W APU PPT on Radeon 780M / Phoenix for ~1.6 ms lower decode time), and asks
//! for it on desktops without a system battery. `AmdLowLatencyDecode::On` / `Off` and
//! `NIGHTJAR_AMD_LOW_LATENCY_DECODE=1` / `0` override that choice. Programs Nightjar starts get
//! the user's own values back (`for_child`).

use std::ffi::OsString;
use std::fs;
use std::path::Path;
use std::process::Command;

use crate::config::AmdLowLatencyDecode;

const FLAG: &str = "lowlatencydec";

/// Whether to set Mesa's `lowlatencydec` flags for this process, and why.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Decision {
    Enable {
        amd_debug: String,
        radv_perftest: String,
        reason: &'static str,
    },
    Skip {
        reason: &'static str,
    },
}

/// `flags` with `lowlatencydec` appended, keeping the user's own flags; unchanged when it is
/// already there, so a second call adds nothing.
pub fn with_low_latency_decode(flags: &str) -> String {
    if flags.split(',').any(|flag| flag.trim() == FLAG) {
        return flags.to_owned();
    }
    let mut out = flags.to_owned();
    if !out.is_empty() && !out.ends_with(',') {
        out.push(',');
    }
    out.push_str(FLAG);
    out
}

/// Whether `supplies` (`/sys/class/power_supply`) lists a present system battery (ignoring
/// peripheral batteries with `scope == "Device"` and empty bays with `present == "0"`).
pub fn has_system_battery(supplies: &Path) -> bool {
    let Ok(entries) = fs::read_dir(supplies) else {
        return false;
    };
    entries.flatten().any(|entry| {
        let path = entry.path();
        let is_battery = fs::read_to_string(path.join("type"))
            .is_ok_and(|kind| kind.trim() == "Battery");
        if !is_battery {
            return false;
        }
        let peripheral = fs::read_to_string(path.join("scope"))
            .is_ok_and(|scope| scope.trim() == "Device");
        let absent = fs::read_to_string(path.join("present"))
            .is_ok_and(|present| present.trim() == "0");
        !peripheral && !absent
    })
}

/// [`has_system_battery`] for this Linux machine's `/sys/class/power_supply`.
#[cfg(target_os = "linux")]
pub fn system_has_battery() -> bool {
    has_system_battery(Path::new("/sys/class/power_supply"))
}

/// Resolves whether Mesa's `lowlatencydec` flags should be applied and what (`AMD_DEBUG`,
/// `RADV_PERFTEST`) become. `NIGHTJAR_AMD_LOW_LATENCY_DECODE` (`"1"` / `"0"`) takes precedence
/// over `setting`; under `Automatic`, a system battery disables it to avoid pinning APU memory
/// clocks and VCN power states. radeonsi still reads the older `R600_DEBUG` when `AMD_DEBUG` is
/// unset, so its flags carry over.
pub fn decide(
    setting: AmdLowLatencyDecode,
    switch: Option<&str>,
    has_battery: bool,
    amd_debug: Option<&str>,
    r600_debug: Option<&str>,
    radv_perftest: Option<&str>,
) -> Decision {
    let reason = match switch.map(str::trim) {
        Some("0") => return Decision::Skip { reason: "NIGHTJAR_AMD_LOW_LATENCY_DECODE=0" },
        Some("1") => "NIGHTJAR_AMD_LOW_LATENCY_DECODE=1",
        _ => match setting {
            AmdLowLatencyDecode::Off => return Decision::Skip { reason: "disabled in settings" },
            AmdLowLatencyDecode::On => "enabled in settings",
            AmdLowLatencyDecode::Automatic if has_battery => {
                return Decision::Skip { reason: "system battery present" };
            }
            AmdLowLatencyDecode::Automatic => "no system battery",
        },
    };
    let amd = amd_debug.or(r600_debug).unwrap_or_default();
    Decision::Enable {
        amd_debug: with_low_latency_decode(amd),
        radv_perftest: with_low_latency_decode(radv_perftest.unwrap_or_default()),
        reason,
    }
}

/// What the variables become under `Automatic` on a desktop without a battery: (`AMD_DEBUG`,
/// `RADV_PERFTEST`), or `None` when switched off.
#[cfg(test)]
pub fn variables(
    switch: Option<&str>,
    amd_debug: Option<&str>,
    r600_debug: Option<&str>,
    radv_perftest: Option<&str>,
) -> Option<(String, String)> {
    match decide(
        AmdLowLatencyDecode::Automatic,
        switch,
        false,
        amd_debug,
        r600_debug,
        radv_perftest,
    ) {
        Decision::Enable { amd_debug, radv_perftest, .. } => Some((amd_debug, radv_perftest)),
        Decision::Skip { .. } => None,
    }
}

/// The variables as the user started Nightjar with them, once `request_with` changed them.
#[cfg(target_os = "linux")]
static ORIGINALS: std::sync::OnceLock<[(&str, Option<OsString>); 2]> = std::sync::OnceLock::new();

/// Sets both variables for this process under `AmdLowLatencyDecode::Automatic`, before SDL_Init
/// and before anything loads Mesa.
#[cfg(target_os = "linux")]
pub fn request() {
    request_with(AmdLowLatencyDecode::Automatic, system_has_battery());
}

/// Sets both variables for this process according to `setting` and `has_battery`, before any
/// worker threads (including `logpipe::start`) spawn and before SDL, VA-API, or Vulkan load Mesa.
#[cfg(target_os = "linux")]
pub fn request_with(setting: AmdLowLatencyDecode, has_battery: bool) {
    let get = |name: &str| std::env::var(name).ok();
    let Decision::Enable { amd_debug, radv_perftest, .. } = decide(
        setting,
        get("NIGHTJAR_AMD_LOW_LATENCY_DECODE").as_deref(),
        has_battery,
        get("AMD_DEBUG").as_deref(),
        get("R600_DEBUG").as_deref(),
        get("RADV_PERFTEST").as_deref(),
    ) else {
        return;
    };
    let _ = ORIGINALS.set(["AMD_DEBUG", "RADV_PERFTEST"].map(|name| (name, std::env::var_os(name))));
    // SAFETY: called once from `main` before worker threads spawn and before Mesa loads.
    unsafe {
        std::env::set_var("AMD_DEBUG", amd_debug);
        std::env::set_var("RADV_PERFTEST", radv_perftest);
    }
}

/// `command` with the user's own `AMD_DEBUG` and `RADV_PERFTEST` (unset when they had none), so
/// a file manager, helper or font tool started from Nightjar does not run with its decode flags.
pub fn for_child(command: &mut Command) -> &mut Command {
    #[cfg(target_os = "linux")]
    if let Some(originals) = ORIGINALS.get() {
        restore(command, originals);
    }
    command
}

fn restore<'a>(command: &'a mut Command, originals: &[(&str, Option<OsString>)]) -> &'a mut Command {
    for (name, value) in originals {
        match value {
            Some(value) => command.env(name, value),
            None => command.env_remove(name),
        };
    }
    command
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn appends_to_empty_and_keeps_user_flags() {
        assert_eq!(with_low_latency_decode(""), "lowlatencydec");
        assert_eq!(with_low_latency_decode("nodcc"), "nodcc,lowlatencydec");
        assert_eq!(with_low_latency_decode("nodcc,"), "nodcc,lowlatencydec");
        assert_eq!(with_low_latency_decode("video_decode,sam"), "video_decode,sam,lowlatencydec");
    }

    #[test]
    fn is_idempotent() {
        assert_eq!(with_low_latency_decode("lowlatencydec"), "lowlatencydec");
        assert_eq!(with_low_latency_decode("nodcc, lowlatencydec"), "nodcc, lowlatencydec");
        let once = with_low_latency_decode("nodcc");
        assert_eq!(with_low_latency_decode(&once), once);
        // A longer flag that only contains the name is a different flag.
        assert_eq!(with_low_latency_decode("nolowlatencydec"), "nolowlatencydec,lowlatencydec");
    }

    /// A child gets the user's values back: their own flags, or none at all.
    #[test]
    fn children_get_the_users_own_variables() {
        let mut command = Command::new("true");
        restore(&mut command, &[("AMD_DEBUG", Some("nodcc".into())), ("RADV_PERFTEST", None)]);
        let envs = command.get_envs().map(|(name, value)| (name.to_owned(), value.map(ToOwned::to_owned))).collect::<Vec<_>>();
        assert_eq!(envs, [(OsString::from("AMD_DEBUG"), Some(OsString::from("nodcc"))), (OsString::from("RADV_PERFTEST"), None)]);
        // Before `request` (and off Linux) nothing changes.
        let mut untouched = Command::new("true");
        assert_eq!(for_child(&mut untouched).get_envs().count(), 0);
    }

    #[test]
    fn variables_follow_the_switch_and_r600_fallback() {
        assert_eq!(variables(None, None, None, None), Some(("lowlatencydec".into(), "lowlatencydec".into())));
        assert_eq!(variables(Some("0"), Some("nodcc"), None, None), None);
        assert_eq!(variables(Some("1"), None, None, None), Some(("lowlatencydec".into(), "lowlatencydec".into())));
        assert_eq!(variables(None, None, Some("nohyperz"), Some("video_decode")), Some(("nohyperz,lowlatencydec".into(), "video_decode,lowlatencydec".into())));
        // AMD_DEBUG wins over R600_DEBUG, as in radeonsi.
        assert_eq!(variables(None, Some("nodcc"), Some("nohyperz"), None).unwrap().0, "nodcc,lowlatencydec");
    }

    #[test]
    fn decision_respects_battery_setting_and_env_override() {
        use AmdLowLatencyDecode::{Automatic, Off, On};
        assert_eq!(
            decide(Automatic, None, true, None, None, None),
            Decision::Skip { reason: "system battery present" }
        );
        assert_eq!(
            decide(Automatic, None, false, None, None, None),
            Decision::Enable {
                amd_debug: "lowlatencydec".into(),
                radv_perftest: "lowlatencydec".into(),
                reason: "no system battery",
            }
        );
        assert_eq!(
            decide(On, None, true, None, None, None),
            Decision::Enable {
                amd_debug: "lowlatencydec".into(),
                radv_perftest: "lowlatencydec".into(),
                reason: "enabled in settings",
            }
        );
        assert_eq!(
            decide(Off, None, false, None, None, None),
            Decision::Skip { reason: "disabled in settings" }
        );
        // Environment variable overrides saved setting in both directions.
        assert_eq!(
            decide(Off, Some("1"), true, None, None, None),
            Decision::Enable {
                amd_debug: "lowlatencydec".into(),
                radv_perftest: "lowlatencydec".into(),
                reason: "NIGHTJAR_AMD_LOW_LATENCY_DECODE=1",
            }
        );
        assert_eq!(
            decide(On, Some("0"), false, None, None, None),
            Decision::Skip { reason: "NIGHTJAR_AMD_LOW_LATENCY_DECODE=0" }
        );
        // Whitespace around 0/1 is trimmed; empty or unrecognized values defer to `setting`.
        assert_eq!(
            decide(Off, Some(" 1 "), true, None, None, None),
            Decision::Enable {
                amd_debug: "lowlatencydec".into(),
                radv_perftest: "lowlatencydec".into(),
                reason: "NIGHTJAR_AMD_LOW_LATENCY_DECODE=1",
            }
        );
        assert_eq!(
            decide(On, Some(" 0 "), false, None, None, None),
            Decision::Skip { reason: "NIGHTJAR_AMD_LOW_LATENCY_DECODE=0" }
        );
        assert_eq!(
            decide(Off, Some(""), false, None, None, None),
            Decision::Skip { reason: "disabled in settings" }
        );
        assert_eq!(
            decide(On, Some("true"), true, None, None, None),
            Decision::Enable {
                amd_debug: "lowlatencydec".into(),
                radv_perftest: "lowlatencydec".into(),
                reason: "enabled in settings",
            }
        );
    }

    #[test]
    fn system_battery_check_ignores_peripheral_and_absent_batteries() {
        let dir = std::env::temp_dir()
            .canonicalize()
            .unwrap()
            .join(format!("nightjar-amd-bat-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir(&dir).unwrap();
        assert!(!has_system_battery(&dir));

        for (name, kind) in [("AC", "Mains\n"), ("hid-ups", "UPS\n"), ("ucsi-source", "USB\n")] {
            let entry = dir.join(name);
            fs::create_dir(&entry).unwrap();
            fs::write(entry.join("type"), kind).unwrap();
        }
        fs::create_dir(dir.join("missing-type")).unwrap();
        assert!(!has_system_battery(&dir));

        let pad = dir.join("ps-controller-battery-0");
        fs::create_dir(&pad).unwrap();
        fs::write(pad.join("type"), "Battery\n").unwrap();
        fs::write(pad.join("scope"), "Device\n").unwrap();
        assert!(!has_system_battery(&dir));

        let empty_bay = dir.join("BAT1");
        fs::create_dir(&empty_bay).unwrap();
        fs::write(empty_bay.join("type"), "Battery\n").unwrap();
        fs::write(empty_bay.join("present"), "0\n").unwrap();
        assert!(!has_system_battery(&dir));

        #[cfg(target_os = "linux")]
        {
            let target = dir.join("_symlink_target_bat");
            fs::create_dir(&target).unwrap();
            fs::write(target.join("type"), "Battery\n").unwrap();
            let link_root = dir.join("_links");
            fs::create_dir(&link_root).unwrap();
            std::os::unix::fs::symlink(&target, link_root.join("BAT0")).unwrap();
            assert!(has_system_battery(&link_root));
            let _ = fs::remove_dir_all(&link_root);
            let _ = fs::remove_dir_all(&target);
        }

        let bat = dir.join("BAT0");
        fs::create_dir(&bat).unwrap();
        fs::write(bat.join("type"), "Battery\n").unwrap();
        assert!(has_system_battery(&dir));

        fs::write(bat.join("scope"), "System\n").unwrap();
        fs::write(bat.join("present"), "1\n").unwrap();
        assert!(has_system_battery(&dir));

        let _ = fs::remove_dir_all(&dir);
        assert!(!has_system_battery(&dir));
    }
}
