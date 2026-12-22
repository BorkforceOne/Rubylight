//! Links on the way to Rubylight's folders: junctions, symbolic links and drives mounted into a
//! folder. Setup follows an administrator's, once, and works on the resolved path from then on.
//! Anyone else could turn theirs while setup writes, so those stop it.
use super::{Untrusted, security::stranger, win32_path};
use anyhow::Result;
use std::path::{Component, Path, PathBuf};

/// More links than this in one path lead round in a circle.
const MOST_LINKS: usize = 32;

#[derive(Debug)]
pub struct Link {
    at: PathBuf,
    /// Where it leads; `None` for a reparse point that is no plain link.
    to: Option<PathBuf>,
    /// Whose it is, unless Administrators', SYSTEM's or TrustedInstaller's.
    stranger: Option<String>,
}
impl std::fmt::Display for Link {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Never "delete it": an installed Rubylight or its settings may be behind it.
        let way_out = if self.stranger.is_some() {
            "Make the link again from a command prompt run as administrator, and try again."
        } else {
            "Put a normal folder in its place and try again."
        };
        write!(f, "{}. {way_out}", self.why())
    }
}
impl Link {
    /// What is in setup's way, without the way out.
    pub(crate) fn why(&self) -> String {
        let mut why = format!("{} is a link", self.at.display());
        if let Some(to) = &self.to {
            let to = win32_path(to).unwrap_or_else(|_| to.clone());
            why += &format!(" to {}", to.display());
        }
        why += &match &self.stranger {
            Some(owner) => format!(
                " that belongs to {owner}, and setup only follows links made by an administrator"
            ),
            None => ", and setup writes through no link there".into(),
        };
        why
    }
    /// The link at `path`, if there is one.
    pub(super) fn at(path: &Path) -> Result<Option<Self>> {
        use std::os::windows::fs::MetadataExt;
        match std::fs::symlink_metadata(path) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error.into()),
            Ok(metadata) if metadata.file_attributes() & 0x400 == 0 => Ok(None),
            Ok(_) => Ok(Some(Self {
                at: path.into(),
                to: std::fs::read_link(path).ok(),
                stranger: stranger(path).unwrap_or_else(|_| Some("an unknown account".into())),
            })),
        }
    }
    /// Whether setup may follow it: a link of an administrator's.
    pub(super) fn trusted(&self) -> bool {
        self.to.is_some() && self.stranger.is_none()
    }
    /// The link where setup follows no one's: its owner is no part of the problem.
    pub(super) fn unwanted(self) -> Self {
        Self {
            stranger: None,
            ..self
        }
    }
    /// Whether a whole drive is mounted here. It may have no other path.
    pub(super) fn mounted_drive(&self) -> bool {
        self.to
            .as_deref()
            .and_then(Path::to_str)
            .and_then(|to| to.get(..11).map(|start| (start, to)))
            .is_some_and(|(start, to)| {
                start.eq_ignore_ascii_case(r"\\?\Volume{")
                    && to.trim_end_matches('\\').ends_with('}')
            })
    }
}
/// `path` with every link on it followed, `path` itself included, as long as each belongs to an
/// administrator. What does not exist yet is kept as it is named.
pub fn followed(path: &Path) -> Result<PathBuf> {
    let steps = |path: &Path| -> Vec<PathBuf> {
        let parts = path.components();
        parts.rev().map(|part| part.as_os_str().into()).collect()
    };
    let mut at = PathBuf::new();
    let mut ahead = steps(path);
    let mut links = 0;
    while let Some(step) = ahead.pop() {
        match step.components().next() {
            Some(Component::ParentDir) => {
                at.pop();
                continue;
            }
            Some(Component::Normal(_)) => at.push(&step),
            _ => {
                at.push(&step);
                continue;
            }
        }
        let Some(link) = Link::at(&at)? else { continue };
        links += 1;
        if !link.trusted() || links > MOST_LINKS {
            return Err(Untrusted::Link(link).into());
        }
        if link.mounted_drive() {
            continue;
        }
        at.pop();
        // A whole path replaces what is there, a relative one goes on from it.
        let to = at.join(link.to.unwrap_or_default());
        ahead.extend(steps(&to));
        at = PathBuf::new();
    }
    if links == 0 {
        return Ok(path.to_owned());
    }
    // A folder on a drive without a letter only has the name Windows finds for it.
    win32_path(&at).or_else(|_| win32_path(&std::fs::canonicalize(path)?))
}

