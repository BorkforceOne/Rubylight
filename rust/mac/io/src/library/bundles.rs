//! Local games, launcher wrappers and GOG records inside Mac applications.
use super::*;

pub(super) fn wrapper_folder(path: &Path) -> bool {
    path.file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| {
            matches!(
                name.to_ascii_lowercase().as_str(),
                "crossover" | "game porting toolkit" | "gptk"
            )
        })
}

/// An application right in a folder of games, which is how most come on macOS.
pub(super) fn application(folder: &Path) -> Option<Game> {
    let mut game = Game::new(
        Source::Local,
        library::folder_key(&folder.to_string_lossy()),
        folder.file_stem()?.to_string_lossy().trim().to_owned(),
        folder,
        Some(Launch::Program {
            program: folder.to_str()?.to_owned(),
            arguments: String::new(),
        }),
    );
    if game.launch.as_ref().is_some_and(shared) {
        return None;
    }
    game.working_dir = folder.parent()?.into();
    game.cover = rom_sidecar_cover(folder, folder.parent()?)
        .filter(|file| file.symlink_metadata().is_ok_and(|m| m.is_file()));
    if game.cover.is_none() {
        game.cover = ["cover.png", "cover.jpg", "cover.jpeg"]
            .map(|name| folder.join("Contents/Resources").join(name))
            .into_iter()
            .find(|file| file.symlink_metadata().is_ok_and(|m| m.is_file()));
    }
    Some(game)
}

/// GOG's own installer can leave its record inside the application. Only use
/// the record for identity and title. Never run play tasks supplied by a file.
pub(super) fn gog_applications(root: &Path, games: &mut Vec<Game>, errors: &mut Vec<String>) {
    for app in catalogue(root, errors) {
        if !app.symlink_metadata().is_ok_and(|m| m.is_dir())
            || crate::process::bundle_program(&app).is_none()
        {
            continue;
        }
        let resources = app.join("Contents/Resources");
        for folder in [resources.join("game"), resources] {
            if !folder.symlink_metadata().is_ok_and(|m| m.is_dir()) {
                continue;
            }
            for path in files(&folder, 1024, errors) {
                let Some(id) = path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .and_then(|n| n.strip_prefix("goggame-"))
                    .and_then(|n| n.strip_suffix(".info"))
                    .filter(|id| !id.is_empty() && id.bytes().all(|c| c.is_ascii_digit()))
                else {
                    continue;
                };
                if !path.symlink_metadata().is_ok_and(|m| m.is_file()) {
                    continue;
                }
                let result = (|| -> Result<Option<Game>> {
                    let record = json(&path)?.context("Missing GOG record")?;
                    if record["gameId"] != id
                        || record["rootGameId"]
                            .as_str()
                            .is_some_and(|root| !root.is_empty() && root != id)
                    {
                        return Ok(None);
                    }
                    let Some(mut game) = application(&app) else {
                        return Ok(None);
                    };
                    game.source = Source::Gog;
                    game.id = id.to_owned();
                    if let Some(title) = record["name"].as_str().filter(|s| !s.trim().is_empty()) {
                        game.name = title.to_owned();
                    }
                    Ok(Some(game))
                })();
                add(result, games, errors);
            }
        }
    }
}
