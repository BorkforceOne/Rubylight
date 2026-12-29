//! A driver double for the external-memory and external-semaphore calls, beside the one for the
//! rest of CUDA.

use super::*;
use crate::nvenc::cuda::tests as fake;

const NT: usize = 0xd312;
const FENCE_NT: usize = 0xf312;
const FENCE_VALUE: u64 = 7;

/// A picture the driver double takes, of any size up to 16 MiB, with a shared fence.
pub(in crate::nvenc) fn shared_with_fence(value: u64) -> Shared {
    Shared {
        linear: false,
        resource: None,
        handle: HANDLE(NT as _),
        _owner: None,
        bytes: 16 << 20,
        fence: Some(SharedFence {
            handle: Some(HANDLE(FENCE_NT as _)),
            _owner: None,
            d3d12: None,
            value,
        }),
    }
}

pub(in crate::nvenc) fn shared() -> Shared {
    shared_with_fence(FENCE_VALUE)
}

thread_local! {
    static OWNER: RefCell<Option<std::sync::Weak<OwnedHandle>>> = const { RefCell::new(None) };
    static REFUSE: Cell<&'static str> = const { Cell::new("") };
    static SHAPE: Cell<CUDA_ARRAY3D_DESCRIPTOR> = Cell::default();
    static ALLOW_SEMAPHORE: Cell<bool> = const { Cell::new(true) };
}

/// Has the call named `stage` fail on this thread, or none for "".
pub(in crate::nvenc) fn refuse(stage: &'static str) {
    REFUSE.set(stage);
}

/// Toggle whether the driver double exposes external-semaphore entry points.
pub(in crate::nvenc) fn set_semaphores(enabled: bool) {
    ALLOW_SEMAPHORE.set(enabled);
}

/// Every call needs the context current.
fn call(name: &'static str) -> CUresult {
    fake::with_fake(|f| {
        f.events.push(name);
        u32::from(
            f.pushes <= f.pops
                || REFUSE.get() == name
                || (REFUSE.get() == "drain" && matches!(name, "copy" | "sync")),
        )
    })
}

