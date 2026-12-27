//! A webOS stream's link, for matching passive measurements to the next start. Use kernel facts
//! on the connection worker. No subprocess, network traffic, local addresses or wireless names.

use nightjar_desktop_ui::network_types::Network;
use std::fs;

/// Multiple active interfaces, virtual links, unreadable sysfs, or a changing route give no match.
pub fn current() -> Network {
    let Ok(entries) = fs::read_dir("/sys/class/net") else {
        return Network::default();
    };
    let mut active = None;
    for entry in entries {
        let Ok(entry) = entry else {
            return Network::default();
        };
        let path = entry.path();
        let read = |file: &str| fs::read_to_string(path.join(file)).ok();
        if read("type").is_some_and(|kind| kind.trim() == "772") {
            continue; // Loopback.
        }
        let state = read("operstate");
        match state.as_deref().map(str::trim) {
            Some("down" | "notpresent" | "lowerlayerdown") => continue,
            Some("up") if active.is_none() && path.join("device").exists() => {}
            _ => return Network::default(),
        }
        let wifi = path.join("wireless").exists()
            || read("uevent").is_some_and(|s| s.lines().any(|line| line == "DEVTYPE=wlan"));
        let ethernet = read("type").is_some_and(|kind| kind.trim() == "1");
        active = Some(classify(wifi, ethernet, read("speed").as_deref()));
    }
    active.unwrap_or_default()
}

fn classify(wifi: bool, ethernet: bool, speed: Option<&str>) -> Network {
    Network {
        wifi,
        link_mbps: if ethernet && !wifi {
            speed
                .and_then(|s| s.trim().parse().ok())
                .unwrap_or_default()
        } else {
            0
        },
        ..Network::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_known_ethernet_port_supplies_a_link_speed() {
        let wifi = classify(true, true, Some("800"));
        assert!(wifi.wifi);
        assert_eq!(wifi.link_mbps, 0);
        assert_eq!(classify(false, true, Some("100\n")).link_mbps, 100);
        assert_eq!(classify(false, true, Some("-1")), Network::default());
        assert_eq!(classify(false, false, Some("100")), Network::default());
    }
}
