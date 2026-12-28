//! Import of a committed D3D12 shared texture, the stacked `R16_UINT` planes of a 10-bit 4:4:4
//! picture, into the pitched CUDA memory that NVENC reads.
//!
//! Each pooled D3D12 texture and its shared completion fence are imported once into the matching
//! [`Input`], so steady-state frames only enqueue `cuWaitExternalSemaphoresAsync` (or a bounded
//! CPU fence wait when external semaphores are unavailable) followed by `cuMemcpy2DAsync_v2` on
//! NVENC's bound IO stream. Teardown waits for any queued copy to finish before destroying the
//! CUDA mappings and device memory.

use super::*;
use crate::compute::wait_fence_until;
use anyhow::ensure;
use std::{
    cell::RefCell,
    os::windows::io::OwnedHandle,
    time::{Duration, Instant},
};
use windows::Win32::{Foundation::HANDLE, Graphics::Direct3D12::ID3D12Fence};

#[cfg(test)]
pub(in crate::nvenc) mod tests;

/// `CUDA_EXTERNAL_MEMORY_DEDICATED` in cuda.h, which a D3D12 resource needs. The subset in
/// dynlink_cuda.h has the types but omits the macro.
const DEDICATED: u32 = 1;

/// How long a CPU fallback or teardown wait on a D3D12 conversion fence may block before
/// declaring the compute queue stuck.
const FENCE_LIMIT: Duration = Duration::from_millis(500);

/// A copy that failed and could not be shown to have ended. What CUDA may still write to or read
/// from was given up for good, and the caller must do the same with the texture and its handle.
#[derive(Debug)]
pub(in crate::nvenc) struct StillRunning;

impl std::fmt::Display for StillRunning {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("the copy of a picture into CUDA memory did not end")
    }
}

impl std::error::Error for StillRunning {}

pub(in crate::nvenc) fn still_running(error: &anyhow::Error) -> bool {
    error.is::<StillRunning>() || error.chain().any(|cause| cause.is::<StillRunning>())
}

// CUDAAPI is __stdcall on Windows, which is the C convention in 64-bit code.
#[derive(Clone, Copy)]
struct SemaphoreApi {
    import: unsafe extern "C" fn(
        *mut CUexternalSemaphore,
        *const CUDA_EXTERNAL_SEMAPHORE_HANDLE_DESC,
    ) -> CUresult,
    wait: unsafe extern "C" fn(
        *const CUexternalSemaphore,
        *const CUDA_EXTERNAL_SEMAPHORE_WAIT_PARAMS,
        u32,
        CUstream,
    ) -> CUresult,
    destroy: unsafe extern "C" fn(CUexternalSemaphore) -> CUresult,
}

#[derive(Clone, Copy)]
struct Driver {
    import: unsafe extern "C" fn(
        *mut CUexternalMemory,
        *const CUDA_EXTERNAL_MEMORY_HANDLE_DESC,
    ) -> CUresult,
    map: unsafe extern "C" fn(
        *mut CUmipmappedArray,
        CUexternalMemory,
        *const CUDA_EXTERNAL_MEMORY_MIPMAPPED_ARRAY_DESC,
    ) -> CUresult,
    level: unsafe extern "C" fn(*mut CUarray, CUmipmappedArray, u32) -> CUresult,
    describe: unsafe extern "C" fn(*mut CUDA_ARRAY3D_DESCRIPTOR, CUarray) -> CUresult,
    sync: unsafe extern "C" fn(CUstream) -> CUresult,
    drain: unsafe extern "C" fn() -> CUresult,
    unmap: unsafe extern "C" fn(CUmipmappedArray) -> CUresult,
    destroy: unsafe extern "C" fn(CUexternalMemory) -> CUresult,
    semaphores: Option<SemaphoreApi>,
}

/// A shared D3D12 fence and value that CUDA waits on before copying a converted texture.
#[derive(Clone)]
pub(in crate::nvenc) struct SharedFence {
    /// NT handle from `ID3D12Device::CreateSharedHandle`, or `None` when sharing was unavailable.
    pub handle: Option<HANDLE>,
    /// Keeps `handle` open for as long as any importer or slot holds this fence.
    pub _owner: Option<Arc<OwnedHandle>>,
    /// Live D3D12 fence for CPU fallback (`wait_fence_until`) and bounded teardown checks.
    pub d3d12: Option<ID3D12Fence>,
    /// Fence value signaled after the compute pass wrote the texture.
    pub value: u64,
}

