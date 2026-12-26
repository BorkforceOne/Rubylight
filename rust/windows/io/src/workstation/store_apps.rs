//! Apps from the Microsoft Store for Work: the list the console offers for approval, and the
//! program an approved entry means in the version that is installed now.
//!
//! Both ask Windows for the packages registered for the PC's signed-in user, so a folder that
//! only looks like a package is never one. Nothing here starts or installs anything.

use crate::library::store::{Installed, packages, text};
use anyhow::{Context, Result};
use butterpollo_session::workstation::store_app::{
    self, Refusal, StoreApplication, StoreProgram, Unsupported,
};
use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
    time::Duration,
};
use windows::{Win32::UI::Shell::SHLoadIndirectString, core::HSTRING};

/// One app of the Start menu that came as a package.
pub struct StoreApp {
    pub name: String,
    /// What an approved entry for it holds. `None` for an app that can't open in Work.
    pub path: Option<String>,
    /// A small PNG.
    pub icon: Option<Vec<u8>>,
    pub unsupported: Option<Unsupported>,
}

/// An icon file larger than this is left out of the list.
const MAX_ICON_BYTES: u64 = 64 * 1024;
const PNG: &[u8] = b"\x89PNG\r\n\x1a\n";

/// The packaged apps of the PC's user, by name. Those that can't open in Work are in it with
/// their reason, so nobody looks for them in vain.
pub fn list() -> Result<Vec<StoreApp>> {
    let mut apps = vec![];
    for package in packages(None)? {
        match applications(&package) {
            Ok(found) => apps.extend(listed(&package, &found)),
            // One broken package does not take the list with it.
            Err(error) => {
                tracing::debug!(package = %package.family, "the package is not listed for Work: {error:#}");
            }
        }
    }
    apps.sort_by_cached_key(|app| (app.name.to_lowercase(), app.path.clone()));
    Ok(apps)
}

/// Where an approved program lies now. Only [`installed_program`] makes one, so nothing is taken
/// for a Store app before Windows has named its package.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    path: PathBuf,
    package: Option<StoreProgram>,
}

impl Found {
    pub fn path(&self) -> &Path {
        &self.path
    }

    pub(super) fn is_store_app(&self) -> bool {
        self.package.is_some()
    }

    /// The package and its version, for an app from the Store.
    pub(super) fn into_package(self) -> Option<StoreProgram> {
        self.package
    }
}

/// The program an approved path means now. A Store app is looked up in the version Windows has
/// installed; every other path stays as it is. Without a reason Windows didn't answer, so nobody
/// knows what is installed.
pub fn installed_program(path: &Path) -> std::result::Result<Found, Option<Refusal>> {
    let Some(approved) = path.to_str().and_then(StoreProgram::parse) else {
        return Ok(Found {
            path: path.into(),
            package: None,
        });
    };
    let found = twice(|| packages(Some(&approved.family))).map_err(|error| {
        tracing::warn!("Work can't look up its apps from the Microsoft Store: {error:#}");
        None
    })?;
    let mut refusal = Refusal::Missing;
    for package in found {
        match program_of(&package, &approved) {
            Ok(program) => return Ok(program),
            Err(reason) => refusal = reason,
        }
    }
    Err(Some(refusal))
}

/// Windows' list of packages can fail once while it installs or updates.
fn twice<T>(mut look: impl FnMut() -> anyhow::Result<T>) -> anyhow::Result<T> {
    look().or_else(|_| {
        std::thread::sleep(Duration::from_millis(200));
        look()
    })
}

fn program_of(package: &Installed, approved: &StoreProgram) -> std::result::Result<Found, Refusal> {
    if let Some(reason) = refused(package) {
        return Err(Refusal::Unsupported(reason));
    }
    let applications = applications(package).map_err(|error| {
        tracing::warn!(package = %package.family, "an approved app can't be read: {error:#}");
        Refusal::Missing
    })?;
    let program = store_app::program_in(&applications, approved)?;
    // On another drive the folder in `Program Files` can be a link. Work only follows real
    // folders, and the real one still has to be this package's.
    let real = real_path(&package.root.join(program)).ok_or(Refusal::Missing)?;
    let found = real
        .to_str()
        .and_then(StoreProgram::parse)
        .filter(|found| {
            found.same_app(approved) && found.full_name.eq_ignore_ascii_case(&package.full_name)
        })
        .ok_or(Refusal::Missing)?;
    Ok(Found {
        path: real,
        package: Some(found),
    })
}

/// Why nothing in this package opens in Work, whatever its programs are.
fn refused(package: &Installed) -> Option<Unsupported> {
    if package.signed {
        store_app::refused_family(&package.family)
    } else {
        Some(Unsupported::Unsigned)
    }
}

