//! Whether a graphics card is built into the processor, by Windows' own word. The video memory does
//! not tell: the firmware may set gigabytes aside for such a one. DXCore answers without creating a
//! device. It came with Windows 10 2004, so it is loaded by hand and never linked.

use anyhow::{Context, Result};
use windows::{
    Win32::{
        Foundation::LUID,
        Graphics::DXCore::{IDXCoreAdapter, IDXCoreAdapterFactory, IsIntegrated},
        System::LibraryLoader::{GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW},
    },
    core::{GUID, HRESULT, Interface, s, w},
};

/// Whether the card with this LUID is built into the processor.
pub fn integrated(luid: (u32, i32)) -> Result<bool> {
    type CreateFactory =
        unsafe extern "system" fn(*const GUID, *mut *mut std::ffi::c_void) -> HRESULT;
    let mut factory = std::ptr::null_mut();
    // SAFETY: the library comes from System32 and stays loaded, `CreateFactory` is the export's
    // documented signature, and a success hands over one reference, which `from_raw` takes.
    let factory = unsafe {
        let library = LoadLibraryExW(w!("dxcore.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32)?;
        let create = GetProcAddress(library, s!("DXCoreCreateAdapterFactory"))
            .context("dxcore.dll has no DXCoreCreateAdapterFactory")?;
        let create: CreateFactory =
            std::mem::transmute::<unsafe extern "system" fn() -> isize, CreateFactory>(create);
        create(&IDXCoreAdapterFactory::IID, &mut factory).ok()?;
        IDXCoreAdapterFactory::from_raw(factory)
    };
    let luid = LUID {
        LowPart: luid.0,
        HighPart: luid.1,
    };
    let mut answer = 0u8;
    // SAFETY: `luid` and `answer` live through the calls, and the property is one byte, a C++ bool.
    unsafe {
        let adapter: IDXCoreAdapter = factory.GetAdapterByLuid(&luid)?;
        adapter.GetProperty(IsIntegrated, 1, (&raw mut answer).cast())?;
    }
    Ok(answer != 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_tells_a_radeon_built_into_the_processor_from_a_card() {
        for gpu in super::super::gpus().unwrap() {
            let answer = integrated(gpu.luid);
            println!("{} {:x}:{:x}: {answer:?}", gpu.name, gpu.vendor, gpu.device);
            // The product names that leave no doubt.
            if gpu.vendor == butterpollo_media_policy::encoder_gpu::AMD_VENDOR {
                if gpu.name.contains(" RX ") {
                    assert!(!answer.unwrap(), "{}", gpu.name);
                } else if gpu.name.ends_with("M Graphics") {
                    assert!(answer.unwrap(), "{}", gpu.name);
                }
            }
        }
        assert!(integrated((0xdead_beef, 0x7fff)).is_err(), "no such card");
    }
}