unsafe extern "C" fn import(
    out: *mut CUexternalMemory,
    desc: *const CUDA_EXTERNAL_MEMORY_HANDLE_DESC,
) -> CUresult {
    // SAFETY: the caller supplies live locals and initialized the Win32 union member.
    unsafe {
        let desc = &*desc;
        assert_eq!((desc.type_, desc.flags, desc.size), (5, 1, 16 << 20));
        assert_eq!(desc.handle.win32.handle as usize, NT);
        assert!(desc.handle.win32.name.is_null());
        assert_eq!(desc.reserved, [0; 16]);
        *out = ptr::without_provenance_mut(1);
    }
    call("import")
}
unsafe extern "C" fn map_buffer(
    out: *mut CUdeviceptr,
    memory: CUexternalMemory,
    desc: *const CUDA_EXTERNAL_MEMORY_BUFFER_DESC,
) -> CUresult {
    // SAFETY: the importer passes two live locals.
    unsafe {
        let desc = &*desc;
        assert_eq!((memory as usize, desc.offset, desc.flags), (1, 0, 0));
        assert_eq!(desc.reserved, [0; 16]);
        assert_eq!(desc.size, 256 * 3 * 64);
        *out = if REFUSE.get() == "null_buffer" {
            0
        } else {
            0x9000
        };
    }
    call("map_buffer")
}
unsafe extern "C" fn map(
    out: *mut CUmipmappedArray,
    memory: CUexternalMemory,
    desc: *const CUDA_EXTERNAL_MEMORY_MIPMAPPED_ARRAY_DESC,
) -> CUresult {
    // SAFETY: the caller supplies live locals.
    unsafe {
        let desc = &*desc;
        let array = desc.arrayDesc;
        assert_eq!((memory as usize, desc.offset, desc.numLevels), (1, 0, 1));
        assert_eq!(desc.reserved, [0; 16]);
        assert_eq!((array.Depth, array.Flags), (0, 0));
        assert_eq!((array.Format, array.NumChannels), (2, 1));
        SHAPE.set(array);
        *out = ptr::without_provenance_mut(2);
    }
    call("map")
}
unsafe extern "C" fn level(out: *mut CUarray, mipmap: CUmipmappedArray, index: u32) -> CUresult {
    assert_eq!((mipmap as usize, index), (2, 0));
    // SAFETY: the caller supplies a live local.
    unsafe { *out = ptr::without_provenance_mut(3) };
    call("level")
}
unsafe extern "C" fn describe(out: *mut CUDA_ARRAY3D_DESCRIPTOR, array: CUarray) -> CUresult {
    assert_eq!(array as usize, 3);
    let mut desc = SHAPE.get();
    match REFUSE.get() {
        "shape" => desc.Height = 0,
        "format" => desc.Format = 1,
        _ => {}
    }
    // SAFETY: the caller supplies a live local.
    unsafe { *out = desc };
    call("describe")
}
unsafe extern "C" fn import_sem(
    out: *mut CUexternalSemaphore,
    desc: *const CUDA_EXTERNAL_SEMAPHORE_HANDLE_DESC,
) -> CUresult {
    // SAFETY: the caller supplies live locals and initialized the Win32 union member.
    unsafe {
        let desc = &*desc;
        assert_eq!((desc.type_, desc.flags), (4, 0));
        assert_eq!(desc.handle.win32.handle as usize, FENCE_NT);
        assert!(desc.handle.win32.name.is_null());
        assert_eq!(desc.reserved, [0; 16]);
        *out = ptr::without_provenance_mut(5);
    }
    call("import_sem")
}
unsafe extern "C" fn wait_sem(
    sems: *const CUexternalSemaphore,
    params: *const CUDA_EXTERNAL_SEMAPHORE_WAIT_PARAMS,
    count: u32,
    stream: CUstream,
) -> CUresult {
    assert_eq!((count, stream as usize), (1, fake::FAKE_STREAM));
    // SAFETY: the caller supplies live locals for 1 semaphore.
    unsafe {
        assert_eq!(*sems as usize, 5);
        let params = &*params;
        assert!(params.params.fence.value > 0);
        assert_eq!(params.params.reserved, [0; 16]);
        assert_eq!(params.flags, 0);
        assert_eq!(params.reserved, [0; 16]);
    }
    call("wait_sem")
}
unsafe extern "C" fn destroy_sem(sem: CUexternalSemaphore) -> CUresult {
    assert_eq!(sem as usize, 5);
    call("destroy_sem")
}
unsafe extern "C" fn sync(stream: CUstream) -> CUresult {
    assert_eq!(stream as usize, fake::FAKE_STREAM);
    call("sync")
}
unsafe extern "C" fn drain() -> CUresult {
    call("drain")
}
unsafe extern "C" fn unmap(mipmap: CUmipmappedArray) -> CUresult {
    assert_eq!(mipmap as usize, 2);
    call("unmap")
}
pub(in crate::nvenc) fn watch_owner(owner: &Arc<OwnedHandle>) {
    OWNER.replace(Some(Arc::downgrade(owner)));
}

unsafe extern "C" fn destroy(memory: CUexternalMemory) -> CUresult {
    assert_eq!(memory as usize, 1);
    if let Some(owner) = OWNER.take() {
        assert!(
            owner.upgrade().is_some(),
            "backing handle released before external memory"
        );
    }
    call("destroy")
}

pub(super) fn driver() -> Driver {
    Driver {
        import,
        buffer: Some(map_buffer),
        map,
        level,
        describe,
        sync,
        drain,
        unmap,
        destroy,
        semaphores: ALLOW_SEMAPHORE.get().then_some(SemaphoreApi {
            import: import_sem,
            wait: wait_sem,
            destroy: destroy_sem,
        }),
    }
}

