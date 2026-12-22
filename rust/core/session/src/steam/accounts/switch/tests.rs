//! The change against a made-up Steam with a clock of its own: every case of the plan, and that
//! no failure leaves the PC on the wrong account.
use super::super::tests::{DAD, MIA, file, row, two};
use super::*;

/// What this Steam does when it is started.
#[derive(Clone, Copy, PartialEq)]
enum Start {
    /// Signs in to the chosen account after this many seconds.
    SignsIn(u64),
    /// Shows its sign-in window or account chooser and stays there.
    Asks,
    /// Updates itself and does not come up in time.
    Updates,
    /// Signs in to this account, whatever was chosen.
    Ignores(u64),
}

struct Fake {
    client: Client,
    game_until: u64,
    download: bool,
    person: bool,
    list: Option<String>,
    choice: Choice,
    start: Start,
    /// Seconds until a Steam asked to close is closed; none when it stays open.
    closes: Option<u64>,
    note: Option<Note>,
    writes: bool,
    stop_at: Option<u64>,
    // The clock, and what is going on.
    ms: u64,
    closing: Option<u64>,
    starting: Option<u64>,
    did: Vec<&'static str>,
}

impl Default for Fake {
    /// Dad is signed in and nobody is there.
    fn default() -> Self {
        Self {
            client: Client::SignedIn(number(DAD)),
            game_until: 0,
            download: false,
            person: false,
            list: Some(two()),
            choice: Choice {
                login: "dad_login".into(),
            },
            start: Start::SignsIn(8),
            closes: Some(3),
            note: None,
            writes: true,
            stop_at: None,
            ms: 0,
            closing: None,
            starting: None,
            did: vec![],
        }
    }
}

impl Fake {
    fn chosen(&self) -> u32 {
        let list = accounts(self.list.as_deref().unwrap()).unwrap();
        list.iter()
            .find(|a| a.login == self.choice.login)
            .map_or(0, |a| number(a.id))
    }
    fn follow(&mut self) {
        if self.closing.is_some_and(|at| self.ms >= at) {
            self.closing = None;
            self.client = Client::Closed;
        }
        let Some(from) = self.starting else { return };
        let running = (self.ms - from) / 1000;
        self.client = match self.start {
            Start::SignsIn(after) if running >= after => Client::SignedIn(self.chosen()),
            Start::Ignores(id) if running >= 5 => Client::SignedIn(number(id)),
            Start::Asks if running >= 3 => Client::SignedOut,
            Start::SignsIn(_) | Start::Ignores(_) | Start::Asks | Start::Updates => {
                Client::Starting
            }
        };
        if matches!(self.client, Client::SignedIn(_)) {
            self.starting = None;
        }
    }
    fn signed_in(&self, id: u64) -> bool {
        self.client == Client::SignedIn(number(id))
    }
    fn untouched(&self) -> bool {
        self.did.is_empty() && self.note.is_none() && self.choice.login == "dad_login"
    }
}

impl Pc for Fake {
    fn look(&mut self) -> Look {
        self.follow();
        Look {
            client: self.client,
            game: self.ms < self.game_until * 1000,
            download: self.download,
            person: self.person,
        }
    }
    fn list(&mut self) -> Option<String> {
        self.list.clone()
    }
    fn choice(&mut self) -> Choice {
        self.choice.clone()
    }
    fn set(&mut self, choice: &Choice, list: &str) -> bool {
        self.follow();
        assert_eq!(self.client, Client::Closed, "only with Steam closed");
        if !self.writes {
            return false;
        }
        self.did.push("set");
        self.choice = choice.clone();
        self.list = Some(list.into());
        true
    }
    fn close(&mut self) -> bool {
        self.did.push("close");
        self.closing = self.closes.map(|after| self.ms + after * 1000);
        true
    }
    fn start(&mut self) -> bool {
        self.did.push("start");
        self.starting = Some(self.ms);
        self.client = Client::Starting;
        true
    }
    fn note(&mut self, note: Option<&Note>) -> bool {
        self.note = note.cloned();
        true
    }
    fn wait(&mut self) -> bool {
        self.ms += STEP.as_millis() as u64;
        self.stop_at.is_none_or(|at| self.ms < at * 1000)
    }
    fn clock(&self) -> Duration {
        Duration::from_millis(self.ms)
    }
}

