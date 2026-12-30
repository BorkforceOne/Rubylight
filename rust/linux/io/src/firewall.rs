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

/// Only policies delivering traffic from this zone to the host count.
/// The policy's name alone tells us nothing about the ports it accepts.
fn policies<'a>(active: &'a str, zone: &str) -> Vec<&'a str> {
    let mut policies: Vec<(&str, bool, bool)> = Vec::new();
    for line in active.lines().filter(|line| !line.trim().is_empty()) {
        if !line.starts_with(char::is_whitespace) {
            policies.push((
                line.split_whitespace().next().unwrap_or_default(),
                false,
                false,
            ));
        } else if let Some((_, from, to)) = policies.last_mut() {
            *from |= words(line, "ingress-zones").any(|z| z == "ANY" || z == zone);
            *to |= words(line, "egress-zones").any(|z| z == "HOST");
        }
    }
    policies
        .into_iter()
        .filter_map(|(name, from, to)| (from && to && name != "allow-host-ipv6").then_some(name))
        .collect()
}

/// Only unconditional openings count. A rich rule may apply to another address.
fn zone_lets_in(
    zone: &str,
    ports: &Ports,
    service: impl Fn(&str) -> Result<String>,
) -> Result<bool> {
    if words(zone, "target").any(|target| target == "ACCEPT") {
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

fn check_zones(
    ports: &Ports,
    interfaces: &[String],
    query: impl Fn(&[&str]) -> Result<String>,
) -> Result<Option<String>> {
    let default = query(&["--get-default-zone"])?;
    let [own, _ranges] = zones(&query(&["--get-active-zones"])?, default.trim(), interfaces);
    let active = query(&["--get-active-policies"]);
    let mut missing = Vec::new();
    for zone in own {
        // Never put arbitrary command output in a suggested shell command.
        anyhow::ensure!(
            !zone.is_empty()
                && zone
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"_.-".contains(&c)),
            "unknown zone"
        );
        let check = || -> Result<bool> {
            let mut rules = query(&[&format!("--zone={zone}"), "--list-all"])?;
            let services = |name: &str| query(&[&format!("--info-service={name}")]);
            let policies = policies(active.as_deref().unwrap_or_default(), &zone);
            for policy in policies {
                if let Ok(policy) = query(&[&format!("--info-policy={policy}")]) {
                    rules.push('\n');
                    rules.push_str(&policy);
                }
            }
            zone_lets_in(&rules, ports, services)
        };
        if !matches!(check(), Ok(true)) && !missing.contains(&zone) {
            missing.push(zone);
        }
    }
    Ok((!missing.is_empty()).then(|| firewalld_message(&missing, ports)))
}

fn firewalld_problem(ports: &Ports) -> Result<Option<String>> {
    let Some(state) = run("firewall-cmd", &["--state"]) else {
        return Ok(None);
    };
    if !state.status.success() {
        let offline = |bytes: &[u8]| String::from_utf8_lossy(bytes).contains("not running");
        if offline(&state.stderr) || offline(&state.stdout) {
            return Ok(None);
        }
        bail!("firewalld status unavailable");
    }
    // Never ask the desktop for administrator privileges.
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
    check_zones(ports, &advertised_interfaces()?, firewalld)
}

fn firewalld_message(zones: &[String], ports: &Ports) -> String {
    let (why, commands) = if zones.is_empty() {
        ("Rubylight cannot read firewalld's active zones. Use sudo firewall-cmd --get-active-zones to find your network, then replace ZONE with its name".to_owned(), firewalld_command("ZONE", ports))
    } else {
        (
            format!(
                "Rubylight could not confirm all streaming ports are open in firewalld ({})",
                zones.join(", ")
            ),
            zones
                .iter()
                .map(|zone| firewalld_command(zone, ports))
                .collect(),
        )
    };
    format!(
        "{why}. If you trust the selected networks, run\n{commands}sudo firewall-cmd --reload\nThen try connecting again"
    )
}

fn firewalld_command(zone: &str, ports: &Ports) -> String {
    format!(
        "sudo firewall-cmd --permanent --zone={zone} --add-port={}/tcp --add-port={}/tcp --add-port={}/tcp --add-port={}-{}/udp && ",
        ports.https, ports.http, ports.rtsp, ports.video, ports.audio
    )
}

/// ufw's user.rules stores one tuple per rule. Lists and ranges can span
/// multiple lines, and the same base port can change every required port.
fn ufw_lets_in(rules: &str, ports: &Ports) -> bool {
    let mut entries = Vec::new();
    for line in rules
        .lines()
        .filter_map(|line| line.strip_prefix("### tuple ### "))
    {
        let mut fields = line.split_whitespace();
        let (Some(action), Some(protocol), Some(open)) =
            (fields.next(), fields.next(), fields.next())
        else {
            continue;
        };
        // An outbound or source-restricted rule cannot establish general access.
        if !matches!(action.split('_').next(), Some("allow" | "limit"))
            || !matches!(fields.nth(2), Some("0.0.0.0/0" | "any"))
            || fields.next() != Some("in")
        {
            continue;
        }
        for transport in ["tcp", "udp"] {
            if protocol == transport || protocol == "any" {
                for range in open.split(',') {
                    let range = if range == "any" {
                        "1-65535".into()
                    } else {
                        range.replace(':', "-")
                    };
                    entries.push(format!("{range}/{transport}"));
                }
            }
        }
    }
    lets_in(&entries, ports)
}

fn ufw_problem(ports: &Ports, read: impl Fn(&str) -> std::io::Result<String>) -> Option<String> {
    let set = |text: &str, line: &str| {
        text.lines()
            .any(|l| l.trim().replace('"', "").eq_ignore_ascii_case(line))
    };
    let reason = match read("/etc/ufw/ufw.conf") {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return None,
        Err(_) => "Rubylight cannot read whether ufw is enabled",
        Ok(config) if !set(&config, "ENABLED=yes") => return None,
        Ok(_) => {
            if read("/etc/default/ufw").is_ok_and(|text| set(&text, "DEFAULT_INPUT_POLICY=ACCEPT"))
            {
                return None;
            }
            match read("/etc/ufw/user.rules") {
                Ok(text) if ufw_lets_in(&text, ports) => return None,
                Ok(_) => "Rubylight could not confirm all streaming ports are open in ufw",
                Err(_) => "Rubylight cannot read ufw's rules. The ports may already be open",
            }
        }
    };
    Some(format!(
        "{reason}. If you trust this network and need to open the ports, run\nsudo ufw allow {},{},{}/tcp && sudo ufw allow {}:{}/udp\nThen try connecting again",
        ports.https, ports.http, ports.rtsp, ports.video, ports.audio
    ))
}

/// Keep checking the other firewall when one cannot be read. An unknown
/// result needs a visible advisory too, without any privilege escalation.
pub fn problems(_program: &Path, base_port: u16) -> Result<Vec<String>> {
    let ports = &Ports::from_base(base_port);
    let firewalld = firewalld_problem(ports).unwrap_or_else(|error| {
        tracing::debug!(%error, "firewalld information unavailable");
        Some(firewalld_message(&[], ports))
    });
    let ufw = ufw_problem(ports, |file| std::fs::read_to_string(file));
    Ok(firewalld.into_iter().chain(ufw).collect())
}

#[cfg(test)]
mod tests;
