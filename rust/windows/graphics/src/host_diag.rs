//! Cached host OS, primary GPU adapter, and GPU driver version diagnostics for Native API
//! `/capabilities` and support telemetry.

use butterpollo_media_policy::encoder_start::Gpu;
use std::{
    collections::BTreeMap,
    sync::{Mutex, OnceLock, PoisonError},
};
use windows::{
    Win32::{
        Graphics::{
            Direct3D11::ID3D11Device,
            Dxgi::{
                CreateDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE, IDXGIAdapter, IDXGIDevice,
                IDXGIFactory1,
            },
        },
        System::Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_DWORD, RRF_RT_REG_SZ, RegGetValueW},
    },
    core::{Interface, PCWSTR, w},
};

/// The adapter actually selected for this capture.
pub fn capture_gpu(gpu: &crate::capture::Device) -> Gpu {
    gpu_of(&gpu.device)
}

/// Static host environment facts probed once per host process.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HostSystemInfo {
    pub os: Option<String>,
    pub gpu: Option<String>,
    pub gpu_driver: Option<String>,
}

/// Returns cached Windows OS, primary hardware GPU, and GPU UMD driver version.
/// Safe to call from a blocking worker; subsequent calls return immediately without Win32 I/O.
pub fn cached() -> &'static HostSystemInfo {
    static INFO: OnceLock<HostSystemInfo> = OnceLock::new();
    INFO.get_or_init(probe_system_info)
}

/// Whether hardware-accelerated GPU scheduling is turned on in Windows; `None` where Windows
/// keeps no choice.
pub fn hardware_scheduling() -> Option<bool> {
    let mut mode = 0u32;
    let mut size = size_of::<u32>() as u32;
    // SAFETY: the names are static null-terminated wide strings, and `mode` is a live u32 of
    // `size` bytes.
    unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            w!("SYSTEM\\CurrentControlSet\\Control\\GraphicsDrivers"),
            w!("HwSchMode"),
            RRF_RT_REG_DWORD,
            None,
            Some((&raw mut mode).cast()),
            Some(&mut size),
        )
        .ok()
        .ok()?;
    }
    match mode {
        1 => Some(false),
        2 => Some(true),
        _ => None,
    }
}

fn probe_system_info() -> HostSystemInfo {
    let os = read_windows_os();
    let (gpu, gpu_driver) = read_primary_gpu();
    HostSystemInfo {
        os,
        gpu,
        gpu_driver,
    }
}

fn read_windows_os() -> Option<String> {
    const KEY: PCWSTR = w!("SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion");
    let read_sz = |name: PCWSTR| -> Option<String> {
        let mut buf = [0u16; 128];
        let mut size = (buf.len() * 2) as u32;
        // SAFETY: `KEY` and `name` are static null-terminated wide strings, and `buf` is a live
        // writable UTF-16 buffer of `size` bytes.
        unsafe {
            RegGetValueW(
                HKEY_LOCAL_MACHINE,
                KEY,
                name,
                RRF_RT_REG_SZ,
                None,
                Some(buf.as_mut_ptr().cast()),
                Some(&mut size),
            )
            .ok()
            .ok()?;
        }
        let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        let text = String::from_utf16(&buf[..len]).ok()?;
        let trimmed = text.trim();
        (!trimmed.is_empty()).then(|| trimmed.to_owned())
    };
    let mut ubr = 0u32;
    let mut size = size_of::<u32>() as u32;
    // SAFETY: `KEY` and `"UBR"` are static null-terminated wide strings and `ubr` is a live u32.
    let ubr = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            KEY,
            w!("UBR"),
            RRF_RT_REG_DWORD,
            None,
            Some((&raw mut ubr).cast()),
            Some(&mut size),
        )
        .ok()
        .ok()
        .map(|()| ubr)
    };
    let product = read_sz(w!("ProductName"));
    let display_version = read_sz(w!("DisplayVersion"));
    let build = read_sz(w!("CurrentBuildNumber"));
    format_windows_os(
        product.as_deref(),
        display_version.as_deref(),
        build.as_deref(),
        ubr,
    )
}