fn play(pc: &mut Fake, id: u64) -> Result<Ready, Refusal> {
    let earlier = pc.note.clone();
    play_as(pc, id, earlier)
}
fn back(pc: &mut Fake) -> Result<Returned, Refusal> {
    let note = pc.note.clone().unwrap();
    put_back(pc, &note)
}

#[test]
fn the_chosen_account_is_signed_in_before_the_game_may_start_and_dad_comes_back() {
    let mut pc = Fake::default();
    assert_eq!(play(&mut pc, MIA), Ok(Ready::Changed));
    assert!(pc.signed_in(MIA));
    assert_eq!(pc.did, ["close", "set", "start"]);
    assert_eq!(
        pc.note,
        Some(Note {
            before: Some(DAD),
            to: MIA,
            ran: true,
            failed: false
        })
    );
    assert_eq!(back(&mut pc), Ok(Returned::Done));
    assert_eq!(pc.note, None);
    pc.ms += 60_000;
    pc.follow();
    assert!(pc.signed_in(DAD));
    assert_eq!(pc.list, Some(two()), "the file is what it was");
}

#[test]
fn the_right_account_restarts_nothing() {
    let mut pc = Fake::default();
    assert_eq!(play(&mut pc, DAD), Ok(Ready::Already));
    assert!(pc.untouched());
    // Also when it could not sign in again without a password.
    pc.list = Some(file(&[row(DAD, "dad_login", "Dad", false, "")]));
    assert_eq!(play(&mut pc, DAD), Ok(Ready::Already));
}

#[test]
fn steam_not_running_is_started_with_the_account_and_closed_again() {
    let mut pc = Fake {
        client: Client::Closed,
        ..Default::default()
    };
    assert_eq!(play(&mut pc, MIA), Ok(Ready::Changed));
    assert_eq!(pc.did, ["set", "start"]);
    assert!(!pc.note.clone().unwrap().ran);
    assert_eq!(back(&mut pc), Ok(Returned::Done));
    assert_eq!(pc.client, Client::Closed, "it did not run before");
    assert_eq!(pc.choice.login, "dad_login");
}

#[test]
fn a_game_a_download_or_a_person_keeps_steam_as_it_is() {
    for (pc, why) in [
        (
            Fake {
                game_until: 9999,
                ..Default::default()
            },
            Refusal::GameRuns,
        ),
        (
            Fake {
                download: true,
                ..Default::default()
            },
            Refusal::Downloading,
        ),
        (
            Fake {
                person: true,
                ..Default::default()
            },
            Refusal::InUse,
        ),
    ] {
        let mut pc = pc;
        assert_eq!(play(&mut pc, MIA), Err(why));
        assert!(pc.untouched() && pc.signed_in(DAD), "{why:?}");
    }
    // The game this launch replaced is just closing.
    let mut pc = Fake {
        game_until: 6,
        ..Default::default()
    };
    assert_eq!(play(&mut pc, MIA), Ok(Ready::Changed));
}

#[test]
fn an_unknown_account_a_forgotten_password_and_a_damaged_list_change_nothing() {
    let cases = [
        (
            Some(file(&[row(DAD, "dad_login", "Dad", true, "")])),
            Refusal::Unknown,
        ),
        (
            Some(file(&[
                row(MIA, "mia_login", "Mia", false, ""),
                row(DAD, "dad_login", "Dad", true, ""),
            ])),
            Refusal::NeedsPassword,
        ),
        (Some(two()[..80].to_owned()), Refusal::ListUnreadable),
        (None, Refusal::ListUnreadable),
    ];
    for (list, why) in cases {
        let mut pc = Fake {
            list,
            ..Default::default()
        };
        assert_eq!(play(&mut pc, MIA), Err(why));
        assert!(pc.untouched() && pc.signed_in(DAD), "{why:?}");
    }
}

