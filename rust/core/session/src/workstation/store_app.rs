//! Apps from the Microsoft Store (MSIX packages) as approved Work applications.
//!
//! Such an app lives in `WindowsApps\<package full name>\`, and an update changes the version in
//! that folder's name. An approved entry with such a path therefore means "this program of this
//! package", in the version Windows has installed: [`StoreProgram`] reads that out of the path,
//! and [`program_in`] finds the program again in the installed package. The entry itself keeps
//! its plain path, so older versions still read the file.
//!
//! Only apps that run as ordinary desktop programs can open in Work. The window of the others
//! belongs to a program of Windows that shows many apps, or they run in a sandbox, so Work could
//! not prove whose picture it shows. [`Unsupported`] says which.
//!
//! Everything here is decided from texts Windows supplied; nothing asks Windows. Whether such an
//! app starts now is decided in [`start`], and what the host tries before it offers one in
//! [`rehearsal`].

pub mod rehearsal;
pub mod start;

use super::setup::is_safe_path_segment;
use crate::library::shown_name;
use anyhow::{Context, Result};
use serde::Deserialize;

/// A program inside an installed package, read from its path.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StoreProgram {
    /// The package's folder name: `Name_Version_Architecture_Resource_PublisherId`.
    pub full_name: String,
    /// `Name_PublisherId`: the same in every version, and only its publisher can sign it.
    pub family: String,
    /// The program's path inside the package folder.
    pub program: String,
}

impl StoreProgram {
    /// The package and program of a path in `WindowsApps`, which Windows keeps in
    /// `Program Files` and at the top of other drives. `None` for every other path.
    pub fn parse(path: &str) -> Option<Self> {
        let (drive, rest) = path.split_once(":\\")?;
        if drive.len() != 1 || !drive.as_bytes()[0].is_ascii_alphabetic() {
            return None;
        }
        let mut parts = rest.split('\\').peekable();
        parts.next_if(|part| part.eq_ignore_ascii_case("Program Files"));
        parts
            .next()
            .filter(|part| part.eq_ignore_ascii_case("WindowsApps"))?;
        let full_name = parts.next()?;
        let family = family_of(full_name)?;
        let program = parts.collect::<Vec<_>>().join("\\");
        Some(Self {
            full_name: full_name.into(),
            family,
            program: program_path(&program)?,
        })
    }

    /// Whether both are the same program of the same package, in any version.
    pub fn same_app(&self, other: &Self) -> bool {
        self.family.eq_ignore_ascii_case(&other.family)
            && self.program.eq_ignore_ascii_case(&other.program)
    }
}

/// `Name_PublisherId` of a package full name, if it is one.
fn family_of(full_name: &str) -> Option<String> {
    let parts: Vec<&str> = full_name.split('_').collect();
    let [name, version, architecture, resource, publisher] = parts[..] else {
        return None;
    };
    let word = |text: &str| {
        text.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-'))
    };
    let numbers: Vec<_> = version.split('.').map(str::parse::<u16>).collect();
    (!name.is_empty()
        && word(name)
        && numbers.len() == 4
        && numbers.iter().all(Result::is_ok)
        && !architecture.is_empty()
        && word(architecture)
        && word(resource)
        && publisher.len() == 13
        && publisher.bytes().all(|b| b.is_ascii_alphanumeric()))
    .then(|| format!("{name}_{publisher}"))
}

/// A program's path inside its package with backslashes, if it names an `.exe` in there.
fn program_path(path: &str) -> Option<String> {
    let path = path.trim().replace('/', "\\");
    let (stem, extension) = path.rsplit('\\').next()?.rsplit_once('.')?;
    (!stem.trim().is_empty()
        && extension.eq_ignore_ascii_case("exe")
        && path.split('\\').all(is_safe_path_segment))
    .then_some(path)
}

/// Why an app from the Store can't open in Work.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unsupported {
    /// Its window belongs to a program of Windows that shows many apps (Calculator).
    SharedWindow,
    /// Windows runs it in a sandbox.
    Sandboxed,
    /// It has no program of its own: another one, such as a browser, runs it.
    NoProgram,
    /// Its package has no signature Windows trusts, or was registered in developer mode.
    Unsigned,
    /// It is not in `WindowsApps`, so its path says nothing about its package. It can be approved
    /// by path, like any other program.
    OrdinaryFolder,
    /// All its copies keep unsaved work in the same files, and Work runs beside the PC's copy.
    SharedDrafts,
}

impl Unsupported {
    pub fn code(self) -> &'static str {
        match self {
            Self::SharedWindow => "shared_window",
            Self::Sandboxed => "sandboxed",
            Self::NoProgram => "no_program",
            Self::Unsigned => "unsigned",
            Self::OrdinaryFolder => "ordinary_folder",
            Self::SharedDrafts => "shared_drafts",
        }
    }
}

