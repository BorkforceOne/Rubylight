//! What a firewall on this PC does to inbound streams: firewalld and ufw, the two CachyOS offers.
use crate::net::advertised_interfaces;
use anyhow::{Context, Result, bail};
use butterpollo_config::config::Ports;
use std::{
    collections::BTreeSet,
    path::Path,
    process::{Command, Output},
};

const READ_FIREWALLD: &str = "org.fedoraproject.FirewallD1.config.info";

/// The program's output; None when it isn't installed.
fn run(program: &str, args: &[&str]) -> Option<Output> {
    Command::new(program)
        .args(args)
        .env("LC_ALL", "C")
        .output()
        .ok()
}

fn firewalld(args: &[&str]) -> Result<String> {
    let output = run("firewall-cmd", args).context("run firewall-cmd")?;
    if !output.status.success() {
        bail!("firewall-cmd {args:?} ended with {}", output.status);
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

/// Whether entries such as `47984/tcp` and `1025-65535/udp` cover the port.
fn covers<'a>(entries: impl IntoIterator<Item = &'a str>, protocol: &str, port: u16) -> bool {
    entries.into_iter().any(|entry| {
        let Some((range, _)) = entry.split_once('/').filter(|(_, p)| *p == protocol) else {
            return false;
        };
        let (from, to) = range.split_once('-').unwrap_or((range, range));
        from.parse::<u16>().is_ok_and(|from| from <= port)
            && to.parse::<u16>().is_ok_and(|to| port <= to)
    })
}

/// Whether what is open lets in every port a stream needs. The console's port and the
/// microphone's may be closed on purpose.
fn lets_in(open: &[String], ports: &Ports) -> bool {
    let open = |protocol, port| covers(open.iter().map(String::as_str), protocol, port);
    [ports.https, ports.http, ports.rtsp]
        .into_iter()
        .all(|port| open("tcp", port))
        && [ports.video, ports.control, ports.audio]
            .into_iter()
            .all(|port| open("udp", port))
}

/// The words after `key:` in what firewall-cmd says of a zone or a service.
fn words<'a>(text: &'a str, key: &str) -> impl Iterator<Item = &'a str> {
    text.lines()
        .filter_map(move |line| line.trim().strip_prefix(key)?.strip_prefix(':'))
        .flat_map(str::split_whitespace)
}

/// firewalld's zones the network's devices arrive in, from `--get-active-zones`: those of the
/// PC's own network interfaces, the default zone for an interface no zone names, and every zone
/// for a range of addresses, which may be the network's.
fn zones(active: &str, default: &str, interfaces: &[String]) -> Vec<String> {
    let mut found = Vec::new();
    let mut unnamed: BTreeSet<&str> = interfaces.iter().map(String::as_str).collect();
    let mut zone = "";
    for line in active.lines() {
        if !line.starts_with(char::is_whitespace) {
            zone = line.split_whitespace().next().unwrap_or_default();
            continue;
        }
        let here = words(line, "interfaces")
            .filter(|name| unnamed.remove(name))
            .count()
            + words(line, "sources").count();
        if here > 0 && !found.iter().any(|known| known == zone) {
            found.push(zone.to_owned());
        }
    }
    if (!unnamed.is_empty() || found.is_empty()) && !found.iter().any(|known| known == default) {
        found.push(default.to_owned());
    }
    found
}

/// Whether a zone, as `--list-all` describes it, lets a stream in; `service` describes a service.
fn zone_lets_in(
    zone: &str,
    ports: &Ports,
    service: impl Fn(&str) -> Result<String>,
) -> Result<bool> {
    let mut open: Vec<String> = words(zone, "ports").map(str::to_owned).collect();
    let mut names: Vec<String> = words(zone, "services").map(str::to_owned).collect();
    let mut seen = BTreeSet::new();
    while let Some(name) = names.pop() {
        let text = service(&name)?;
        open.extend(words(&text, "ports").map(str::to_owned));
        if seen.insert(name) {
            names.extend(
                words(&text, "includes")
                    .filter(|name| !seen.contains(*name))
                    .map(str::to_owned),
            );
        }
    }
    let protocols: Vec<&str> = words(zone, "protocols").collect();
    for protocol in ["tcp", "udp"] {
        if protocols.contains(&protocol) {
            open.push(format!("1-65535/{protocol}"));
        }
    }
    if words(zone, "target").any(|target| target == "ACCEPT") || lets_in(&open, ports) {
        return Ok(true);
    }
    // What a rich rule lets in depends on addresses and priorities.
    if zone
        .lines()
        .any(|line| line.trim_start().starts_with("rule ") && line.contains("accept"))
    {
        bail!("a rich rule of firewalld may let streams in");
    }
    Ok(false)
}

