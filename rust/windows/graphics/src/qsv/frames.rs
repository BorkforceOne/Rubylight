//! Pictures that stay on the graphics card: the textures Quick Sync reads, and the frame allocator
//! through which its runtime asks for them.
//!
//! Intel's rules for input in video memory: single NV12 or P010 textures of the coded size, bound
//! as a decoder or render target, on a multithread-protected device, named by an allocator that is
//! set once, right after the session is made. The runtime never gets a pointer to pixels here.

use anyhow::{Context, Result, bail, ensure};
use butterpollo_win_abi::qsv::*;
use std::{
    collections::HashMap,
    ffi::c_void,
    mem::zeroed,
    ptr,
    sync::{Mutex, PoisonError},
};
use windows::{
    Win32::Graphics::{
        Direct3D11::*,
        Dxgi::Common::{
            DXGI_FORMAT, DXGI_FORMAT_NV12, DXGI_FORMAT_P010, DXGI_FORMAT_R8_UNORM,
            DXGI_FORMAT_R8G8_UNORM, DXGI_FORMAT_R16_UNORM, DXGI_FORMAT_R16G16_UNORM,
            DXGI_SAMPLE_DESC,
        },
    },
    core::Interface,
};

/// More frames than any encoder asks for at once.
const MAX_REQUEST: u16 = 64;

/// The allocator of one session. It must outlive the session, which keeps pointers into it.
pub(super) struct Frames(Box<Shared>);

struct Shared {
    /// What the runtime gets. Its `pthis` is this structure.
    allocator: mfxFrameAllocator,
    device: ID3D11Device,
    held: Mutex<Held>,
}

/// The runtime calls in from threads of its own.
#[derive(Default)]
struct Held {
    last: usize,
    textures: HashMap<usize, Texture>,
    /// The lists of names given out by `Alloc`, until `Free`.
    lists: Vec<Box<[mfxMemId]>>,
}

struct Texture {
    texture: ID3D11Texture2D,
    /// The runtime asked for it.
    asked: bool,
}

impl Held {
    fn keep(&mut self, texture: ID3D11Texture2D) -> mfxMemId {
        self.last += 1;
        let asked = false;
        self.textures.insert(self.last, Texture { texture, asked });
        ptr::without_provenance_mut(self.last)
    }
}

impl Frames {
    pub(super) fn new(device: &ID3D11Device) -> Self {
        let mut shared = Box::new(Shared {
            // SAFETY: a C structure of pointers and reserved words; the callbacks are set below.
            allocator: unsafe { zeroed() },
            device: device.clone(),
            held: Mutex::default(),
        });
        shared.allocator.pthis = (&raw const *shared).cast_mut().cast();
        shared.allocator.Alloc = Some(alloc);
        shared.allocator.Lock = Some(lock);
        shared.allocator.Unlock = Some(unlock);
        shared.allocator.GetHDL = Some(handle);
        shared.allocator.Free = Some(free);
        Self(shared)
    }

    pub(super) fn allocator(&mut self) -> *mut mfxFrameAllocator {
        &raw mut self.0.allocator
    }

    /// A black texture for one picture of the encoder's coded size, and its name for the runtime.
    pub(super) fn picture(&self, info: &mfxFrameInfo) -> Result<(mfxMemId, ID3D11Texture2D)> {
        let texture = texture(&self.0.device, info, D3D11_BIND_RENDER_TARGET, true)?;
        let mut held = self.0.held.lock().unwrap_or_else(PoisonError::into_inner);
        Ok((held.keep(texture.clone()), texture))
    }

    /// Whether the runtime ever asked for the texture `id`. One that encoded a picture without
    /// asking did not read it.
    pub(super) fn asked(&self, id: mfxMemId) -> bool {
        let held = self.0.held.lock().unwrap_or_else(PoisonError::into_inner);
        held.textures.get(&id.addr()).is_some_and(|t| t.asked)
    }
}

/// Luma and neutral chroma clear colours for planar YUV black (`Y = 0`, `U = V = midpoint`).
/// Exact UNORM midpoints (`128 / 255` for 8-bit NV12 -> `0x80`, `32768 / 65535` for 10-bit-in-16
/// P010 -> `0x8000`) avoid half-way rounding ties on `0.5` and prevent bright-green (`U = 0,
/// V = 0`) padding rows from bleeding into the visible picture edge.
const LUMA_BLACK: [f32; 4] = [0.0, 0.0, 0.0, 0.0];
const NV12_CHROMA_NEUTRAL: [f32; 4] = [128.0 / 255.0, 128.0 / 255.0, 0.0, 0.0];
const P010_CHROMA_NEUTRAL: [f32; 4] = [32768.0 / 65535.0, 32768.0 / 65535.0, 0.0, 0.0];

