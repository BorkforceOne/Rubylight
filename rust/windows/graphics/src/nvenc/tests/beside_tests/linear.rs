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
    let slot = session.imported_slot(&importer, 0x700, linear(7))?;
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
    assert!(session.imported_slot(&importer, 0x700, linear(8)).is_err());
    assert_eq!(count("wait_sem"), 1);
    session.drain_within(COMPLETION_TIMEOUT)?;
    assert_eq!(session.poll()?.len(), 1);
    assert_eq!(session.imported_slot(&importer, 0x700, linear(8))?, slot);
    assert_eq!(count("wait_sem"), 2);
    assert_eq!(count("map_buffer"), 1);
    assert_eq!(count("sync"), 0);
    with_fake(|f| {
        assert_eq!(f.allocations, 0);
        assert!(f.async_copy_streams.is_empty());
    });
    session.submit_frame(slot, None, false, Instant::now(), None, true)?;
    drop(session);
    assert_clean();
    with_fake(|f| {
        assert!(
            f.events
                .ends_with(&["sync", "destroy_sem", "free", "destroy"]),
            "{:?}",
            f.events
        );
        assert_eq!(f.pushes, f.pops);
    });
    assert_eq!(count("free"), 1);
    Ok(())
}

struct DirectFirst(StandIn, bool);
impl Convert for DirectFirst {
    fn convert(&mut self, picture: &Picture<'_>) -> Result<Converted> {
        let mut converted = self.0.convert(picture)?;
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
    for (registration, at) in [(false, 0), (true, 0), (true, 1)] {
        let (mut encoder, warnings) = encoder(&gpu)?;
        let counts = Arc::new(Counts::default());
        encoder.beside_for_test(Box::new(DirectFirst(
            StandIn {
                counts: counts.clone(),
                fails_at: None,
                device_lost: false,
            },
            true,
        )))?;
        assert_eq!(
            run(&mut encoder, &gpu, |frame| {
                if frame == at {
                    state(|d| d.reject_linear = registration);
                    if !registration {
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
        assert_eq!(count("map_buffer"), at + 1);
        assert_eq!(count("wait_sem"), PICTURES);
        assert_eq!(count("free"), at + usize::from(registration));
        assert_eq!(count("destroy"), at + 1);
        with_fake(|f| assert_eq!(f.async_copy_streams.len(), PICTURES - at));
        drop(encoder);
        assert_clean();
        assert_eq!(count("destroy"), TEXTURES + at + 1);
        assert_eq!(count("free"), TEXTURES + at + usize::from(registration));
    }
    Ok(())
}
