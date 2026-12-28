//! Hand a picture converted by the display driver to a private encoder target.
//! AMF changes the target's state and signals its own per-texture fence. NVENC
//! can keep a target mapped over a repeat. Neither may own a shared ring slot.

use super::*;
use crate::capture::{DirectRgb, GpuImage};
use butterpollo_media_policy::rtsp::Negotiated;
use std::mem::ManuallyDrop;

impl Converter {
    /// Ask for the same constants the encoder will use, including the current
    /// display luminance. DirectRgb validates the two native, cursor-free modes.
    pub(crate) fn direct_rgb(
        &self,
        config: &Negotiated,
        image: &GpuImage,
        luminance: [f32; 2],
    ) -> Option<DirectRgb> {
        if config.yuv444
            || config.sdr_10bit
            || image.cursor.is_some()
            || image
                .ready
                .as_ref()
                .is_some_and(|ready| !ready.accepts_reader(&self.compute))
        {
            return None;
        }
        let values = crate::gpu_color::frame_constants(config, image, luminance);
        let request = DirectRgb::new(values).ok()?;
        self.accepts_direct(request).then_some(request)
    }

    fn accepts_direct(&self, request: DirectRgb) -> bool {
        !self.packs_chroma
            && (!request.ten_bit() || self.hdr_stats_supports_p010())
            && self
                .focus
                .as_deref()
                .is_none_or(|focus| focus.settings.is_none())
            && self.layout == OutputLayout::for_420(request.ten_bit())
            && (self.width, self.height) == (request.width(), request.height())
    }

    pub(super) fn record_direct(
        &self,
        slot: usize,
        index: usize,
        state: D3D12_RESOURCE_STATES,
        source: &ID3D12Resource,
        request: DirectRgb,
    ) -> Result<()> {
        let target = &self.targets[index].texture;
        // SAFETY: the capture keeps this D3D12 resource alive.
        let desc = unsafe { source.GetDesc() };
        anyhow::ensure!(
            self.accepts_direct(request)
                && source != target.as_ref()
                && matches_source(request, &self.values, &desc),
            "virtual display conversion does not match the encoder input"
        );
        if request.ten_bit() && self.hdr_stats.is_some() {
            // SAFETY: `convert` waited for `self.slots[slot].last()`, so the GPU is
            // done reading this slot's 256-byte Config slice before `submit_hdr_stats`
            // reads `sourceSize` and `fullRange` for `hdr_stats_p010_cs`.
            unsafe { self.write_values(slot) };
        }

        let Slot {
            allocator, list, ..
        } = &self.slots[slot];
        // SAFETY: convert waited for the previous list in this slot. The
        // target is free including AMF's completion signal. The driver's
        // written fence orders the source, promoted from COMMON for the
        // read. Submission retains it through the compute fence.
        unsafe {
            allocator.Reset()?;
            list.Reset(allocator, None)?;
            let change = |before, after| {
                let mut barriers = [transition(target, before, after)];
                list.ResourceBarrier(&barriers);
                drop_barriers(&mut barriers);
            };
            if state != D3D12_RESOURCE_STATE_COPY_DEST {
                change(state, D3D12_RESOURCE_STATE_COPY_DEST);
            }
            copy_planes(list, source, target);
            change(D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_COMMON);
            list.Close()?;
        }
        Ok(())
    }
}

fn matches_source(request: DirectRgb, values: &[u32; 20], desc: &D3D12_RESOURCE_DESC) -> bool {
    request.values() == values
        && desc.Dimension == D3D12_RESOURCE_DIMENSION_TEXTURE2D
        && desc.Format.0 as u32 == request.target_format()
        && desc.Width == u64::from(request.width())
        && desc.Height == request.height()
        && desc.MipLevels == 1
        && desc.DepthOrArraySize == 1
        && desc.SampleDesc.Count == 1
        && desc.SampleDesc.Quality == 0
}