#[test]
fn a_slow_steam_is_waited_for() {
    let mut pc = Fake {
        start: Start::SignsIn(70),
        ..Default::default()
    };
    assert_eq!(play(&mut pc, MIA), Ok(Ready::Changed));
    // Found starting: it may come up with the right account by itself.
    let mut pc = Fake {
        client: Client::Starting,
        starting: Some(0),
        ..Default::default()
    };
    assert_eq!(play(&mut pc, DAD), Ok(Ready::Already));
    assert!(pc.did.is_empty());
}

#[test]
fn a_steam_that_asks_ends_the_launch_and_dad_comes_back() {
    let mut pc = Fake {
        start: Start::Asks,
        ..Default::default()
    };
    assert_eq!(play(&mut pc, MIA), Err(Refusal::WaitsForSignIn));
    assert!(pc.note.clone().unwrap().failed);
    // Someone types the password right now: not under their hands.
    pc.person = true;
    assert_eq!(back(&mut pc), Err(Refusal::InUse));
    pc.person = false;
    pc.start = Start::SignsIn(5);
    pc.starting = None;
    assert_eq!(back(&mut pc), Ok(Returned::Done));
    pc.ms += 60_000;
    pc.follow();
    assert!(pc.signed_in(DAD));
}

#[test]
fn an_updating_steam_is_left_alone_and_the_next_try_works() {
    // Already updating when the launch comes.
    let mut pc = Fake {
        client: Client::Starting,
        starting: Some(0),
        start: Start::Updates,
        ..Default::default()
    };
    assert_eq!(play(&mut pc, MIA), Err(Refusal::Busy));
    assert!(pc.untouched());
    // Updating when it starts again.
    let mut pc = Fake {
        start: Start::Updates,
        ..Default::default()
    };
    assert_eq!(play(&mut pc, MIA), Err(Refusal::Busy));
    assert!(pc.ms <= 121_000, "{} ms", pc.ms);
    assert_eq!(back(&mut pc), Err(Refusal::Busy), "the update goes on");
    pc.start = Start::SignsIn(0);
    assert_eq!(play(&mut pc, MIA), Ok(Ready::Already));
    let note = pc.note.unwrap();
    assert_eq!((note.before, note.failed), (Some(DAD), false));
}

#[test]
fn the_game_never_starts_in_another_account() {
    let mut pc = Fake {
        start: Start::Ignores(DAD),
        ..Default::default()
    };
    assert_eq!(play(&mut pc, MIA), Err(Refusal::OtherAccount));
    assert_eq!(
        back(&mut pc),
        Ok(Returned::Dropped),
        "Dad is signed in again"
    );
    assert_eq!(pc.note, None);
}

#[test]
fn a_steam_that_does_not_close_is_not_killed() {
    let mut pc = Fake {
        closes: None,
        ..Default::default()
    };
    assert_eq!(play(&mut pc, MIA), Err(Refusal::StaysOpen));
    assert_eq!(pc.did, ["close"]);
    assert!(pc.signed_in(DAD) && pc.choice.login == "dad_login");
    // It closes later after all, and runs again as before.
    pc.client = Client::Closed;
    assert_eq!(back(&mut pc), Ok(Returned::Done));
    assert_eq!(pc.did, ["close", "set", "start"]);
}

#[test]
fn a_stopped_launch_and_a_refused_write_are_put_right() {
    let mut pc = Fake {
        stop_at: Some(6),
        ..Default::default()
    };
    assert_eq!(play(&mut pc, MIA), Err(Refusal::Stopped));
    pc.stop_at = None;
    pc.starting = None;
    pc.client = Client::SignedIn(number(MIA));
    assert_eq!(back(&mut pc), Ok(Returned::Done));
    assert_eq!(pc.choice.login, "dad_login");

    let mut pc = Fake {
        writes: false,
        ..Default::default()
    };
    assert_eq!(play(&mut pc, MIA), Err(Refusal::NotWritten));
    assert_eq!(pc.client, Client::Closed);
    pc.writes = true;
    assert_eq!(back(&mut pc), Ok(Returned::Done));
    assert_eq!(pc.did, ["close", "set", "start"]);
}

