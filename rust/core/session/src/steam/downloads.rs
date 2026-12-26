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
    let mut scan = super::Discovery::default();
    let libraries = super::libraries_checked(&[root.to_owned()], &mut scan);
    !scan.incomplete
        && !libraries.is_empty()
        && libraries.iter().all(|apps| {
            super::manifests_checked(apps).is_some_and(|paths| {
                paths.iter().all(|path| {
                    read_capped(path).is_ok_and(|text| {
                        Vdf::parse(&text)
                            .at(&["AppState", "StateFlags"])
                            .and_then(Vdf::number)
                            .is_some_and(|flags| !in_progress(flags))
                    })
                })
            })
        })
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
            assert!(!downloads_idle(&roots[0]));
            write(40, "4");
            assert!(downloads_idle(&roots[0]));
        }
        write(20, "1026");
        #[cfg(target_os = "linux")]
        assert!(!downloads_idle(&roots[0]));
        assert!(downloading(&roots));
    }
}