/// CUDA memory for a picture of 17x2, and the copy into it.
unsafe extern "C" fn allocate(
    out: *mut CUdeviceptr,
    pitch: *mut usize,
    bytes: usize,
    rows: usize,
    alignment: u32,
) -> CUresult {
    assert_eq!((bytes, rows, alignment), (34, 6, 16));
    // SAFETY: the caller supplies live locals.
    unsafe {
        *out = 4;
        *pitch = if REFUSE.get() == "pitch" { 35 } else { 128 };
    }
    call("allocate")
}
unsafe extern "C" fn copy(desc: *const CUDA_MEMCPY2D, stream: CUstream) -> CUresult {
    // SAFETY: the caller supplies a live local.
    let desc = unsafe { &*desc };
    assert_eq!(stream as usize, fake::FAKE_STREAM);
    assert_eq!((desc.srcMemoryType, desc.srcArray as usize), (3, 3));
    assert_eq!((desc.dstMemoryType, desc.dstDevice), (2, 4));
    assert_eq!(
        (desc.dstPitch, desc.WidthInBytes, desc.Height),
        (128, 34, 6)
    );
    call("copy")
}
fn importer() -> Importer {
    fake::reset();
    refuse("");
    set_semaphores(true);
    let mut context = fake::fake_context(true);
    let api = Arc::get_mut(&mut Rc::get_mut(&mut context).unwrap().api).unwrap();
    api.allocate = allocate;
    api.copy_async = Some(copy);
    context.mark_stream_bound();
    Importer::new(&context).unwrap()
}
/// The calls since the last time, after which the context is current nowhere.
fn calls() -> String {
    fake::with_fake(|f| {
        assert_eq!(f.pushes, f.pops);
        std::mem::take(&mut f.events).join(" ")
    })
}

/// The memory of an [`Input`] as NVENC sees it, its rows without padding.
pub(in crate::nvenc) fn readback(input: &Input) -> Result<Vec<u16>> {
    let mut samples = vec![0u16; (input.width * input.rows) as usize];
    let bytes = input.width as usize * 2;
    let transfer = CUDA_MEMCPY2D {
        srcMemoryType: CUmemorytype_enum_CU_MEMORYTYPE_DEVICE,
        srcDevice: input.pointer,
        srcPitch: input.pitch as usize,
        dstMemoryType: CUmemorytype_enum_CU_MEMORYTYPE_HOST,
        dstHost: samples.as_mut_ptr().cast(),
        dstPitch: bytes,
        WidthInBytes: bytes,
        Height: input.rows as usize,
        ..Default::default()
    };
    let _guard = input.context.enter()?;
    if let Some(imported) = input.imported.as_ref() {
        // `io_stream` is `CU_STREAM_NON_BLOCKING`; synchronize it before reading back on stream 0.
        imported.finish_copy(input.context.io_stream())?;
    }
    // SAFETY: the context is current, and `samples` holds every row until the call returns.
    let copied = unsafe { (input.context.api.copy)(&transfer) };
    check(copied, "read an input back")?;
    Ok(samples)
}

#[test]
fn a_picture_is_imported_once_and_refreshed_without_per_frame_sync_or_reimport() -> Result<()> {
    let importer = importer();
    let input = importer.input(shared(), 17, 2)?;
    assert!(input.resource.is_null() && !input.mapped);
    assert_eq!((input.pointer, input.pitch), (4, 128));
    assert_eq!(
        calls(),
        "allocate import map level describe import_sem wait_sem copy"
    );
    importer.refresh(&input, shared_with_fence(8))?;
    assert_eq!(calls(), "wait_sem copy");
    importer.refresh(&input, shared_with_fence(9))?;
    assert_eq!(calls(), "wait_sem copy");
    drop(input);
    assert_eq!(calls(), "sync destroy_sem unmap destroy free");
    Ok(())
}

#[test]
fn shared_buffers_require_a_mapping_and_a_fence_and_retain_unfinished_waits() -> Result<()> {
    let mut importer = importer();
    let shared = Shared {
        linear: true,
        ..shared()
    };
    let map = importer.driver.buffer.take();
    assert!(importer.input(shared.clone(), 64, 64).is_err());
    assert_eq!(calls(), "import destroy");
    importer.driver.buffer = map;
    refuse("null_buffer");
    assert!(importer.input(shared.clone(), 64, 64).is_err());
    assert_eq!(calls(), "import map_buffer destroy");
    refuse("");
    let input = importer.input(shared.clone(), 64, 64)?;
    assert_eq!(calls(), "import map_buffer import_sem");
    assert!(
        importer
            .refresh(
                &input,
                Shared {
                    fence: None,
                    ..shared.clone()
                }
            )
            .is_err()
    );
    assert_eq!(calls(), "");
    importer.refresh(&input, shared)?;
    assert_eq!(calls(), "wait_sem");
    refuse("drain");
    drop(input);
    assert_eq!(calls(), "sync drain");
    refuse("");
    Ok(())
}

