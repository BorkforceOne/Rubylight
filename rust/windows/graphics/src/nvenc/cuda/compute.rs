//! Import of a committed D3D12 shared texture, the stacked `R16_UINT` planes of a 10-bit 4:4:4
//! picture, into the pitched CUDA memory that NVENC reads. The caller has waited until D3D12 is
//! done with the texture, and keeps it and its NT handle until the call returns.

use super::*;
use anyhow::ensure;
use windows::Win32::Foundation::HANDLE;

#[cfg(test)]
pub(in crate::nvenc) mod tests;

/// `CUDA_EXTERNAL_MEMORY_DEDICATED` in cuda.h, which a D3D12 resource needs. The subset in
/// dynlink_cuda.h has the types but omits the macro.
const DEDICATED: u32 = 1;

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
    error.chain().any(|cause| cause.is::<StillRunning>())
}

// CUDAAPI is __stdcall on Windows, which is the C convention in 64-bit code.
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
}

/// A shared texture to read: its NT handle and how many bytes D3D12 allocated for it.
#[derive(Clone, Copy)]
pub(in crate::nvenc) struct Shared {
    pub handle: HANDLE,
    pub bytes: u64,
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
                driver: tests::DRIVER,
            });
        }
        let library = context.api._library.as_ref().context("no CUDA driver")?;
        // SAFETY: each symbol is declared with the CUDA driver API's signature, and `context`
        // keeps the DLL loaded for as long as this lives.
        let driver = unsafe {
            Driver {
                import: *library.get(b"cuImportExternalMemory\0")?,
                map: *library.get(b"cuExternalMemoryGetMappedMipmappedArray\0")?,
                level: *library.get(b"cuMipmappedArrayGetLevel\0")?,
                describe: *library.get(b"cuArray3DGetDescriptor_v2\0")?,
                sync: *library.get(b"cuStreamSynchronize\0")?,
                drain: *library.get(b"cuCtxSynchronize\0")?,
                unmap: *library.get(b"cuMipmappedArrayDestroy\0")?,
                destroy: *library.get(b"cuDestroyExternalMemory\0")?,
            }
        };
        Ok(Self {
            context: context.clone(),
            driver,
        })
    }

    /// `shared`, `width` samples wide and three times `height` rows tall, in new CUDA memory.
    pub(in crate::nvenc) fn input(&self, shared: Shared, width: u32, height: u32) -> Result<Input> {
        let rows = height.checked_mul(3).context("4:4:4 height overflow")?;
        let bytes = width.checked_mul(2).context("4:4:4 width overflow")?;
        ensure!(width != 0 && rows != 0, "an empty 4:4:4 picture");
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
        if let Err(error) = self.refresh(&input, shared) {
            if still_running(&error) {
                std::mem::forget(input);
            }
            return Err(error);
        }
        Ok(input)
    }

    /// Copies `shared` into `input`, which [`Self::input`] made and nothing reads now, and waits
    /// for the end of the copy. After [`StillRunning`] the caller must never free `input`.
    pub(in crate::nvenc) fn refresh(&self, input: &Input, shared: Shared) -> Result<()> {
        let bytes = input.width as usize * 2;
        ensure!(
            input.resource.is_null() && input.pointer != 0 && input.pitch as usize >= bytes,
            "not an imported 4:4:4 input"
        );
        ensure!(
            !shared.handle.is_invalid(),
            "no handle of the 4:4:4 picture"
        );
        ensure!(
            shared.bytes != u64::MAX && shared.bytes >= bytes as u64 * u64::from(input.rows),
            "D3D12 allocated {} bytes for a larger 4:4:4 picture",
            shared.bytes
        );
        let copy = self.context.api.copy_async.context("no CUDA stream copy")?;
        let stream = self.context.io_stream();
        let _guard = self.context.enter()?;
        let mut mapping = self.driver.mapping(shared, input.width, input.rows)?;
        let transfer = CUDA_MEMCPY2D {
            srcMemoryType: CUmemorytype_enum_CU_MEMORYTYPE_ARRAY,
            srcArray: mapping.array,
            dstMemoryType: CUmemorytype_enum_CU_MEMORYTYPE_DEVICE,
            dstDevice: input.pointer,
            dstPitch: input.pitch as usize,
            WidthInBytes: bytes,
            Height: input.rows as usize,
            ..Default::default()
        };
        // Even a refused call can report the error of an earlier one, so the wait comes either way.
        // SAFETY: the context is current. The array lives in `mapping` and the destination in
        // `input`, both until the copy has ended or for good. `stream` is the session's.
        let (copied, synced, ended) = unsafe {
            let copied = copy(&transfer, stream);
            let synced = (self.driver.sync)(stream);
            (copied, synced, synced == 0 || (self.driver.drain)() == 0)
        };
        if !ended {
            std::mem::forget(mapping);
            return Err(StillRunning.into());
        }
        check(copied, "copy imported 4:4:4 picture")?;
        check(synced, "wait for the imported 4:4:4 picture")?;
        mapping.close()
    }
}

/// An imported texture as a CUDA array.
struct Mapping<'a> {
    driver: &'a Driver,
    memory: CUexternalMemory,
    mipmap: CUmipmappedArray,
    /// Level zero of `mipmap`, which owns it.
    array: CUarray,
}

impl Driver {
    fn mapping(&self, shared: Shared, width: u32, rows: u32) -> Result<Mapping<'_>> {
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
        let mut mapping = Mapping {
            driver: self,
            memory: ptr::null_mut(),
            mipmap: ptr::null_mut(),
            array: ptr::null_mut(),
        };
        let mut actual = CUDA_ARRAY3D_DESCRIPTOR::default();
        // SAFETY: the caller's context is current, and all descriptors and outputs are live through
        // each call. An output is taken over only from a call that succeeded.
        unsafe {
            let mut memory = ptr::null_mut();
            check((self.import)(&mut memory, &source), "import D3D12 texture")?;
            ensure!(!memory.is_null(), "CUDA returned no external memory");
            mapping.memory = memory;
            let mut mipmap = ptr::null_mut();
            check(
                (self.map)(&mut mipmap, memory, &layout),
                "map D3D12 texture",
            )?;
            ensure!(!mipmap.is_null(), "CUDA returned no mipmapped array");
            mapping.mipmap = mipmap;
            check(
                (self.level)(&mut mapping.array, mipmap, 0),
                "resolve D3D12 texture",
            )?;
            ensure!(!mapping.array.is_null(), "CUDA returned no array");
            check(
                (self.describe)(&mut actual, mapping.array),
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
        Ok(mapping)
    }
}

impl Mapping<'_> {
    fn close(&mut self) -> Result<()> {
        // Each is taken once. The memory stays if its array could not go.
        let memory = std::mem::take(&mut self.memory);
        let mipmap = std::mem::take(&mut self.mipmap);
        // SAFETY: the caller's context is still current, and no copy uses either object.
        unsafe {
            if !mipmap.is_null() {
                check((self.driver.unmap)(mipmap), "unmap D3D12 texture")?;
            }
            if !memory.is_null() {
                check((self.driver.destroy)(memory), "release D3D12 texture")?;
            }
        }
        Ok(())
    }
}

impl Drop for Mapping<'_> {
    fn drop(&mut self) {
        if let Err(error) = self.close() {
            tracing::error!(%error, "CUDA kept an imported picture");
        }
    }
}