/// Packages that never open in Work, by family. Work signs in to the same Windows account, so an
/// app and its copy there use the same data. Most apps only share settings; Notepad keeps the
/// text of unsaved tabs that way, and nothing says that two copies respect each other's.
pub fn refused_family(family: &str) -> Option<Unsupported> {
    family
        .eq_ignore_ascii_case("Microsoft.WindowsNotepad_8wekyb3d8bbwe")
        .then_some(Unsupported::SharedDrafts)
}

/// One application of an installed package.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StoreApplication {
    /// Its id inside the package; `family!id` is what Windows calls it.
    pub id: String,
    /// Its program inside the package folder.
    pub program: Option<String>,
    /// Its name as written, which can be a reference into the package's texts.
    pub name: String,
    /// The path of its small icon inside the package, without the qualifiers of the real files.
    /// Empty without one.
    pub logo: String,
    /// Whether it is in the Start menu.
    pub listed: bool,
    /// Why it can't open in Work.
    pub unsupported: Option<Unsupported>,
}

#[derive(Deserialize)]
struct Manifest {
    #[serde(rename = "Applications")]
    applications: Option<Applications>,
}
#[derive(Deserialize)]
struct Applications {
    #[serde(rename = "Application", default)]
    list: Vec<Application>,
}
#[derive(Deserialize)]
struct Application {
    #[serde(rename = "@Id", default)]
    id: String,
    #[serde(rename = "@Executable", default)]
    executable: String,
    #[serde(rename = "@EntryPoint", default)]
    entry_point: String,
    #[serde(rename = "@TrustLevel", default)]
    trust_level: String,
    #[serde(rename = "@RuntimeBehavior", default)]
    runtime_behavior: String,
    #[serde(rename = "VisualElements")]
    visuals: Option<Visuals>,
}
#[derive(Default, Deserialize)]
struct Visuals {
    #[serde(rename = "@DisplayName", default)]
    name: String,
    #[serde(rename = "@Square44x44Logo", default)]
    logo: String,
    #[serde(rename = "@AppListEntry", default)]
    list_entry: String,
}

impl Application {
    /// An app is a desktop program only when its manifest says so. Whatever is unknown is not
    /// one, and a sandbox wins over everything else that is written there.
    fn unsupported(&self, program: Option<&str>) -> Option<Unsupported> {
        let is = |value: &str, name: &str| value.eq_ignore_ascii_case(name);
        if program.is_none() {
            return Some(Unsupported::NoProgram);
        }
        if is(&self.trust_level, "appContainer")
            || is(&self.entry_point, "Windows.PartialTrustApplication")
        {
            return Some(Unsupported::Sandboxed);
        }
        let full_trust = is(&self.entry_point, "Windows.FullTrustApplication")
            && (self.trust_level.is_empty() || is(&self.trust_level, "mediumIL"));
        let desktop = self.entry_point.is_empty()
            && is(&self.trust_level, "mediumIL")
            && (is(&self.runtime_behavior, "packagedClassicApp")
                || is(&self.runtime_behavior, "win32App"));
        (!full_trust && !desktop).then_some(Unsupported::SharedWindow)
    }
}

/// The applications of a package's `AppxManifest.xml`.
pub fn applications(manifest: &str) -> Result<Vec<StoreApplication>> {
    let manifest: Manifest = quick_xml::de::from_str(manifest.trim_start_matches('\u{feff}'))
        .context("AppxManifest.xml is not readable.")?;
    let list = manifest.applications.map(|a| a.list).unwrap_or_default();
    Ok(list
        .into_iter()
        .map(|app| {
            let program = program_path(&app.executable);
            let unsupported = app.unsupported(program.as_deref());
            let visuals = app.visuals.unwrap_or_default();
            let logo = visuals.logo.replace('/', "\\");
            StoreApplication {
                id: app.id,
                program,
                name: visuals.name,
                logo: if logo.split('\\').all(is_safe_path_segment) {
                    logo
                } else {
                    String::new()
                },
                listed: !visuals.list_entry.eq_ignore_ascii_case("none"),
                unsupported,
            }
        })
        .collect())
}

/// Why an approved app from the Store is not opened.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// Its package is not installed for the PC's user, or no longer has this program.
    Missing,
    Unsupported(Unsupported),
    /// Windows does not let Rubylight start it, or not beside a copy that is open at the PC.
    NotStarted,
}

impl Refusal {
    /// The word the console knows it by.
    pub fn code(self) -> &'static str {
        match self {
            Self::Missing => "missing",
            Self::Unsupported(reason) => reason.code(),
            Self::NotStarted => "not_started",
        }
    }
}