/// A junction at `at` to `to` that belongs to `owner`, for tests in an elevated run.
#[cfg(test)]
pub(crate) fn junction(at: &Path, to: &Path, owner: &str) -> Result<()> {
    let (at, to) = (at.display().to_string(), to.display().to_string());
    let owner = format!("*{owner}");
    for (program, arguments) in [
        ("cmd.exe", vec!["/c", "mklink", "/J", &at, &to]),
        ("icacls.exe", vec![&at, "/setowner", &owner, "/L", "/Q"]),
    ] {
        let wait = std::time::Duration::from_secs(10);
        let (code, output) = super::run(&super::system32(program), &arguments, wait)?;
        anyhow::ensure!(code == 0, "{program} {arguments:?}: {output}");
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::system::{elevated, no_reparse_ancestors};

    const ADMINISTRATORS: &str = "S-1-5-32-544";
    const USERS: &str = "S-1-5-32-545";

    #[test]
    fn a_path_without_links_stays_as_it_was_given() -> Result<()> {
        let folder = tempfile::tempdir()?;
        for path in [
            folder.path().to_path_buf(),
            folder.path().join("not/there/yet"),
        ] {
            assert_eq!(followed(&path)?, path);
        }
        Ok(())
    }
    #[test]
    fn only_a_whole_drive_counts_as_mounted() {
        let mounted = |to: &str| {
            let link = Link {
                at: r"C:\Games".into(),
                to: Some(to.into()),
                stranger: None,
            };
            link.mounted_drive()
        };
        let volume = r"\\?\Volume{0a1b2c3d-0000-0000-0000-100000000000}";
        assert!(mounted(volume) && mounted(&format!("{volume}\\")));
        assert!(!mounted(&format!(r"{volume}\Games")));
        assert!(!mounted(r"\\?\D:\Games") && !mounted(r"D:\Games") && !mounted("Vé"));
    }
    #[test]
    fn an_administrators_links_are_followed_and_nobody_elses() -> Result<()> {
        // #331: Program Files, ProgramData or a games folder moved to another drive.
        if !elevated() {
            return Ok(());
        }
        let temp = tempfile::tempdir_in(crate::system::program_data())?;
        let temp = std::path::absolute(temp.path())?;
        let games = temp.join("drive").join("Games");
        std::fs::create_dir_all(&games)?;
        let first = temp.join("first");
        junction(&first, &games, ADMINISTRATORS)?;
        let second = temp.join("second");
        junction(&second, &first, ADMINISTRATORS)?;
        for link in [&first, &second] {
            // Also when Rubylight's folder in it is still to be made.
            let real = followed(&link.join("Rubylight/assets"))?;
            assert_eq!(real, games.join("Rubylight/assets"));
            no_reparse_ancestors(&real)?;
            assert!(no_reparse_ancestors(&link.join("Rubylight")).is_err());
        }
        // Somebody else's, on its own and as one of a chain.
        let theirs = temp.join("theirs");
        junction(&theirs, &games, USERS)?;
        let through = temp.join("through");
        junction(&through, &theirs, ADMINISTRATORS)?;
        for link in [&theirs, &through] {
            let error = followed(&link.join("Rubylight")).unwrap_err();
            assert!(matches!(error.downcast_ref(), Some(Untrusted::Link(_))));
            let said = error.to_string();
            let named = format!("{} is a link to {}", theirs.display(), games.display());
            assert!(said.starts_with(&named), "{said}");
            assert!(said.contains("Make the link again from"), "{said}");
        }
        // Round in a circle.
        let there = temp.join("there");
        let back = temp.join("back");
        junction(&there, &back, ADMINISTRATORS)?;
        junction(&back, &there, ADMINISTRATORS)?;
        assert!(followed(&there).is_err());
        for link in [first, second, theirs, through, there, back] {
            std::fs::remove_dir(link)?;
        }
        Ok(())
    }
}