/// A shared texture to read: its NT handle, allocation size, and optional D3D12 completion fence.
#[derive(Clone)]
pub(in crate::nvenc) struct Shared {
    pub handle: HANDLE,
    /// Keeps `handle` open for as long as any importer or slot holds this `Shared`.
    /// `None` only for synthetic handles in fake-driver tests.
    pub _owner: Option<Arc<OwnedHandle>>,
    pub bytes: u64,
    pub fence: Option<SharedFence>,
}

/// Cached CUDA external memory (and optional D3D12 fence semaphore) for one pooled D3D12 texture.
pub(super) struct Imported {
    driver: Driver,
    memory: CUexternalMemory,
    mipmap: CUmipmappedArray,
    /// Level zero of `mipmap`, which owns it.
    array: CUarray,
    semaphore: Option<CUexternalSemaphore>,
    _handle: Option<Arc<OwnedHandle>>,
    _fence_handle: Option<Arc<OwnedHandle>>,
    /// Latest D3D12 fence + value waited on GPU-side, checked before teardown sync so a hung
    /// compute queue never deadlocks `cuStreamSynchronize`.
    last_fence: RefCell<Option<(ID3D12Fence, u64)>>,
    /// True while an async copy may still be in flight on NVENC's IO stream.
    copied: Cell<bool>,
}

impl Imported {
    /// Whether GPU D3D12 external fence semaphore synchronization is active for this mapping.
    #[cfg(test)]
    pub(super) fn uses_semaphore(&self) -> bool {
        self.semaphore.is_some()
    }

    fn wait_last_fence(&self) -> bool {
        let Some((fence, value)) = self.last_fence.borrow().clone() else {
            return true;
        };
        // SAFETY: `fence` is a live D3D12 fence kept alive by this `Imported`.
        let completed = unsafe { fence.GetCompletedValue() };
        if completed != u64::MAX && completed >= value {
            return true;
        }
        wait_fence_until(&fence, value, Instant::now() + FENCE_LIMIT).is_ok()
    }

    fn sync_stream(&self, stream: CUstream) -> bool {
        // SAFETY: the caller holds the owning CUDA context current and `stream` is its IO stream.
        unsafe { (self.driver.sync)(stream) == 0 || (self.driver.drain)() == 0 }
    }

    /// Ensure any queued GPU copy on `stream` has finished, then release all imported CUDA
    /// handles. Must be called with the owning CUDA context current. Returns [`StillRunning`] if
    /// completion cannot be proved; the caller must then leak both `self` and the target buffer.
    pub(super) fn close(&mut self, stream: CUstream) -> Result<()> {
        if self.copied.get() {
            let ended = self.wait_last_fence() && self.sync_stream(stream);
            if !ended {
                return Err(StillRunning.into());
            }
            self.copied.set(false);
        }
        let semaphore = self.semaphore.take();
        let mipmap = std::mem::take(&mut self.mipmap);
        let memory = std::mem::take(&mut self.memory);
        self.array = ptr::null_mut();
        let mut first_error = None;
        // SAFETY: the caller's context is current, and no copy still reads `mipmap`/`memory` or
        // waits on `semaphore`.
        unsafe {
            if let (Some(sem), Some(api)) = (semaphore, self.driver.semaphores)
                && let Err(error) = check((api.destroy)(sem), "release D3D12 fence semaphore")
            {
                first_error.get_or_insert(error);
            }
            if !mipmap.is_null()
                && let Err(error) = check((self.driver.unmap)(mipmap), "unmap D3D12 texture")
            {
                // Keep `memory` alive if its array could not be unmapped.
                return Err(first_error.unwrap_or(error));
            }
            if !memory.is_null()
                && let Err(error) = check((self.driver.destroy)(memory), "release D3D12 texture")
            {
                first_error.get_or_insert(error);
            }
        }
        if let Some(error) = first_error {
            return Err(error);
        }
        Ok(())
    }

    /// Wait for any queued copy on `stream` to complete (used by test readbacks and failed
    /// `submit_frame` cleanup).
    pub(super) fn finish_copy(&self, stream: CUstream) -> Result<()> {
        if !self.copied.get() {
            return Ok(());
        }
        if !self.wait_last_fence() || !self.sync_stream(stream) {
            return Err(StillRunning.into());
        }
        self.copied.set(false);
        Ok(())
    }
}

pub(in crate::nvenc) struct Importer {
    context: Rc<Context>,
    driver: Driver,
}