/// Formats a human-readable Windows OS version string, correcting Windows 11's registry
/// `ProductName` (which reports `"Windows 10"` on builds >= 22000).
pub(crate) fn format_windows_os(
    product: Option<&str>,
    display_version: Option<&str>,
    build: Option<&str>,
    ubr: Option<u32>,
) -> Option<String> {
    let build_num = build.and_then(|b| b.trim().parse::<u32>().ok());
    let base = match (product.map(str::trim).filter(|s| !s.is_empty()), build_num) {
        (Some(name), Some(n)) if n >= 22000 && name.contains("Windows 10") => {
            name.replacen("Windows 10", "Windows 11", 1)
        }
        (Some(name), _) => name.to_owned(),
        (None, Some(n)) if n >= 22000 => "Windows 11".to_owned(),
        (None, Some(_)) => "Windows 10".to_owned(),
        (None, None) => return None,
    };
    let mut out = base;
    if let Some(dv) = display_version.map(str::trim).filter(|s| !s.is_empty()) {
        out.push(' ');
        out.push_str(dv);
    }
    if let Some(b) = build.map(str::trim).filter(|s| !s.is_empty()) {
        out.push_str(" (");
        out.push_str(b);
        if let Some(u) = ubr {
            out.push('.');
            out.push_str(&u.to_string());
        }
        out.push(')');
    }
    Some(out)
}

/// Formats a DXGI 64-bit UMD version (`LARGE_INTEGER`) into dotted `a.b.c.d` form.
pub(crate) fn format_umd_version(raw: i64) -> Option<String> {
    if raw <= 0 {
        return None;
    }
    let v = raw as u64;
    let a = (v >> 48) & 0xFFFF;
    let b = (v >> 32) & 0xFFFF;
    let c = (v >> 16) & 0xFFFF;
    let d = v & 0xFFFF;
    Some(format!("{a}.{b}.{c}.{d}"))
}

fn card_name(description: &[u16]) -> String {
    let len = description
        .iter()
        .position(|&c| c == 0)
        .unwrap_or(description.len());
    String::from_utf16_lossy(&description[..len])
        .trim()
        .to_owned()
}

fn driver_version(adapter: &IDXGIAdapter) -> Option<String> {
    // SAFETY: `IDXGIDevice::IID` is a valid COM interface GUID for `CheckInterfaceSupport`.
    unsafe { adapter.CheckInterfaceSupport(&IDXGIDevice::IID) }
        .ok()
        .and_then(format_umd_version)
}

/// The graphics card with `luid`, by `read` the first time.
fn known(luid: (i32, u32), read: impl FnOnce() -> Gpu) -> Gpu {
    static KNOWN: Mutex<BTreeMap<(i32, u32), Gpu>> = Mutex::new(BTreeMap::new());
    let mut known = KNOWN.lock().unwrap_or_else(PoisonError::into_inner);
    // A driver that didn't say its version is asked again.
    known.retain(|_, gpu| !gpu.driver.is_empty());
    known.entry(luid).or_insert_with(read).clone()
}

/// The graphics card `device` is on and its driver, whichever Windows lists first. Empty where
/// Windows doesn't say. The startup check reads it, and a stream's start asks no driver again:
/// a card gets another LUID from Windows when its driver is replaced.
pub fn gpu_of(device: &ID3D11Device) -> Gpu {
    let read = || -> windows::core::Result<Gpu> {
        // SAFETY: `device` is live, and each call returns an owned adapter or descriptor.
        let (adapter, desc) = unsafe {
            let adapter = device.cast::<IDXGIDevice>()?.GetAdapter()?;
            let desc = adapter.GetDesc()?;
            (adapter, desc)
        };
        let luid = desc.AdapterLuid;
        Ok(known((luid.HighPart, luid.LowPart), || Gpu {
            card: format!(
                "{} ({:04x}:{:04x})",
                card_name(&desc.Description),
                desc.VendorId,
                desc.DeviceId
            ),
            driver: driver_version(&adapter).unwrap_or_default(),
        }))
    };
    read().unwrap_or_default()
}

