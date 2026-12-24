//! Games installed with Lutris or added to the Bottles library, including the Flatpak
//! packages. These stores keep a catalogue even if the user exports no menu shortcuts.
use crate::process::{find_program, open_unfollowed, quoted};
use anyhow::{Context, Result, ensure};
use butterpollo_session::library::{Game, Launch, Source};
use rusqlite::{Connection, OpenFlags, limits::Limit};
use serde::Deserialize;
use std::{
    collections::BTreeMap,
    io::Read,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

const LUTRIS: &str = "net.lutris.Lutris";
const BOTTLES: &str = "com.usebottles.bottles";

/// A program and literal arguments. The host retains the typed action for launch.
struct Client {
    binary: String,
    prefix: Vec<&'static str>,
}

impl Client {
    fn find(name: &'static str, package: Option<&'static str>) -> Option<Self> {
        let mut prefix = vec![];
        let binary = if let Some(id) = package {
            prefix.push("run");
            if id == BOTTLES {
                prefix.push("--command=bottles-cli");
            }
            prefix.push(id);
            super::flatpak(id)?
        } else {
            find_program(name)?
        };
        Some(Self {
            binary: binary.to_str()?.to_owned(),
            prefix,
        })
    }

    fn game(&self, id: String, title: &str, args: &[&str]) -> Game {
        let arguments = self
            .prefix
            .iter()
            .chain(args)
            .map(|s| quoted(s))
            .collect::<Vec<_>>()
            .join(" ");
        let mut game = Game::new(
            Source::Local,
            id,
            title.to_owned(),
            Path::new(""),
            Some(Launch::Program {
                program: self.binary.clone(),
                arguments,
            }),
        );
        game.working_dir = std::env::home_dir().unwrap_or_default();
        game
    }
}

fn plain(name: &str) -> bool {
    !matches!(name, "" | "." | "..")
        && !name.contains(['/', '\\'])
        && !name.chars().any(char::is_control)
}

/// Open the catalogue read-only. Bound lock waits, row size, work and results. Some older
/// Lutris installations have neither a directory column nor hidden categories.
fn lutris(file: &Path, cache: &Path, client: &Client, key: &str) -> Result<Vec<Game>> {
    let meta = std::fs::symlink_metadata(file)?;
    ensure!(
        meta.is_file() && meta.len() <= 256 * 1024 * 1024,
        "Invalid Lutris library"
    );
    let db = Connection::open_with_flags(
        file,
        OpenFlags::SQLITE_OPEN_READ_ONLY
            | OpenFlags::SQLITE_OPEN_NO_MUTEX
            | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )?;
    db.busy_timeout(Duration::from_millis(100))?;
    db.set_limit(Limit::SQLITE_LIMIT_LENGTH, 16 * 1024 * 1024)?;
    db.pragma_update(None, "trusted_schema", false)?;
    let until = Instant::now() + Duration::from_secs(3);
    db.progress_handler(50_000, Some(move || Instant::now() >= until));
    let directory = if db.prepare("SELECT directory FROM games LIMIT 0").is_ok() {
        "directory"
    } else {
        "NULL"
    };
    let hidden = if db.table_exists(None, "categories")?
        && db.table_exists(None, "games_categories")?
    {
        "AND id NOT IN (SELECT game_id FROM games_categories JOIN categories ON categories.id = category_id WHERE categories.name = '.hidden')"
    } else {
        ""
    };
    let mut query = db.prepare(&format!(
        "SELECT id, name, slug, {directory} FROM games
        WHERE installed = 1 AND runner != 'steam' {hidden} LIMIT 10001"
    ))?;
    let mut rows = query.query([])?;
    let mut games = Vec::new();
    let data = file.parent().context("Missing Lutris data directory")?;
    while let Some(row) = rows.next()? {
        ensure!(games.len() < 10_000, "Lutris has more than 10000 games");
        let Ok(id) = row.get::<_, i64>(0) else {
            continue;
        };
        let text = |col| {
            row.get_ref(col)
                .ok()
                .and_then(|value| value.as_str().ok())
                .unwrap_or("")
                .trim()
        };
        let slug = text(2);
        let title = if text(1).is_empty() { slug } else { text(1) };
        if id <= 0 || title.is_empty() || title.chars().any(char::is_control) {
            continue;
        }
        let mut game = client.game(
            format!("lutris:{key}{id}"),
            title,
            &[&format!("lutris:rungameid/{id}")],
        );
        if Path::new(text(3)).is_absolute() {
            game.install_dir = text(3).to_owned();
        }
        if plain(slug) {
            game.cover = [data, cache]
                .into_iter()
                .flat_map(|root| ["coverart", "banners"].map(|kind| root.join(kind)))
                .flat_map(|dir| ["jpg", "png"].map(|ext| dir.join(format!("{slug}.{ext}"))))
                .find(|path| path.is_file());
        }
        games.push(game);
    }
    Ok(games)
}

#[derive(Deserialize)]
struct Entry {
    name: Option<String>,
    bottle: Option<Bottle>,
    thumbnail: Option<String>,
}
#[derive(Deserialize)]
struct Bottle {
    name: String,
    path: Option<String>,
}

fn bottles(file: &Path, client: &Client, key: &str) -> Result<Vec<Game>> {
    let mut bytes = vec![];
    open_unfollowed(file, false)?
        .take(1024 * 1024 + 1)
        .read_to_end(&mut bytes)?;
    ensure!(bytes.len() <= 1024 * 1024, "Invalid Bottles library");
    let records: BTreeMap<String, Entry> = serde_yaml_ng::from_slice(&bytes)?;
    Ok(records
        .into_iter()
        .filter_map(|(id, entry)| {
            let bottle = entry.bottle?;
            let title = entry.name.as_deref()?.trim();
            if !plain(&id)
                || !plain(&bottle.name)
                || title.is_empty()
                || title.chars().any(char::is_control)
            {
                return None;
            }
            let mut game = client.game(
                format!("bottles:{key}{id}"),
                title,
                &["run", "-b", &bottle.name, "-p", title],
            );
            if let Some(name) = bottle.path.filter(|name| plain(name))
                && let Some(picture) = entry
                    .thumbnail
                    .as_deref()
                    .and_then(|s| s.strip_prefix("grid:"))
                    .filter(|p| plain(p))
            {
                let cover = file
                    .parent()?
                    .join("bottles")
                    .join(name)
                    .join("grids")
                    .join(picture);
                game.cover = cover.is_file().then_some(cover);
            }
            Some(game)
        })
        .collect())
}

pub(super) fn discover(games: &mut Vec<Game>, errors: &mut Vec<String>) {
    let Some(home) = std::env::home_dir() else {
        return;
    };
    let xdg = |name, fallback: &str| {
        std::env::var_os(name)
            .map(PathBuf::from)
            .filter(|dir| dir.is_absolute())
            .unwrap_or_else(|| home.join(fallback))
    };
    let data = xdg("XDG_DATA_HOME", ".local/share");
    let cache = xdg("XDG_CACHE_HOME", ".cache");
    for (name, id, file) in [
        ("lutris", LUTRIS, "lutris/pga.db"),
        ("bottles-cli", BOTTLES, "bottles/library.yml"),
    ] {
        let package = home.join(".var/app").join(id);
        for (file, cache, source, key) in [
            (data.join(file), cache.join("lutris"), None, ""),
            (
                package.join("data").join(file),
                package.join("cache/lutris"),
                Some(id),
                "flatpak:",
            ),
        ] {
            if !file.is_file() {
                continue;
            }
            let Some(client) = Client::find(name, source) else {
                continue;
            };
            let found = if id == LUTRIS {
                lutris(&file, &cache, &client, key)
            } else {
                bottles(&file, &client, key)
            };
            match found {
                Ok(found) => games.extend(found),
                Err(error) => errors.push(format!("Reading {}: {error:#}", file.display())),
            }
        }
    }
}

#[test]
fn stores_filter_hidden_games_and_pass_titles_as_literal_arguments() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("pga.db");
    Connection::open(&file).unwrap().execute_batch("
        CREATE TABLE games(id, name, slug, runner, installed);
        INSERT INTO games VALUES (1,'One','one','wine',1),(2,'Two','two','wine',1),(3,'Other','other','steam',1);
        CREATE TABLE categories(id, name);
        INSERT INTO categories VALUES (4,'.hidden');
        CREATE TABLE games_categories(category_id, game_id);
        INSERT INTO games_categories VALUES (4,2);").unwrap();
    let client = Client {
        binary: "/usr/bin/lutris".into(),
        prefix: vec![],
    };
    let games = lutris(&file, dir.path(), &client, "").unwrap();
    assert_eq!(games.len(), 1);
    assert_eq!(games[0].id, "lutris:1");
    assert!(super::shared(games[0].launch.as_ref().unwrap()));
    let file = dir.path().join("library.yml");
    std::fs::write(
        &file,
        "abc:\n  name: One's $(game)\n  bottle:\n    name: My games\n",
    )
    .unwrap();
    let client = Client {
        binary: "/usr/bin/bottles-cli".into(),
        prefix: vec![],
    };
    let games = bottles(&file, &client, "").unwrap();
    let action = games[0].launch.as_ref().unwrap();
    assert!(!super::shared(action));
    assert_eq!(
        super::command(action, false).unwrap().1,
        ["run", "-b", "My games", "-p", "One's $(game)"]
    );
}