impl Importer {
    pub(in crate::nvenc) fn new(context: &Rc<Context>) -> Result<Self> {
        ensure!(
            !context.io_stream().is_null() && context.api.copy_async.is_some(),
            "NVENC and CUDA share no stream in this driver"
        );
        #[cfg(test)]
        if context.api._library.is_none() {
            return Ok(Self {
                context: context.clone(),
                driver: tests::driver(),
            });
        }
        let library = context.api._library.as_ref().context("no CUDA driver")?;
        // SAFETY: each symbol is declared with the CUDA driver API's signature, and `context`
        // keeps the DLL loaded for as long as this lives.
        let driver = unsafe {
            let semaphores = match (
                library.get(b"cuImportExternalSemaphore\0"),
                library.get(b"cuWaitExternalSemaphoresAsync\0"),
                library.get(b"cuDestroyExternalSemaphore\0"),
            ) {
                (Ok(import), Ok(wait), Ok(destroy)) => Some(SemaphoreApi {
                    import: *import,
                    wait: *wait,
                    destroy: *destroy,
                }),
                _ => None,
            };
            Driver {
                import: *library.get(b"cuImportExternalMemory\0")?,
                map: *library.get(b"cuExternalMemoryGetMappedMipmappedArray\0")?,
                level: *library.get(b"cuMipmappedArrayGetLevel\0")?,
                describe: *library.get(b"cuArray3DGetDescriptor_v2\0")?,
                sync: *library.get(b"cuStreamSynchronize\0")?,
                drain: *library.get(b"cuCtxSynchronize\0")?,
                unmap: *library.get(b"cuMipmappedArrayDestroy\0")?,
                destroy: *library.get(b"cuDestroyExternalMemory\0")?,
                semaphores,
            }
        };
        Ok(Self {
            context: context.clone(),
            driver,
        })
    }

    fn validate_shared(shared: &Shared, bytes: usize, rows: u32) -> Result<()> {
        ensure!(
            !shared.handle.is_invalid(),
            "no handle of the 4:4:4 picture"
        );
        ensure!(
            shared.bytes != u64::MAX && shared.bytes >= bytes as u64 * u64::from(rows),
            "D3D12 allocated {} bytes for a larger 4:4:4 picture",
            shared.bytes
        );
        Ok(())
    }

    /// Imports `shared` (`width` samples wide and three times `height` rows tall) once into new
    /// pitched CUDA memory and enqueues the first GPU copy on NVENC's IO stream.
    pub(in crate::nvenc) fn input(&self, shared: Shared, width: u32, height: u32) -> Result<Input> {
        let rows = height.checked_mul(3).context("4:4:4 height overflow")?;
        let bytes = width.checked_mul(2).context("4:4:4 width overflow")?;
        ensure!(width != 0 && rows != 0, "an empty 4:4:4 picture");
        Self::validate_shared(&shared, bytes as usize, rows)?;
        let _guard = self.context.enter()?;
        let (mut pointer, mut pitch) = (0, 0);
        // SAFETY: the context is current and both outputs are live locals.
        let allocated = unsafe {
            (self.context.api.allocate)(&mut pointer, &mut pitch, bytes as usize, rows as usize, 16)
        };
        check(allocated, "allocate pitched 4:4:4 input")?;
        // Frees the memory from here on.
        let mut input = Input {
            context: self.context.clone(),
            _texture: None,
            lock: None,
            imported: None,
            resource: ptr::null_mut(),
            pointer,
            pitch: 0,
            width,
            rows,
            mapped: false,
        };
        input.pitch = pitch
            .try_into()
            .context("CUDA pitch exceeds the NVENC ABI")?;
        ensure!(
            pointer != 0 && input.pitch >= bytes && input.pitch.is_multiple_of(4),
            "invalid CUDA pitched allocation"
        );
        let imported = self.driver.import(&shared, width, rows)?;
        input.imported = Some(imported);
        if let Err(error) = self.copy_into(&input, shared.fence.as_ref()) {
            if still_running(&error) {
                std::mem::forget(input);
            }
            return Err(error);
        }
        Ok(input)
    }

    /// Enqueues a GPU copy from the cached external-memory mapping of `input` into its pitched
    /// CUDA buffer on NVENC's IO stream. After [`StillRunning`] the caller must never free `input`.
    pub(in crate::nvenc) fn refresh(&self, input: &Input, shared: Shared) -> Result<()> {
        let bytes = input.width as usize * 2;
        ensure!(
            input.resource.is_null()
                && input.pointer != 0
                && input.pitch as usize >= bytes
                && input.imported.is_some(),
            "not an imported 4:4:4 input"
        );
        Self::validate_shared(&shared, bytes, input.rows)?;
        self.copy_into(input, shared.fence.as_ref())
    }

