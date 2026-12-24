//! What this machine runs: distribution, kernel, GPUs and their drivers.
use std::{
    fs,
    path::{Path, PathBuf},
    sync::OnceLock,
};

/// The adapter actually selected for this capture. On hybrid systems it need not be card0.
pub fn capture_gpu(gpu: &crate::capture::Device) -> butterpollo_media_policy::encoder_start::Gpu {
    let driver = gpu
        .node
        .as_deref()
        .and_then(Path::file_name)
        .and_then(|node| {
            fs::read_link(Path::new("/sys/class/drm").join(node).join("device/driver")).ok()
        })
        .and_then(|path| {
            path.file_name()
                .map(|name| name.to_string_lossy().into_owned())
        })
        .map(|name| {
            let version = text(format!("/sys/module/{name}/version"))
                .or_else(kernel)
                .unwrap_or_default();
            format!("{name} {version}")
        });
    butterpollo_media_policy::encoder_start::Gpu {
        card: gpu.display.adapter.clone(),
        driver: driver.unwrap_or_default(),
    }
}

/// Windows' hardware-accelerated GPU scheduling switch has no Linux equivalent.
pub fn hardware_scheduling() -> Option<bool> {
    None
}

/// Static host facts read once per process.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HostSystemInfo {
    pub os: Option<String>,
    pub gpu: Option<String>,
    pub gpu_driver: Option<String>,
}
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Gpu {
    /// The number in `card0`.
    pub card: u32,
    pub vendor: u32,
    pub device: u32,
    pub name: String,
    /// The kernel driver, such as `amdgpu`.
    pub driver: String,
    /// Its device directory in /sys.
    pub path: PathBuf,
}
fn text(path: impl AsRef<Path>) -> Option<String> {
    Some(fs::read_to_string(path).ok()?.trim().to_owned()).filter(|text| !text.is_empty())
}
fn hex(path: impl AsRef<Path>) -> Option<u32> {
    u32::from_str_radix(text(path)?.trim_start_matches("0x"), 16).ok()
}
/// A device's name in the PCI id list, which most distributions install.
fn pci_name(list: &str, vendor: u32, device: u32) -> Option<String> {
    let mut lines = list
        .lines()
        .skip_while(|line| !line.starts_with(&format!("{vendor:04x}  ")));
    lines.next()?;
    let name = lines
        .take_while(|line| line.starts_with('\t') || line.starts_with('#') || line.is_empty())
        .find_map(|line| line.strip_prefix(&format!("\t{device:04x}  ")))?;
    // "Navi 48 [Radeon RX 9070/9070 XT/9070 GRE]": the name on the box is in the brackets.
    Some(
        match name
            .split_once('[')
            .and_then(|(_, rest)| rest.split_once(']'))
        {
            Some((box_name, _)) => box_name.to_owned(),
            None => name.to_owned(),
        },
    )
}
/// A driver change or a new PCI device allows the host to try the codec probe again.
/// Read sysfs alone, without opening a device or parsing the product-name database.
pub fn adapters() -> String {
    find_gpus(Path::new("/sys/class/drm"), "")
        .into_iter()
        .map(|gpu| {
            let driver = text(format!("/sys/module/{}/version", gpu.driver)).unwrap_or_default();
            format!(
                "{}:{:04x}:{:04x}:{}:{driver}",
                gpu.path.display(),
                gpu.vendor,
                gpu.device,
                gpu.driver
            )
        })
        .collect::<Vec<_>>()
        .join(",")
}
/// The GPUs in this machine, in the order the kernel numbers them, without virtual displays.
pub fn gpus() -> Vec<Gpu> {
    let ids = ["/usr/share/hwdata/pci.ids", "/usr/share/misc/pci.ids"]
        .iter()
        .find_map(|path| fs::read(path).ok())
        .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
        .unwrap_or_default();
    find_gpus(Path::new("/sys/class/drm"), &ids)
}
fn find_gpus(drm: &Path, ids: &str) -> Vec<Gpu> {
    let mut gpus: Vec<Gpu> = fs::read_dir(drm)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let card = entry
                .file_name()
                .to_str()?
                .strip_prefix("card")?
                .parse()
                .ok()?;
            let path = fs::canonicalize(entry.path().join("device")).ok()?;
            let (vendor, device) = (hex(path.join("vendor"))?, hex(path.join("device"))?);
            let driver = fs::read_link(path.join("driver"))
                .ok()
                .and_then(|link| Some(link.file_name()?.to_str()?.to_owned()))
                .unwrap_or_default();
            let name = text(path.join("product_name"))
                .or_else(|| pci_name(ids, vendor, device))
                .unwrap_or_else(|| {
                    use butterpollo_media_policy::encoder_gpu::{is_amd, is_nvidia};
                    let maker = match vendor {
                        v if is_amd(v) => "AMD",
                        v if is_nvidia(v) => "NVIDIA",
                        0x8086 => "Intel",
                        _ => "GPU",
                    };
                    format!("{maker} {vendor:04x}:{device:04x}")
                });
            Some(Gpu {
                card,
                vendor,
                device,
                name,
                driver,
                path,
            })
        })
        .collect();
    gpus.sort_by_key(|gpu| gpu.card);
    gpus
}
/// The running kernel's release.
pub fn kernel() -> Option<String> {
    text("/proc/sys/kernel/osrelease")
}
/// Distribution, first GPU and its driver, read once.
pub fn cached() -> &'static HostSystemInfo {
    static INFO: OnceLock<HostSystemInfo> = OnceLock::new();
    INFO.get_or_init(|| {
        let release = text("/etc/os-release").or_else(|| text("/usr/lib/os-release"));
        let name = release.as_deref().and_then(pretty_name);
        let gpu = gpus().into_iter().next();
        HostSystemInfo {
            os: match (name, kernel()) {
                (Some(name), Some(kernel)) => Some(format!("{name} (Linux {kernel})")),
                (None, kernel) => kernel.map(|kernel| format!("Linux {kernel}")),
                (name, None) => name,
            },
            gpu_driver: gpu.as_ref().and_then(|gpu| {
                // NVIDIA's own module has a version; those in the kernel have the kernel's.
                let version =
                    text(format!("/sys/module/{}/version", gpu.driver)).or_else(kernel)?;
                Some(format!("{} {version}", gpu.driver))
            }),
            gpu: gpu.map(|gpu| gpu.name),
        }
    })
}
fn pretty_name(release: &str) -> Option<String> {
    let value = release
        .lines()
        .find_map(|line| line.strip_prefix("PRETTY_NAME="))?;
    Some(value.trim_matches(['"', '\'']).to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_gpu_is_named_from_the_id_list() {
        let ids = "1002  Advanced Micro Devices\n\t7550  Navi 48 [Radeon RX 9070 XT]\n\t\t1da2 e490  Nitro\n10de  NVIDIA\n\t2684  AD102 [GeForce RTX 4090]\n";
        assert_eq!(pci_name(ids, 0x1002, 0x7550).unwrap(), "Radeon RX 9070 XT");
        assert_eq!(pci_name(ids, 0x10de, 0x2684).unwrap(), "GeForce RTX 4090");
        assert_eq!(pci_name(ids, 0x1002, 0x2684), None);
        let sys = tempfile::tempdir().unwrap();
        for (card, vendor) in [
            ("card1", "0x10de"),
            ("card0", "0x1002"),
            ("card0-DP-1", "0x1002"),
        ] {
            let device = sys.path().join(card).join("device");
            fs::create_dir_all(&device).unwrap();
            fs::write(device.join("vendor"), vendor).unwrap();
            fs::write(device.join("device"), "0x2684\n").unwrap();
        }
        // A display device without PCI ids, such as the virtual one, is no GPU.
        fs::create_dir_all(sys.path().join("card2/device")).unwrap();
        let gpus = find_gpus(sys.path(), ids);
        assert_eq!(
            gpus.iter().map(|gpu| gpu.name.as_str()).collect::<Vec<_>>(),
            ["AMD 1002:2684", "GeForce RTX 4090"]
        );
    }
    #[test]
    fn the_distribution_is_named() {
        assert_eq!(
            pretty_name("NAME=\"CachyOS Linux\"\nPRETTY_NAME=\"CachyOS\"\n").unwrap(),
            "CachyOS"
        );
        assert!(cached().os.as_ref().unwrap().contains("Linux"));
    }
}