fn real_path(path: &Path) -> Option<PathBuf> {
    let real = std::fs::canonicalize(path).ok()?;
    let real = real.to_str()?;
    Some(real.strip_prefix(r"\\?\").unwrap_or(real).into())
}

fn applications(package: &Installed) -> Result<Vec<StoreApplication>> {
    let manifest = package.root.join("AppxManifest.xml");
    store_app::applications(&text(&manifest)?).with_context(|| manifest.display().to_string())
}

/// The Start menu entries of one package, each program once.
fn listed(package: &Installed, applications: &[StoreApplication]) -> Vec<StoreApp> {
    let entries: Vec<_> = applications.iter().filter(|app| app.listed).collect();
    let package_name = package
        .family
        .split_once('_')
        .map_or(package.family.as_str(), |(name, _)| name);
    let mut programs = BTreeSet::new();
    let mut apps = vec![];
    for app in &entries {
        let mut unsupported = app.unsupported.or_else(|| refused(package));
        let path = match (&app.program, unsupported) {
            (Some(program), None) => {
                let file = package.root.join(program);
                // Only a package in `WindowsApps` can be told apart again when it runs.
                match file
                    .to_str()
                    .filter(|path| StoreProgram::parse(path).is_some())
                {
                    Some(path) if file.is_file() => {
                        if !programs.insert(path.to_lowercase()) {
                            continue;
                        }
                        Some(path.to_owned())
                    }
                    _ => {
                        unsupported = Some(Unsupported::OrdinaryFolder);
                        None
                    }
                }
            }
            _ => None,
        };
        apps.push(StoreApp {
            name: store_app::listed_name(
                app,
                entries.len() == 1,
                &package.display_name,
                package_name,
                |address| package_text(package, address),
            ),
            path,
            icon: icon(&package.root, &app.logo),
            unsupported,
        });
    }
    apps
}

/// One text of a package, in the language of whoever asks. By the package's name Windows also
/// looks into its language packs. Its own text file, asked when that finds nothing, often holds
/// only English.
fn package_text(package: &Installed, address: &str) -> Option<String> {
    let file = package.root.join("resources.pri");
    indirect_text(&package.full_name, address).or_else(|| indirect_text(file.to_str()?, address))
}

fn indirect_text(source: &str, address: &str) -> Option<String> {
    let source = HSTRING::from(format!("@{{{source}?{address}}}"));
    let mut out = [0u16; 256];
    // SAFETY: `source` is NUL-terminated and outlives the call, which writes at most `out`.
    unsafe { SHLoadIndirectString(&source, &mut out, None) }.ok()?;
    let end = out.iter().position(|&unit| unit == 0)?;
    String::from_utf16(&out[..end]).ok()
}

fn icon(root: &Path, logo: &str) -> Option<Vec<u8>> {
    let folder = root.join(logo).parent()?.to_path_buf();
    let files: Vec<String> = std::fs::read_dir(&folder)
        .ok()?
        .filter_map(|entry| entry.ok()?.file_name().into_string().ok())
        .collect();
    let file = folder.join(store_app::icon_file(logo, &files)?);
    if std::fs::metadata(&file).ok()?.len() > MAX_ICON_BYTES {
        return None;
    }
    std::fs::read(file)
        .ok()
        .filter(|bytes| bytes.starts_with(PNG))
}

#[cfg(test)]
mod tests {
    use super::*;

    const FULL_NAME: &str = "Contoso.Notes_1.4.0.0_x64__8wekyb3d8bbwe";

    fn package(root: PathBuf) -> Installed {
        Installed {
            family: "Contoso.Notes_8wekyb3d8bbwe".into(),
            full_name: FULL_NAME.into(),
            signed: true,
            display_name: "Contoso Notes".into(),
            root,
        }
    }

    fn write(root: &Path, file: &str, bytes: &[u8]) {
        let file = root.join(file);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, bytes).unwrap();
    }

    #[test]
    fn a_lookup_that_fails_once_is_tried_again() {
        let mut calls = 0;
        let mut look = |fails: usize| {
            calls = 0;
            twice(|| {
                calls += 1;
                anyhow::ensure!(calls > fails, "busy");
                Ok(calls)
            })
            .ok()
        };
        assert_eq!([look(0), look(1), look(2)], [Some(1), Some(2), None]);
    }

    #[test]
    fn the_list_names_what_can_not_open_and_leaves_out_what_is_not_in_the_start_menu() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join(FULL_NAME);
        let png = [PNG, b"small"].concat();
        write(
            &root,
            "Assets/Logo.targetsize-48_altform-unplated.png",
            &png,
        );
        write(&root, "Assets/Broken.png", b"no picture");
        write(
            &root,
            "AppxManifest.xml",
            br#"<Package xmlns:uap="uap"><Applications>
                <Application Id="Calc" Executable="Calc.exe" EntryPoint="Calc.App">
                  <uap:VisualElements DisplayName="Calc" Square44x44Logo="Assets\Logo.png" />
                </Application>
                <Application Id="Web">
                  <uap:VisualElements DisplayName="Web" Square44x44Logo="Assets\Broken.png" />
                </Application>
                <Application Id="Helper" Executable="Helper.exe" EntryPoint="Windows.FullTrustApplication">
                  <uap:VisualElements DisplayName="Helper" AppListEntry="none" />
                </Application>
                <Application Id="Loose" Executable="Loose.exe" EntryPoint="Windows.FullTrustApplication">
                  <uap:VisualElements DisplayName="Loose" />
                </Application>
              </Applications></Package>"#,
        );
        write(&root, "Loose.exe", b"");
        let package = package(root);
        let apps = listed(&package, &applications(&package).unwrap());
        // `Loose` could run, but its folder is not in `WindowsApps`: it can be added by path.
        let shown: Vec<_> = apps
            .iter()
            .map(|app| (app.name.as_str(), app.unsupported, app.icon.is_some()))
            .collect();
        assert_eq!(
            shown,
            [
                ("Calc", Some(Unsupported::SharedWindow), true),
                ("Web", Some(Unsupported::NoProgram), false),
                ("Loose", Some(Unsupported::OrdinaryFolder), false),
            ]
        );
        assert!(apps.iter().all(|app| app.path.is_none()));
        // The same package without a trusted signature: its desktop app is named, never offered.
        let copy = Installed {
            signed: false,
            ..package
        };
        let apps = listed(&copy, &applications(&copy).unwrap());
        let loose = apps.iter().find(|app| app.name == "Loose").unwrap();
        assert_eq!(loose.unsupported, Some(Unsupported::Unsigned));
        assert!(loose.path.is_none());
    }

    #[test]
    fn an_ordinary_path_stays_and_a_folder_that_looks_like_a_package_is_none() {
        let ordinary = Path::new(r"C:\Windows\System32\notepad.exe");
        let found = installed_program(ordinary).unwrap();
        assert!(found.path() == ordinary && !found.is_store_app());
        // Nobody has this package installed, whatever lies in the folder.
        let made_up = format!(r"C:\Program Files\WindowsApps\{FULL_NAME}\Notes.exe");
        assert_eq!(
            installed_program(Path::new(&made_up)),
            Err(Some(Refusal::Missing))
        );
    }

    /// A real folder with the right name is refused when it is not where packages live. A package
    /// without a trusted signature, or of a refused app, is refused before anything in it is read.
    #[test]
    fn a_program_outside_windowsapps_or_of_a_refused_package_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join(FULL_NAME);
        write(
            &root,
            "AppxManifest.xml",
            br#"<Package><Applications>
                <Application Id="App" Executable="Notes.exe" EntryPoint="Windows.FullTrustApplication" />
              </Applications></Package>"#,
        );
        write(&root, "Notes.exe", b"");
        let approved = StoreProgram::parse(&format!(
            r"C:\Program Files\WindowsApps\{FULL_NAME}\Notes.exe"
        ))
        .unwrap();
        let installed = package(root);
        assert_eq!(program_of(&installed, &approved), Err(Refusal::Missing));
        let copy = Installed {
            signed: false,
            ..installed
        };
        assert_eq!(
            program_of(&copy, &approved),
            Err(Refusal::Unsupported(Unsupported::Unsigned))
        );
        let notepad = Installed {
            family: "Microsoft.WindowsNotepad_8wekyb3d8bbwe".into(),
            signed: true,
            ..copy
        };
        assert_eq!(
            program_of(&notepad, &approved),
            Err(Refusal::Unsupported(Unsupported::SharedDrafts))
        );
    }

    /// Reads this PC's real apps. Run by hand: `cargo nextest run -p butterpollo-win-io
    /// --run-ignored only -E 'test(real_store_apps)' --no-capture`.
    #[test]
    #[ignore = "reads the PC's installed packages"]
    fn real_store_apps() {
        let started = std::time::Instant::now();
        let apps = list().expect("the list of apps");
        println!("{} apps in {:?}", apps.len(), started.elapsed());
        for app in &apps {
            println!(
                "{} | {:?} | icon {:?} | {}",
                app.name,
                app.unsupported,
                app.icon.as_ref().map(Vec::len),
                app.path.as_deref().unwrap_or("-")
            );
        }
        for path in apps.iter().filter_map(|app| app.path.as_deref()) {
            // Every listed app is found again from an entry of an older version.
            let approved = StoreProgram::parse(path).unwrap();
            let mut parts: Vec<_> = approved.full_name.split('_').collect();
            parts[1] = "0.0.0.1";
            let old = path.replace(&approved.full_name, &parts.join("_"));
            let now = installed_program(Path::new(&old)).unwrap_or_else(|reason| {
                panic!("{path} is not found again: {reason:?}");
            });
            assert!(now.path().to_str().unwrap().eq_ignore_ascii_case(path));
            assert!(now.is_store_app());
        }
    }
}