    /// Wait for any queued copy on `input` after a failed NVENC submission so teardown can proceed
    /// without freeing active GPU memory.
    pub(in crate::nvenc) fn finish_copy(&self, input: &Input) -> Result<()> {
        let Some(imported) = input.imported.as_ref() else {
            return Ok(());
        };
        if !imported.copied.get() {
            return Ok(());
        }
        let _guard = self.context.enter().map_err(|error| {
            anyhow::Error::new(StillRunning).context(format!(
                "re-entering CUDA context after submit failure: {error:#}"
            ))
        })?;
        imported.finish_copy(self.context.io_stream())
    }

    fn copy_into(&self, input: &Input, fence: Option<&SharedFence>) -> Result<()> {
        let imported = input
            .imported
            .as_ref()
            .context("not an imported 4:4:4 input")?;
        let bytes = input.width as usize * 2;
        let copy = self.context.api.copy_async.context("no CUDA stream copy")?;
        let stream = self.context.io_stream();
        let _guard = self.context.enter()?;
        let mut waited = 0;
        let mut waited_gpu = false;
        if let Some(fence) = fence {
            if let (Some(sem), Some(api)) = (imported.semaphore, imported.driver.semaphores) {
                let mut params = CUDA_EXTERNAL_SEMAPHORE_WAIT_PARAMS::default();
                params.params.fence.value = fence.value;
                // SAFETY: the context is current, `sem` is a live imported D3D12 fence semaphore,
                // `params` is zeroed except `params.fence.value`, and `stream` is NVENC's IO
                // stream.
                waited = unsafe { (api.wait)(&sem, &params, 1, stream) };
                if waited == 0 {
                    waited_gpu = true;
                    *imported.last_fence.borrow_mut() =
                        fence.d3d12.clone().map(|d3d12| (d3d12, fence.value));
                }
            } else if let Some(d3d12) = fence.d3d12.as_ref() {
                wait_fence_until(d3d12, fence.value, Instant::now() + FENCE_LIMIT)
                    .context("waiting for the compute conversion")?;
                *imported.last_fence.borrow_mut() = None;
            }
        }
        let transfer = CUDA_MEMCPY2D {
            srcMemoryType: CUmemorytype_enum_CU_MEMORYTYPE_ARRAY,
            srcArray: imported.array,
            dstMemoryType: CUmemorytype_enum_CU_MEMORYTYPE_DEVICE,
            dstDevice: input.pointer,
            dstPitch: input.pitch as usize,
            WidthInBytes: bytes,
            Height: input.rows as usize,
            ..Default::default()
        };
        let copied = if waited == 0 {
            // SAFETY: the context is current. The array lives in `imported` and the destination
            // in `input`, both until `Input::drop` syncs `stream` (or for good on `StillRunning`).
            // `stream` is NVENC's bound IO stream so `nvEncEncodePicture` reads after this copy.
            unsafe { copy(&transfer, stream) }
        } else {
            0
        };
        if waited != 0 || copied != 0 {
            let fence_done = if waited_gpu {
                imported.wait_last_fence()
            } else {
                true
            };
            let ended = fence_done && imported.sync_stream(stream);
            if !ended {
                imported.copied.set(true);
                return Err(StillRunning.into());
            }
            imported.copied.set(false);
            check(waited, "wait for D3D12 conversion fence")?;
            check(copied, "copy imported 4:4:4 picture")?;
        }
        imported.copied.set(true);
        Ok(())
    }
}

impl Driver {
    fn import(&self, shared: &Shared, width: u32, rows: u32) -> Result<Imported> {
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
            memory: ptr::null_mut(),
            mipmap: ptr::null_mut(),
            array: ptr::null_mut(),
            semaphore: None,
            _handle: shared._owner.clone(),
            _fence_handle: shared.fence.as_ref().and_then(|fence| fence._owner.clone()),
            last_fence: RefCell::new(None),
            copied: Cell::new(false),
        };
        let result: Result<()> = (|| {
            let mut actual = CUDA_ARRAY3D_DESCRIPTOR::default();
            // SAFETY: the caller's context is current, and all descriptors and outputs are live
            // through each call. An output is taken over only from a call that succeeded.
            unsafe {
                let mut memory = ptr::null_mut();
                check((self.import)(&mut memory, &source), "import D3D12 texture")?;
                ensure!(!memory.is_null(), "CUDA returned no external memory");
                imported.memory = memory;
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
            }
            ensure!(
                actual.Width == width as usize
                    && actual.Height == rows as usize
                    && actual.Depth == 0
                    && actual.Format == layout.arrayDesc.Format
                    && actual.NumChannels == 1,
                "CUDA sees another layout than the 4:4:4 picture's"
            );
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
            let _ = imported.close(ptr::null_mut());
            return Err(error);
        }
        Ok(imported)
    }
}