fn plane_clear_spec(format: DXGI_FORMAT) -> Result<(DXGI_FORMAT, DXGI_FORMAT, [f32; 4])> {
    match format {
        DXGI_FORMAT_NV12 => Ok((
            DXGI_FORMAT_R8_UNORM,
            DXGI_FORMAT_R8G8_UNORM,
            NV12_CHROMA_NEUTRAL,
        )),
        DXGI_FORMAT_P010 => Ok((
            DXGI_FORMAT_R16_UNORM,
            DXGI_FORMAT_R16G16_UNORM,
            P010_CHROMA_NEUTRAL,
        )),
        _ => bail!("Quick Sync asked to clear an unknown picture format"),
    }
}

/// Clears a `D3D11_BIND_RENDER_TARGET` NV12 or P010 texture to black on the GPU so coded rows
/// and columns beyond the visible picture start with neutral chroma instead of driver garbage or
/// all-zero green.
fn clear_black(
    device: &ID3D11Device,
    texture: &ID3D11Texture2D,
    format: DXGI_FORMAT,
) -> Result<()> {
    let (luma_format, chroma_format, chroma_clear) = plane_clear_spec(format)?;
    let plane_view = |view_format| -> Result<ID3D11RenderTargetView> {
        let desc = D3D11_RENDER_TARGET_VIEW_DESC {
            Format: view_format,
            ViewDimension: D3D11_RTV_DIMENSION_TEXTURE2D,
            ..Default::default()
        };
        let mut view = None;
        // SAFETY: `texture` is a live `D3D11_BIND_RENDER_TARGET` planar YUV texture on `device`;
        // `desc` selects a compatible per-plane view format for mip slice 0 and outlives the call.
        unsafe {
            device.CreateRenderTargetView(texture, Some(ptr::from_ref(&desc)), Some(&mut view))?;
        }
        view.context("D3D11 returned no Quick Sync plane render target view")
    };
    let luma = plane_view(luma_format).context("creating Quick Sync luma clear view")?;
    let chroma = plane_view(chroma_format).context("creating Quick Sync chroma clear view")?;
    // SAFETY: `device` is live and owns its immediate context.
    let context = unsafe { device.GetImmediateContext()? };
    let lock: ID3D11Multithread = context
        .cast()
        .context("locking the Quick Sync D3D11 device context")?;
    // SAFETY: `lock` serializes immediate-context access with capture and conversion threads;
    // `luma` and `chroma` are live RTVs on `device`, and `Leave` runs unconditionally.
    unsafe {
        lock.Enter();
        context.ClearRenderTargetView(&luma, &LUMA_BLACK);
        context.ClearRenderTargetView(&chroma, &chroma_clear);
        lock.Leave();
    }
    Ok(())
}

fn texture(
    device: &ID3D11Device,
    info: &mfxFrameInfo,
    bind: D3D11_BIND_FLAG,
    black: bool,
) -> Result<ID3D11Texture2D> {
    let format = format(info.FourCC).context("Quick Sync asked for an unknown picture format")?;
    // SAFETY: video frames use the geometry member of the union.
    let size = unsafe { info.__bindgen_anon_1.__bindgen_anon_1 };
    ensure!(
        size.Width > 0 && size.Height > 0,
        "Quick Sync asked for an empty picture"
    );
    let desc = D3D11_TEXTURE2D_DESC {
        Width: u32::from(size.Width),
        Height: u32::from(size.Height),
        MipLevels: 1,
        ArraySize: 1,
        Format: format,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: bind.0 as u32,
        ..Default::default()
    };
    let mut made = None;
    // SAFETY: the device is live; the description and out-pointer outlive the call.
    // Pass no `pInitialData`: D3D11 drivers may reject initial data for planar YUV render
    // targets, and `clear_black` initializes the coded padding on the GPU below.
    unsafe {
        device.CreateTexture2D(&desc, None, Some(&mut made))?;
    }
    let texture = made.context("D3D11 returned no Quick Sync picture")?;
    if black {
        ensure!(
            bind == D3D11_BIND_RENDER_TARGET,
            "Quick Sync can only clear a render-target texture to black"
        );
        clear_black(device, &texture, format)?;
    }
    Ok(texture)
}

fn format(fourcc: u32) -> Option<DXGI_FORMAT> {
    match fourcc.to_le_bytes() {
        [b'N', b'V', b'1', b'2'] => Some(DXGI_FORMAT_NV12),
        [b'P', b'0', b'1', b'0'] => Some(DXGI_FORMAT_P010),
        _ => None,
    }
}

