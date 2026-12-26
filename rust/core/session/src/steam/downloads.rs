//! Whether Steam is downloading or updating anything, from the libraries' manifests.
use super::{Vdf, libraries, manifests, read_capped};
use std::path::PathBuf;

// Steam's `EAppState` bits in a manifest's `StateFlags`.
const UPDATE_RUNNING: u64 = 1 << 8;
const UPDATE_PAUSED: u64 = 1 << 9;
const UPDATE_STARTED: u64 = 1 << 10;

/// Whether a manifest in the libraries of `roots` says its app is being downloaded or updated. A
/// closed Steam leaves the flags as they were, so this means something only while it runs. A
/// paused download is none, and a manifest that can't be read says nothing.
pub fn downloading(roots: &[PathBuf]) -> bool {
    libraries(roots)
        .iter()
        .flat_map(|library| manifests(library))
        .any(|manifest| {
            read_capped(&manifest).is_ok_and(|text| {
                Vdf::parse(&text)
                    .at(&["AppState", "StateFlags"])
                    .and_then(Vdf::number)
                    .is_some_and(in_progress)
            })
        })
}

/// A Gamescope handoff requires positive evidence that every library is idle.
#[cfg(target_os = "linux")]
pub fn downloads_idle(root: &std::path::Path) -> bool {
    // Discovery intentionally tolerates missing libraries and partial documents.
    // For shutdown, read a fresh index and require every listed folder, including
    // the installation itself, to be accounted for. A rewrite can truncate a VDF
    // between any two fields, even after an apparently valid first entry.
    fn document(path: &std::path::Path, key: &str) -> Option<Vdf> {
        let (doc, complete) = Vdf::parse_status(&read_capped(path).ok()?);
        if !complete || doc.entries().len() != 1 {
            return None;
        }
        doc.get(key).cloned()
    }
    fn unique<'a>(object: &'a Vdf, key: &str) -> Option<&'a Vdf> {
        let mut matches = object
            .entries()
            .iter()
            .filter(|(k, _)| k.eq_ignore_ascii_case(key));
        let (_, value) = matches.next()?;
        matches.next().is_none().then_some(value)
    }
    fn idle(root: &std::path::Path) -> Option<bool> {
        let apps = super::steamapps(root)?.canonicalize().ok()?;
        let index = document(&apps.join("libraryfolders.vdf"), "libraryfolders")?;
        let mut seen = std::collections::BTreeSet::new();
        for (number, folder) in index.entries() {
            if !seen.insert(number.parse::<u32>().ok()?) {
                return None;
            }
            let path = std::path::Path::new(unique(folder, "path")?.text()?);
            if !path.is_absolute() || !super::on_this_pc(path) {
                return None;
            }
            let library = super::steamapps(path)?.canonicalize().ok()?;
            if number == "0" && library != apps {
                return None;
            }
            for path in super::manifest_names(&library)? {
                let state = document(&path, "AppState")?;
                if in_progress(unique(&state, "StateFlags")?.number()?) {
                    return Some(false);
                }
            }
        }
        Some(index.get("0").is_some())
    }
    idle(root) == Some(true)
}

fn in_progress(flags: u64) -> bool {
    flags & (UPDATE_RUNNING | UPDATE_STARTED) != 0 && flags & UPDATE_PAUSED == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_download_in_progress_counts() {
        let folder = tempfile::tempdir().unwrap();
        let apps = folder.path().join("steamapps");
        std::fs::create_dir(&apps).unwrap();
        let roots = [folder.path().to_owned()];
        let write = |id: u32, flags: &str| {
            std::fs::write(
                apps.join(format!("appmanifest_{id}.acf")),
                format!("\"AppState\"\n{{\n\t\"appid\"\t\t\"{id}\"\n\t\"StateFlags\"\t\t\"{flags}\"\n}}\n"),
            )
            .unwrap();
        };
        assert!(!downloading(&roots));
        // Installed; an update waiting; one paused; a damaged file.
        for (id, flags) in [(10, "4"), (20, "6"), (30, "1538"), (40, "x")] {
            write(id, flags);
        }
        assert!(!downloading(&roots));
        #[cfg(target_os = "linux")]
        {
            std::fs::write(
                apps.join("libraryfolders.vdf"),
                format!(
                    r#""libraryfolders" {{ "0" {{ "path" "{}" }} }}"#,
                    folder.path().display()
                ),
            )
            .unwrap();
            assert!(!downloads_idle(&roots[0]));
            write(40, "4");
            assert!(downloads_idle(&roots[0]));
        }
        write(20, "1026");
        #[cfg(target_os = "linux")]
        assert!(!downloads_idle(&roots[0]));
        assert!(downloading(&roots));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn gamescope_requires_complete_library_and_manifest_data_before_shutdown() {
        let root = tempfile::tempdir().unwrap();
        let other = tempfile::tempdir().unwrap();
        let apps = root.path().join("steamapps");
        let extra = other.path().join("steamapps");
        std::fs::create_dir(&apps).unwrap();
        std::fs::create_dir(&extra).unwrap();
        let index = apps.join("libraryfolders.vdf");
        let full = format!(
            r#""libraryfolders" {{ "0" {{ "path" "{}" }} "1" {{ "path" "{}" }} }}"#,
            root.path().display(),
            other.path().display()
        );
        let idle = || downloads_idle(root.path());
        assert!(!idle());
        for corrupt in [
            "",
            "broken",
            "libraryfolders {}",
            &full[..full.find("\"1\"").unwrap()],
            &full[..full.len() - 1],
            &(full.clone() + " }"),
            &full.replace("\"1\"", "\"0\""),
            &full.replace("\"path\"", "\"missing\""),
        ] {
            std::fs::write(&index, corrupt).unwrap();
            assert!(!idle(), "{corrupt}");
        }
        std::fs::write(&index, full).unwrap();
        assert!(idle());
        let manifest = extra.join("appmanifest_42.acf");
        for bad in [
            "AppState { StateFlags 1026 }",
            "AppState { StateFlags 4",
            "AppState { StateFlags 4 StateFlags 1026 }",
        ] {
            std::fs::write(&manifest, bad).unwrap();
            assert!(!idle(), "{bad}");
        }
        std::fs::write(&manifest, "AppState { StateFlags 4 }").unwrap();
        assert!(idle());
        std::fs::remove_file(manifest).unwrap();
        std::fs::remove_dir(extra).unwrap();
        assert!(!idle());
    }
}
