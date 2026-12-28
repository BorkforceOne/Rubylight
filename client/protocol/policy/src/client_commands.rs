//! Commands the player's own computer runs when a stream starts and ends (nightjar#479).
//!
//! A layer holds a start command, an end command and whether the launch waits for the start.
//! The nearest layer that sets a start or end command wins as a whole, and a layer can clear both
//! to say none. The commands are desktop-only and typed here, never imported or synced.

/// How long a launch may wait for the start command when "Wait until finished" is on.
pub const START_WAIT_LIMIT_MS: u64 = 10_000;
/// The longest command line the settings page accepts.
pub const MAX_COMMAND_CHARS: usize = 2048;
/// The settings keys of one client command layer.
pub const KEYS: [&str; 3] = [
    "client_command_start",
    "client_command_end",
    "client_command_wait",
];

/// Which layer supplied the commands used for a stream.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Layer {
    #[default]
    All,
    Pc,
    Game,
}

impl Layer {
    /// A stable key for a stream's settings and crash note.
    pub fn key(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::Pc => "pc",
            Self::Game => "game",
        }
    }

    /// The layer as a log line names it.
    pub fn log_name(self) -> &'static str {
        match self {
            Self::All => "all PCs",
            Self::Pc => "this PC",
            Self::Game => "this game",
        }
    }
}

/// One resolved pair of client commands.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Commands {
    pub start: String,
    pub end: String,
    pub wait: bool,
}

impl Commands {
    /// Whether there is neither a start nor an end command.
    pub fn is_empty(&self) -> bool {
        self.start.trim().is_empty() && self.end.trim().is_empty()
    }
}

/// What one settings layer supplies. `None` means the layer leaves that value alone.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LayerUpdate<'a> {
    pub start: Option<&'a str>,
    pub end: Option<&'a str>,
    pub wait: Option<bool>,
}

/// Resolves one settings layer over the values below it. A layer that sets a start or end
/// command wins as a whole: the other command becomes empty and the wait defaults to off, unless
/// this layer sets it too. A layer that sets only the wait keeps the commands below it.
pub fn resolve_layer(base: &Commands, layer: &LayerUpdate<'_>) -> Commands {
    if layer.start.is_some() || layer.end.is_some() {
        Commands {
            start: layer.start.unwrap_or_default().to_owned(),
            end: layer.end.unwrap_or_default().to_owned(),
            wait: layer.wait.unwrap_or(false),
        }
    } else {
        Commands {
            wait: layer.wait.unwrap_or(base.wait),
            ..base.clone()
        }
    }
}

/// The layer whose commands win: the nearest of the game, the PC and all PCs that sets one.
pub fn layer_with_commands(game_has: bool, pc_has: bool) -> Layer {
    if game_has {
        Layer::Game
    } else if pc_has {
        Layer::Pc
    } else {
        Layer::All
    }
}

/// Whether `key` is one of the client command settings keys.
pub fn is_key(key: &str) -> bool {
    KEYS.contains(&key)
}

/// Whether a command can be stored and passed to the system shell.
pub fn valid_command(command: &str) -> bool {
    command.chars().count() <= MAX_COMMAND_CHARS && !command.contains('\0')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_nearest_layer_with_a_command_wins_as_a_whole() {
        let all = Commands {
            start: "start-all".into(),
            end: "end-all".into(),
            wait: true,
        };
        let pc = resolve_layer(
            &all,
            &LayerUpdate {
                start: Some("start-pc"),
                ..Default::default()
            },
        );
        assert_eq!(
            pc,
            Commands {
                start: "start-pc".into(),
                end: String::new(),
                wait: false,
            }
        );
        let game = resolve_layer(
            &pc,
            &LayerUpdate {
                end: Some("end-game"),
                wait: Some(true),
                ..Default::default()
            },
        );
        assert_eq!(
            game,
            Commands {
                start: String::new(),
                end: "end-game".into(),
                wait: true,
            }
        );
        // A layer can say none by setting empty commands.
        let none = resolve_layer(
            &game,
            &LayerUpdate {
                start: Some(""),
                end: Some(""),
                wait: None,
            },
        );
        assert!(none.is_empty() && !none.wait);
    }

    #[test]
    fn a_layer_that_only_sets_wait_keeps_the_commands_below_it() {
        let base = Commands {
            start: "start".into(),
            end: "end".into(),
            wait: false,
        };
        let resolved = resolve_layer(
            &base,
            &LayerUpdate {
                wait: Some(true),
                ..Default::default()
            },
        );
        assert_eq!(resolved, Commands { wait: true, ..base });
    }

    #[test]
    fn the_nearest_layer_that_sets_a_command_is_named() {
        assert_eq!(layer_with_commands(false, false), Layer::All);
        assert_eq!(layer_with_commands(false, true), Layer::Pc);
        assert_eq!(layer_with_commands(true, true), Layer::Game);
        assert!(KEYS.iter().all(|key| is_key(key)));
        assert!(!is_key("client_command_other"));
        assert_eq!(START_WAIT_LIMIT_MS, 10_000);
    }

    #[test]
    fn blank_or_overlong_commands_are_recognized() {
        assert!(valid_command("taskkill /im steam.exe"));
        assert!(valid_command(""));
        assert!(!valid_command(&"x".repeat(MAX_COMMAND_CHARS + 1)));
        assert!(!valid_command("echo a\0b"));
        assert!(Commands::default().is_empty());
        assert!(
            !Commands {
                end: "cleanup".into(),
                ..Default::default()
            }
            .is_empty()
        );
    }
}
