//! CUDA external memory and optional semaphore setup for one pooled target.

use super::*;

impl Driver {
    pub(super) fn import(
        &self,
        shared: &Shared,
        width: u32,
        rows: u32,
        context: &Rc<Context>,
    ) -> Result<Imported> {
        let mut source = CUDA_EXTERNAL_MEMORY_HANDLE_DESC {
            type_: CUexternalMemoryHandleType_enum_CU_EXTERNAL_MEMORY_HANDLE_TYPE_D3D12_RESOURCE,
            size: shared.bytes,
            flags: DEDICATED,
            ..Default::default()
        };
        source.handle.win32.handle = shared.handle.0;
        let layout = CUDA_EXTERNAL_MEMORY_MIPMAPPED_ARRAY_DESC {
            arrayDesc: CUDA_ARRAY3D_DESCRIPTOR {
                Width: width as usize,
                Height: rows as usize,
                Format: CUarray_format_enum_CU_AD_FORMAT_UNSIGNED_INT16,
                NumChannels: 1,
                ..Default::default()
            },
            numLevels: 1,
            ..Default::default()
        };
        let mut imported = Imported {
            driver: *self,
            buffer: None,
            _resource: shared.resource.clone(),
            memory: ptr::null_mut(),
            mipmap: ptr::null_mut(),
            array: ptr::null_mut(),
            semaphore: None,
            _handle: shared._owner.clone(),
            _fence_handle: shared.fence.as_ref().and_then(|fence| fence._owner.clone()),
            last_fence: RefCell::new(None),
            queued: Cell::new(false),
        };
        let result: Result<()> = (|| {
            let mut actual = CUDA_ARRAY3D_DESCRIPTOR::default();
            // SAFETY: the caller's context is current, and all descriptors and outputs are live
            // through each call. An output is taken over only from a call that succeeded.
            unsafe {
                let mut memory = ptr::null_mut();
                check((self.import)(&mut memory, &source), "import D3D12 resource")?;
                ensure!(!memory.is_null(), "CUDA returned no external memory");
                imported.memory = memory;
                if shared.linear {
                    let map = self
                        .buffer
                        .context("cuExternalMemoryGetMappedBuffer unavailable")?;
                    let desc = CUDA_EXTERNAL_MEMORY_BUFFER_DESC {
                        size: u64::from(crate::compute::linear_pitch(width)) * u64::from(rows),
                        ..Default::default()
                    };
                    let mut pointer = 0;
                    check(map(&mut pointer, memory, &desc), "map shared D3D12 buffer")?;
                    ensure!(pointer != 0, "CUDA returned no buffer");
                    imported.buffer = Some(pointer);
                } else {
                    let mut mipmap = ptr::null_mut();
                    check(
                        (self.map)(&mut mipmap, memory, &layout),
                        "map D3D12 texture",
                    )?;
                    ensure!(!mipmap.is_null(), "CUDA returned no mipmapped array");
                    imported.mipmap = mipmap;
                    check(
                        (self.level)(&mut imported.array, mipmap, 0),
                        "resolve D3D12 texture",
                    )?;
                    ensure!(!imported.array.is_null(), "CUDA returned no array");
                    check(
                        (self.describe)(&mut actual, imported.array),
                        "describe D3D12 texture",
                    )?;
                    ensure!(
                        actual.Width == width as usize
                            && actual.Height == rows as usize
                            && actual.Depth == 0
                            && actual.Format == layout.arrayDesc.Format
                            && actual.NumChannels == 1,
                        "CUDA sees another layout than the 4:4:4 picture's"
                    );
                }
            }
            if let (Some(api), Some(fence)) = (self.semaphores, shared.fence.as_ref())
                && let Some(handle) = fence.handle
                && !handle.is_invalid()
            {
                let mut desc = CUDA_EXTERNAL_SEMAPHORE_HANDLE_DESC {
                    type_: CUexternalSemaphoreHandleType_enum_CU_EXTERNAL_SEMAPHORE_HANDLE_TYPE_D3D12_FENCE,
                    flags: 0,
                    ..Default::default()
                };
                desc.handle.win32.handle = handle.0;
                let mut sem = ptr::null_mut();
                // SAFETY: the caller's context is current, `handle` is an open shared D3D12 fence
                // handle kept alive by `_fence_handle`, and `desc`/`sem` are live locals.
                let status = unsafe { (api.import)(&mut sem, &desc) };
                if status == 0 && !sem.is_null() {
                    imported.semaphore = Some(sem);
                } else if fence.d3d12.is_some() {
                    tracing::debug!(
                        status,
                        "CUDA D3D12 fence semaphore import unavailable; falling back to CPU fence wait"
                    );
                } else {
                    check(status, "import D3D12 fence semaphore")?;
                    bail!("CUDA returned no external semaphore");
                }
            }
            Ok(())
        })();
        if let Err(error) = result {
            if let Err(cleanup) = imported.close(context) {
                tracing::error!(%cleanup, "CUDA retained a partially imported 4:4:4 picture");
            }
            return Err(error);
        }
        Ok(imported)
    }
}