#[test]
fn every_refusal_gives_back_what_was_taken_so_far() {
    for (stage, expected) in [
        ("import", "import"),
        ("map", "import map destroy"),
        ("level", "import map level unmap destroy"),
        ("describe", "import map level describe unmap destroy"),
        ("shape", "import map level describe unmap destroy"),
        ("format", "import map level describe unmap destroy"),
        (
            "import_sem",
            "import map level describe import_sem unmap destroy",
        ),
        (
            "wait_sem",
            "import map level describe import_sem wait_sem sync destroy_sem unmap destroy",
        ),
        (
            "copy",
            "import map level describe import_sem wait_sem copy sync destroy_sem unmap destroy",
        ),
        // CUDA may still use both sides, so neither goes.
        (
            "drain",
            "import map level describe import_sem wait_sem copy sync drain",
        ),
    ] {
        let importer = importer();
        refuse(stage);
        let error = importer.input(shared(), 17, 2).err().expect(stage);
        assert_eq!(still_running(&error), stage == "drain", "{stage}");
        let freed = if stage == "drain" { "" } else { " free" };
        assert_eq!(calls(), format!("allocate {expected}{freed}"), "{stage}");
        refuse("");
    }
    for (stage, expected) in [
        ("wait_sem", "wait_sem sync"),
        ("copy", "wait_sem copy sync"),
        ("drain", "wait_sem copy sync drain"),
    ] {
        let importer = importer();
        let input = importer.input(shared(), 17, 2).unwrap();
        calls();
        refuse(stage);
        let error = importer.refresh(&input, shared_with_fence(8)).unwrap_err();
        assert_eq!(still_running(&error), stage == "drain", "{stage}");
        assert_eq!(calls(), expected, "{stage}");
        refuse("");
        if stage == "drain" {
            std::mem::forget(input);
        } else {
            drop(input);
            assert_eq!(calls(), "destroy_sem unmap destroy free", "{stage}");
        }
    }
    for (stage, expected) in [("allocate", "allocate"), ("pitch", "allocate free")] {
        let importer = importer();
        refuse(stage);
        assert!(importer.input(shared(), 17, 2).is_err(), "{stage}");
        assert_eq!(calls(), expected, "{stage}");
        refuse("");
    }
}

#[test]
fn missing_semaphore_symbols_still_cache_the_mapping_and_copy_async() -> Result<()> {
    fake::reset();
    refuse("");
    set_semaphores(false);
    let mut context = fake::fake_context(true);
    let api = Arc::get_mut(&mut Rc::get_mut(&mut context).unwrap().api).unwrap();
    api.allocate = allocate;
    api.copy_async = Some(copy);
    context.mark_stream_bound();
    let importer = Importer::new(&context)?;
    let input = importer.input(shared(), 17, 2)?;
    assert_eq!(calls(), "allocate import map level describe copy");
    importer.refresh(&input, shared_with_fence(8))?;
    assert_eq!(calls(), "copy");
    drop(input);
    assert_eq!(calls(), "sync unmap destroy free");
    set_semaphores(true);
    Ok(())
}

#[test]
fn nonsense_never_reaches_the_driver() {
    fake::reset();
    // NVENC did not take the stream, so nothing would order its reads behind the copy.
    assert!(Importer::new(&fake::fake_context(true)).is_err());
    assert!(Importer::new(&fake::fake_context(false)).is_err());
    let importer = importer();
    for (width, height) in [(0, 2), (17, 0), (u32::MAX, 2), (17, u32::MAX)] {
        assert!(importer.input(shared(), width, height).is_err());
    }
    assert_eq!(calls(), "");
    let input = importer.input(shared(), 17, 2).unwrap();
    calls();
    for bad in [
        Shared {
            handle: HANDLE::default(),
            ..shared()
        },
        // One byte short of 34 bytes in 6 rows, and D3D12's answer for a refused description.
        Shared {
            bytes: 203,
            ..shared()
        },
        Shared {
            bytes: u64::MAX,
            ..shared()
        },
    ] {
        assert!(importer.refresh(&input, bad).is_err());
    }
    assert_eq!(calls(), "");
}

