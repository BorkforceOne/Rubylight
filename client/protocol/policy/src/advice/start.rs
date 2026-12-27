//! A starting rate from an actual connection test or from large pictures in a recent stream.
//! Neither path sends a probe while the player waits for the first picture.

use rubylight_native_api::advice::{Link, MIN_SECONDS, Record};
use serde::{Deserialize, Serialize};

/// One completed speed test, in the same private file as the streams. No addresses or SSIDs.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TestSpeed {
    pub peer: String,
    pub network: String,
    pub kbps: u32,
    pub at: u64,
}

/// Called only on a fresh conventional Auto start. `usual` already includes the mobile cap,
/// which no measurement may raise. The same 1.5× headroom as the connection test leaves room
/// for keyframes, audio, repair packets and other traffic.
pub fn measured_start(
    usual: u32,
    peer: &str,
    network: &str,
    now: u64,
    test: Option<&TestSpeed>,
    records: &[Record],
) -> u32 {
    if peer.is_empty() || network.is_empty() {
        return usual;
    }
    let recent = |at, age| at > 0 && at <= now && now - at <= age;
    let test = test.filter(|test| {
        test.peer == peer && test.network == network && test.kbps > 0 && recent(test.at, 3600)
    });
    let last = records.iter().rev().find(|record| {
        record.place.peer == peer
            && record.place.network == network
            && record.place.link != Link::Unknown
            && record.seconds >= MIN_SECONDS
            && recent(record.ended, 24 * 3600)
            && record.room_kbps.is_some_and(|kbps| kbps > 0)
    });
    let budget =
        |kbps: u32| ((u64::from(kbps) * 2 / 3) as u32).max(crate::bitrate::DEFAULT_FLOOR_KBPS);
    if let Some(test) = test.filter(|test| last.is_none_or(|record| test.at >= record.ended)) {
        return usual.min(budget(test.kbps));
    }
    if let Some(record) = last
        && let Some(room) = record.room_kbps
    {
        // A sender paced to the current bitrate can make a fast path look slow. Avoid a ratchet
        // down on each start when the previous rate was carried cleanly.
        let safe = if record.lossy.is_some_and(|lost| lost <= 5) {
            record.setup.bitrate_kbps.min(room)
        } else {
            0
        };
        return usual.min(budget(room).max(safe));
    }
    usual
}