fn firewalld_problem(ports: &Ports) -> Result<Option<String>> {
    let running = run("firewall-cmd", &["--state"]).is_some_and(|output| {
        output.status.success() && String::from_utf8_lossy(&output.stdout).trim() == "running"
    });
    if !running {
        return Ok(None);
    }
    // firewall-cmd would have the desktop ask for the administrator's password.
    let allowed = run(
        "pkcheck",
        &[
            "--action-id",
            READ_FIREWALLD,
            "--process",
            &std::process::id().to_string(),
        ],
    );
    if !allowed.is_some_and(|output| output.status.success()) {
        bail!("this user may not read firewalld's rules");
    }
    let default = firewalld(&["--get-default-zone"])?.trim().to_owned();
    let zones = zones(
        &firewalld(&["--get-active-zones"])?,
        &default,
        &advertised_interfaces()?,
    );
    for zone in &zones {
        let zone = firewalld(&[&format!("--zone={zone}"), "--list-all"])?;
        if zone_lets_in(&zone, ports, |name| {
            firewalld(&[&format!("--info-service={name}")])
        })? {
            return Ok(None);
        }
    }
    let zone = match zones.first() {
        Some(zone) if *zone != default => format!(" --zone={zone}"),
        _ => String::new(),
    };
    Ok(Some(format!(
        "firewalld blocks Rubylight's ports. Run: sudo firewall-cmd --permanent{zone} --add-port={{{},{},{},{}}}/tcp --add-port={}-{}/udp && sudo firewall-cmd --reload",
        ports.https, ports.http, ports.web, ports.rtsp, ports.video, ports.rtsp
    )))
}

/// Whether ufw's rules, as `user.rules` keeps them, let in the port every client asks first:
/// `### tuple ### allow tcp 47984,47989:47990 0.0.0.0/0 any 0.0.0.0/0 in`.
fn ufw_lets_in(rules: &str, ports: &Ports) -> bool {
    rules
        .lines()
        .filter_map(|line| line.strip_prefix("### tuple ### allow"))
        .any(|rule| {
            let mut fields = rule.split_whitespace().skip_while(|f| f.starts_with('_'));
            let (Some(protocol), Some(open)) = (fields.next(), fields.next()) else {
                return false;
            };
            matches!(protocol, "tcp" | "any")
                && (open == "any"
                    || open.split(',').any(|range| {
                        covers(
                            [format!("{}/tcp", range.replace(':', "-")).as_str()],
                            "tcp",
                            ports.http,
                        )
                    }))
        })
}

/// Each reason the active firewall keeps clients out, as far as an unprivileged host can read
/// it. Empty when no known firewall is active or it lets Rubylight in, an error when it can't
/// tell.
pub fn problems(_program: &Path, ports: &Ports) -> Result<Vec<String>> {
    let mut problems: Vec<String> = firewalld_problem(ports)?.into_iter().collect();
    // ufw's rules need root; its on/off state and rule files usually do not.
    let ufw = std::fs::read_to_string("/etc/ufw/ufw.conf").unwrap_or_default();
    if ufw
        .lines()
        .any(|line| line.trim().eq_ignore_ascii_case("ENABLED=yes"))
        && let Ok(rules) = std::fs::read_to_string("/etc/ufw/user.rules")
        && !ufw_lets_in(&rules, ports)
    {
        problems.push(format!(
            "ufw blocks Rubylight's ports. Run: sudo ufw allow {},{},{},{}/tcp && sudo ufw allow {}:{}/udp",
            ports.https, ports.http, ports.web, ports.rtsp, ports.video, ports.rtsp
        ));
    }
    Ok(problems)
}

#[cfg(test)]
mod tests {
    use super::*;

    const PORT: u16 = 47989;

    fn zone(services: &str, ports: &str) -> String {
        format!(
            "public (default, active)\n  target: default\n  interfaces: eth0\n  sources: \n  services: {services}\n  ports: {ports}\n  protocols: \n  forward-ports: \n  source-ports: 1-65535/tcp 1-65535/udp\n  rich rules: \n"
        )
    }

    fn service(name: &str) -> Result<String> {
        Ok(match name {
            "ssh" => "ssh\n  ports: 22/tcp\n  includes: \n",
            "sunshine" => "sunshine\n  ports: 47984/tcp 47989/tcp 48010/tcp 47998-48000/udp\n",
            // Two services that include each other end the search all the same.
            "games" => "games\n  ports: \n  includes: sunshine loop\n",
            "loop" => "loop\n  ports: \n  includes: games\n",
            _ => bail!("INVALID_SERVICE"),
        }
        .to_owned())
    }

