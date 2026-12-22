//! Launch, stream, return and quit of a background game whose Windows side
//! is a fake. The host, its sessions and the media sockets are real.
use super::*;
use crate::{
    state::test_support::Fixture,
    workstation::games::fake::{PICTURE, SOUND, World},
};
use butterpollo_media_policy::rtsp::Negotiated;
use butterpollo_session::{nucleus::mode::Mode, session::Role, workstation::game::play::Step};
use std::{net::UdpSocket, thread::JoinHandle};

type Games = Adapter<World, World, butterpollo_session::workstation::game::pad::Seat<World, World>>;

struct Test {
    fixture: Fixture,
    client: Client,
    world: World,
    games: Arc<Games>,
}

impl Test {
    fn new() -> Self {
        let fixture = Fixture::new();
        *fixture.host.apps.write().unwrap() = vec![App {
            name: "Duck".into(),
            cmd: r"C:\Games\Duck\Duck.exe".into(),
            working_dir: String::new(),
            prep: Vec::new(),
            computed_id: None,
            aliases: Vec::new(),
            extra: Default::default(),
        }];
        let client = fixture.client(u32::MAX);
        let world = World::default();
        let (plays, port) = world.plays();
        let files = world.clone();
        let vet: Vet = Box::new(move |_, exe| {
            assert_eq!(exe, r"C:\Games\Duck\Duck.exe");
            let mut pc = files.pc();
            pc.vetted += 1;
            pc.vet.map_or(Ok(()), Err)
        });
        Self {
            games: Adapter::new(plays, port, vet),
            fixture,
            client,
            world,
        }
    }

    fn launch(&self) -> Launch {
        let mut launch = self.fixture.launch(self.client.clone(), Role::Stream);
        launch.background = Some(true);
        launch.options.insert("rlTest".into(), "1".into());
        launch
    }

    fn open(&self, launch: Launch) -> Result<Launch, Refusal> {
        let game = Game::select(Mode::Workstation, &launch.client.uuid, launch.app_id).unwrap();
        self.games
            .open(&self.fixture.host, launch, game, (1280, 720), false)
            .map_err(|error| *error.downcast_ref::<Refusal>().expect("a refusal"))
    }

    fn pending(&self) -> usize {
        self.fixture.host.sessions.lock().unwrap().pending.len()
    }

    /// The device connects, and its stream runs on a thread of its own.
    fn connect(&self, launch: &Launch) -> Stream {
        let session = Session::new(launch.clone(), Negotiated::default());
        {
            let mut sessions = self.fixture.host.sessions.lock().unwrap();
            sessions.pending.remove(&launch.id);
            sessions.active.insert(launch.id.clone(), session.clone());
        }
        let media = Media::loopback().unwrap();
        let socket = || {
            let socket = UdpSocket::bind("127.0.0.1:0").unwrap();
            socket
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            socket
        };
        let (video, audio) = (socket(), socket());
        media.pinged(
            &launch.id,
            video.local_addr().unwrap(),
            audio.local_addr().unwrap(),
        );
        let (games, s) = (self.games.clone(), session.clone());
        Stream {
            thread: std::thread::spawn(move || games.stream(&media, &s)),
            session,
            video,
            audio,
        }
    }
}

struct Stream {
    thread: JoinHandle<Result<()>>,
    session: Arc<Session>,
    video: UdpSocket,
    audio: UdpSocket,
}

impl Stream {
    fn plays(&self) {
        let mut buffer = [0; 64];
        for (socket, expected) in [(&self.video, PICTURE), (&self.audio, SOUND)] {
            let length = socket.recv(&mut buffer).unwrap();
            assert_eq!(&buffer[..length], expected);
        }
    }

    fn over(self, host: &Shared) -> Result<()> {
        let result = self.thread.join().unwrap();
        host.sessions
            .lock()
            .unwrap()
            .active
            .remove(&self.session.launch.id);
        result
    }
}

