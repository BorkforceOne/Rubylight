//! Exercise the real host and device tunnel workers over a private packet queue.
use super::*;
use crate::{
    client::{ClientConfig, ClientTunnel, HostInfo, Status},
    host::{Device, HostConfig, HostService},
    overlay::{Config, Registry, selector, validate},
    record::Ports,
};
use std::{sync::atomic::AtomicBool, thread, time::Instant};

#[test]
fn profiles_are_scoped_and_never_accept_credentials_or_public_networks() {
    assert!(validate("tailscale", "https://user@example.com").is_err());
    assert!(validate("tailscale", "https://example.com/?key=abc").is_err());
    assert!(validate("tailscale", "http://example.com").is_err());
    assert!(validate("tailscale", "").is_ok());
    assert!(validate("zerotier", "ff0000ffff000000").is_err());
    assert_eq!(
        validate("zerotier", "ABCD123456781234").unwrap(),
        "abcd123456781234"
    );
    assert_ne!(selector("tailscale", ""), selector("zerotier", ""));
    let peer = "192.0.2.1:99".parse().unwrap();
    assert_ne!(address(1, peer), address(2, peer));
    assert_eq!(unpack(address(1, peer)), Some((1, peer)));
    assert_eq!(unpack(peer), None);
    let id = selector("tailscale", "");
    for addr in [
        "127.0.0.1:47998",
        "192.0.2.10:22",
        "[::1]:47998",
        "224.0.0.1:47998",
    ] {
        assert!(Destination::parse(&serde_json::json!([{"id":id,"address":addr}])).is_empty());
    }
}

#[test]
fn only_the_paired_device_can_refresh_a_host_session() {
    let keys = Keys::new([1; 32]);
    let request = Record {
        role: Role::Client,
        time: unix_now(),
        session: [2; 16],
        peer_session: [0; 16],
        nat: Nat::Unknown,
        endpoints: vec![],
        ports: None,
    };
    let packet = seal(&request, &keys);
    let reply = answer(&packet, &keys, [3; 16], Ports::default()).unwrap();
    let record = Record::open(&keys, Role::Host, &reply[4..]).unwrap();
    assert_eq!(record.session, [3; 16]);
    assert_eq!(record.peer_session, [2; 16]);
    assert!(answer(&packet, &Keys::new([4; 32]), [3; 16], Ports::default()).is_none());
    assert!(answer(&reply, &keys, [3; 16], Ports::default()).is_none());
    let old = Record {
        time: unix_now() - 600,
        ..request
    };
    assert!(answer(&seal(&old, &keys), &keys, [3; 16], Ports::default()).is_none());
}

struct Link(mpsc::Sender<(SocketAddr, Vec<u8>)>);
impl crate::overlay::PacketSocket for Link {
    fn local_addr(&self) -> io::Result<SocketAddr> {
        unreachable!()
    }
    fn recv_from(&self, _: &mut [u8]) -> io::Result<(usize, SocketAddr)> {
        unreachable!()
    }
    fn send_to(&self, data: &[u8], to: SocketAddr) -> io::Result<usize> {
        self.0
            .send((to, data.to_vec()))
            .map_err(|_| io::ErrorKind::BrokenPipe)?;
        Ok(data.len())
    }
}

#[test]
fn stale_session_without_stun_or_dht_connects_and_revoke_ends_the_path() {
    let server = "192.0.2.1:47998".parse().unwrap();
    let device = "192.0.2.2:52000".parse().unwrap();
    let (tx, rx) = mpsc::channel();
    let p = Arc::new(Profile {
        id: selector("tailscale", ""),
        provider: "tailscale".into(),
        config: Config {
            network: String::new(),
            state: Default::default(),
            library: Default::default(),
            port: 0,
            planet: None,
            accept_routes: false,
            stop: Arc::new(AtomicBool::new(false)),
        },
        socket: std::sync::RwLock::new(Some(Arc::new(Link(tx)))),
        routes: Routes::new(),
        status: Mutex::new(super::super::Status::Online(device)),
        worker: Mutex::new(None),
    });
    let _ = REGISTRY.set(Registry {
        host: false,
        root: Default::default(),
        edits: Mutex::new(()),
        profiles: Mutex::new(vec![p.clone()]),
    });
    let target = Destination {
        id: p.id.clone(),
        addr: server,
    };
    let slot = p.routes.slot;
    let link = thread::spawn(move || {
        while let Ok((to, mut data)) = rx.recv() {
            if to == server {
                let deliver = HOST.lock().unwrap().clone().unwrap();
                deliver(&mut data, address(slot, device));
            } else {
                assert_eq!(to, device);
                p.routes.dispatch(server, &mut data);
            }
        }
    });
    let ports = Ports {
        http: 49371,
        https: 49372,
        rtsp: 49373,
        control: 49374,
        video: 49375,
        audio: 49376,
        mic: 49377,
    };
    let host = HostService::start(HostConfig {
        ports,
        service: "127.0.0.1".parse().unwrap(),
        per_device_source: false,
        bind: "127.0.0.1:0".parse().unwrap(),
        local_ipv6: vec![],
        stun_servers: vec![],
        bootstrap: vec![],
    })
    .unwrap();
    let secret = [8; 32];
    // A native invitation also carries a rendezvous secret. A network query
    // using that secret must receive no reply until explicitly admitted.
    host.listen_on_networks();
    let phone = Device {
        id: "phone".into(),
        name: "Phone".into(),
        secret,
    };
    host.set_devices(vec![phone.clone()]);
    let unpaired = Node::bind("127.0.0.1:0".parse().unwrap(), vec![]).unwrap();
    assert!(probe(&unpaired, &Keys::new(secret), std::slice::from_ref(&target)).is_none());
    unpaired.stop();
    host.set_devices_with_networks(
        vec![Device {
            id: "phone".into(),
            name: "Phone".into(),
            secret,
        }],
        &["phone".to_owned()],
    );
    let (client, start) = ClientTunnel::prepare_with_networks(vec![target]);
    start(ClientConfig {
        host_id: "overlay".into(),
        secret,
        known: Some(HostInfo {
            session: Some([42; 16]),
            ..Default::default()
        }),
        stun_servers: vec![],
        bootstrap: vec![],
        head_start: Duration::ZERO,
    });
    let until = Instant::now() + Duration::from_secs(5);
    while Instant::now() < until && !matches!(client.status(), Status::Connected { .. }) {
        thread::sleep(Duration::from_millis(10));
    }
    let status = client.status();
    host.set_devices(vec![]);
    let paths = host.status().paths;
    client.stop();
    host.stop();
    let removed = REGISTRY
        .get()
        .unwrap()
        .profiles
        .lock()
        .unwrap()
        .pop()
        .unwrap();
    removed.socket.write().unwrap().take();
    link.join().unwrap();
    assert!(
        matches!(status, Status::Connected { peer, .. } if peer == address(slot, server)),
        "{status:?}"
    );
    assert!(paths.is_empty());
    assert!(socket_for(address(slot, server)).is_none());
}
