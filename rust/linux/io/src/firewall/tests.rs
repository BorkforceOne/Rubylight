//! Reading firewall output without querying the machine or changing any rules.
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
    assert!(!zone_open(&rule(
        "family=\"ipv4\" source address=\"192.168.0.0/16\" accept"
    )));
    assert!(!zone_open(&rule("service name=\"ssh\" reject")));
}

#[test]
fn a_policy_for_this_pc_may_open_the_ports() {
    let applicable = |text: &str| !policies(text, "public").is_empty();
    let shipped = "allow-host-ipv6\n  ingress-zones: ANY\n  egress-zones: HOST\n";
    let own = |from: &str, to: &str| {
        format!("{shipped}mine (active)\n  ingress-zones: {from}\n  egress-zones: {to}\n")
    };
    assert!(!applicable(""));
    assert!(!applicable(shipped));
    assert!(applicable(&own("home public", "HOST")));
    assert!(applicable(&own("ANY", "HOST")));
    assert!(!applicable(&own("home", "HOST")));
    assert!(!applicable(&own("ANY", "ANY")));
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
fn only_missing_interface_zones_are_named_even_with_an_open_source_zone() {
    let inspect = |policy: &str| {
        check_zones(&Ports::from_base(PORT), &["eth0".into(), "wlan0".into()], |args| Ok(match args {
            ["--get-default-zone"] => "public\n".into(),
            ["--get-active-zones"] => "trusted\n  sources: 10.1.0.0/16\nhome\n  interfaces: wlan0\npublic\n  interfaces: eth0\n".into(),
            ["--get-active-policies"] => "local\n  ingress-zones: ANY\n  egress-zones: HOST\n".into(),
            ["--info-policy=local"] => policy.into(),
            ["--zone=public", "--list-all"] => zone("", "47989/tcp"),
            ["--zone=home", "--list-all"] => zone("sunshine", ""),
            ["--zone=trusted", "--list-all"] => "target: ACCEPT".into(),
            ["--info-service=sunshine"] => service("sunshine")?,
            _ => panic!("{args:?}"),
        })).unwrap()
    };
    let result = inspect("ports: 22/tcp").unwrap();
    assert!(result.contains("sudo firewall-cmd --permanent --zone=public --add-port=47984/tcp --add-port=47989/tcp --add-port=48010/tcp --add-port=47998-48000/udp && sudo firewall-cmd --reload"));
    assert!(!result.contains("home") && !result.contains("trusted"));
    assert!(inspect("ports: 47984/tcp 48010/tcp 47998-48000/udp").is_none());
    assert!(inspect("target: ACCEPT").is_none());
}

#[test]
fn the_advice_opens_every_zone_of_the_network() {
    let message = firewalld_message(&["home".into(), "public".into()], &Ports::from_base(PORT));
    for zone in ["home", "public"] {
        assert!(message.contains(&format!("--zone={zone} --add-port=47984/tcp --add-port=47989/tcp --add-port=48010/tcp --add-port=47998-48000/udp")));
    }
    assert_eq!(message.matches("--reload").count(), 1);
}

#[test]
fn unreadable_ufw_rules_are_uncertain_and_the_command_uses_the_configured_ports() {
    let problem = |enabled, accept| {
        ufw_problem(&Ports::from_base(48989), |file| match file {
            "/etc/ufw/ufw.conf" => Ok(if enabled { "ENABLED=yes" } else { "ENABLED=no" }.into()),
            "/etc/default/ufw" if accept => Ok("DEFAULT_INPUT_POLICY=ACCEPT".into()),
            _ => Err(std::io::ErrorKind::PermissionDenied.into()),
        })
    };
    assert!(problem(false, false).is_none());
    assert!(problem(true, true).is_none());
    let advice = problem(true, false).unwrap();
    assert!(advice.contains("cannot read ufw's rules"));
    assert!(
        advice.contains("sudo ufw allow 48984,48989,49010/tcp && sudo ufw allow 48998:49000/udp")
    );
}

#[test]
fn ufw_rules_name_ports_in_lists_and_ranges() {
    let ports = Ports::from_base(PORT);
    let rule = |allow: &str| format!("### tuple ### {allow} 0.0.0.0/0 any 0.0.0.0/0 in\n");
    let tcp = rule("allow tcp 47984,47989,47990,48010");
    let udp = rule("allow udp 47998:48000");
    assert!(ufw_lets_in(&(tcp.clone() + &udp), &ports));
    assert!(ufw_lets_in(&rule("allow any any"), &ports));
    assert!(ufw_lets_in(&rule("allow any 47984:48010"), &ports));
    for partial in [
        "allow tcp 47989",
        "allow_log tcp 47989",
        "allow any 47989",
        "limit tcp 47989",
        "allow tcp 47984:47990",
    ] {
        assert!(!ufw_lets_in(&rule(partial), &ports));
        assert!(ufw_lets_in(
            &(rule(partial) + &rule("allow tcp 47984,48010") + &udp),
            &ports
        ));
    }
    for closed in [
        "deny udp 47998:48000",
        "allow udp 47989",
        "allow tcp 22",
        "allow udp 47998,48000",
    ] {
        assert!(!ufw_lets_in(&(tcp.clone() + &rule(closed)), &ports));
    }
    assert!(!ufw_lets_in(&(tcp + &udp.replace(" in", " out")), &ports));
    assert!(!ufw_lets_in("*filter\n", &ports));
}

#[test]
fn unknown_firewalld_zone_never_guesses_or_copies_a_command_from_the_rules() {
    let ports = Ports::from_base(48989);
    let unknown = firewalld_message(&[], &ports);
    assert!(unknown.contains("--get-active-zones"));
    assert!(unknown.contains("--zone=ZONE --add-port=48984/tcp"));
    assert!(check_zones(&ports, &[], |_| Ok("unexpected;zone".into())).is_err());
    let partial = check_zones(&ports, &[], |args| match args {
        ["--get-default-zone"] => Ok("lan".into()),
        ["--get-active-zones"] => Ok(String::new()),
        _ => bail!("not authorized"),
    })
    .unwrap()
    .unwrap();
    assert!(partial.contains("--zone=lan "));
    assert!(!partial.contains("--zone=ZONE"));
}
