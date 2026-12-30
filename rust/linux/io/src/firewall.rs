//! What a firewall on this PC does to inbound streams: firewalld and ufw, the two CachyOS offers.
use crate::net::advertised_interfaces;
use anyhow::{Context, Result, bail};
use butterpollo_config::config::Ports;
use std::{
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
/// PC's own network interfaces, with the default zone for an interface no zone names, and apart
/// from them the zones for a range of addresses, which may be the network's.
fn zones(active: &str, default: &str, interfaces: &[String]) -> [Vec<String>; 2] {
    let [mut own, mut ranges] = [Vec::new(), Vec::new()];
    let mut unnamed: Vec<&String> = interfaces.iter().collect();
    let mut zone = "";
    for line in active.lines() {
        if !line.starts_with(char::is_whitespace) {
            zone = line.split_whitespace().next().unwrap_or_default();
            continue;
        }
        // `enp+` is every interface whose name starts so.
        let names = |interface: &str| {
            words(line, "interfaces").any(|name| match name.strip_suffix('+') {
                Some(start) => interface.starts_with(start),
                None => interface == name,
            })
        };
        unnamed.retain(|interface| !names(interface));
        if interfaces.iter().any(|interface| names(interface)) {
            own.push(zone.to_owned());
        }
        if words(line, "sources").next().is_some() {
            ranges.push(zone.to_owned());
        }
    }
    if (!unnamed.is_empty() || own.is_empty()) && !own.iter().any(|zone| zone == default) {
        own.push(default.to_owned());
    }
    [own, ranges]
}

/// Whether one of firewalld's policies, from `--get-active-policies`, may let the network's
/// devices in past their zone. firewalld's own `allow-host-ipv6` is for finding neighbours only.
fn a_policy_may_let_in(active: &str, zones: &[String]) -> bool {
    let mut policies: Vec<(&str, bool, bool)> = Vec::new();
    for line in active.lines() {
        if !line.starts_with(char::is_whitespace) {
            policies.push((
                line.split_whitespace().next().unwrap_or_default(),
                false,
                false,
            ));
        } else if let Some((_, from, to)) = policies.last_mut() {
            *from |=
                words(line, "ingress-zones").any(|z| z == "ANY" || zones.iter().any(|o| o == z));
            *to |= words(line, "egress-zones").any(|z| z == "HOST");
        }
    }
    policies
        .iter()
        .any(|&(name, from, to)| from && to && name != "allow-host-ipv6")
}

/// Whether a zone, as `--list-all` describes it, lets a stream in, or may: `service` describes a
/// service.
fn zone_lets_in(
    zone: &str,
    ports: &Ports,
    service: impl Fn(&str) -> Result<String>,
) -> Result<bool> {
    // What a rich rule lets in depends on addresses and priorities.
    let rich = zone
        .lines()
        .any(|line| line.trim_start().starts_with("rule ") && line.contains("accept"));
    if rich || words(zone, "target").any(|target| target == "ACCEPT") {
        return Ok(true);
    }
    let mut open: Vec<String> = words(zone, "ports").map(str::to_owned).collect();
    let mut protocols: Vec<String> = words(zone, "protocols").map(str::to_owned).collect();
    let mut names: Vec<String> = words(zone, "services").map(str::to_owned).collect();
    let mut next = 0;
    while let Some(name) = names.get(next) {
        let text = service(name)?;
        open.extend(words(&text, "ports").map(str::to_owned));
        protocols.extend(words(&text, "protocols").map(str::to_owned));
        for name in words(&text, "includes") {
            if !names.iter().any(|known| known == name) {
                names.push(name.to_owned());
            }
        }
        next += 1;
    }
    for protocol in protocols {
        open.push(format!("1-65535/{protocol}"));
    }
    Ok(lets_in(&open, ports))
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
    let [own, ranges] = zones(
        &firewalld(&["--get-active-zones"])?,
        &default,
        &advertised_interfaces()?,
    );
    let all: Vec<String> = own.iter().chain(&ranges).cloned().collect();
    if a_policy_may_let_in(&firewalld(&["--get-active-policies"])?, &all) {
        return Ok(None);
    }
    for zone in &all {
        let zone = firewalld(&[&format!("--zone={zone}"), "--list-all"])?;
        if zone_lets_in(&zone, ports, |name| {
            firewalld(&[&format!("--info-service={name}")])
        })? {
            return Ok(None);
        }
    }
    Ok(Some(firewalld_message(&own, &default, ports)))
}

fn firewalld_message(zones: &[String], default: &str, ports: &Ports) -> String {
    let commands: String = zones
        .iter()
        .map(|zone| {
            let zone = if zone == default {
                String::new()
            } else {
                format!(" --zone={zone}")
            };
            format!(
                "sudo firewall-cmd --permanent{zone} --add-port={}/tcp --add-port={}/tcp --add-port={}/tcp --add-port={}-{}/udp && ",
                ports.https, ports.http, ports.rtsp, ports.video, ports.audio
            )
        })
        .collect();
    format!("firewalld blocks Rubylight's ports. Run: {commands}sudo firewall-cmd --reload")
}

/// Whether ufw's rules, as `user.rules` keeps them, let in the port every client asks first:
/// `### tuple ### allow tcp 47984,47989:47990 0.0.0.0/0 any 0.0.0.0/0 in`.
fn ufw_lets_in(rules: &str, ports: &Ports) -> bool {
    rules
        .lines()
        .filter_map(|line| line.strip_prefix("### tuple ### "))
        .any(|rule| {
            let mut fields = rule.split_whitespace();
            let (Some(action), Some(protocol), Some(open)) =
                (fields.next(), fields.next(), fields.next())
            else {
                return false;
            };
            // `limit` lets in too, just not many times a minute; `allow_log` also logs.
            ["allow", "limit"]
                .iter()
                .any(|word| action.starts_with(word))
                && matches!(protocol, "tcp" | "any")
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
pub fn problems(_program: &Path, base_port: u16) -> Result<Vec<String>> {
    let ports = &Ports::from_base(base_port);
    let mut problems: Vec<String> = firewalld_problem(ports)?.into_iter().collect();
    // ufw's rules need root; its on/off state and rule files usually do not.
    let set = |file, line: &str| {
        std::fs::read_to_string(file)
            .unwrap_or_default()
            .lines()
            .any(|l| l.trim().replace('"', "").eq_ignore_ascii_case(line))
    };
    if set("/etc/ufw/ufw.conf", "ENABLED=yes")
        && !set("/etc/default/ufw", "DEFAULT_INPUT_POLICY=ACCEPT")
        && let Ok(rules) = std::fs::read_to_string("/etc/ufw/user.rules")
        && !ufw_lets_in(&rules, ports)
    {
        problems.push(format!(
            "ufw blocks Rubylight's ports. Run: sudo ufw allow {},{},{}/tcp && sudo ufw allow {}:{}/udp",
            ports.https, ports.http, ports.rtsp, ports.video, ports.audio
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
            "games" => "games\n  ports: \n  includes: loop sunshine\n",
            "loop" => "loop\n  ports: \n  includes: games\n",
            "samba-client" => "samba-client\n  ports: 138/udp\n  includes: netbios-ns\n",
            "netbios-ns" => "netbios-ns\n  ports: 137/udp\n",
            "everything" => "everything\n  ports: \n  protocols: tcp udp\n",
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
        assert!(zone_open(&zone("loop", "")));
        assert!(zone_open(&zone("everything", "")));
        // The zone Fedora Workstation ships, and its `home`.
        let workstation = "1025-65535/udp 1025-65535/tcp";
        assert!(zone_open(&zone("samba-client ssh", workstation)));
        assert!(!zone_open(&zone("samba-client ssh", "")));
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
        let rule = |rule: &str| zone("ssh", "") + "\trule " + rule + "\n";
        assert!(zone_open(&rule(
            "family=\"ipv4\" source address=\"192.168.0.0/16\" accept"
        )));
        assert!(!zone_open(&rule("service name=\"ssh\" reject")));
    }

    #[test]
    fn a_policy_for_this_pc_may_open_the_ports() {
        let zones = ["public".to_owned()];
        let shipped = "allow-host-ipv6\n  ingress-zones: ANY\n  egress-zones: HOST\n";
        let own = |from: &str, to: &str| {
            format!("{shipped}mine (active)\n  ingress-zones: {from}\n  egress-zones: {to}\n")
        };
        assert!(!a_policy_may_let_in("", &zones));
        assert!(!a_policy_may_let_in(shipped, &zones));
        assert!(a_policy_may_let_in(&own("home public", "HOST"), &zones));
        assert!(a_policy_may_let_in(&own("ANY", "HOST"), &zones));
        assert!(!a_policy_may_let_in(&own("home", "HOST"), &zones));
        assert!(!a_policy_may_let_in(&own("ANY", "ANY"), &zones));
    }

    #[test]
    fn the_zones_of_the_network_count() {
        let zones = |active, interfaces: &[&str]| {
            let interfaces: Vec<String> = interfaces.iter().map(|&i| i.to_owned()).collect();
            zones(active, "public", &interfaces)
        };
        let own = |active, interfaces: &[&str]| {
            let [own, ranges] = zones(active, interfaces);
            assert!(ranges.is_empty());
            own
        };
        let active = "docker\n  interfaces: docker0\nhome\n  interfaces: wlan0 virbr1\npublic (default)\n  interfaces: eth0\n";
        assert_eq!(own(active, &["wlan0"]), ["home"]);
        assert_eq!(own(active, &["eth0", "wlan0"]), ["home", "public"]);
        // No zone names it, or the PC isn't on a network yet: the default zone.
        assert_eq!(own(active, &["wlan0", "eth1"]), ["home", "public"]);
        assert_eq!(own(active, &[]), ["public"]);
        assert_eq!(own("", &["eth0"]), ["public"]);
        assert_eq!(own("home\n  interfaces: enp+\n", &["enp5s0"]), ["home"]);
        let both = "aaa\n  interfaces: enp+\nhome\n  interfaces: enp5s0\n";
        assert_eq!(own(both, &["enp5s0"]), ["aaa", "home"]);
        let ranges = "guest\n  sources: 10.0.50.0/24\npublic\n  interfaces: eth0\n";
        assert_eq!(zones(ranges, &["eth0"]), [["public"], ["guest"]]);
    }

    #[test]
    fn the_advice_opens_every_zone_of_the_network() {
        let message = |zones: &[&str]| {
            let zones: Vec<String> = zones.iter().map(|&z| z.to_owned()).collect();
            firewalld_message(&zones, "public", &Ports::from_base(PORT))
        };
        let open = "--add-port=47984/tcp --add-port=47989/tcp --add-port=48010/tcp --add-port=47998-48000/udp && sudo firewall-cmd";
        assert_eq!(
            message(&["public"]),
            format!(
                "firewalld blocks Rubylight's ports. Run: sudo firewall-cmd --permanent {open} --reload"
            )
        );
        assert_eq!(
            message(&["home", "public"]),
            format!(
                "firewalld blocks Rubylight's ports. Run: sudo firewall-cmd --permanent --zone=home {open} --permanent {open} --reload"
            )
        );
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
            "limit tcp 47989",
        ] {
            assert!(ufw_lets_in(&rule(open), &ports), "{open}");
        }
        for closed in ["deny tcp 47989", "allow udp 47989", "allow tcp 22"] {
            assert!(!ufw_lets_in(&rule(closed), &ports), "{closed}");
        }
        assert!(!ufw_lets_in("*filter\n", &ports));
    }
}
