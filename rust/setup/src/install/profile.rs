//! Installation targeting, profile trust repair, migration checks and console CA trust.
use super::{
    moved_aside,
    named_files::named_files,
    staging::{own_entries, secure_install},
};
use crate::{
    detect, host_service,
    log::line,
    payload,
    private_files::{PORT_FILE, Private},
    system,
};
use anyhow::{Context, Result, anyhow, bail};
use serde_json::json;
use std::{
    path::{Path, PathBuf},
    time::Duration,
};

/// What setup does with the folder it installs into.
#[derive(Debug, PartialEq)]
pub(super) enum Target {
    /// A new installation, or a damaged one with nothing to restore.
    Fresh,
    /// The installed service is updated in its folder, with a backup.
    InPlace,
    /// The installed service's folder, here, has a link in it (see
    /// `unrepairable`), so the installation moves to another folder.
    Move(PathBuf),
}
/// Whether an installed Rubylight service is updated in place, with a
/// backup and rollback. An installation whose folder or manifest is gone has
/// nothing to restore; the full installation repairs it instead. Another
/// folder is refused unless the installed one has to be left.
pub(super) fn target(found: &detect::Found, install: &Path) -> Result<Target> {
    let Some(current) = found.service_install.as_deref() else {
        return Ok(Target::Fresh);
    };
    let Ok(current_folder) = current.canonicalize() else {
        line(format!(
            "the service folder {} is missing; installing in full",
            current.display()
        ));
        return Ok(Target::Fresh);
    };
    if install.canonicalize().ok().as_ref() != Some(&current_folder) {
        if let Some(reason) = &found.relocate {
            line(format!(
                "leaving {} for {}: {reason}",
                current.display(),
                install.display()
            ));
            return Ok(Target::Move(current.to_owned()));
        }
        bail!(
            "Rubylight is installed in {}. Install the update into that folder so the previous version can be restored if needed. Nothing has been changed.",
            current.display()
        );
    }
    if let Err(error) = payload::manifest(&current_folder) {
        line(format!(
            "the installed package has no readable manifest ({error:#}); installing in full"
        ));
        return Ok(Target::Fresh);
    }
    Ok(Target::InPlace)
}
/// Whether setup would update an installed Rubylight where it is, which never
/// touches another host, rather than install in full.
pub(crate) fn updates_in_place(found: &detect::Found, install: &Path) -> bool {
    matches!(target(found, install), Ok(Target::InPlace))
}
/// Why the installed service's folder cannot be updated where it is: a link
/// on the way to it that isn't an administrator's, or one inside it. Setup
/// would change files somewhere else.
pub(crate) fn unrepairable(install: &Path) -> Option<anyhow::Error> {
    super::install_path(install)
        .and_then(|install| {
            own_entries(&install)
                .iter()
                .try_for_each(|entry| system::unlinked(entry))
        })
        .err()
}
/// The installed service's folder, which the SYSTEM service runs programs
/// from. Earlier installers locked down a folder the user had created (such
/// as D:\Rubylight) but left that user its owner, who can change its
/// permissions back at any time. Once the caller has identified the
/// installed service, that owner is replaced, as `prepare_profile` does for
/// the profile.
pub(crate) fn prepare_install(install: &Path) -> Result<()> {
    if let Some(reason) = unrepairable(install) {
        bail!(
            "Rubylight in {} was left as it is and keeps running. {reason:#}",
            install.display()
        );
    }
    lock_down(install)
}
fn denied(error: std::io::Error) -> bool {
    error.kind() == std::io::ErrorKind::PermissionDenied
}
/// Takes the installed service's folder back if not even administrators may open it: setup would
/// find nothing there, and install in full without a backup.
pub(crate) fn reopen(install: &Path) {
    if std::fs::read_dir(install).is_err_and(denied)
        && let Err(error) = prepare_install(install)
    {
        line(format!("{error:#}"));
    }
}
/// The installation folder, or a file of the installed version in it, that setup still may not
/// open after [`prepare_install`]. The installation can't be updated where it is then.
pub(crate) fn closed(install: &Path) -> Option<PathBuf> {
    if std::fs::read_dir(install).is_err_and(denied) {
        return Some(install.to_owned());
    }
    payload::manifest(install)
        .ok()?
        .iter()
        .filter_map(|entry| payload::safe_join(install, &entry.path).ok())
        .find(|file| std::fs::File::open(file).is_err_and(denied))
}
/// Program Files' folder for Rubylight, unless `install` is that one.
fn elsewhere(install: &Path) -> Result<Option<PathBuf>> {
    let new = super::install_path(&detect::default_folder())?;
    let install = super::install_path(install)?;
    let same = new.as_os_str().eq_ignore_ascii_case(install.as_os_str());
    Ok((!same).then_some(new))
}
/// Stops the update of an installation that stays [`closed`] before anything changes.
pub(crate) fn refuse_closed(install: &Path) -> Result<()> {
    let Some(file) = closed(install) else {
        return Ok(());
    };
    bail!(
        "Rubylight in {} keeps running, but Windows doesn't let setup open {}. {}",
        install.display(),
        file.display(),
        help_for_closed(install)?
    )
}
pub(super) fn help_for_closed(install: &Path) -> Result<&'static str> {
    Ok(if elsewhere(install)?.is_some() {
        "Run the Rubylight installer: it moves Rubylight to Program Files and keeps your settings and paired devices."
    } else {
        "Restart the PC and try again. If that doesn't help, uninstall Rubylight without the factory reset, which keeps your settings and paired devices, and install it again."
    })
}
/// Where Rubylight goes from `install` if that stays [`closed`]: to Program Files, as from behind
/// somebody else's link. `None` if it can stay, or is there already.
pub(super) fn way_out(install: &Path) -> Result<Option<PathBuf>> {
    let Some(file) = closed(install) else {
        return Ok(None);
    };
    let Some(new) = elsewhere(install)? else {
        return Ok(None);
    };
    line(format!(
        "leaving {} for {}: Windows lets nobody open {}",
        install.display(),
        new.display(),
        file.display()
    ));
    Ok(Some(new))
}
/// Gives `install`, or what is Rubylight's in it, back to administrators alone.
/// Who may change it stops nobody (#331): what fails is in the log. A link
/// inside does.
pub(crate) fn lock_down(install: &Path) -> Result<()> {
    let check = || {
        own_entries(install)
            .iter()
            .try_for_each(|entry| system::trusted_tree(entry, &[]))?;
        // Nobody else may change it, but administrators may not read it either.
        closed(install).map_or(Ok(()), |file| {
            bail!("setup may not open {}", file.display())
        })
    };
    let Err(error) = check() else {
        return Ok(());
    };
    line(format!(
        "repairing permissions on {}: {error:#}",
        install.display()
    ));
    system::unless_linked(install, secure_install(install).and_then(|()| check()))
}
/// Canonicalizes the deepest existing ancestor and appends the rest, so a
/// folder that does not exist yet compares with canonical ones even when it
/// was given through an 8.3 short name (`C:\Users\RUNNER~1\...`).
pub(super) fn canonical_prefix(path: &Path) -> PathBuf {
    let mut existing = path;
    let mut missing = Vec::new();
    loop {
        if let Ok(canonical) = existing.canonicalize() {
            return missing
                .iter()
                .rev()
                .fold(canonical, |path, name| path.join(name));
        }
        match (existing.parent(), existing.file_name()) {
            (Some(parent), Some(name)) => {
                missing.push(name.to_owned());
                existing = parent;
            }
            _ => return path.to_owned(),
        }
    }
}
/// Whether `install` is `root` or inside it.
pub(super) fn folder_inside(install: &Path, root: &Path) -> Result<bool> {
    // A drive root ends in its separator already (`c:\`), a folder does not.
    let root_path = root.to_string_lossy().to_lowercase();
    let root_path = root_path.trim_end_matches('\\');
    let install_path = system::win32_path(&canonical_prefix(install))?
        .to_string_lossy()
        .to_lowercase();
    let install_path = install_path.trim_end_matches('\\');
    Ok(install_path == root_path || install_path.starts_with(&format!("{root_path}\\")))
}
/// Side by side, no file of another host may be overwritten, whether setup knows
/// that host by its Apps entry or only by its service.
pub(super) fn outside_other_hosts(found: &detect::Found, install: &Path) -> Result<()> {
    let products = found
        .packages
        .iter()
        .chain(&found.legacy)
        .chain(&found.vibepollo_entries)
        .filter_map(|product| Some((product.location.as_deref()?, product.name.clone())));
    let services = found.other_service_folders.iter().map(|(service, folder)| {
        (
            folder.as_path(),
            format!("the host behind the {service} service"),
        )
    });
    for (root, host) in products.chain(services) {
        if let Ok(root) = root.canonicalize() {
            let root = system::win32_path(&root)?;
            if folder_inside(install, &root)? {
                bail!(
                    "Choose an installation folder outside {}: {host} stays installed there. Nothing has been changed.",
                    root.display()
                );
            }
        }
    }
    Ok(())
}
/// Side by side runs as `RubylightService`. Another program's service of that
/// name is not Rubylight's to stop or point elsewhere; `program` is what it runs.
pub(super) fn refuse_foreign_service(program: Option<&Path>) -> Result<()> {
    match program {
        Some(program) if !detect::our_service(program) => bail!(
            "A service named {} already exists and runs {}, which is not Rubylight. Setup does not stop or change it, and Rubylight needs that name to install side by side. Remove that service, then run setup again. Nothing has been changed.",
            host_service::SIDE_BY_SIDE,
            program.display()
        ),
        _ => Ok(()),
    }
}
pub(super) fn profile_empty(profile: &Path) -> Result<bool> {
    match std::fs::read_dir(profile) {
        Ok(mut entries) => Ok(entries.next().transpose()?.is_none()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(true),
        Err(error) => Err(error).context("checking the existing Rubylight profile"),
    }
}
pub(super) fn migration_source(
    found: &detect::Found,
    profile: &Path,
    install: &Path,
) -> Result<Option<PathBuf>> {
    let mut sources: Vec<(&str, PathBuf)> = Vec::new();
    for product in found
        .packages
        .iter()
        .chain(&found.legacy)
        .chain(&found.vibepollo_entries)
    {
        // An entry left behind after its folder was deleted has nothing to
        // import, and its removal deletes nothing.
        let Some(root) = product
            .location
            .as_ref()
            .and_then(|root| root.canonicalize().ok())
        else {
            line(format!(
                "{} has no installation folder; nothing to import",
                product.name
            ));
            continue;
        };
        let root = system::win32_path(&root)?;
        if folder_inside(install, &root)? {
            bail!(
                "Choose an installation folder outside {}; removing the previous host could delete Rubylight's files",
                root.display()
            );
        }
        // The confirmation summary already says these settings were not
        // found; such a host is replaced without an import, as before.
        if !detect::has_profile(&root) {
            line(format!(
                "{} in {} has no settings to import",
                product.name,
                root.display()
            ));
        } else if !sources.iter().any(|(_, known)| known == &root) {
            sources.push((&product.name, root));
        }
    }
    let Some((name, source)) = sources.first() else {
        return Ok(None);
    };
    if sources.len() > 1 {
        let hosts = sources
            .iter()
            .map(|(name, root)| format!("{name} ({})", root.display()))
            .collect::<Vec<_>>()
            .join(", ");
        bail!(
            "Setup can import the settings of only one previous host, and these each have their own: {hosts}. Uninstall the ones whose settings you do not need, then run setup again. Nothing has been changed."
        );
    }
    if !profile_empty(profile)? {
        bail!(
            "Rubylight already has settings in {}, and {name} has its own in {}. To keep Rubylight's, uninstall {name} first; to import {name}'s instead, move the Rubylight folder elsewhere. Then run setup again. Nothing has been changed.",
            profile.display(),
            source.display()
        );
    }
    Ok(Some(source.clone()))
}
/// The journal of an import in progress, beside the profile (`config`) in
/// the settings root: which host's settings are being imported into which
/// profile. Written before the import starts and cleared once Rubylight's
/// service is registered from the new installation, so a power loss or
/// crash in between is told apart from settings Rubylight itself owns.
pub(super) const IMPORT_MARKER: &str = "import-in-progress.json";
pub(super) fn import_marker_path(profile: &Path) -> PathBuf {
    profile.parent().unwrap_or(profile).join(IMPORT_MARKER)
}
/// Record that importing `source` into `profile` is about to start.
pub(super) fn begin_import(profile: &Path, source: &Path) -> Result<()> {
    use std::io::Write;
    let root = profile.parent().context("profile has no parent")?;
    std::fs::create_dir_all(root)?;
    let path = root.join(IMPORT_MARKER);
    let temp = path.with_extension("json.tmp");
    let value = json!({
        "source": source.display().to_string(),
        "profile": profile.display().to_string(),
    });
    let written = (|| -> std::io::Result<()> {
        let mut file = std::fs::File::create(&temp)?;
        file.write_all(&serde_json::to_vec(&value)?)?;
        file.sync_all()?;
        drop(file);
        std::fs::rename(&temp, &path)
    })();
    if written.is_err() {
        let _ = std::fs::remove_file(&temp);
    }
    written.with_context(|| format!("recording the settings import in {}", path.display()))?;
    Ok(())
}
/// Runs `import`, which puts a profile together beside its place and then moves
/// it there. The folder both are in is for administrators until what is
/// private in the profile has rights of its own.
pub(super) fn import_privately(profile: &Path, import: impl FnOnce() -> Result<()>) -> Result<()> {
    import_privately_with(
        profile,
        |path, users_read| {
            let path = real_place(path, path.is_file())?;
            system::restrict_except(&path, users_read, &[nucleus_user_root(&path)])
        },
        secure_profile,
        import,
    )
}
pub(super) fn import_privately_with(
    profile: &Path,
    mut restrict: impl FnMut(&Path, bool) -> Result<()>,
    secure: impl FnOnce(&Path) -> Result<()>,
    import: impl FnOnce() -> Result<()>,
) -> Result<()> {
    let root = profile.parent().context("profile has no parent")?;
    if let Err(error) = restrict(root, false) {
        line(format!(
            "warning: the settings are imported with the folder's earlier permissions: {error:#}"
        ));
    }
    let imported = import();
    let opened = if imported.is_ok() {
        // Before the folder is opened again.
        let private = private_in(profile);
        for path in private.folders.iter().chain(&private.files) {
            if path.exists()
                && let Err(error) = restrict(path, false)
            {
                line(format!("warning: importing the settings: {error:#}"));
            }
        }
        secure(profile)
    } else {
        restrict(root, true)
    };
    // Setup secures the profile again later.
    if let Err(error) = opened {
        line(format!(
            "warning: the permissions of the imported settings are not complete yet: {error:#}"
        ));
    }
    imported
}
/// Forget an import once it has committed or been undone.
pub(super) fn clear_import_marker(profile: &Path) {
    match std::fs::remove_file(import_marker_path(profile)) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => line(format!(
            "warning: the import record in {} could not be removed: {error}",
            import_marker_path(profile).display()
        )),
    }
}
/// The import journal for `profile`, if one was left behind.
pub(super) fn interrupted_import(profile: &Path) -> Option<serde_json::Value> {
    let bytes = std::fs::read(import_marker_path(profile)).ok()?;
    serde_json::from_slice::<serde_json::Value>(&bytes)
        .ok()
        .filter(serde_json::Value::is_object)
}
/// Recover from a setup that died (power loss, a crash) while importing a
/// previous host's settings: the partial profile it left would otherwise
/// make every later setup refuse ("Rubylight already has settings"), with
/// the only way out a manual folder move. When the journal is there, no
/// Rubylight service or Apps entry exists yet (the import never committed)
/// and the previous host is still installed with its settings, the partial
/// profile is wiped so this run imports again from that host. Conservative:
/// a Rubylight service or entry means the profile may be Rubylight's own,
/// and it is never touched.
pub(super) fn recover_interrupted_import(found: &detect::Found, profile: &Path) -> Result<()> {
    let Some(marker) = interrupted_import(profile) else {
        return Ok(());
    };
    if found.service_install.is_some() || found.butterpollo.is_some() {
        line(format!(
            "an import into {} was interrupted, but a Rubylight service or Apps entry exists, so its settings are left untouched",
            profile.display()
        ));
        // The settings stay, but the stale journal goes: it described an import
        // that will never be resumed into a profile that is already Rubylight's
        // own, and leaving it would re-report (and re-enter this branch) on
        // every later setup.
        clear_import_marker(profile);
        return Ok(());
    }
    let (Some(source), Some(marked_profile)) =
        (marker["source"].as_str(), marker["profile"].as_str())
    else {
        clear_import_marker(profile);
        return Ok(());
    };
    if canonical_prefix(Path::new(marked_profile)) != canonical_prefix(profile) {
        line(format!(
            "the interrupted-import record is for {}, not {}, so it is cleared",
            marked_profile,
            profile.display()
        ));
        clear_import_marker(profile);
        return Ok(());
    }
    let source_path = Path::new(source);
    let source_folder = source_path.parent().unwrap_or(source_path);
    let previous_present = source_path.join("sunshine.conf").is_file()
        && found
            .packages
            .iter()
            .chain(&found.vibepollo_entries)
            .chain(&found.legacy)
            .filter_map(|product| product.location.as_deref())
            .any(|location| {
                canonical_prefix(location) == canonical_prefix(source_path)
                    || canonical_prefix(location) == canonical_prefix(source_folder)
            });
    if !previous_present {
        line(format!(
            "an import from {source} was interrupted, but that host is no longer installed with its settings; the profile in {} is left as it is",
            profile.display()
        ));
        clear_import_marker(profile);
        return Ok(());
    }
    line(format!(
        "an earlier setup was interrupted while importing settings from {source}; removing the partial settings in {} and importing again",
        profile.display()
    ));
    match std::fs::remove_dir_all(profile) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => {
            return Err(error).with_context(|| {
                format!(
                    "removing the partial settings in {} an interrupted import left",
                    profile.display()
                )
            });
        }
    }
    clear_import_marker(profile);
    Ok(())
}
/// Runs the import and the steps before the previous host is removed. When
/// one fails, the profile this run imported into is removed again:
/// `migration_source` found it empty, and a retry refuses to import over
/// settings it would take for Rubylight's own.
#[cfg(test)]
pub(super) fn undo_import_on_error(
    profile: &Path,
    importing: bool,
    steps: impl FnOnce() -> Result<()>,
) -> Result<()> {
    let mut earlier = None;
    undo_profile_on_error(profile, importing, &mut earlier, |_, _| steps())
}
/// Runs profile setup/import and package copy before the previous host is
/// removed. On error, removes any profile created or imported in this run and
/// restores an earlier profile moved aside for side-by-side (`earlier`) back
/// to `profile`.
pub(super) fn undo_profile_on_error(
    profile: &Path,
    mut created_profile: bool,
    earlier: &mut Option<PathBuf>,
    steps: impl FnOnce(&mut bool, &mut Option<PathBuf>) -> Result<()>,
) -> Result<()> {
    let Err(error) = steps(&mut created_profile, earlier) else {
        return Ok(());
    };
    if !created_profile && earlier.is_none() {
        return Err(error);
    }
    match std::fs::remove_dir_all(profile) {
        Ok(()) => {}
        Err(undo) if undo.kind() == std::io::ErrorKind::NotFound => {}
        Err(undo) => {
            return Err(anyhow!(
                "{error:#}\n\nThe settings setup imported into {} could not be removed again ({undo}). Delete that folder, then run setup again.",
                profile.display()
            ));
        }
    }
    if let Some(aside) = earlier.as_ref() {
        match std::fs::rename(aside, profile) {
            Ok(()) => *earlier = None,
            Err(undo) => {
                return Err(anyhow!(
                    "{error:#}\n\nThe earlier settings moved to {} could not be restored to {} ({undo}).",
                    aside.display(),
                    profile.display()
                ));
            }
        }
    }
    Err(error)
}
/// Stop `services`, restarting those that were running if any stop fails.
pub(super) fn stop_running<F: FnMut(&str) -> Result<()>>(
    services: &[&'static str],
    running: impl Fn(&str) -> bool,
    mut stop: impl FnMut(&str) -> Result<()>,
    start: F,
) -> Result<Restart<F>> {
    let mut restart = Restart {
        services: Vec::new(),
        start,
    };
    for &service in services {
        if running(service) {
            restart.services.push(service);
        }
        stop(service)?;
    }
    Ok(restart)
}
/// Starts `services` when dropped, so that setup returning early with an
/// error never leaves the streaming host stopped; cleared on success.
pub(super) struct Restart<F: FnMut(&str) -> Result<()>> {
    pub(super) services: Vec<&'static str>,
    pub(super) start: F,
}
impl<F: FnMut(&str) -> Result<()>> Drop for Restart<F> {
    fn drop(&mut self) {
        for service in &self.services {
            if let Err(error) = (self.start)(service) {
                line(format!(
                    "the {service} service could not be restarted: {error:#}"
                ));
            }
        }
    }
}
/// What butterpollo.exe printed when it failed: anyhow's "Error: ..." and
/// its "Caused by:" chain, which follow any warnings.
/// Vibepollo's journal of NVIDIA profile changes, and the program that can
/// undo them, both still present.
pub(super) fn nvprefs_undo_pending(program_data: &Path, previous: &Path) -> bool {
    program_data.join("Sunshine\\nvprefs_undo.json").is_file()
        && previous.join("sunshine.exe").is_file()
}
pub(super) fn import_error(output: &str) -> Option<String> {
    let lines: Vec<&str> = output.lines().collect();
    let start = lines.iter().rposition(|line| line.starts_with("Error: "))?;
    let error = lines[start..].join("\n");
    Some(error["Error: ".len()..].trim().to_owned())
}
/// SYSTEM and Administrators control the service profile, users may read
/// it (the launcher takes the port from it); its settings, keys, backups,
/// state and crash dumps ([`Private`]) are not readable by users, nor are
/// older profiles moved aside. The users' Nucleus copies keep the
/// permissions the host gave them, which let each user write in their own.
pub(super) fn secure_profile(profile: &Path) -> Result<()> {
    let root = profile.parent().context("profile has no parent")?;
    let private = private_in(profile);
    let [root_kept, profile_kept] = opaque_in(profile, root, &private);
    let kept = |folder: &Path| -> &[PathBuf] {
        if folder == root {
            &root_kept
        } else if folder == profile {
            &profile_kept
        } else {
            &[]
        }
    };
    let is_file = |path: &Path| private.files.iter().any(|file| file == path);
    // Where an administrator moved a folder by a link, that is the one.
    let real = |folder: &Path| -> Result<(PathBuf, Vec<PathBuf>)> {
        let real = real_place(folder, is_file(folder))?;
        let kept = kept(folder)
            .iter()
            .filter_map(|kept| kept.strip_prefix(folder).ok());
        let kept = kept.map(|kept| real.join(kept)).collect();
        Ok((real, kept))
    };
    secure_profile_with(
        profile,
        &private,
        |folder, users_read| {
            let (path, kept) = real(folder)?;
            if std::fs::symlink_metadata(&path).is_ok() {
                system::restrict_except(&path, users_read, &kept)
            } else if is_file(folder) {
                // One being written, in the state's place by now.
                Ok(())
            } else {
                system::create_restricted(&path, users_read)
            }
        },
        |folder| {
            let (path, kept) = real(folder)?;
            // By name, not only those found above: the host may run and save meanwhile.
            system::inherit_contents_except(&path, &kept, |entry| {
                let below = entry.strip_prefix(&path);
                below.is_ok_and(|below| private.keeps(&folder.join(below)))
            })
        },
    )?;
    for file in appeared(profile, &private) {
        // Gone again: one being written, in the state's place by now.
        if let Err(error) = real_place(&file, true).and_then(|file| system::restrict(&file, false))
            && file.exists()
        {
            line(format!("warning: securing the profile: {error:#}"));
        }
    }
    Ok(())
}
/// `path` once an administrator's links on the way are followed. A file is not
/// followed itself: what it leads to isn't Rubylight's.
fn real_place(path: &Path, is_file: bool) -> Result<PathBuf> {
    match (path.parent(), path.file_name()) {
        (Some(folder), Some(name)) if is_file => Ok(system::followed(folder)?.join(name)),
        _ => system::followed(path),
    }
}
/// What of `profile` is private, also under the names its settings give.
pub(super) fn private_in(profile: &Path) -> Private {
    Private::of(profile, named_files(profile))
}
/// What in the profile's folder `root`, and what in `profile`, doesn't inherit
/// their permissions.
pub(super) fn opaque_in(profile: &Path, root: &Path, private: &Private) -> [Vec<PathBuf>; 2] {
    let mut in_root = vec![nucleus_user_root(root), profile.to_path_buf()];
    in_root.extend(private.previous.iter().cloned());
    let mut in_profile = private.folders.clone();
    // Also one that isn't there yet, so that its folder is never reset as a whole.
    for file in private.files.iter().chain(&private.named) {
        if file.starts_with(profile) {
            in_profile.push(file.clone());
        } else {
            in_root.push(file.clone());
        }
    }
    [in_root, in_profile]
}
/// The private files of `profile` that are not among those of `before`.
pub(super) fn appeared(profile: &Path, before: &Private) -> Vec<PathBuf> {
    let mut files = private_in(profile).files;
    files.retain(|file| !before.files.contains(file));
    files
}
/// Gives the settings the rights of their folder, before an earlier version is
/// put back: its launcher takes the port from them, and it would not keep
/// [`PORT_FILE`] up to date. A version that keeps them to administrators does both again as its
/// host starts.
pub(crate) fn share_settings(profile: &Path) {
    let port = profile.join(PORT_FILE);
    if let Err(error) = std::fs::remove_file(&port)
        && error.kind() != std::io::ErrorKind::NotFound
    {
        line(format!(
            "note: {} could not be removed: {error}",
            port.display()
        ));
    }
    let settings = profile.join("sunshine.conf");
    if !settings.is_file() {
        return;
    }
    let settings = settings.display().to_string();
    let reset = system::run(
        &system::system32("icacls.exe"),
        &[&settings, "/reset", "/L", "/Q"],
        Duration::from_secs(30),
    );
    if !matches!(reset, Ok((0, _))) {
        line(format!(
            "note: Start Rubylight may not find the port until settings are saved in the console: the permissions of {settings} could not be reset"
        ));
    }
}
/// Goes on past what can't be restricted, so that the rest is, but not past somebody
/// else's link at or in the profile or its folder. Of what is in the profile, only its
/// keys and backups count for the result; the log has the rest.
pub(super) fn secure_profile_with(
    profile: &Path,
    private: &Private,
    mut restrict: impl FnMut(&Path, bool) -> Result<()>,
    mut inherit: impl FnMut(&Path) -> Result<()>,
) -> Result<()> {
    let root = profile.parent().context("profile has no parent")?;
    std::fs::create_dir_all(root)?;
    // Lock what is private directly, without ever resetting its ACL to
    // inherit users' read access from `profile` or `root`.
    let folders = || private.folders.iter().chain(&private.previous);
    let counted = ["credentials", "networks", "backups"].map(|folder| profile.join(folder));
    let mut first = None;
    let mut failed = |path: &Path, error: anyhow::Error| {
        line(format!("warning: securing the profile: {error:#}"));
        let counts = path == root || path == profile || counted.iter().any(|it| it == path);
        if counts {
            system::go_on(&mut first, Err(error))
        } else {
            Ok(())
        }
    };
    let mut kept = Vec::new();
    for path in [root, profile] {
        if let Err(error) = restrict(path, true) {
            failed(path, error)?;
            kept.push(path);
        }
    }
    for path in folders().chain(&private.files) {
        if let Err(error) = restrict(path, false) {
            failed(path, error)?;
            kept.push(path);
        }
    }
    for folder in folders().map(PathBuf::as_path).chain([profile, root]) {
        // What is in a folder that kept its rights doesn't take those.
        if !kept.contains(&folder)
            && let Err(error) = inherit(folder)
        {
            failed(folder, error)?;
        }
    }
    first.map_or(Ok(()), Err)
}
/// The name of the root the host makes for the console's certificate
/// (`butterpollo_crypto::crypto::CONSOLE_ROOT_NAME`). certutil's `-delstore`
/// by this name also removes the roots whose name adds a host's own unit.
pub(super) const CONSOLE_ROOT_NAME: &str = "Rubylight local console";
/// Browsers open the console without a warning once its root is trusted
/// (see `ConsoleCertificate`). Roots of an earlier console certificate go.
/// [`trust_console`] where setup has no notes to show, as in an update.
pub(crate) fn trust_console_or_warn(profile: &Path) {
    if let Err(error) = trust_console(profile) {
        line(format!(
            "warning: browsers will warn about the console's certificate: its root could not be trusted: {error:#}"
        ));
    }
}
pub(crate) fn trust_console(profile: &Path) -> Result<()> {
    let root = profile.join("credentials").join("console-root.pem");
    if !root.is_file() {
        bail!("the host did not make {}", root.display());
    }
    untrust_console();
    let root = root.display().to_string();
    let (code, output) = system::run(
        &system::system32("certutil.exe"),
        &["-f", "-addstore", "Root", &root],
        Duration::from_secs(30),
    )?;
    if code != 0 {
        bail!("certutil exited with {code}: {}", output.trim());
    }
    Ok(())
}
pub(crate) fn untrust_console() {
    let _ = system::run(
        &system::system32("certutil.exe"),
        &["-delstore", "Root", CONSOLE_ROOT_NAME],
        Duration::from_secs(30),
    );
}
/// The host's folder of users' own Nucleus copies
/// (`butterpollo_session::nucleus::install::user_root`).
pub(super) fn nucleus_user_root(root: &Path) -> PathBuf {
    root.join("nucleus-user")
}
/// Makes the profile's folder safe for the SYSTEM service, returning where a
/// folder it could not trust was moved. `installed`: a Rubylight service is
/// registered, which identifies the folder as Rubylight's.
pub(crate) fn prepare_profile(profile: &Path, installed: bool) -> Result<Option<PathBuf>> {
    let given = profile.parent().context("profile has no parent")?;
    let root = &match system::followed(given) {
        // Somebody else's link in the folder's own place moves aside below.
        Err(_) if !installed && given.parent().is_some_and(|p| system::followed(p).is_ok()) => {
            given.to_path_buf()
        }
        followed => followed?,
    };
    let profile = &root.join(profile.file_name().context("profile has no name")?);
    // One look decides: users may create folders in ProgramData, so a
    // missing root is made here, locked down from the start, and fails if
    // someone made it meanwhile.
    let present = match std::fs::symlink_metadata(root) {
        Ok(_) => true,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => false,
        Err(error) => return Err(error.into()),
    };
    if !present {
        return system::create_restricted(root, true).map(|()| None);
    }
    if installed {
        return repair_profile(profile).map(|()| None);
    }
    // No service vouches for this folder (left by another tool, an old
    // uninstall or anyone who could create it): it is kept only when no one
    // else owns or may change anything in it, so nothing can be added after
    // the check either. Otherwise its settings and pairings are not adopted:
    // it moves aside unchanged (#61). The host checks the Nucleus copies it
    // lets users write itself.
    let error = match trusted_settings(profile) {
        Ok(()) => return Ok(None),
        Err(error) if error.downcast_ref::<system::Untrusted>().is_some() => error,
        Err(error) => return Err(error),
    };
    // An empty one, such as a folder just made on another drive for a link to
    // it, has nothing to keep: a new one takes its place.
    if matches!(error.downcast_ref(), Some(system::Untrusted::Account(_)))
        && std::fs::remove_dir(root).is_ok()
    {
        return system::create_restricted(root, true).map(|()| None);
    }
    let seconds = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let name = root.file_name().context("profile root has no name")?;
    // Another move in the same second took the first name.
    let aside = (0..100)
        .map(|n| {
            let suffix = if n == 0 {
                String::new()
            } else {
                format!("-{n}")
            };
            root.with_file_name(format!("{}.untrusted-{seconds}{suffix}", name.display()))
        })
        .find(|aside| std::fs::symlink_metadata(aside).is_err())
        .context("no free name to move the profile to")?;
    line(format!(
        "moving {} to {}: {error:#}",
        root.display(),
        aside.display()
    ));
    crate::log::forget_copy();
    std::fs::rename(root, &aside)
        .with_context(|| {
            format!(
                "Setup could not move the earlier Rubylight settings folder {} to {}; another program may have a file in it open",
                root.display(),
                aside.display()
            )
        })?;
    match system::create_restricted(root, true) {
        Ok(()) => Ok(Some(aside)),
        Err(error) => Err(moved_aside(error, &aside)),
    }
}
/// Whether everything in the settings folder is the service's, but for the
/// users' Nucleus copies, which the host lets users write and checks itself.
/// An administrator may have moved one of its folders elsewhere by a link.
fn trusted_settings(profile: &Path) -> Result<()> {
    let root = profile.parent().context("profile has no parent")?;
    system::trusted_tree(root, &[nucleus_user_root(root)])?;
    for folder in moved_folders(profile)? {
        system::trusted_tree(&folder, &[])?;
    }
    Ok(())
}
/// Where the profile and its private folders are, if a link leads there.
fn moved_folders(profile: &Path) -> Result<Vec<PathBuf>> {
    moved_folders_with(profile, system::followed)
}
pub(super) fn moved_folders_with(
    profile: &Path,
    follow: impl Fn(&Path) -> Result<PathBuf>,
) -> Result<Vec<PathBuf>> {
    let mut moved = Vec::new();
    for folder in [
        profile,
        &profile.join("credentials"),
        &profile.join("networks"),
        &profile.join("backups"),
    ] {
        let real = follow(folder)?;
        if real != folder && real.is_dir() {
            moved.push(real);
        }
    }
    Ok(moved)
}
/// Makes the installed service's profile, which `prepare_profile` found a
/// moment ago, all the service's. Earlier installers restricted its ACL but
/// left its user owner, and a repair that fails partway leaves the rest, so
/// every run repairs until nothing in it but the users' Nucleus copies is
/// anyone else's. What Windows does not let setup repair stops nobody (#331),
/// only a link does. Gone now, it is an error, not a folder to make with
/// ProgramData's permissions.
pub(super) fn repair_profile(profile: &Path) -> Result<()> {
    let root = profile.parent().context("profile has no parent")?;
    let Err(error) = trusted_settings(profile) else {
        return Ok(());
    };
    if std::fs::symlink_metadata(root).is_err() {
        return Err(error.context(format!("checking {}", root.display())));
    }
    line(format!("repairing {}: {error:#}", root.display()));
    // The repair leaves the Nucleus copies' folder as it is: it doesn't adopt
    // what may be a user's, and the host checks it itself.
    system::unless_linked(root, secure_profile(profile))?;
    // The installed version still takes the port from the settings, and stays
    // if this setup goes no further.
    if !profile.join(PORT_FILE).is_file() {
        share_settings(profile);
    }
    system::unless_linked(root, trusted_settings(profile))
}
