//! Copies buffers and converted pictures back from the compute device, for tests.

use super::*;

/// What `copy` puts into a buffer of `size` bytes, after waiting for the GPU.
fn copied(
    compute: &Compute,
    size: u64,
    copy: impl FnOnce(&ID3D12GraphicsCommandList, &ID3D12Resource),
) -> Result<Vec<u8>> {
    let buffer = focus_buffer(
        &compute.device,
        D3D12_HEAP_TYPE_READBACK,
        size,
        D3D12_RESOURCE_STATE_COPY_DEST,
    )?;
    // SAFETY: The copy is waited for before Map, and the slice stays inside the mapped buffer of
    // `size` bytes until Unmap.
    unsafe {
        let allocator: ID3D12CommandAllocator = compute
            .device
            .CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_COMPUTE)?;
        let list: ID3D12GraphicsCommandList = compute.device.CreateCommandList(
            0,
            D3D12_COMMAND_LIST_TYPE_COMPUTE,
            &allocator,
            None,
        )?;
        copy(&list, &buffer);
        list.Close()?;
        compute.wait(compute.execute(&list)?)?;
        let mut mapped = std::ptr::null_mut();
        buffer.Map(0, None, Some(&mut mapped))?;
        let bytes = std::slice::from_raw_parts(mapped.cast::<u8>(), size as usize).to_vec();
        buffer.Unmap(0, None);
        Ok(bytes)
    }
}

/// The first `size` bytes of `source`.
pub(crate) fn buffer(compute: &Compute, source: &ID3D12Resource, size: u64) -> Result<Vec<u8>> {
    copied(compute, size, |list, target| {
        // SAFETY: Both buffers are live and at least `size` bytes long.
        unsafe { list.CopyBufferRegion(target, 0, source, 0, size) };
    })
}

/// An NV12, P010, AYUV or stacked 10-bit 4:4:4 picture as stored: each plane row by row, without the rows' padding.
pub(crate) fn picture(compute: &Compute, picture: &ID3D12Resource) -> Result<Vec<u8>> {
    // SAFETY: `picture` is a live resource.
    let desc = unsafe { picture.GetDesc() };
    let (planes, pixel_bytes) = match desc.Format {
        DXGI_FORMAT_NV12 => (2, 1),
        DXGI_FORMAT_AYUV => (1, 4),
        DXGI_FORMAT_R16_UINT => (1, 2),
        _ => (2, 2),
    };
    let mut layouts = [D3D12_PLACED_SUBRESOURCE_FOOTPRINT::default(); 2];
    let mut size = 0u64;
    // SAFETY: `layouts` holds an entry for each of the planes asked for.
    unsafe {
        compute.device.GetCopyableFootprints(
            &desc,
            0,
            planes,
            0,
            Some(layouts.as_mut_ptr()),
            None,
            None,
            Some(&mut size),
        );
    }
    let layouts = &layouts[..planes as usize];
    let bytes = copied(compute, size, |list, target| {
        for (plane, layout) in layouts.iter().enumerate() {
            let destination = D3D12_TEXTURE_COPY_LOCATION {
                pResource: std::mem::ManuallyDrop::new(Some(target.clone())),
                Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
                Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
                    PlacedFootprint: *layout,
                },
            };
            let source = D3D12_TEXTURE_COPY_LOCATION {
                pResource: std::mem::ManuallyDrop::new(Some(picture.clone())),
                Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
                Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
                    SubresourceIndex: plane as u32,
                },
            };
            // SAFETY: Both locations name live resources, and the buffer was sized for every
            // plane's footprint.
            unsafe { list.CopyTextureRegion(&destination, 0, 0, 0, &source, None) };
            drop(std::mem::ManuallyDrop::into_inner(destination.pResource));
            drop(std::mem::ManuallyDrop::into_inner(source.pResource));
        }
    })?;
    let mut rows = Vec::new();
    for (plane, layout) in layouts.iter().enumerate() {
        for y in 0..desc.Height as usize >> plane {
            let row = layout.Offset as usize + y * layout.Footprint.RowPitch as usize;
            rows.extend_from_slice(&bytes[row..][..desc.Width as usize * pixel_bytes]);
        }
    }
    Ok(rows)
}
