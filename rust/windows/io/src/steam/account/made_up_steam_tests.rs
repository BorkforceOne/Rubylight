//! The change of account from end to end, against a made-up Steam: a folder with a real account
//! list and a real registry key of the test's own. Only Steam's program is played by the test,
//! which reads the list and the key as Steam does when it starts. No account, no sign-in and
//! nothing of an installed Steam is touched.
use super::*;
use butterpollo_session::steam::accounts::{
    accounts, number as account_number,
    switch::{
        Blocked, Choice, Launch, Look, Note, Pc, Ready, Refusal, Returned, STEP, for_launch,
        put_back,
    },
};
use std::{
    os::windows::fs::OpenOptionsExt,
    sync::atomic::{AtomicU32, Ordering},
    time::Duration,
};
use windows::Win32::System::Registry::{
    KEY_ALL_ACCESS, REG_OPTION_VOLATILE, RegCreateKeyExW, RegDeleteTreeW,
};

const MIA: u64 = 76_561_197_960_266_729;
const DAD: u64 = 76_561_197_960_266_730;
const STEAM: u32 = 4242;

/// As Steam writes it, with a field and a comment nothing here knows.
const LIST: &str = "\"users\"\n{\n\t\"76561197960266729\"\n\t{\n\t\t\"AccountName\"\t\t\"mia_login\"\n\t\t\"PersonaName\"\t\t\"Mia\"\n\t\t\"RememberPassword\"\t\t\"1\"\n\t\t\"WantsOfflineMode\"\t\t\"0\"\n\t\t\"MostRecent\"\t\t\"0\"\n\t\t\"Timestamp\"\t\t\"1766000000\"\n\t}\n\t// kept\n\t\"76561197960266730\"\n\t{\n\t\t\"AccountName\"\t\t\"dad_login\"\n\t\t\"PersonaName\"\t\t\"Dad\"\n\t\t\"RememberPassword\"\t\t\"1\"\n\t\t\"Unknown\"\t\t\"7\"\n\t\t\"MostRecent\"\t\t\"1\"\n\t\t\"Timestamp\"\t\t\"1766000001\"\n\t}\n}\n";
/// What stands for the file with the sign-in tokens.
const SECRETS: &str = "\"InstallConfigStore\" { \"ConnectCache\" { \"made\" \"up\" } }";

#[derive(Clone, Copy, PartialEq)]
enum Start {
    SignsIn,
    /// The window that asks which account to use.
    Asks,
}

struct Steam {
    /// Held open for this test alone: whoever opened it would fail. Closed before the folder goes.
    _secrets: std::fs::File,
    _temp: tempfile::TempDir,
    root: PathBuf,
    key: String,
    start: Start,
    running: bool,
    up_at: Option<Duration>,
    closed_at: Option<Duration>,
    now: Duration,
    stop_at: Option<Duration>,
    note: Option<Note>,
    did: Vec<&'static str>,
}

impl Drop for Steam {
    fn drop(&mut self) {
        let path = wide(&self.key);
        // SAFETY: the path is NUL-terminated and outlives the call. It is this test's own key.
        let _ = unsafe { RegDeleteTreeW(HKEY_USERS, PCWSTR(path.as_ptr())) };
    }
}

fn create(path: &str) -> Key {
    let path = wide(path);
    let mut key = HKEY::default();
    // SAFETY: the path is NUL-terminated and outlives the call; `key` is a live local.
    unsafe {
        RegCreateKeyExW(
            HKEY_USERS,
            PCWSTR(path.as_ptr()),
            None,
            None,
            REG_OPTION_VOLATILE,
            KEY_ALL_ACCESS,
            None,
            &mut key,
            None,
        )
    }
    .ok()
    .unwrap();
    Key(key)
}

