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
    assert!(!second.paused());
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