/// The program of an approved entry in the installed package, as its manifest writes it. Never
/// another program than the approved one: a package whose program moved has to be chosen again.
pub fn program_in<'a>(
    applications: &'a [StoreApplication],
    approved: &StoreProgram,
) -> std::result::Result<&'a str, Refusal> {
    let mut refusal = Refusal::Missing;
    for app in applications {
        let Some(program) = app
            .program
            .as_deref()
            .filter(|program| program.eq_ignore_ascii_case(&approved.program))
        else {
            continue;
        };
        match app.unsupported {
            None => return Ok(program),
            Some(reason) => refusal = Refusal::Unsupported(reason),
        }
    }
    Err(refusal)
}

/// The addresses under which a text of a package may be found (`ms-resource:AppName`), the
/// likeliest first. Empty for a text that is no reference.
pub fn text_addresses(reference: &str, package_name: &str) -> Vec<String> {
    const SCHEME: &str = "ms-resource:";
    let reference = reference.trim();
    let Some(key) = reference
        .get(..SCHEME.len())
        .filter(|scheme| scheme.eq_ignore_ascii_case(SCHEME))
        .map(|_| &reference[SCHEME.len()..])
    else {
        return vec![];
    };
    // `//Name/Resources/Text` is whole, `///Resources/Text` leaves the package out.
    if let Some(whole) = key.strip_prefix("//").filter(|rest| !rest.starts_with('/')) {
        return vec![format!("{SCHEME}//{whole}")];
    }
    let key = key.trim_start_matches('/');
    if key.is_empty() {
        return vec![];
    }
    let mut addresses = vec![format!("{SCHEME}//{package_name}/Resources/{key}")];
    if key.contains('/') {
        addresses.insert(0, format!("{SCHEME}//{package_name}/{key}"));
    }
    addresses
}

/// The name an app is listed under: its own, the package's when that is the only app in it, and
/// otherwise what its package or program is called. `resolve` looks a reference up.
pub fn listed_name(
    app: &StoreApplication,
    only_one: bool,
    package_display_name: &str,
    package_name: &str,
    resolve: impl Fn(&str) -> Option<String>,
) -> String {
    let own = shown_name(&app.name).map(str::to_owned).or_else(|| {
        text_addresses(&app.name, package_name)
            .iter()
            .find_map(|address| resolve(address))
            .and_then(|name| shown_name(&name).map(str::to_owned))
    });
    let package = shown_name(package_display_name).filter(|_| only_one);
    let program = || {
        let file = app.program.as_deref()?.rsplit('\\').next()?;
        Some(file.rsplit_once('.')?.0.to_owned())
    };
    own.or_else(|| package.map(str::to_owned))
        .or_else(|| program().filter(|_| !only_one))
        .unwrap_or_else(|| {
            package_name
                .rsplit('.')
                .next()
                .unwrap_or(package_name)
                .to_owned()
        })
}

/// The icon size the console asks for, in pixels.
const ICON: u32 = 48;

/// The best icon among `files`, the names in the folder of `logo`. A package has one file for
/// each size and look (`Logo.targetsize-48_altform-unplated.png`), and rarely one named `logo`.
pub fn icon_file<'a>(logo: &str, files: &'a [String]) -> Option<&'a str> {
    let (stem, extension) = logo.rsplit('\\').next()?.rsplit_once('.')?;
    let rank = |file: &str| -> Option<(bool, u32, bool)> {
        let (name, found) = file.rsplit_once('.')?;
        let head = name.get(..stem.len())?;
        if !found.eq_ignore_ascii_case(extension) || !head.eq_ignore_ascii_case(stem) {
            return None;
        }
        let (mut size, mut plated) = (44, true);
        match &name[stem.len()..] {
            "" => {}
            qualifiers => {
                for part in qualifiers.strip_prefix('.')?.split('_') {
                    let (kind, value) = part.split_once('-')?;
                    match kind.to_ascii_lowercase().as_str() {
                        "targetsize" => size = value.parse().ok()?,
                        "scale" => size = 44 * value.parse::<u32>().ok()?.min(1000) / 100,
                        "altform" if value.eq_ignore_ascii_case("unplated") => plated = false,
                        // For high contrast, a language or a light taskbar.
                        _ => return None,
                    }
                }
            }
        }
        // Large enough first, then the nearest size, then without a plate.
        Some((size < ICON, size.abs_diff(ICON), plated))
    };
    files
        .iter()
        .filter_map(|file| Some((rank(file)?, file.as_str())))
        .min()
        .map(|(_, file)| file)
}

#[cfg(test)]
mod tests;