/// The identity of each graphics card. Windows gives a card another one when its driver is
/// replaced, so this changes with a driver update. No driver is asked.
pub fn adapters() -> String {
    // SAFETY: `CreateDXGIFactory1` creates a new factory with no borrowed pointers.
    let Ok(factory) = (unsafe { CreateDXGIFactory1::<IDXGIFactory1>() }) else {
        return String::new();
    };
    let mut cards = vec![];
    // SAFETY: each call returns an owned adapter or descriptor, until no adapter is left.
    while let Ok(adapter) = unsafe { factory.EnumAdapters1(cards.len() as u32) } {
        // SAFETY: `adapter` is the owned one just returned.
        let luid = unsafe { adapter.GetDesc1() }.map(|desc| desc.AdapterLuid);
        cards.push(luid.map_or_else(
            |_| "?".into(),
            |luid| format!("{:x}:{:x}", luid.HighPart, luid.LowPart),
        ));
    }
    cards.join(" ")
}

fn read_primary_gpu() -> (Option<String>, Option<String>) {
    // SAFETY: `CreateDXGIFactory1` creates a new factory with no borrowed pointers.
    let Ok(factory) = (unsafe { CreateDXGIFactory1::<IDXGIFactory1>() }) else {
        return (None, None);
    };
    let mut index = 0u32;
    loop {
        // SAFETY: `EnumAdapters1` returns an owned COM adapter or `DXGI_ERROR_NOT_FOUND`.
        let Ok(adapter) = (unsafe { factory.EnumAdapters1(index) }) else {
            break;
        };
        index += 1;
        // SAFETY: `GetDesc1` writes into a fresh `DXGI_ADAPTER_DESC1`.
        let Ok(desc) = (unsafe { adapter.GetDesc1() }) else {
            continue;
        };
        if (desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32) != 0 {
            continue;
        }
        let name = card_name(&desc.Description);
        if name.is_empty() {
            continue;
        }
        let driver = driver_version(&adapter);
        return (Some(name), driver);
    }
    (None, None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cards_driver_is_asked_once_until_windows_lists_it_anew() {
        let read = |driver: &str| Gpu {
            card: "GPU".into(),
            driver: driver.into(),
        };
        // No adapter has these.
        let (before, after) = ((-7, 1), (-7, 2));
        assert_eq!(known(before, || read("1")), read("1"));
        assert_eq!(known(before, || unreachable!()), read("1"));
        assert_eq!(known(after, || read("")), read(""));
        assert_eq!(known(after, || read("2")), read("2"));
    }

    #[test]
    fn formats_windows_11_and_10_os_strings() {
        assert_eq!(
            format_windows_os(
                Some("Windows 10 Pro"),
                Some("24H2"),
                Some("26100"),
                Some(3476)
            )
            .as_deref(),
            Some("Windows 11 Pro 24H2 (26100.3476)")
        );
        assert_eq!(
            format_windows_os(
                Some("Windows 10 Home"),
                Some("22H2"),
                Some("19045"),
                Some(5000)
            )
            .as_deref(),
            Some("Windows 10 Home 22H2 (19045.5000)")
        );
        assert_eq!(format_windows_os(None, None, None, None), None);
    }

    #[test]
    fn formats_dxgi_umd_driver_version() {
        let raw = ((32u64 << 48) | (12033u64 << 16) | 1030u64) as i64;
        assert_eq!(format_umd_version(raw).as_deref(), Some("32.0.12033.1030"));
        assert_eq!(format_umd_version(0), None);
    }
}
