//! Registration, retirement and refusal of shared D3D12 buffers.
use super::*;

fn linear(value: u64) -> cuda::compute::Shared {
    cuda::compute::Shared {
        linear: true,
        ..external::shared_with_fence(value)
    }
}

#[test]
fn shared_pointer_waits_once_per_picture_and_retires_before_unmapping() -> Result<()> {
    reset();
    cuda::tests::reset();
    external::refuse("");
    external::set_semaphores(true);
    let context = fake_context(true);
    let mut session = opt_tests::open_cuda(&stream(), context.clone())?;
    let importer = Importer::new(&context)?;
    let owner = Arc::new(std::os::windows::io::OwnedHandle::from(
        std::fs::File::open("NUL")?,
    ));
    external::watch_owner(&owner);
    let held = Arc::downgrade(&owner);
    let target = |value| cuda::compute::Shared {
        _owner: Some(owner.clone()),
        ..linear(value)
    };
    let slot = session.imported_slot(&importer, 0x700, target(7))?;
    state(|d| {
        assert_eq!(d.cuda_inputs, [(0x9000, 64, 64, 256)]);
        assert_eq!(
            d.resources[&0x9000],
            _NV_ENC_BUFFER_FORMAT_NV_ENC_BUFFER_FORMAT_YUV444_10BIT
        );
    });
    let pitch = session.slots[slot].input.pitch;
    assert_eq!([0, pitch * 64, pitch * 128], [0, 16384, 32768]);
    session.submit_frame(slot, None, true, Instant::now(), None, true)?;
    assert!(session.imported_slot(&importer, 0x700, target(8)).is_err());
    assert_eq!(count("wait_sem"), 1);
    session.drain_within(COMPLETION_TIMEOUT)?;
    assert_eq!(session.poll()?.len(), 1);
    assert_eq!(session.imported_slot(&importer, 0x700, target(8))?, slot);
    assert_eq!(count("wait_sem"), 2);
    assert_eq!(count("map_buffer"), 1);
    assert_eq!(count("sync"), 0);
    with_fake(|f| {
        assert_eq!(f.allocations, 0);
        assert!(f.async_copy_streams.is_empty());
    });
    session.submit_frame(slot, None, false, Instant::now(), None, true)?;
    drop(owner);
    assert!(held.upgrade().is_some());
    drop(session);
    assert!(held.upgrade().is_none());
    assert_clean();
    with_fake(|f| {
        assert!(
            f.events.ends_with(&[
                "unregister_linear",
                "sync",
                "destroy_sem",
                "free",
                "destroy"
            ]),
            "{:?}",
            f.events
        );
        assert_eq!(f.pushes, f.pops);
    });
    assert_eq!(count("free"), 1);
    Ok(())
}

#[test]
fn refused_free_retains_the_mapping_handle_and_context() -> Result<()> {
    cuda::tests::reset();
    external::refuse("");
    external::set_semaphores(true);
    let context = fake_context(true);
    context.mark_stream_bound();
    let retained = Rc::downgrade(&context);
    let importer = Importer::new(&context)?;
    let owner = Arc::new(std::os::windows::io::OwnedHandle::from(
        std::fs::File::open("NUL")?,
    ));
    let held = Arc::downgrade(&owner);
    let shared = cuda::compute::Shared {
        _owner: Some(owner),
        ..linear(7)
    };
    let input = importer.input(shared.clone(), 64, 64)?;
    importer.refresh(&input, shared)?;
    with_fake(|f| f.refuse = "free");
    drop(input);
    drop(importer);
    drop(context);
    with_fake(|f| f.refuse = "");
    assert_eq!(count("free"), 1);
    assert_eq!(count("destroy"), 0);
    assert!(held.upgrade().is_some() && retained.upgrade().is_some());
    Ok(())
}