/// # Safety
/// `this` is null or the `pthis` of an allocator whose [`Frames`] is alive.
unsafe fn shared<'a>(this: mfxHDL) -> Option<&'a Shared> {
    // SAFETY: as the caller guarantees. Everything behind it that changes is in a mutex.
    unsafe { this.cast::<Shared>().as_ref() }
}

/// Frames the runtime wants beside the pictures it is given. It makes those of a kind refused here
/// itself.
unsafe extern "C" fn alloc(
    this: mfxHDL,
    request: *mut mfxFrameAllocRequest,
    response: *mut mfxFrameAllocResponse,
) -> mfxStatus {
    // SAFETY: the runtime passes the allocator back and structures that live for this call.
    let (Some(shared), Some(request), Some(response)) =
        (unsafe { (shared(this), request.as_ref(), response.as_mut()) })
    else {
        return mfxStatus_MFX_ERR_NULL_PTR;
    };
    let kind = u32::from(request.Type);
    let wants = |flag: u32| kind & flag != 0;
    let bind = if wants(MFX_MEMTYPE_VIDEO_MEMORY_PROCESSOR_TARGET) {
        D3D11_BIND_RENDER_TARGET
    } else if wants(MFX_MEMTYPE_VIDEO_MEMORY_DECODER_TARGET) {
        D3D11_BIND_DECODER
    } else {
        return mfxStatus_MFX_ERR_UNSUPPORTED;
    };
    let count = request.NumFrameSuggested.max(request.NumFrameMin);
    if format(request.Info.FourCC).is_none() || !(1..=MAX_REQUEST).contains(&count) {
        return mfxStatus_MFX_ERR_UNSUPPORTED;
    }
    let made: Result<Vec<_>> = (0..count)
        .map(|_| texture(&shared.device, &request.Info, bind, false))
        .collect();
    let textures = match made {
        Ok(textures) => textures,
        Err(error) => {
            tracing::debug!(error = %format!("{error:#}"), kind, "Quick Sync's own frames");
            return mfxStatus_MFX_ERR_MEMORY_ALLOC;
        }
    };
    let mut held = shared.held.lock().unwrap_or_else(PoisonError::into_inner);
    let mut names: Box<[mfxMemId]> = textures.into_iter().map(|t| held.keep(t)).collect();
    response.AllocId = {
        // SAFETY: both members of the union are the same number.
        unsafe { request.__bindgen_anon_1.AllocId }
    };
    response.mids = names.as_mut_ptr();
    response.NumFrameActual = count;
    held.lists.push(names);
    OK
}

/// No picture here has an address in main memory.
unsafe extern "C" fn lock(_: mfxHDL, _: mfxMemId, _: *mut mfxFrameData) -> mfxStatus {
    mfxStatus_MFX_ERR_LOCK_MEMORY
}

unsafe extern "C" fn unlock(_: mfxHDL, _: mfxMemId, _: *mut mfxFrameData) -> mfxStatus {
    OK
}

/// A texture and its place in an array of textures, always the first: each has one of its own.
unsafe extern "C" fn handle(this: mfxHDL, id: mfxMemId, out: *mut mfxHDL) -> mfxStatus {
    // SAFETY: the runtime passes the allocator back.
    let Some(shared) = (unsafe { shared(this) }) else {
        return mfxStatus_MFX_ERR_NULL_PTR;
    };
    if out.is_null() {
        return mfxStatus_MFX_ERR_NULL_PTR;
    }
    let mut held = shared.held.lock().unwrap_or_else(PoisonError::into_inner);
    let Some(entry) = held.textures.get_mut(&id.addr()) else {
        return mfxStatus_MFX_ERR_INVALID_HANDLE;
    };
    entry.asked = true;
    let pair = mfxHDLPair {
        first: entry.texture.as_raw(),
        second: ptr::null_mut::<c_void>(),
    };
    // SAFETY: with D3D11 the runtime passes room for a pair. The texture stays alive in `held`.
    unsafe { out.cast::<mfxHDLPair>().write_unaligned(pair) };
    OK
}

unsafe extern "C" fn free(this: mfxHDL, response: *mut mfxFrameAllocResponse) -> mfxStatus {
    // SAFETY: the runtime passes the allocator back and a structure that lives for this call.
    let (Some(shared), Some(response)) = (unsafe { (shared(this), response.as_ref()) }) else {
        return mfxStatus_MFX_ERR_NULL_PTR;
    };
    let mut held = shared.held.lock().unwrap_or_else(PoisonError::into_inner);
    let list = held
        .lists
        .iter()
        .position(|list| ptr::eq(list.as_ptr(), response.mids));
    if let Some(list) = list {
        for id in held.lists.swap_remove(list) {
            held.textures.remove(&id.addr());
        }
    }
    OK
}

