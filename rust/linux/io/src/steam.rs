//! The Steam client: where it is, whether it runs, and the user's artwork.
use std::path::{Path, PathBuf};

pub mod account;

fn home() -> Option<PathBuf> {
    std::env::home_dir()
}
/// Whether Steam is the Flatpak one.
pub fn flatpak_installed() -> bool {
    crate::library::flatpak("com.valvesoftware.Steam").is_some()
}
/// Whether the Steam client runs, so that a `steam://` command never starts it by accident.
pub fn is_running() -> bool {
    crate::process::session_processes().is_ok_and(|list| list.iter().any(|p| p.name == "steam"))
}
/// Whether `link` starts a game: any other opens a page of Steam's window.
pub(crate) fn is_game(link: &str) -> bool {
    ["steam://rungameid/", "steam://run/", "steam://launch/"]
        .iter()
        .any(|game| {
            link.get(..game.len())
                .is_some_and(|head| head.eq_ignore_ascii_case(game))
        })
}
/// Whether opening `link` starts Steam itself, only for a game. It is then started without its
/// window (`-silent`), which would be drawn into the stream until the game shows, and behind the
/// game for as long as that runs. A Steam that runs already ignores the option.
pub(crate) fn starts_for_a_game(link: &str) -> bool {
    is_game(link) && !is_running()
}
/// Steam installations of this user: the native client's data folders, then Flatpak's and
/// Snap's. Links between them (`~/.steam/root`) count once.
pub fn roots() -> Vec<PathBuf> {
    let Some(home) = home() else { return vec![] };
    let mut found: Vec<PathBuf> = Vec::new();
    for folder in [
        ".local/share/Steam",
        ".steam/root",
        ".steam/steam",
        ".var/app/com.valvesoftware.Steam/.local/share/Steam",
        ".var/app/com.valvesoftware.Steam/data/Steam",
        "snap/steam/common/.local/share/Steam",
    ] {
        if let Ok(path) = home.join(folder).canonicalize()
            && path.join("steamapps").is_dir()
            && !found.contains(&path)
        {
            found.push(path);
        }
    }
    found
}
pub fn as_session_user_strict<T>(work: impl FnOnce() -> T) -> Option<T> {
    Some(work())
}
fn open_artwork(path: &Path, max_bytes: u64) -> Option<(std::fs::File, std::fs::Metadata)> {
    let root = std::fs::File::open("/").ok()?;
    let relative = path.strip_prefix("/").ok()?.to_str()?;
    let file = crate::user_folder::open_below(&root, &[relative], libc::O_RDONLY).ok()?;
    let meta = file.metadata().ok()?;
    (meta.is_file() && meta.len() <= max_bytes).then_some((file, meta))
}
/// `(size, modified_unix_secs)` of a local artwork file; links and oversized files are refused.
pub fn stat_user_artwork(path: &Path, max_bytes: u64) -> Option<(u64, u64)> {
    let (_, meta) = open_artwork(path, max_bytes)?;
    let modified = meta
        .modified()
        .ok()?
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    Some((meta.len(), modified))
}
pub fn read_user_artwork(path: &Path, max_bytes: u64) -> Option<Vec<u8>> {
    use std::io::Read;
    let (file, _) = open_artwork(path, max_bytes)?;
    let mut bytes = Vec::new();
    file.take(max_bytes + 1).read_to_end(&mut bytes).ok()?;
    (bytes.len() as u64 <= max_bytes).then_some(bytes)
}

#[cfg(test)]
mod tests {
    #[test]
    fn only_a_game_is_started_without_the_window() {
        for game in [
            "steam://rungameid/3115160",
            "steam://run/620//-novid/",
            "STEAM://launch/620/dialog",
        ] {
            assert!(super::is_game(game), "{game}");
        }
        for page in [
            "steam://open/bigpicture",
            "steam://store/620",
            "steam:",
            "é",
        ] {
            assert!(!super::is_game(page), "{page}");
        }
    }
}
