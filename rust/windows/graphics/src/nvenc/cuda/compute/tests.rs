//! A driver double for the external-memory calls, beside the one for the rest of CUDA.

use super::*;
use crate::nvenc::cuda::tests as fake;

const NT: usize = 0xd312;
/// A picture the driver double takes, of any size up to 16 MiB.
pub(in crate::nvenc) const SHARED: Shared = Shared {
    handle: HANDLE(NT as _),
    bytes: 16 << 20,
};

thread_local! {
    static REFUSE: Cell<&'static str> = const { Cell::new("") };
    static SHAPE: Cell<CUDA_ARRAY3D_DESCRIPTOR> = Cell::default();
}

/// Has the call named `stage` fail on this thread, or none for "".
pub(in crate::nvenc) fn refuse(stage: &'static str) {
    REFUSE.set(stage);
}

/// Every call needs the context current.
fn call(name: &'static str) -> CUresult {
    fake::with_fake(|f| {
        f.events.push(name);
        u32::from(
            f.pushes <= f.pops
                || REFUSE.get() == name
                || (REFUSE.get() == "drain" && name == "sync"),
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
        assert_eq!((desc.type_, desc.flags, desc.size), (5, 1, SHARED.bytes));
        assert_eq!(desc.handle.win32.handle as usize, NT);
        assert!(desc.handle.win32.name.is_null());
        assert_eq!(desc.reserved, [0; 16]);
        *out = ptr::without_provenance_mut(1);
    }
    call("import")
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
unsafe extern "C" fn destroy(memory: CUexternalMemory) -> CUresult {
    assert_eq!(memory as usize, 1);
    call("destroy")
}
pub(super) const DRIVER: Driver = Driver {
    import,
    map,
    level,
    describe,
    sync,
    drain,
    unmap,
    destroy,
};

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
    // SAFETY: the context is current, and `samples` holds every row until the call returns.
    let copied = unsafe { (input.context.api.copy)(&transfer) };
    check(copied, "read an input back")?;
    Ok(samples)
}

#[test]
fn a_picture_is_copied_on_the_sessions_stream_and_again_into_the_same_memory() -> Result<()> {
    let importer = importer();
    let input = importer.input(SHARED, 17, 2)?;
    assert!(input.resource.is_null() && !input.mapped);
    assert_eq!((input.pointer, input.pitch), (4, 128));
    assert_eq!(
        calls(),
        "allocate import map level describe copy sync unmap destroy"
    );
    importer.refresh(&input, SHARED)?;
    assert_eq!(calls(), "import map level describe copy sync unmap destroy");
    drop(input);
    assert_eq!(calls(), "free");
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
        ("copy", "import map level describe copy sync unmap destroy"),
        (
            "sync",
            "import map level describe copy sync drain unmap destroy",
        ),
        // CUDA may still use both sides, so neither goes.
        ("drain", "import map level describe copy sync drain"),
        ("unmap", "import map level describe copy sync unmap"),
        (
            "destroy",
            "import map level describe copy sync unmap destroy",
        ),
    ] {
        let importer = importer();
        let input = importer.input(SHARED, 17, 2).unwrap();
        calls();
        refuse(stage);
        let error = importer.refresh(&input, SHARED).unwrap_err();
        assert_eq!(still_running(&error), stage == "drain", "{stage}");
        assert_eq!(calls(), expected, "{stage}");
        // The first picture of a texture: its new memory goes too.
        let error = importer.input(SHARED, 17, 2).err().expect(stage);
        assert_eq!(still_running(&error), stage == "drain", "{stage}");
        let freed = if stage == "drain" { "" } else { " free" };
        assert_eq!(calls(), format!("allocate {expected}{freed}"), "{stage}");
        refuse("");
    }
    for (stage, expected) in [("allocate", "allocate"), ("pitch", "allocate free")] {
        let importer = importer();
        refuse(stage);
        assert!(importer.input(SHARED, 17, 2).is_err(), "{stage}");
        assert_eq!(calls(), expected, "{stage}");
        refuse("");
    }
}

#[test]
fn nonsense_never_reaches_the_driver() {
    fake::reset();
    // NVENC did not take the stream, so nothing would order its reads behind the copy.
    assert!(Importer::new(&fake::fake_context(true)).is_err());
    assert!(Importer::new(&fake::fake_context(false)).is_err());
    let importer = importer();
    for (width, height) in [(0, 2), (17, 0), (u32::MAX, 2), (17, u32::MAX)] {
        assert!(importer.input(SHARED, width, height).is_err());
    }
    assert_eq!(calls(), "");
    let input = importer.input(SHARED, 17, 2).unwrap();
    calls();
    for shared in [
        Shared {
            handle: HANDLE::default(),
            ..SHARED
        },
        // One byte short of 34 bytes in 6 rows, and D3D12's answer for a refused description.
        Shared {
            bytes: 203,
            ..SHARED
        },
        Shared {
            bytes: u64::MAX,
            ..SHARED
        },
    ] {
        assert!(importer.refresh(&input, shared).is_err());
    }
    assert_eq!(calls(), "");
}

#[test]
fn the_descriptors_match_the_windows_cuda_abi() {
    use std::mem::{offset_of, size_of};
    assert_eq!(size_of::<CUDA_EXTERNAL_MEMORY_HANDLE_DESC>(), 104);
    assert_eq!(offset_of!(CUDA_EXTERNAL_MEMORY_HANDLE_DESC, handle), 8);
    assert_eq!(offset_of!(CUDA_EXTERNAL_MEMORY_HANDLE_DESC, size), 24);
    assert_eq!(size_of::<CUDA_ARRAY3D_DESCRIPTOR>(), 40);
    assert_eq!(size_of::<CUDA_EXTERNAL_MEMORY_MIPMAPPED_ARRAY_DESC>(), 120);
    assert_eq!(
        offset_of!(CUDA_EXTERNAL_MEMORY_MIPMAPPED_ARRAY_DESC, numLevels),
        48
    );
    assert_eq!(size_of::<CUDA_MEMCPY2D>(), 128);
    assert_eq!(offset_of!(CUDA_MEMCPY2D, WidthInBytes), 112);
}
