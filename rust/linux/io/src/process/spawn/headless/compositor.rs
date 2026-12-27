//! Optional Gamescope for a private launch. Only the matching compositor, helper and
//! Vulkan layer understand this combination of fractional refresh, pacing and HDR.
use super::{Command, Path, PathBuf, Rate, find_program};
use std::env;

fn package(binary: PathBuf) -> Option<PathBuf> {
    let binary = binary.canonicalize().ok()?;
    let dir = binary.parent()?;
    if !binary.ends_with("lib/rubylight-gamescope/v1/rubylight-gamescope")
        || !dir.join("wsi.json").is_file()
        || !dir.join("wsi.so").is_file()
        || find_program(dir.join("gamescopereaper").to_str()?).is_none()
    {
        return None;
    }
    Some(binary)
}

fn prepend(dir: &Path, key: &str) -> Option<std::ffi::OsString> {
    let current = env::var_os(key);
    env::join_paths(
        std::iter::once(dir.to_owned()).chain(current.iter().flat_map(env::split_paths)),
    )
    .ok()
}

fn private() -> Option<Command> {
    let binary = package(find_program("rubylight-gamescope")?)?;
    let dir = binary.parent()?;
    let mut command = Command::new(&binary);
    // Gamescope calls gamescopereaper by name. Its nested game enables the implicit
    // layer. Suppress the distro layer only inside this process tree.
    command
        .env("PATH", prepend(dir, "PATH")?)
        .env(
            "VK_ADD_IMPLICIT_LAYER_PATH",
            prepend(dir, "VK_ADD_IMPLICIT_LAYER_PATH")?,
        )
        .env("DISABLE_GAMESCOPE_WSI", "1");
    Some(command)
}

pub(super) fn launch(stock: PathBuf, rate: Rate, hdr: bool) -> (Command, Option<PathBuf>) {
    if env::var_os("RUBYLIGHT_GAMESCOPE").as_deref() == Some("1".as_ref()) {
        if let Some(mut command) = private() {
            configure(&mut command, rate, true, hdr);
            let layer = Path::new(command.get_program())
                .parent()
                .map(Path::to_owned);
            return (command, layer);
        }
        tracing::warn!("Private Gamescope package missing or incomplete, using system Gamescope");
    }
    let mut command = Command::new(stock);
    configure(&mut command, rate, false, hdr);
    (command, None)
}

fn configure(command: &mut Command, rate: Rate, private: bool, hdr: bool) {
    let fps = rate.0.div_ceil(1000);
    // Stock Gamescope samples on a timer. A second vblank gives low-rate games another
    // chance to finish before capture. The private compositor paints on each commit.
    let refresh = if private {
        command.arg("--adaptive-sync");
        if hdr {
            command.args([
                "--hdr-enabled",
                "--hdr-debug-force-support",
                "--hdr-sdr-content-nits",
                "203",
            ]);
        }
        rate.to_string()
    } else if fps <= 60 {
        (fps * 2).to_string()
    } else {
        fps.to_string()
    };
    command.args(["-r", &refresh, "--framerate-limit", &fps.to_string()]);
}

#[test]
fn gamescope_modes_keep_stock_and_sdr_separate() {
    let args = |mhz, private, hdr| {
        let mut command = Command::new("gamescope");
        configure(&mut command, Rate(mhz), private, hdr);
        command
            .get_args()
            .map(|arg| arg.to_owned())
            .collect::<Vec<_>>()
    };
    assert_eq!(
        args(59_940, false, true),
        ["-r", "120", "--framerate-limit", "60"]
    );
    assert_eq!(
        args(120_000, false, false),
        ["-r", "120", "--framerate-limit", "120"]
    );
    assert_eq!(
        args(59_940, true, false),
        ["--adaptive-sync", "-r", "59.940", "--framerate-limit", "60"]
    );
    assert_eq!(
        args(120_000, true, true),
        [
            "--adaptive-sync",
            "--hdr-enabled",
            "--hdr-debug-force-support",
            "--hdr-sdr-content-nits",
            "203",
            "-r",
            "120",
            "--framerate-limit",
            "120"
        ]
    );
}

#[test]
fn gamescope_requires_the_matching_helper_and_layer() {
    use std::os::unix::fs::PermissionsExt;
    let temp = tempfile::tempdir().unwrap();
    let dir = temp
        .path()
        .canonicalize()
        .unwrap()
        .join("lib/rubylight-gamescope/v1");
    std::fs::create_dir_all(&dir).unwrap();
    let binary = dir.join("rubylight-gamescope");
    std::fs::write(&binary, []).unwrap();
    for file in ["wsi.json", "wsi.so", "gamescopereaper"] {
        assert!(package(binary.clone()).is_none());
        std::fs::write(dir.join(file), []).unwrap();
    }
    assert!(package(binary.clone()).is_none());
    std::fs::set_permissions(
        dir.join("gamescopereaper"),
        std::fs::Permissions::from_mode(0o755),
    )
    .unwrap();
    assert_eq!(package(binary.clone()), Some(binary));
}
