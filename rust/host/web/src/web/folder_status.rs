//! Read-only checks of saved roots for the console's shared folder editor.
use butterpollo_stream::state::Shared;
use butterpollo_win_io::{
    shared_folder::SharedFolder,
    user_folder::{UserContext, UserFolderError},
};
use serde_json::{Value, json};
use std::{io::ErrorKind, path::Path, time::Duration};
use tokio::{sync::Semaphore, task::JoinSet};

/// A sleeping drive may outlive the request. Keep its permit on the blocking
/// thread until the OS returns, even if the request times out or is cancelled.
static PROBES: Semaphore = Semaphore::const_new(4);

fn status(result: Result<(), UserFolderError>) -> &'static str {
    match result {
        Ok(()) => "ok",
        Err(UserFolderError::Io(e)) if e.kind() == ErrorKind::NotFound => "missing",
        Err(UserFolderError::Io(e)) if e.kind() == ErrorKind::NotADirectory => "file",
        Err(UserFolderError::Io(e)) if e.kind() == ErrorKind::PermissionDenied => "unreadable",
        Err(UserFolderError::OutsideFolder) => "unreadable",
        Err(_) => "unavailable",
    }
}

fn probe(path: &Path, user: &UserContext) -> Result<(), UserFolderError> {
    // Match native folder access. An administrator may choose a linked
    // root on Linux. Only names *below* that root must stay confined.
    #[cfg(target_os = "linux")]
    let result = {
        user.verify()?;
        SharedFolder::open(path)
    };
    #[cfg(not(target_os = "linux"))]
    let result = SharedFolder::open_in_context(path, user);
    user.verify()?;
    result.map(drop)
}

/// The editor's id/path pairs only filter the saved configuration. Never
/// open a submitted path or return any path, file name or OS diagnostic.
pub(super) async fn check(h: &Shared, requested: &Value) -> Value {
    check_with(h, requested, UserContext::verify).await
}

async fn check_with(
    h: &Shared,
    requested: &Value,
    verify: impl FnOnce(&UserContext) -> Result<(), UserFolderError>,
) -> Value {
    let saved = h.config.read().unwrap().shared_folders();
    let mut states = serde_json::Map::new();
    let user = UserContext::current().ok();
    let mut jobs = JoinSet::new();
    for folder in saved {
        if requested.get(&folder.id).and_then(Value::as_str) != folder.path.to_str() {
            continue;
        }
        states.insert(folder.id.clone(), json!("unavailable"));
        let Some(user) = user.clone() else { continue };
        jobs.spawn(async move {
            let permit = PROBES.acquire().await.expect("folder probes never close");
            tokio::task::spawn_blocking(move || {
                let _permit = permit;
                (folder.id, probe(&folder.path, &user))
            })
            .await
        });
    }
    let deadline = tokio::time::Instant::now() + Duration::from_secs(4);
    let mut switched = false;
    while let Ok(Some(result)) = tokio::time::timeout_at(deadline, jobs.join_next()).await {
        if let Ok(Ok((id, outcome))) = result {
            if matches!(
                outcome,
                Err(UserFolderError::IdentityChanged | UserFolderError::NoConsoleUser)
            ) {
                switched = true;
                break;
            }
            states.insert(id, json!(status(outcome)));
        }
    }
    // A completed probe might predate a switch while another drive
    // was asleep. Never publish partial results for the previous user.
    if switched || user.as_ref().is_some_and(|user| verify(user).is_err()) {
        for state in states.values_mut() {
            *state = json!("unavailable");
        }
    }
    json!({"status":true,"folders":states})
}

#[cfg(test)]
mod tests {
    use super::*;
    use butterpollo_config::config::Config;
    use butterpollo_stream::state::test_support::Fixture;
    use std::fs;

    #[tokio::test]
    async fn saved_roots_only_survive_unplug_replacement_and_recovery() {
        let f = Fixture::new();
        let path = f.host.directory.join("我的游戏");
        let other = f.host.directory.join("draft");
        let folders = json!([{"id":"games","name":"Games","path":path}]);
        *f.host.config.write().unwrap() =
            Config::parse(&format!("shared_folders = {folders}")).unwrap();
        let before = f.host.config.read().unwrap().shared_folders();
        let draft = json!({"games":other,"unshared":path});
        assert_eq!(
            check(&f.host, &draft).await,
            json!({"status":true,"folders":{}})
        );
        let requested = json!({"games":path});
        for state in ["missing", "ok", "missing", "file", "ok"] {
            match state {
                "ok" => {
                    if path.is_file() {
                        fs::remove_file(&path).unwrap();
                    }
                    fs::create_dir(&path).unwrap();
                }
                "missing" if path.is_dir() => fs::rename(&path, &other).unwrap(),
                "file" => fs::write(&path, b"private").unwrap(),
                _ => {}
            }
            assert_eq!(
                check(&f.host, &requested).await,
                json!({"status":true,"folders":{"games":state}})
            );
        }
        assert_eq!(f.host.config.read().unwrap().shared_folders(), before);
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn a_saved_link_is_as_available_as_its_native_folder_root() {
        let f = Fixture::new();
        let link = f.host.directory.join("link");
        let target = f.host.directory.join("target");
        fs::create_dir(&target).unwrap();
        std::os::unix::fs::symlink(&target, &link).unwrap();
        let folders = json!([{"id":"linked","name":"Linked","path":link}]);
        *f.host.config.write().unwrap() =
            Config::parse(&format!("shared_folders = {folders}")).unwrap();
        let request = json!({"linked":link});
        assert!(SharedFolder::open(&link).is_ok());
        assert_eq!(check(&f.host, &request).await["folders"]["linked"], "ok");
        fs::remove_dir(&target).unwrap();
        assert_eq!(
            check(&f.host, &request).await["folders"]["linked"],
            "missing"
        );
    }

    #[tokio::test]
    async fn a_user_switch_before_reply_discards_all_completed_results() {
        let f = Fixture::new();
        let first = f.host.directory.join("available");
        let second = f.host.directory.join("not-present");
        fs::create_dir(&first).unwrap();
        let folders = json!([
            {"id":"one","name":"First","path":first},
            {"id":"two","name":"Second","path":second}
        ]);
        *f.host.config.write().unwrap() =
            Config::parse(&format!("shared_folders = {folders}")).unwrap();
        let request = json!({"one":first,"two":second});
        assert_eq!(
            check(&f.host, &request).await["folders"],
            json!({"one":"ok","two":"missing"})
        );
        let reply = check_with(&f.host, &request, |_| Err(UserFolderError::IdentityChanged)).await;
        assert_eq!(
            reply["folders"],
            json!({"one":"unavailable","two":"unavailable"})
        );
    }

    #[test]
    fn denied_or_changed_user_never_exposes_a_path() {
        let denied = std::io::Error::new(ErrorKind::PermissionDenied, "private path");
        assert_eq!(status(Err(denied.into())), "unreadable");
        assert_eq!(status(Err(UserFolderError::IdentityChanged)), "unavailable");
        assert_eq!(status(Err(UserFolderError::NoConsoleUser)), "unavailable");
    }
}