struct DirectFirst(StandIn, bool, Option<&'static str>);
impl Convert for DirectFirst {
    fn convert(&mut self, picture: &Picture<'_>) -> Result<Converted> {
        let mut converted = self.0.convert(picture)?;
        if self.1
            && let Some(stage) = self.2
            && converted.key == 0x701
        {
            return beside::LinearRefused::target(self.1, Err(anyhow::anyhow!(stage)));
        }
        converted.shared.linear = self.1;
        Ok(converted)
    }
    fn use_array(&mut self) -> Result<()> {
        assert!(std::mem::take(&mut self.1));
        Ok(())
    }
}

#[test]
fn refused_mapping_or_registration_retries_same_picture_and_stays_on_array() -> Result<()> {
    let _com = ComGuard::new()?;
    let gpu = Device::warp_for_test()?;
    for (registration, at, setup) in [
        (false, 0, None),
        (true, 0, None),
        (true, 1, None),
        (false, 1, Some("allocate buffer")),
        (false, 1, Some("create shared handle")),
    ] {
        let (mut encoder, warnings) = encoder(&gpu)?;
        let counts = Arc::new(Counts::default());
        encoder.beside_for_test(Box::new(DirectFirst(
            StandIn {
                counts: counts.clone(),
                fails_at: None,
                device_lost: false,
            },
            true,
            setup,
        )))?;
        assert_eq!(
            run(&mut encoder, &gpu, |frame| {
                if frame == at {
                    state(|d| d.reject_linear = registration);
                    if !registration && setup.is_none() {
                        external::refuse("map_buffer");
                    }
                }
            })?,
            PICTURES
        );
        external::refuse("");
        assert_eq!(counts.converted.load(Ordering::SeqCst), PICTURES + 1);
        assert!(encoder.converts_on_compute() && !encoder.compute_fell_back());
        assert_eq!(messages(&warnings).len(), 1);
        assert!(messages(&warnings)[0].contains("shared buffer"));
        let imports = at + usize::from(setup.is_none());
        assert_eq!(count("map_buffer"), imports);
        assert_eq!(count("wait_sem"), PICTURES);
        assert_eq!(count("free"), at + usize::from(registration));
        assert_eq!(count("destroy"), imports);
        with_fake(|f| assert_eq!(f.async_copy_streams.len(), PICTURES - at));
        drop(encoder);
        assert_clean();
        assert_eq!(count("destroy"), TEXTURES + imports);
        assert_eq!(count("free"), TEXTURES + at + usize::from(registration));
    }
    Ok(())
}

#[test]
fn stalled_linear_slot_aborts_array_fallback_after_second_allocation_fails() -> Result<()> {
    let _com = ComGuard::new()?;
    let gpu = Device::warp_for_test()?;
    let (mut encoder, warnings) = encoder(&gpu)?;
    let counts = Arc::new(Counts::default());
    encoder.beside_for_test(Box::new(DirectFirst(
        StandIn {
            counts: counts.clone(),
            fails_at: None,
            device_lost: false,
        },
        true,
        Some("allocate buffer"),
    )))?;
    let result = run(&mut encoder, &gpu, |frame| {
        if frame == 1 {
            external::refuse("drain");
        }
    });
    external::refuse("");
    let error = result.unwrap_err();
    assert!(cuda::compute::still_running(&error), "{error:#}");
    assert!(encoder.compute_fell_back());
    assert_eq!(messages(&warnings).len(), 1);
    assert_eq!(counts.converted.load(Ordering::SeqCst), 2);
    drop(encoder);
    assert_clean();
    assert_eq!(counts.dropped.load(Ordering::SeqCst), 0);
    assert_eq!(count("wait_sem"), 1);
    assert_eq!(count("unregister_linear"), 1);
    assert_eq!(count("sync"), 1);
    assert_eq!(count("drain"), 1);
    assert_eq!(count("free"), 0);
    assert_eq!(count("destroy"), 0);
    with_fake(|f| {
        assert_eq!(f.allocations, 0);
        assert!(f.async_copy_streams.is_empty() && f.map_streams.is_empty());
    });
    Ok(())
}
