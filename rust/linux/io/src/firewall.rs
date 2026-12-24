//! What a firewall on this PC does to inbound streams: firewalld and ufw, the two CachyOS offers.
use anyhow::Result;
use std::path::Path;

fn quiet(program: &str, args: &[&str]) -> Option<(bool, String)> {
    let output = std::process::Command::new(program)
        .args(args)
        .output()
        .ok()?;
    Some((
        output.status.success(),
        String::from_utf8_lossy(&output.stdout).into_owned(),
    ))
}

/// Whether firewalld's port list, such as `8080/udp 1025-65535/tcp`, lets in every port that
/// clients need. Fedora Workstation and SteamOS open all ports above the first 1024.
fn lets_in(ports: &str) -> bool {
    let open = |protocol: &str, first: u16, last: u16| {
        ports.split_whitespace().any(|entry| {
            let Some((range, _)) = entry.split_once('/').filter(|(_, p)| *p == protocol) else {
                return false;
            };
            let (from, to) = range.split_once('-').unwrap_or((range, range));
            from.parse::<u16>().is_ok_and(|from| from <= first)
                && to.parse::<u16>().is_ok_and(|to| last <= to)
        })
    };
    [47984, 47989, 47990, 48010]
        .iter()
        .all(|&port| open("tcp", port, port))
        && open("udp", 47998, 48010)
}

/// Each reason the active firewall keeps clients out, as far as an unprivileged host can read
/// it. Empty when no known firewall is active or it lets Rubylight in.
pub fn problems(_program: &Path) -> Result<Vec<String>> {
    let mut problems = Vec::new();
    if let Some((true, state)) = quiet("firewall-cmd", &["--state"])
        && state.trim() == "running"
    {
        let services = quiet("firewall-cmd", &["--list-services"])
            .map(|(_, text)| text)
            .unwrap_or_default();
        let ports = quiet("firewall-cmd", &["--list-ports"])
            .map(|(_, text)| text)
            .unwrap_or_default();
        if !services
            .split_whitespace()
            .any(|s| matches!(s, "rubylight" | "sunshine"))
            && !lets_in(&ports)
        {
            problems.push(
                "firewalld blocks Rubylight's ports. Run: sudo firewall-cmd --permanent --add-port={47984,47989,47990,48010}/tcp --add-port=47998-48010/udp && sudo firewall-cmd --reload"
                    .to_owned(),
            );
        }
    }
    // ufw's rules need root; its on/off state and rule files usually do not.
    let ufw = std::fs::read_to_string("/etc/ufw/ufw.conf").unwrap_or_default();
    if ufw
        .lines()
        .any(|line| line.trim().eq_ignore_ascii_case("ENABLED=yes"))
        && let Ok(rules) = std::fs::read_to_string("/etc/ufw/user.rules")
        && !rules.contains("47989")
    {
        problems.push(
            "ufw blocks Rubylight's ports. Run: sudo ufw allow 47984,47989,47990,48010/tcp && sudo ufw allow 47998:48010/udp"
                .to_owned(),
        );
    }
    Ok(problems)
}

#[test]
fn a_range_of_open_ports_is_not_a_blocked_one() {
    // The default zones of Fedora Workstation and SteamOS, and what the message above adds.
    assert!(lets_in("1025-65535/udp 1025-65535/tcp"));
    assert!(lets_in("1024-65535/tcp 1024-65535/udp"));
    assert!(lets_in(
        "47984/tcp 47989/tcp 47990/tcp 48010/tcp 47998-48010/udp"
    ));
    for blocked in ["", "47989/tcp", "1025-65535/tcp", "8080/tcp 1025-65535/udp"] {
        assert!(!lets_in(blocked), "{blocked}");
    }
}
