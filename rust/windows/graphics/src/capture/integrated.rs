//! Whether a graphics card is built into the processor, by Windows' own word. The video memory does
//! not tell: the firmware may set gigabytes aside for such a one. DXCore answers without creating a
//! device. A virtual display makes Windows list the card that draws it a second time, under a LUID
//! that DXCore doesn't know; the card's other entry answers for that one. DXCore came with Windows 10 2004, so it is loaded by hand and never linked.

use super::Gpu;
use anyhow::{Context, Result};
use windows::{
    Win32::{
        Foundation::LUID,
        Graphics::DXCore::{IDXCoreAdapter, IDXCoreAdapterFactory, IsIntegrated},
        System::LibraryLoader::{GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW},
    },
    core::{GUID, HRESULT, Interface, s, w},
};

/// Whether `gpu`, one of `gpus`, is built into the processor.
pub fn integrated(gpus: &[Gpu], gpu: &Gpu) -> Result<bool> {
    answer(gpus, gpu, by_luid)
}

fn answer(gpus: &[Gpu], gpu: &Gpu, ask: impl Fn((u32, i32)) -> Result<bool>) -> Result<bool> {
    ask(gpu.luid).or_else(|error| {
        gpus.iter()
            .filter(|other| other.luid != gpu.luid)
            .filter(|other| (other.vendor, other.device) == (gpu.vendor, gpu.device))
            .find_map(|other| ask(other.luid).ok())
            .ok_or(error)
    })
}

fn by_luid(luid: (u32, i32)) -> Result<bool> {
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

    /// What the product name says, where it leaves no doubt. "RX" alone does: "Radeon RX Vega 11
    /// Graphics" is built in, "Radeon RX Vega" is a card.
    fn by_name(name: &str) -> Option<bool> {
        if name.ends_with(" Graphics") {
            Some(true)
        } else {
            name.contains(" RX ").then_some(false)
        }
    }

    #[test]
    fn a_radeons_name_says_whether_it_is_built_in() {
        for (name, built_in) in [
            ("AMD Radeon RX 7900 XT", Some(false)),
            ("AMD Radeon RX 7700S", Some(false)),
            ("Radeon RX Vega", Some(false)),
            ("AMD Radeon RX Vega 11 Graphics", Some(true)),
            ("AMD Radeon 780M Graphics", Some(true)),
            ("AMD Radeon(TM) Graphics", Some(true)),
            ("AMD Radeon PRO W7500", None),
        ] {
            assert_eq!(by_name(name), built_in, "{name}");
        }
    }

    #[test]
    fn windows_tells_a_radeon_built_into_the_processor_from_a_card() {
        let gpus = super::super::gpus().unwrap();
        for gpu in &gpus {
            let answer = integrated(&gpus, gpu);
            println!("{} {:x}:{:x}: {answer:?}", gpu.name, gpu.vendor, gpu.device);
            if gpu.vendor == butterpollo_media_policy::encoder_gpu::AMD_VENDOR
                && let Some(expected) = by_name(&gpu.name)
            {
                assert_eq!(answer.unwrap(), expected, "{}", gpu.name);
            }
        }
        assert!(by_luid((0xdead_beef, 0x7fff)).is_err(), "no such card");
    }

    #[test]
    fn the_second_entry_of_a_card_that_draws_a_virtual_display_is_answered_by_the_first() {
        let gpu = |device, luid| Gpu {
            name: String::new(),
            vendor: butterpollo_media_policy::encoder_gpu::AMD_VENDOR,
            dedicated_memory: 0,
            device,
            luid: (luid, 0),
            pnp_id: None,
            preference: None,
        };
        // A card, a built-in one, and both again as DXCore doesn't know them.
        let gpus = [
            gpu(0x744c, 1),
            gpu(0x15bf, 2),
            gpu(0x744c, 3),
            gpu(0x15bf, 4),
        ];
        let ask = |(luid, _): (u32, i32)| match luid {
            1 => Ok(false),
            2 => Ok(true),
            _ => anyhow::bail!("unknown"),
        };
        let answers = gpus.each_ref().map(|gpu| answer(&gpus, gpu, ask).unwrap());
        assert_eq!(answers, [false, true, false, true]);
        assert!(answer(&gpus[..2], &gpu(0x7550, 5), ask).is_err());
    }
}
