//! Snapshot a shared page at process death, then open it as the next host.
use super::*;
use std::time::{Duration, Instant};

const NODE: &str = "renderD128";
const NAME: &str = "stream h264_vaapi 960x540";

#[test]
fn previous_boot_and_recent_pictures_never_block_a_new_stream() -> Result<()> {
    for (elapsed, reboot, completed, pause) in [
        (5, false, false, false),
        (999, false, false, false),
        (1000, false, false, true),
        (2000, true, false, false),
        (2000, false, true, false),
    ] {
        let dir = tempfile::tempdir()?;
        let host = |boot| Journal::open(dir.path().into(), "test-".into(), vec![boot; 36]);
        let first = host(1)?;
        let record = first.begin(NODE, NAME)?;
        let at = Instant::now() + Duration::from_secs(3);
        record.submitted(at);
        record.heartbeat(at + Duration::from_millis(elapsed));
        if completed {
            record.finished(false);
        }
        let path = dir.path().join("test-renderD128");
        let snapshot = fs::read(&path)?;
        drop(record);
        assert!(!path.exists());
        fs::write(&path, snapshot)?;
        let next = host(if reboot { 2 } else { 1 })?;
        assert_eq!(next.paused(), pause, "{elapsed} ms, reboot={reboot}");
        if pause {
            assert!(next.begin(NODE, NAME).is_err());
            let file = File::open(&path)?;
            assert_eq!(
                page::failure(&file, &next.boot).as_deref(),
                Some("stream h264_vaapi 960x540 (unanswered picture)")
            );
            assert!(next.retry()?);
        }
        let check = next.begin(NODE, "check h264_vaapi 640x480")?;
        assert!(!next.retry()?);
        drop(check);
        assert!(!path.exists());
    }
    Ok(())
}

#[test]
fn hosts_cannot_replace_live_notes_and_a_lost_context_survives_close() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let host = || Journal::open(dir.path().into(), "test-".into(), vec![1; 36]);
    let first = host()?;
    let stream = first.begin(NODE, NAME)?;
    let another = first.begin(NODE, "stream hevc_vaapi 1920x1080")?;
    let second = host()?;
    assert!(second.paused());
    assert!(second.retry().is_err());
    assert!(second.begin(NODE, NAME).is_err());
    let other_card = second.begin("renderD129", NAME)?;
    stream.finished(true);
    drop((stream, other_card, another));
    assert!(!dir.path().join("test-renderD129").exists());
    let next = host()?;
    assert!(next.paused());
    assert!(next.retry()?);
    assert!(!next.paused());
    Ok(())
}

#[test]
fn retry_tolerates_a_missing_note_and_only_blocks_the_affected_card() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let host = || Journal::open(dir.path().into(), "test-".into(), vec![1; 36]);
    host()?.begin(NODE, NAME)?.finished(true);
    let next = host()?;
    assert!(next.paused());
    let _other = next.begin("renderD129", NAME)?;
    fs::remove_file(dir.path().join("test-renderD128"))?;
    assert!(next.retry()?);
    Ok(())
}

#[test]
fn writing_a_note_is_optional_and_later_starts_can_try_again() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let host = Journal::open(dir.path().into(), "test-".into(), vec![1; 36])?;
    std::fs::remove_dir(dir.path())?;
    assert!(host.record(NODE, NAME)?.is_none());
    std::fs::create_dir(dir.path())?;
    assert!(host.record(NODE, NAME)?.is_some());
    let other = Journal::open(dir.path().into(), "test-".into(), vec![1; 36])?;
    let record = host.begin(NODE, NAME)?;
    assert!(other.record(NODE, NAME).is_err());
    assert_eq!(other.reason(NODE), Some(messages::BUSY));
    drop(record);
    assert!(other.retry()?);
    assert!(other.record(NODE, NAME)?.is_some());
    Ok(())
}

#[test]
fn reconnect_during_own_note_teardown_is_never_another_host() -> Result<()> {
    use crate::encoder::amd;
    let dir = tempfile::tempdir()?;
    let journal = Journal::open(dir.path().into(), "test-".into(), vec![1; 36])?;
    let node = "/dev/dri/renderD991";
    let (closing, next) = std::sync::mpsc::sync_channel::<amd::Lease>(0);
    std::thread::scope(|scope| -> Result<()> {
        scope.spawn(move || {
            for lease in next {
                // A poller may still hold the last reference after the worker leaves.
                let extra = lease.recording.clone();
                drop(lease);
                drop(extra);
            }
        });
        for _ in 0..10_000 {
            let mut lease = amd::enter("amf", Some(node), false)?.unwrap();
            lease.recording = Some(journal.begin(node, NAME)?);
            lease.closing();
            closing
                .send(lease)
                .unwrap_or_else(|_| panic!("closer stopped"));
        }
        drop(closing);
        Ok(())
    })?;
    assert!(!journal.paused());
    Ok(())
}

#[test]
fn a_failed_child_blocks_the_next_start_unless_explicitly_retried() -> Result<()> {
    for retry in [false, true] {
        let dir = tempfile::tempdir()?;
        let open = || Journal::open(dir.path().into(), "test-".into(), vec![1; 36]);
        let host = open()?;
        let check = host.begin(NODE, "codec check")?;
        host.child_failed(&check);
        drop(check);
        assert!(host.paused());
        if retry {
            assert!(host.retry()?);
            host.begin(NODE, NAME)?;
        }
        drop(host);
        let next = open()?;
        assert_eq!(next.reason(NODE), (!retry).then_some(messages::STOPPED));
        assert!(next.begin("renderD129", NAME).is_ok());
    }
    Ok(())
}