#[test]
fn a_device_plays_leaves_and_returns_to_the_same_game() {
    let test = Test::new();
    let host = &test.fixture.host;
    let first = test.open(test.launch()).unwrap();
    assert!(first.isolated && test.pending() == 1);
    {
        let pc = test.world.pc();
        assert_eq!((pc.vetted, pc.opened, pc.started), (1, 1, 1));
        let order = pc.order.as_ref().unwrap();
        assert_eq!(order.size, (1280, 720));
        assert_eq!(order.config.get("lan_encryption_mode", ""), "2");
        assert!(!order.config.boolean("stream_mic", true));
    }
    let stream = test.connect(&first);
    stream.plays();
    assert_eq!(test.games.status().map(|now| now.step), Some(Step::Playing));
    assert!(stream.session.stats.frames.load(Ordering::Relaxed) > 0);
    stream.session.stop();
    stream.over(host).unwrap();
    assert_eq!(test.games.status().map(|now| now.step), Some(Step::Paused));

    let second = test.open(test.launch()).unwrap();
    let stream = test.connect(&second);
    stream.plays();
    let pc = test.world.pc();
    assert_eq!((pc.vetted, pc.opened, pc.started, pc.closed), (1, 1, 1, 0));
    drop(pc);
    assert!(!test.games.quit("someone else"));
    assert!(test.games.quit(&test.client.uuid));
    stream.over(host).unwrap();
    assert!(!test.games.busy() && !test.world.pc().running);
}

#[test]
fn the_same_device_never_streams_the_game_twice() {
    let test = Test::new();
    let first = test.open(test.launch()).unwrap();
    let stream = test.connect(&first);
    stream.plays();
    let host = test.fixture.host.clone();
    let session = stream.session.clone();
    let ended = std::thread::spawn(move || {
        while !session.stopping() {
            std::thread::sleep(Duration::from_millis(1));
        }
        stream.over(&host)
    });
    let second = test.open(test.launch()).unwrap();
    ended.join().unwrap().unwrap();
    assert_ne!(first.id, second.id);
    assert_eq!(test.world.pc().started, 1);
    test.connect(&second).plays();
    test.games.stop(End::HostStopping);
}

#[test]
fn a_game_that_closes_ends_its_stream_and_says_so() {
    let test = Test::new();
    let launch = test.open(test.launch()).unwrap();
    let stream = test.connect(&launch);
    stream.plays();
    test.world.pc().running = false;
    let session = stream.session.clone();
    stream.over(&test.fixture.host).unwrap();
    assert!(!test.games.busy());
    let warnings = session.launch.warnings.snapshot();
    assert!(warnings.iter().any(|w| w.code == "background_game"));
}

#[test]
fn the_pcs_owner_ends_the_game_and_its_device_hears_who_did() {
    let test = Test::new();
    let launch = test.open(test.launch()).unwrap();
    let stream = test.connect(&launch);
    stream.plays();
    test.games.stop(End::Interrupted);
    assert!(!test.games.busy());
    assert!(test.games.status().is_none());
    let told = stream.over(&test.fixture.host).unwrap_err();
    assert_eq!(told.to_string(), End::Interrupted.text().unwrap());
}