#[test]
fn the_account_from_before_the_first_change_is_the_one_that_comes_back() {
    let tom = MIA + 50;
    let mut pc = Fake {
        list: Some(file(&[
            row(MIA, "mia_login", "Mia", true, ""),
            row(DAD, "dad_login", "Dad", true, ""),
            row(tom, "tom_login", "Tom", true, ""),
        ])),
        ..Default::default()
    };
    assert_eq!(play(&mut pc, MIA), Ok(Ready::Changed));
    assert_eq!(play(&mut pc, tom), Ok(Ready::Changed));
    let note = pc.note.clone().unwrap();
    assert_eq!((note.before, note.to), (Some(DAD), tom));
    // Dad's own device brings Dad back: nothing is left to do.
    assert_eq!(play(&mut pc, DAD), Ok(Ready::Changed));
    assert_eq!(pc.note, None);
}

#[test]
fn what_somebody_chose_meanwhile_stays() {
    let mut pc = Fake::default();
    play(&mut pc, MIA).unwrap();
    pc.client = Client::SignedIn(number(DAD));
    assert_eq!(back(&mut pc), Ok(Returned::Dropped));
    assert_eq!(pc.did.len(), 3, "no further restart");

    let mut pc = Fake::default();
    play(&mut pc, MIA).unwrap();
    pc.client = Client::Closed;
    pc.choice.login = "dad_login".into();
    assert_eq!(back(&mut pc), Ok(Returned::Dropped));

    // Mia closed Steam: Dad is chosen for its next start, and it stays closed.
    let mut pc = Fake::default();
    play(&mut pc, MIA).unwrap();
    pc.client = Client::Closed;
    assert_eq!(back(&mut pc), Ok(Returned::Done));
    assert_eq!(pc.client, Client::Closed);
    assert_eq!(pc.choice.login, "dad_login");
}

#[test]
fn coming_back_waits_for_mias_download_and_game() {
    let mut pc = Fake::default();
    play(&mut pc, MIA).unwrap();
    pc.download = true;
    assert_eq!(back(&mut pc), Err(Refusal::Downloading));
    pc.download = false;
    pc.game_until = 9999;
    assert_eq!(back(&mut pc), Err(Refusal::GameRuns));
    assert!(pc.note.is_some() && pc.signed_in(MIA));
}

#[test]
fn a_pc_that_signed_nobody_in_does_so_again() {
    let mut pc = Fake {
        client: Client::SignedOut,
        choice: Choice::default(),
        ..Default::default()
    };
    assert_eq!(play(&mut pc, MIA), Ok(Ready::Changed));
    assert_eq!(pc.note.clone().unwrap().before, None);
    assert_eq!(back(&mut pc), Ok(Returned::Done));
    assert_eq!(pc.choice.login, "");
    assert!(!pc.list.unwrap().contains("\"AutoLogin\"\t\t\"1\""));
}

#[test]
fn only_input_since_the_last_stream_with_a_steam_window_open_is_a_person() {
    let s = Duration::from_secs;
    assert!(person_uses_steam(true, Some(s(10)), None));
    assert!(!person_uses_steam(false, Some(s(10)), None), "no window");
    assert!(!person_uses_steam(true, Some(s(600)), None), "nobody there");
    assert!(
        !person_uses_steam(true, Some(s(10)), Some(s(5))),
        "the stream's own input"
    );
    assert!(person_uses_steam(true, Some(s(10)), Some(s(60))));
    assert!(
        person_uses_steam(true, None, None),
        "unknown counts as there"
    );
}

#[test]
fn the_note_and_the_refusals_name_nobody() {
    let note = Note {
        before: Some(DAD),
        to: MIA,
        ran: true,
        failed: false,
    };
    let text = serde_json::to_string(&note).unwrap();
    assert_eq!(serde_json::from_str::<Note>(&text).unwrap(), note);
    assert!(!text.contains("login"));
    let texts: std::collections::BTreeSet<&str> =
        Refusal::ALL.iter().map(|why| why.text()).collect();
    assert_eq!(texts.len(), Refusal::ALL.len());
    assert!(
        texts
            .iter()
            .all(|text| text.ends_with('.') && !text.contains("account \""))
    );
}