    fn zone_open(text: &str) -> bool {
        zone_lets_in(text, &Ports::from_base(PORT), service).unwrap()
    }

    #[test]
    fn a_range_of_open_ports_is_not_a_blocked_one() {
        for open in [
            // The default zones of Fedora Workstation and SteamOS, and what the message adds.
            "1025-65535/udp 1025-65535/tcp",
            "1024-65535/tcp 1024-65535/udp",
            "47984/tcp 47989/tcp 47990/tcp 48010/tcp 47998-48010/udp",
            // One by one, without the console and the microphone.
            "47984/tcp 47989/tcp 48010/tcp 47998/udp 47999/udp 48000/udp",
        ] {
            assert!(zone_open(&zone("ssh", open)), "{open}");
        }
        for blocked in [
            "",
            "47989/tcp",
            "1025-65535/tcp",
            "8080/tcp 1025-65535/udp",
            "47984/tcp 47989/tcp 48010/tcp 47998/udp 48000/udp",
        ] {
            assert!(!zone_open(&zone("ssh", blocked)), "{blocked}");
        }
    }

    #[test]
    fn a_host_on_other_ports_needs_those() {
        let ports = Ports::from_base(48989);
        let usual = zone("sunshine", "");
        assert!(!zone_lets_in(&usual, &ports, service).unwrap());
        let own = zone(
            "",
            "48984/tcp 48989/tcp 49010/tcp 48998/udp 48999/udp 49000/udp",
        );
        assert!(zone_lets_in(&own, &ports, service).unwrap());
        assert!(!zone_open(&own));
    }

    #[test]
    fn services_protocols_and_the_target_open_ports_too() {
        assert!(zone_open(&zone("ssh sunshine", "")));
        assert!(zone_open(&zone("games", "")));
        let closed = zone("ssh", "");
        assert!(zone_open(
            &closed.replace("target: default", "target: ACCEPT")
        ));
        assert!(zone_open(
            &closed.replace("protocols: ", "protocols: tcp udp")
        ));
        assert!(!zone_open(&closed.replace("protocols: ", "protocols: tcp")));
    }

    #[test]
    fn what_cannot_be_read_is_not_called_blocked() {
        let ports = Ports::from_base(PORT);
        assert!(zone_lets_in(&zone("unknown", ""), &ports, service).is_err());
        let rich =
            zone("ssh", "") + "\trule family=\"ipv4\" source address=\"192.168.0.0/16\" accept\n";
        assert!(zone_lets_in(&rich, &ports, service).is_err());
        let rich = zone("ssh", "") + "\trule service name=\"ssh\" reject\n";
        assert!(!zone_lets_in(&rich, &ports, service).unwrap());
    }

    #[test]
    fn the_zones_of_the_network_count() {
        let zones = |active, interfaces: &[&str]| {
            let interfaces: Vec<String> = interfaces.iter().map(|&i| i.to_owned()).collect();
            zones(active, "public", &interfaces)
        };
        let active = "docker\n  interfaces: docker0\nhome\n  interfaces: wlan0 virbr1\npublic (default)\n  interfaces: eth0\n";
        assert_eq!(zones(active, &["wlan0"]), ["home"]);
        assert_eq!(zones(active, &["eth0", "wlan0"]), ["home", "public"]);
        // No zone names it, or the PC isn't on a network yet: the default zone.
        assert_eq!(zones(active, &["wlan0", "eth1"]), ["home", "public"]);
        assert_eq!(zones(active, &[]), ["public"]);
        assert_eq!(zones("", &["eth0"]), ["public"]);
        let ranges = "trusted\n  sources: 192.168.1.0/24\npublic\n  interfaces: eth0\n";
        assert_eq!(zones(ranges, &["eth0"]), ["trusted", "public"]);
    }

    #[test]
    fn ufw_rules_name_ports_in_lists_and_ranges() {
        let ports = Ports::from_base(PORT);
        let rule = |allow: &str| {
            format!(
                "*filter\n### tuple ### {allow} 0.0.0.0/0 any 0.0.0.0/0 in\n-A ufw-user-input\n"
            )
        };
        for open in [
            "allow tcp 47984,47989,47990,48010",
            "allow tcp 47984:47990",
            "allow_log tcp 47989",
            "allow any 47989",
            "allow any any",
        ] {
            assert!(ufw_lets_in(&rule(open), &ports), "{open}");
        }
        for closed in ["deny tcp 47989", "allow udp 47989", "allow tcp 22"] {
            assert!(!ufw_lets_in(&rule(closed), &ports), "{closed}");
        }
        assert!(!ufw_lets_in("*filter\n", &ports));
    }
}