#[test]
fn a_refusal_opens_nothing_and_touches_no_other_stream() {
    let refused: [(fn(&Test, &mut Launch), Refusal); 6] = [
        (|_, launch| launch.rtsp_encrypted = false, Refusal::Client),
        (|_, launch| launch.options.clear(), Refusal::Client),
        (
            |_, launch| {
                let surround = (0x3f_u32 << 16 | 6).to_string();
                launch.options.insert("surroundAudioInfo".into(), surround);
            },
            Refusal::Surround,
        ),
        (
            |test, _| test.world.pc().vet = Some(Refusal::AntiCheat),
            Refusal::AntiCheat,
        ),
        (
            |test, launch| {
                let mut apps = test.fixture.host.apps.write().unwrap();
                apps[0].cmd += " -server";
                launch.app_id = apps[0].id();
            },
            Refusal::Options,
        ),
        (
            |test, _| test.world.pc().open = Some(Refusal::Session),
            Refusal::Session,
        ),
    ];
    for (spoil, refusal) in refused {
        let test = Test::new();
        let mut other = test.client.clone();
        other.uuid = "at-the-pc".into();
        let other = test.fixture.session(other, Role::Stream);
        let mut launch = test.launch();
        spoil(&test, &mut launch);
        assert_eq!(test.open(launch).err(), Some(refusal));
        let pc = test.world.pc();
        assert_eq!((pc.opened, pc.started, pc.running), (0, 0, false));
        assert!(pc.pad.is_none() && test.pending() == 0);
        assert!(!other.stopping());
        drop(pc);
        assert!(!test.games.busy());
    }
}

#[test]
fn only_the_device_that_started_the_game_gets_in() {
    let test = Test::new();
    test.open(test.launch()).unwrap();
    let mut stranger = test.launch();
    stranger.client.uuid = "phone".into();
    assert_eq!(test.open(stranger).err(), Some(Refusal::OtherPlayer));
    assert_eq!((test.pending(), test.world.pc().started), (1, 1));
}

#[test]
fn whatever_is_withdrawn_during_the_start_ends_it() {
    // The host stops or somebody disconnects everything at the PC.
    let test = Test::new();
    let games = Arc::downgrade(&test.games);
    test.world.pc().during = Some(Box::new(move || {
        let games = games.upgrade().unwrap();
        assert!(games.busy(), "Work must see the start");
        games.interrupt();
    }));
    assert_eq!(test.open(test.launch()).err(), Some(Refusal::Cancelled));
    assert_eq!((test.world.pc().started, test.pending()), (0, 0));

    // The device loses its pairing.
    let host = Arc::downgrade(&test.fixture.host);
    test.world.pc().during = Some(Box::new(move || {
        let host = host.upgrade().unwrap();
        host.paired.write().unwrap().clients.clear();
    }));
    assert_eq!(test.open(test.launch()).err(), Some(Refusal::NotAllowed));
    assert_eq!((test.world.pc().started, test.pending()), (0, 0));
    assert!(!test.games.busy());
}

#[test]
fn an_isolated_stream_keeps_its_settings_whatever_the_device_chose() {
    let test = Test::new();
    for (key, value) in [
        ("stream_mic", "true"),
        ("client_roaming", "true"),
        ("lan_encryption_mode", "0"),
        ("wan_encryption_mode", "0"),
        ("capture_window", "window"),
    ] {
        let mut config = test.fixture.host.config.write().unwrap();
        config.values.insert(key.into(), value.into());
    }
    let mut launch = test.launch();
    launch.isolated = true;
    let config = crate::stream::effective_config(&test.fixture.host, &launch).unwrap();
    assert!(!config.boolean("stream_mic", true) && !config.boolean("client_roaming", true));
    for key in ["lan_encryption_mode", "wan_encryption_mode"] {
        assert_eq!(config.get(key, ""), "2");
    }
    assert_eq!(config.get("capture_window", ""), "");
}

#[test]
fn a_picture_leaves_spread_out_and_catches_up_when_late() {
    let start = Instant::now();
    let ms = Duration::from_millis;
    let mut outbox = Outbox::default();
    outbox.fill((0..4u8).map(|n| vec![n]), start, ms(8));
    let mut sent = Vec::new();
    for (at, expected) in [(0, 1), (1, 1), (2, 2), (10, 4), (20, 4)] {
        outbox.send(start + ms(at), |packet| sent.push(packet[0]));
        assert_eq!(sent.len(), expected, "after {at} ms");
    }
    assert_eq!(sent, [0, 1, 2, 3]);
    assert!(outbox.next.is_none());
    outbox.fill(std::iter::empty(), start, ms(8));
    assert!(outbox.next.is_none());
}