/// Copy the entire luma and interleaved chroma subresources independently.
///
/// # Safety
/// Both resources are distinct single-sample, one-mip, one-slice NV12 or
/// P010 textures of identical format and extent. The caller orders access
/// in copy-compatible states and retains both resources through completion.
pub(crate) unsafe fn copy_planes(
    list: &ID3D12GraphicsCommandList,
    source: &ID3D12Resource,
    target: &ID3D12Resource,
) {
    for plane in 0..2 {
        let location = |resource: &ID3D12Resource| D3D12_TEXTURE_COPY_LOCATION {
            pResource: ManuallyDrop::new(Some(resource.clone())),
            Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
            Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
                SubresourceIndex: plane,
            },
        };
        let src = location(source);
        let dst = location(target);
        // SAFETY: the caller checked the shape and states of both planes.
        unsafe { list.CopyTextureRegion(&dst, 0, 0, 0, &src, None) };
        drop(ManuallyDrop::into_inner(src.pResource));
        drop(ManuallyDrop::into_inner(dst.pResource));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::capture::{Device, Image, Pixel, idd_push::direct_test_image};

    #[test]
    fn both_planes_require_the_exact_driver_conversion_and_resource_shape() {
        for (hdr, pixel, format) in [
            (false, Pixel::Bgra8, DXGI_FORMAT_NV12),
            (true, Pixel::RgbaF16, DXGI_FORMAT_P010),
        ] {
            let config = Negotiated {
                width: 1920,
                height: 1080,
                hdr,
                ..Default::default()
            };
            let values =
                crate::gpu_color::constants(&config, (1920, 1080, pixel), [100., 1.], None);
            let request = DirectRgb::new(values).unwrap();
            let desc = D3D12_RESOURCE_DESC {
                Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
                Width: 1920,
                Height: 1080,
                DepthOrArraySize: 1,
                MipLevels: 1,
                Format: format,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                ..Default::default()
            };
            assert!(matches_source(request, &values, &desc));
            for word in 0..values.len() {
                let mut changed = values;
                changed[word] ^= 1;
                assert!(!matches_source(request, &changed, &desc), "word {word}");
            }
            let corrupt: [fn(&mut D3D12_RESOURCE_DESC); 7] = [
                |d| d.Format = DXGI_FORMAT_B8G8R8A8_UNORM,
                |d| d.Dimension = D3D12_RESOURCE_DIMENSION_BUFFER,
                |d| d.Width += 2,
                |d| d.Height += 2,
                |d| d.DepthOrArraySize += 1,
                |d| d.MipLevels += 1,
                |d| d.SampleDesc.Count += 1,
            ];
            for change in corrupt {
                let mut bad = desc;
                change(&mut bad);
                assert!(!matches_source(request, &values, &bad));
            }
        }
    }

    #[test]
    #[ignore = "requires shared D3D11/D3D12 NV12 and P010"]
    fn gpu_direct_yuv_reuses_private_targets_only_after_release() -> Result<()> {
        let _com = crate::capture::ComGuard::new()?;
        let gpu = Device::new("")?;
        let compute = Compute::for_device(&gpu.device)?;
        for (hdr, pixel, red) in [
            (false, Pixel::Bgra8, &[0, 0, 255, 255][..]),
            (true, Pixel::RgbaF16, &[0, 60, 0, 0, 0, 0, 0, 60][..]),
        ] {
            let config = Negotiated {
                width: 64,
                height: 32,
                hdr,
                ..Default::default()
            };
            let mut converter = Converter::new(compute.clone(), 64, 32, hdr)?;
            converter.set_max_targets(1);
            converter.values =
                crate::gpu_color::constants(&config, (64, 32, pixel), [100., 1.], None);
            let request = DirectRgb::new(converter.values).unwrap();
            let image = direct_test_image(&gpu, compute.clone(), request)?;
            let ring = compute.open(&image.texture)?;
            let render = |converter: &mut Converter, color: &[u8]| -> Result<Converted> {
                let rgb = GpuImage::upload_settled(
                    &gpu,
                    &Image {
                        pixel,
                        width: 64,
                        height: 32,
                        captured: std::time::Instant::now(),
                        stride: 64 * color.len(),
                        bytes: color.repeat(64 * 32),
                    },
                )?;
                let converted =
                    converter.convert(&compute.open(&rgb.texture)?, format(pixel), None, &rgb)?;
                converted.wait()?;
                Ok(converted)
            };

            // Put a red reference into the shared ring. Write black into the
            // sole private target so a missing Y or UV copy cannot go unnoticed.
            let reference = render(&mut converter, red)?;
            let expected = readback::picture(&compute, &reference.texture)?;
            // SAFETY: identical YUV textures in COMMON. The simultaneous
            // ring write decays to COMMON. Wait before freeing the list.
            unsafe {
                let kind = D3D12_COMMAND_LIST_TYPE_COMPUTE;
                let allocator: ID3D12CommandAllocator =
                    compute.device.CreateCommandAllocator(kind)?;
                let list: ID3D12GraphicsCommandList = compute
                    .device
                    .CreateCommandList(0, kind, &allocator, None)?;
                copy_planes(&list, &reference.texture, &ring);
                list.Close()?;
                if let Err(error) = compute.execute(&list).and_then(|value| compute.wait(value)) {
                    // A failed signal does not undo the preceding submission.
                    let mut work = RetainedWork::new(&compute, &compute.queue);
                    work.keep(&allocator);
                    work.keep(&list);
                    work.keep(reference.texture.as_ref());
                    work.keep(&ring);
                    work.finish(&compute);
                    return Err(error);
                }
            }
            drop(reference);
            let held = render(&mut converter, &[0; 8][..red.len()])?;
            let old = readback::picture(&compute, &held.texture)?;
            let uv = 64 * 32 * if hdr { 2 } else { 1 };
            anyhow::ensure!(
                old[..uv] != expected[..uv] && old[uv..] != expected[uv..],
                "reference pictures must differ on both planes"
            );
            let key = held.texture.as_raw();
            let value = held.value;
            let convert = |c: &mut Converter| c.convert(&ring, format(pixel), None, &image);
            assert!(convert(&mut converter).is_err());
            drop(held);

            converter.values[7] ^= 1;
            assert!(convert(&mut converter).is_err());
            converter.values[7] ^= 1;
            let before = Arc::strong_count(&image.texture);
            let copied = convert(&mut converter)?;
            assert_eq!(Arc::strong_count(&image.texture), before + 1);
            copied.wait()?;
            converter.release_completed();
            assert_eq!(Arc::strong_count(&image.texture), before);
            assert_eq!(copied.texture.as_raw(), key);
            assert_ne!(copied.texture.as_raw(), ring.as_raw());
            assert!(copied.value > value);
            anyhow::ensure!(
                readback::picture(&compute, &copied.texture)? == expected,
                "YUV differs for {pixel:?}"
            );
        }
        Ok(())
    }
}