impl Steam {
    /// Dad is signed in and nobody is there.
    fn new() -> Self {
        static COUNT: AtomicU32 = AtomicU32::new(0);
        let temp = tempfile::tempdir().unwrap();
        // The test folder may be named by a short name.
        let real = std::fs::canonicalize(temp.path()).unwrap();
        let text = real.to_string_lossy();
        let root = PathBuf::from(text.strip_prefix(r"\\?\").unwrap_or(&text)).join("Steam");
        std::fs::create_dir_all(root.join("config")).unwrap();
        std::fs::write(list_path(&root), LIST).unwrap();
        let secrets = root.join("config").join("config.vdf");
        std::fs::write(&secrets, SECRETS).unwrap();
        let key = format!(
            r"{}\Software\Rubylight\Tests\steam-{}-{}",
            crate::process::user_sid().unwrap(),
            std::process::id(),
            COUNT.fetch_add(1, Ordering::Relaxed)
        );
        let steam = Self {
            _secrets: std::fs::OpenOptions::new()
                .read(true)
                .share_mode(0)
                .open(secrets)
                .unwrap(),
            _temp: temp,
            root,
            key,
            start: Start::SignsIn,
            running: true,
            up_at: None,
            closed_at: None,
            now: Duration::ZERO,
            stop_at: None,
            note: None,
            did: vec![],
        };
        let login: Vec<u8> = wide("dad_login")
            .into_iter()
            .flat_map(u16::to_le_bytes)
            .collect();
        create(&steam.key)
            .set("AutoLoginUser", REG_SZ, &login)
            .unwrap();
        steam.says(STEAM, account_number(DAD));
        steam
    }
    /// What the running Steam writes about itself.
    fn says(&self, pid: u32, user: u32) {
        let key = create(&format!(r"{}\ActiveProcess", self.key));
        key.set("pid", REG_DWORD, &pid.to_le_bytes()).unwrap();
        key.set("ActiveUser", REG_DWORD, &user.to_le_bytes())
            .unwrap();
    }
    fn processes(&self) -> Vec<Process> {
        let process = |pid, name: &str| Process {
            pid,
            parent: 0,
            started: 1,
            name: name.into(),
        };
        if self.running {
            vec![
                process(STEAM, "steam.exe"),
                process(STEAM + 1, "steamwebhelper.exe"),
            ]
        } else {
            vec![]
        }
    }
    fn client(&self) -> Client {
        client_in(Some(&self.key), &self.processes())
    }
    fn follow(&mut self) {
        if self.closed_at.is_some_and(|at| self.now >= at) {
            self.closed_at = None;
            self.up_at = None;
            self.running = false;
            self.says(0, 0);
        }
        if self.up_at.is_some_and(|at| self.now >= at) {
            self.up_at = None;
            let login = automatic_in(&self.key);
            let known = accounts(&std::fs::read_to_string(list_path(&self.root)).unwrap());
            let account = known
                .unwrap()
                .into_iter()
                .find(|account| account.remembered && account.login == login);
            if let (Start::SignsIn, Some(account)) = (self.start, account) {
                self.says(STEAM, account_number(account.id));
            }
        }
    }
    fn file(&self) -> String {
        std::fs::read_to_string(list_path(&self.root)).unwrap()
    }
    fn is_as_it_was(&self) -> bool {
        self.file() == LIST && automatic_in(&self.key) == "dad_login" && self.note.is_none()
    }
    fn launch(&mut self, wanted: u64) -> Result<Launch, Blocked> {
        let waits = self.note.clone();
        for_launch(self, Some(wanted), waits)
    }
}

impl Pc for Steam {
    fn look(&mut self) -> Look {
        self.follow();
        Look {
            client: self.client(),
            game: game_runs_in(&self.key),
            download: false,
            person: false,
        }
    }
    fn list(&mut self) -> Option<String> {
        list(&self.root)
    }
    fn choice(&mut self) -> Choice {
        Choice {
            login: automatic_in(&self.key),
        }
    }
    fn set(&mut self, choice: &Choice, list: &str) -> bool {
        assert!(!self.running, "only with Steam closed");
        self.did.push("set");
        choose_in(&self.key, &self.root, &choice.login, list).is_ok()
    }
    fn close(&mut self) -> bool {
        self.did.push("close");
        self.closed_at = Some(self.now + Duration::from_secs(3));
        true
    }
    fn start(&mut self) -> bool {
        self.did.push("start");
        self.running = true;
        self.says(STEAM, 0);
        self.up_at = Some(self.now + Duration::from_secs(8));
        true
    }
    fn note(&mut self, note: Option<&Note>) -> bool {
        self.note = note.cloned();
        true
    }
    fn wait(&mut self) -> bool {
        self.now += STEP;
        self.stop_at.is_none_or(|at| self.now < at)
    }
    fn clock(&self) -> Duration {
        self.now
    }
}

fn signed_in(id: u64) -> Client {
    Client::SignedIn(account_number(id))
}

#[test]
fn mia_plays_with_her_account_and_dad_finds_every_byte_as_he_left_it() {
    let mut steam = Steam::new();
    assert_eq!(steam.client(), signed_in(DAD));
    assert_eq!(steam.launch(MIA), Ok(Launch::Ready(Ready::Changed)));
    assert_eq!(steam.client(), signed_in(MIA));
    assert_eq!(automatic_in(&steam.key), "mia_login");
    // Steam's own field and comment stay, and only the two flags moved.
    let changed: Vec<_> = LIST
        .lines()
        .zip(steam.file().lines().map(str::to_owned).collect::<Vec<_>>())
        .filter(|(before, after)| before != after)
        .map(|(_, after)| after.trim().to_owned())
        .collect();
    assert_eq!(
        changed,
        ["\"MostRecent\"\t\t\"1\"", "\"MostRecent\"\t\t\"0\""]
    );

    let note = steam.note.clone().unwrap();
    assert_eq!(put_back(&mut steam, &note), Ok(Returned::Done));
    steam.now += Duration::from_secs(60);
    steam.follow();
    assert_eq!(steam.client(), signed_in(DAD));
    assert!(steam.is_as_it_was());
}

#[test]
fn a_steam_that_asks_which_account_to_use_goes_back_and_the_game_may_start() {
    let mut steam = Steam::new();
    steam.start = Start::Asks;
    assert_eq!(steam.launch(MIA), Ok(Launch::Kept(Refusal::WaitsForSignIn)));
    assert_eq!(
        steam.did,
        ["close", "set", "start", "close", "set", "start"]
    );
    assert!(steam.running && steam.is_as_it_was());
}

#[test]
fn a_list_that_is_damaged_missing_or_behind_a_link_leaves_steam_alone() {
    let damage: [fn(&Path); 3] = [
        |path| std::fs::write(path, &LIST[..200]).unwrap(),
        |path| std::fs::remove_file(path).unwrap(),
        |path| {
            let folder = path.parent().unwrap();
            let elsewhere = folder.with_file_name("elsewhere");
            std::fs::create_dir(&elsewhere).unwrap();
            std::fs::write(elsewhere.join("loginusers.vdf"), LIST).unwrap();
            let steam = folder.parent().unwrap();
            let other = steam.with_file_name("Linked");
            std::fs::create_dir(&other).unwrap();
            let made = std::process::Command::new("cmd")
                .args(["/C", "mklink", "/J"])
                .arg(other.join("config"))
                .arg(&elsewhere)
                .status()
                .unwrap();
            assert!(made.success(), "mklink /J failed");
        },
    ];
    for (index, damage) in damage.into_iter().enumerate() {
        let mut steam = Steam::new();
        damage(&list_path(&steam.root));
        if index == 2 {
            steam.root = steam.root.with_file_name("Linked");
        }
        assert_eq!(
            steam.launch(MIA),
            Ok(Launch::Kept(Refusal::ListUnreadable)),
            "case {index}"
        );
        assert!(steam.did.is_empty() && steam.note.is_none());
        assert_eq!(steam.client(), signed_in(DAD));
        assert_eq!(automatic_in(&steam.key), "dad_login");
    }
}

#[test]
fn a_running_game_keeps_steam_and_the_values_of_a_crashed_one_do_not_count() {
    let mut steam = Steam::new();
    create(&steam.key)
        .set("RunningAppID", REG_DWORD, &730u32.to_le_bytes())
        .unwrap();
    assert_eq!(steam.launch(MIA), Ok(Launch::Kept(Refusal::GameRuns)));
    assert!(steam.did.is_empty() && steam.is_as_it_was());
    // Steam crashed and runs again: what it said about its account before is not true now.
    steam.says(STEAM - 1, account_number(MIA));
    assert_eq!(steam.client(), Client::SignedOut);
}

#[test]
fn a_host_that_stopped_half_way_puts_dad_back_from_its_note() {
    let mut steam = Steam::new();
    steam.stop_at = Some(Duration::from_secs(6));
    assert!(steam.launch(MIA).is_err());
    let note = steam.note.clone().unwrap();
    assert!(note.failed);
    assert_eq!(automatic_in(&steam.key), "mia_login");
    steam.stop_at = None;
    steam.now += Duration::from_secs(60);
    // As the next host reads it.
    let read: Note = serde_json::from_slice(&serde_json::to_vec(&note).unwrap()).unwrap();
    assert_eq!(put_back(&mut steam, &read), Ok(Returned::Done));
    steam.now += Duration::from_secs(60);
    steam.follow();
    assert_eq!(steam.client(), signed_in(DAD));
    assert!(steam.is_as_it_was());
}