#[test]
fn finish_copy_reports_still_running_when_context_enter_fails() -> Result<()> {
    // Also verify `still_running` matches `anyhow::Context::context(StillRunning)` directly.
    assert!(still_running(
        &anyhow::anyhow!("enter failed").context(StillRunning)
    ));
    unsafe extern "C" fn fail_push(_: CUcontext) -> CUresult {
        1
    }
    fake::reset();
    refuse("");
    set_semaphores(true);
    let mut context = fake::fake_context(true);
    {
        let api = Arc::get_mut(&mut Rc::get_mut(&mut context).unwrap().api).unwrap();
        api.allocate = allocate;
        api.copy_async = Some(copy);
    }
    context.mark_stream_bound();
    let importer = Importer::new(&context)?;
    let input = importer.input(shared(), 17, 2)?;
    drop(importer);
    let mut failing_ctx = fake::fake_context(true);
    {
        let api = Arc::get_mut(&mut Rc::get_mut(&mut failing_ctx).unwrap().api).unwrap();
        api.push = fail_push;
        api.copy_async = Some(copy);
    }
    failing_ctx.mark_stream_bound();
    let failing_importer = Importer::new(&failing_ctx)?;
    let error = failing_importer
        .finish_copy(&input)
        .expect_err("failed context enter during finish_copy must report StillRunning");
    assert!(still_running(&error), "{error:#}");
    // Clean up `input` on the healthy context so the test leaves no leak.
    drop(input);
    Ok(())
}

#[test]
fn the_descriptors_match_the_windows_cuda_abi() {
    use std::mem::{offset_of, size_of};
    assert_eq!(size_of::<CUDA_EXTERNAL_MEMORY_BUFFER_DESC>(), 88);
    assert_eq!(offset_of!(CUDA_EXTERNAL_MEMORY_BUFFER_DESC, size), 8);
    assert_eq!(offset_of!(CUDA_EXTERNAL_MEMORY_BUFFER_DESC, flags), 16);
    assert_eq!(size_of::<CUDA_EXTERNAL_MEMORY_HANDLE_DESC>(), 104);
    assert_eq!(offset_of!(CUDA_EXTERNAL_MEMORY_HANDLE_DESC, handle), 8);
    assert_eq!(offset_of!(CUDA_EXTERNAL_MEMORY_HANDLE_DESC, size), 24);
    assert_eq!(size_of::<CUDA_EXTERNAL_SEMAPHORE_HANDLE_DESC>(), 96);
    assert_eq!(offset_of!(CUDA_EXTERNAL_SEMAPHORE_HANDLE_DESC, handle), 8);
    assert_eq!(offset_of!(CUDA_EXTERNAL_SEMAPHORE_HANDLE_DESC, flags), 24);
    assert_eq!(size_of::<CUDA_EXTERNAL_SEMAPHORE_WAIT_PARAMS>(), 144);
    assert_eq!(offset_of!(CUDA_EXTERNAL_SEMAPHORE_WAIT_PARAMS, flags), 72);
    assert_eq!(size_of::<CUDA_ARRAY3D_DESCRIPTOR>(), 40);
    assert_eq!(size_of::<CUDA_EXTERNAL_MEMORY_MIPMAPPED_ARRAY_DESC>(), 120);
    assert_eq!(
        offset_of!(CUDA_EXTERNAL_MEMORY_MIPMAPPED_ARRAY_DESC, numLevels),
        48
    );
    assert_eq!(size_of::<CUDA_MEMCPY2D>(), 128);
    assert_eq!(offset_of!(CUDA_MEMCPY2D, WidthInBytes), 112);
}