const OK: mfxStatus = mfxStatus_MFX_ERR_NONE;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::capture::Device;
    use butterpollo_media_policy::rtsp::Negotiated;

    #[test]
    fn neutral_black_clear_values_quantize_to_exact_yuv_black() {
        let (nv12_y, nv12_uv, nv12_chroma) = plane_clear_spec(DXGI_FORMAT_NV12).unwrap();
        assert_eq!(
            (nv12_y, nv12_uv),
            (DXGI_FORMAT_R8_UNORM, DXGI_FORMAT_R8G8_UNORM)
        );
        assert_eq!((LUMA_BLACK[0] * 255.0).round() as u8, 0x00);
        assert_eq!((nv12_chroma[0] * 255.0).round() as u8, 0x80);
        assert_eq!((nv12_chroma[1] * 255.0).round() as u8, 0x80);

        let (p010_y, p010_uv, p010_chroma) = plane_clear_spec(DXGI_FORMAT_P010).unwrap();
        assert_eq!(
            (p010_y, p010_uv),
            (DXGI_FORMAT_R16_UNORM, DXGI_FORMAT_R16G16_UNORM)
        );
        assert_eq!((LUMA_BLACK[0] * 65535.0).round() as u16, 0x0000);
        assert_eq!(
            ((p010_chroma[0] * 65535.0).round() as u16).to_le_bytes(),
            [0x00, 0x80]
        );
        assert_eq!(
            ((p010_chroma[1] * 65535.0).round() as u16).to_le_bytes(),
            [0x00, 0x80]
        );

        assert!(plane_clear_spec(DXGI_FORMAT(0)).is_err());
    }

    #[test]
    fn picture_clears_nv12_and_p010_to_neutral_black_on_gpu() -> Result<()> {
        let gpu = Device::warp_for_test()?;
        let frames = Frames::new(&gpu.device);
        let formats: &[bool] = if crate::gpu_color::has_ten_bit_for_test(&gpu) {
            &[false, true]
        } else {
            &[false]
        };
        for &hdr in formats {
            let coded = Negotiated {
                width: 34,
                height: 18,
                hdr,
                ..Negotiated::default()
            };
            let info = super::super::config::frame_info(&coded);
            let (_, texture) = frames.picture(&info)?;
            let mut desc = D3D11_TEXTURE2D_DESC::default();
            // SAFETY: `texture` is a live D3D11 texture and `desc` is a live out-structure.
            unsafe { texture.GetDesc(&mut desc) };
            assert_eq!((desc.Width, desc.Height), (48, 32));
            desc.Usage = D3D11_USAGE_STAGING;
            desc.BindFlags = 0;
            desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
            let mut staging = None;
            // SAFETY: `gpu.device` is live and `desc` describes a valid staging texture.
            unsafe {
                gpu.device
                    .CreateTexture2D(&desc, None, Some(&mut staging))?;
            }
            let staging = staging.context("no staging texture")?;
            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            // SAFETY: `staging` and `texture` share `gpu.device` with matching dimensions and
            // format; `Map` is paired with `Unmap` before returning.
            unsafe {
                gpu.context.CopyResource(&staging, &texture);
                gpu.context
                    .Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))?;
            }
            let pitch = mapped.RowPitch as usize;
            let width = desc.Width as usize;
            let height = desc.Height as usize;
            let sample_bytes = if hdr { 2 } else { 1 };
            let row_bytes = width * sample_bytes;
            // SAFETY: the mapped staging texture remains valid until `Unmap` below and holds
            // `height` luma rows followed by `height / 2` chroma rows at stride `pitch`.
            let (luma_zero, chroma_neutral) = unsafe {
                let base = mapped.pData.cast::<u8>();
                let luma_zero = (0..height).all(|y| {
                    std::slice::from_raw_parts(base.add(y * pitch), row_bytes)
                        .iter()
                        .all(|&b| b == 0)
                });
                let uv_base = base.add(height * pitch);
                let chroma_neutral = (0..height / 2).all(|y| {
                    let row = std::slice::from_raw_parts(uv_base.add(y * pitch), row_bytes);
                    if hdr {
                        let (samples, rest) = row.as_chunks::<2>();
                        rest.is_empty()
                            && samples
                                .iter()
                                .all(|&sample| sample == 0x8000u16.to_le_bytes())
                    } else {
                        row.iter().all(|&b| b == 0x80)
                    }
                });
                gpu.context.Unmap(&staging, 0);
                (luma_zero, chroma_neutral)
            };
            assert!(luma_zero, "luma plane must be zero (hdr={hdr})");
            assert!(
                chroma_neutral,
                "chroma plane must be neutral black, not zero/green (hdr={hdr})"
            );
        }
        Ok(())
    }
}
