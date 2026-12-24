//! Pictures of a faster source on a display that follows the stream, as
//! recorded from Windows on 24 December 2026: 120 fps streams of a 240 Hz
//! desktop under load, in which 8.1.3 left up to 310 pictures in 20 s half a
//! period late or more.

use super::session_loop::{recorded, session_captured, vrr};
use super::*;

/// Times between the pictures Windows handed over in a run that got about 120 a
/// second and a second copy of some, in 0.1 ms.
const NONE_TO_SPARE: [u16; 424] = [
    46, 82, 12, 71, 91, 10, 70, 80, 11, 72, 90, 13, 64, 86, 10, 72, 87, 13, 65, 87, 5, 32, 41, 96,
    10, 63, 89, 9, 68, 96, 10, 63, 84, 10, 69, 89, 10, 73, 84, 10, 68, 87, 13, 25, 42, 84, 11, 72,
    91, 10, 66, 89, 10, 69, 89, 10, 67, 88, 10, 68, 91, 11, 65, 81, 11, 77, 87, 10, 67, 85, 9, 74,
    86, 10, 68, 84, 10, 75, 89, 10, 68, 87, 11, 67, 90, 10, 69, 81, 10, 73, 90, 13, 64, 90, 10, 68,
    92, 14, 60, 87, 5, 32, 40, 93, 12, 64, 89, 10, 68, 93, 10, 21, 42, 86, 10, 27, 43, 89, 11, 69,
    88, 10, 70, 82, 10, 72, 85, 10, 74, 92, 10, 18, 44, 81, 11, 77, 89, 10, 66, 89, 10, 70, 85, 11,
    69, 87, 10, 71, 84, 10, 69, 84, 10, 76, 91, 9, 20, 44, 89, 10, 68, 91, 10, 69, 84, 10, 69, 92,
    10, 66, 85, 10, 27, 43, 87, 10, 71, 84, 10, 75, 91, 12, 61, 89, 10, 69, 96, 11, 59, 85, 9, 31,
    38, 90, 10, 70, 88, 5, 28, 42, 90, 10, 73, 84, 10, 69, 91, 12, 65, 87, 10, 24, 45, 90, 10, 67,
    87, 9, 28, 41, 94, 4, 27, 44, 81, 10, 74, 93, 11, 64, 88, 10, 24, 42, 93, 11, 65, 87, 11, 71,
    87, 10, 67, 87, 11, 67, 95, 9, 65, 84, 15, 69, 84, 13, 66, 93, 10, 70, 79, 11, 71, 91, 11, 66,
    87, 10, 74, 86, 10, 67, 85, 11, 71, 89, 10, 66, 89, 11, 68, 91, 10, 21, 44, 82, 12, 75, 88, 11,
    63, 91, 11, 23, 42, 92, 12, 67, 85, 10, 68, 90, 17, 64, 84, 5, 29, 43, 97, 11, 60, 88, 10, 72,
    94, 6, 21, 41, 89, 11, 69, 89, 11, 68, 86, 6, 29, 41, 86, 11, 71, 88, 10, 28, 41, 94, 5, 24,
    48, 85, 5, 29, 42, 89, 12, 70, 87, 5, 28, 49, 83, 11, 70, 87, 10, 27, 40, 91, 14, 19, 43, 89,
    10, 25, 42, 88, 11, 72, 86, 10, 67, 92, 10, 69, 86, 9, 25, 43, 92, 10, 65, 87, 11, 69, 90, 11,
    66, 89, 10, 69, 91, 13, 61, 87, 10, 73, 89, 10, 65, 84, 11, 73, 90, 10, 65, 89, 5, 30, 41, 91,
    11, 67, 87, 10, 67, 83, 11, 78, 84, 10, 68, 86, 13, 69, 85, 11,
];
/// Times between the pictures in a run that got all 240 a second, in 0.1 ms.
const SHOWN: [u16; 522] = [
    42, 41, 42, 42, 41, 42, 42, 41, 42, 41, 42, 42, 41, 42, 42, 41, 42, 42, 41, 42, 42, 41, 42, 42,
    42, 41, 42, 42, 41, 42, 42, 41, 42, 42, 41, 42, 42, 41, 42, 42, 41, 42, 42, 41, 42, 41, 42, 42,
    83, 42, 41, 42, 106, 4, 15, 44, 98, 5, 20, 45, 40, 58, 25, 45, 39, 66, 17, 41, 40, 42, 42, 41,
    42, 42, 43, 41, 42, 42, 40, 42, 42, 41, 42, 42, 100, 5, 21, 42, 43, 66, 15, 43, 40, 41, 41, 42,
    42, 41, 42, 42, 41, 42, 42, 41, 42, 42, 41, 42, 42, 41, 43, 41, 42, 42, 41, 42, 42, 41, 42, 42,
    41, 42, 41, 42, 42, 41, 42, 42, 41, 42, 42, 41, 97, 4, 25, 46, 40, 64, 17, 42, 42, 65, 17, 43,
    40, 42, 42, 41, 42, 42, 41, 42, 42, 41, 42, 42, 41, 42, 42, 42, 41, 42, 42, 41, 42, 42, 41, 42,
    42, 41, 42, 42, 42, 41, 42, 42, 41, 42, 42, 41, 42, 42, 41, 42, 42, 41, 42, 41, 106, 6, 24,
    137, 9, 14, 131, 5, 26, 43, 42, 66, 16, 47, 40, 61, 19, 43, 42, 39, 42, 42, 41, 42, 42, 42, 42,
    41, 42, 41, 42, 42, 41, 42, 42, 41, 42, 42, 41, 42, 42, 41, 42, 42, 41, 42, 41, 42, 42, 83, 42,
    41, 42, 42, 41, 42, 42, 41, 42, 42, 41, 42, 42, 41, 42, 42, 41, 42, 42, 41, 42, 42, 41, 42, 42,
    42, 42, 42, 41, 42, 42, 41, 42, 42, 41, 102, 5, 18, 44, 39, 42, 42, 41, 42, 42, 41, 42, 41, 42,
    42, 41, 42, 42, 41, 42, 42, 41, 42, 42, 41, 42, 42, 42, 41, 42, 42, 41, 102, 6, 17, 43, 41, 66,
    17, 46, 93, 8, 19, 46, 38, 64, 20, 42, 40, 42, 42, 41, 42, 42, 41, 42, 42, 41, 42, 42, 41, 42,
    42, 41, 42, 42, 41, 42, 103, 4, 19, 43, 39, 42, 42, 42, 41, 42, 42, 41, 42, 42, 41, 42, 42, 41,
    42, 42, 41, 42, 42, 41, 42, 42, 41, 84, 41, 42, 42, 41, 42, 42, 41, 42, 42, 41, 42, 41, 42, 42,
    41, 42, 42, 41, 42, 42, 41, 42, 42, 41, 42, 42, 41, 42, 42, 41, 42, 102, 5, 18, 43, 40, 42, 42,
    41, 42, 42, 41, 42, 42, 41, 42, 42, 41, 42, 42, 42, 41, 42, 41, 42, 42, 41, 42, 42, 41, 42, 42,
    41, 42, 42, 41, 42, 42, 41, 43, 41, 42, 42, 41, 42, 42, 41, 42, 42, 41, 42, 42, 41, 42, 42, 42,
    41, 42, 42, 41, 42, 41, 42, 42, 41, 42, 41, 42, 42, 41, 42, 42, 41, 42, 42, 41, 42, 42, 41, 42,
    41, 42, 42, 41, 42, 42, 41, 42, 42, 41, 42, 42, 41, 42, 42, 41, 42, 42, 41, 42, 42, 41, 42, 42,
    42, 42, 41, 42, 41, 103, 5, 17, 42, 42, 41, 42, 42, 41, 42, 42, 41, 42, 42,
];
/// How long after it was shown the host had each of them, in 0.1 ms.
const HANDED_OVER: [u16; 523] = [
    1, 2, 6, 24, 2, 3, 2, 24, 0, 6, 4, 23, 1, 3, 2, 26, 2, 1, 2, 21, 1, 6, 56, 19, 0, 2, 3, 22, 4,
    2, 5, 24, 1, 3, 2, 26, 1, 4, 1, 20, 2, 3, 3, 26, 0, 1, 65, 28, 7, 3, 20, 4, 2, 0, 1, 1, 1, 1,
    0, 0, 0, 0, 1, 1, 0, 1, 0, 0, 1, 3, 24, 4, 5, 3, 20, 1, 1, 60, 23, 1, 0, 2, 27, 0, 5, 0, 0, 0,
    1, 0, 0, 0, 0, 4, 28, 1, 3, 5, 33, 3, 3, 4, 25, 1, 7, 6, 20, 2, 1, 2, 25, 0, 2, 3, 20, 1, 4, 2,
    25, 1, 4, 2, 21, 1, 2, 2, 27, 2, 1, 64, 27, 0, 5, 0, 0, 1, 1, 0, 1, 1, 1, 1, 1, 0, 1, 2, 24, 4,
    5, 5, 22, 1, 1, 59, 23, 1, 4, 3, 27, 1, 1, 3, 22, 3, 2, 2, 18, 2, 3, 5, 26, 1, 0, 1, 23, 0, 4,
    5, 23, 0, 2, 1, 24, 4, 1, 59, 23, 0, 2, 0, 0, 1, 0, 1, 1, 1, 0, 0, 0, 1, 0, 1, 0, 0, 0, 1, 1,
    0, 24, 5, 2, 5, 22, 1, 1, 4, 24, 0, 2, 4, 23, 1, 4, 2, 27, 2, 0, 2, 25, 2, 5, 4, 20, 0, 1, 68,
    32, 4, 2, 25, 2, 6, 1, 23, 1, 2, 3, 27, 0, 2, 2, 29, 2, 5, 6, 24, 2, 1, 3, 25, 1, 6, 59, 22, 1,
    2, 1, 26, 3, 5, 3, 20, 0, 2, 1, 0, 0, 0, 1, 26, 0, 6, 3, 20, 1, 0, 2, 24, 0, 2, 4, 23, 1, 4, 3,
    29, 1, 2, 61, 24, 0, 3, 5, 20, 0, 4, 1, 0, 0, 1, 1, 0, 0, 1, 0, 0, 1, 0, 0, 0, 0, 0, 5, 25, 3,
    3, 2, 25, 1, 3, 60, 24, 0, 1, 2, 24, 1, 9, 5, 22, 1, 3, 0, 1, 0, 1, 3, 24, 0, 7, 4, 27, 0, 2,
    3, 25, 1, 1, 3, 23, 1, 3, 2, 26, 1, 1, 2, 36, 6, 3, 21, 1, 3, 2, 26, 1, 2, 3, 23, 0, 3, 3, 26,
    9, 8, 5, 21, 1, 1, 58, 22, 1, 2, 3, 26, 1, 6, 4, 22, 2, 2, 1, 1, 0, 1, 2, 25, 0, 2, 6, 26, 2,
    1, 2, 25, 4, 6, 59, 21, 1, 1, 2, 25, 1, 2, 3, 27, 1, 5, 1, 28, 1, 1, 2, 18, 1, 2, 4, 21, 0, 4,
    1, 18, 4, 3, 2, 20, 3, 0, 2, 21, 1, 2, 6, 22, 1, 2, 1, 25, 0, 5, 3, 22, 0, 1, 0, 26, 1, 2, 4,
    24, 0, 4, 2, 24, 4, 2, 0, 20, 2, 1, 2, 25, 1, 6, 3, 22, 1, 0, 2, 26, 0, 2, 4, 24, 1, 4, 61, 25,
    1, 2, 2, 24, 2, 1, 4, 24, 0, 1, 0, 0, 1, 1, 1, 27, 1, 5, 4, 22, 1, 1, 2, 32,
];
/// Times between the pictures in a run that often got three within 7 ms and
/// then none for 9 ms, in 0.1 ms.
const BUNCHED: [u16; 525] = [
    99, 4, 21, 44, 44, 60, 20, 46, 93, 4, 23, 42, 99, 4, 22, 43, 44, 59, 21, 46, 39, 64, 18, 43,
    96, 4, 23, 43, 40, 42, 41, 42, 42, 41, 42, 42, 101, 5, 19, 44, 99, 4, 19, 49, 38, 63, 18, 43,
    98, 5, 20, 42, 101, 4, 20, 49, 38, 61, 19, 42, 98, 5, 21, 43, 42, 62, 20, 48, 35, 42, 41, 42,
    100, 5, 21, 42, 105, 5, 15, 139, 5, 21, 42, 44, 67, 16, 43, 99, 4, 19, 46, 88, 5, 28, 42, 43,
    64, 18, 45, 90, 4, 28, 42, 97, 5, 21, 47, 41, 57, 23, 42, 97, 4, 22, 44, 95, 4, 24, 43, 94, 5,
    25, 42, 43, 65, 17, 47, 90, 5, 24, 43, 98, 5, 21, 43, 92, 5, 28, 42, 99, 5, 19, 44, 90, 5, 28,
    45, 39, 65, 19, 45, 87, 5, 29, 42, 98, 4, 21, 44, 96, 5, 23, 43, 98, 4, 21, 47, 41, 58, 22, 44,
    94, 5, 23, 43, 42, 64, 18, 46, 87, 5, 29, 42, 97, 5, 22, 48, 39, 58, 22, 42, 99, 4, 20, 44, 42,
    65, 17, 48, 87, 5, 26, 43, 43, 58, 26, 43, 88, 5, 29, 42, 95, 4, 24, 43, 94, 4, 27, 44, 40, 64,
    19, 45, 93, 5, 22, 42, 44, 63, 19, 45, 89, 5, 28, 42, 98, 4, 21, 47, 89, 4, 29, 41, 97, 4, 22,
    46, 92, 6, 23, 43, 101, 4, 19, 47, 90, 4, 27, 45, 95, 4, 21, 43, 44, 60, 21, 43, 95, 5, 23, 44,
    98, 4, 20, 43, 45, 58, 22, 45, 93, 4, 24, 43, 100, 4, 20, 44, 43, 59, 21, 45, 97, 4, 20, 42,
    41, 65, 19, 46, 37, 42, 41, 42, 97, 5, 24, 43, 95, 6, 21, 43, 96, 5, 23, 42, 100, 4, 21, 42,
    93, 5, 26, 45, 97, 5, 20, 43, 44, 59, 22, 42, 98, 4, 21, 45, 98, 4, 20, 44, 43, 59, 22, 43, 42,
    58, 24, 45, 92, 5, 23, 42, 96, 6, 23, 43, 42, 59, 23, 45, 92, 4, 26, 41, 98, 5, 23, 43, 94, 4,
    25, 41, 99, 5, 21, 43, 93, 4, 28, 45, 98, 5, 19, 42, 43, 60, 21, 43, 101, 4, 19, 46, 93, 5, 21,
    44, 91, 5, 27, 43, 97, 5, 22, 46, 93, 5, 23, 41, 98, 4, 23, 48, 87, 5, 28, 42, 42, 65, 18, 46,
    39, 58, 23, 45, 94, 4, 23, 43, 97, 5, 21, 48, 90, 5, 26, 41, 98, 4, 22, 43, 93, 4, 27, 44, 41,
    66, 17, 42, 94, 5, 24, 43, 97, 4, 23, 42, 94, 5, 26, 42, 42, 66, 18, 47, 36, 59, 23, 42, 97,
    11, 19, 41, 98, 4, 21, 45, 89, 4, 29, 42, 98, 4, 22, 47, 38, 58, 26, 41, 95, 5, 59, 96, 5, 32,
    41, 99, 4, 21, 43, 44, 59, 21, 45, 93, 4, 24, 42, 95, 5, 25, 43, 95, 4, 24, 42, 102, 5, 20, 41,
    93, 4, 27, 46, 96, 5, 19,
];
/// How long after it was shown the host had each of those, in 0.1 ms.
const BUNCHED_HANDED_OVER: [u16; 526] = [
    0, 1, 1, 1, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 1, 0, 0, 1, 1, 1, 0, 1, 0, 0, 0, 0, 1, 0, 0, 2, 25,
    2, 7, 3, 21, 1, 2, 1, 0, 1, 0, 0, 0, 1, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 1, 0,
    0, 0, 0, 0, 0, 1, 0, 4, 21, 1, 1, 0, 0, 0, 1, 0, 0, 1, 0, 0, 1, 1, 0, 0, 0, 0, 0, 0, 1, 1, 0,
    0, 0, 0, 0, 1, 0, 1, 0, 1, 1, 0, 0, 1, 1, 0, 0, 1, 0, 1, 0, 0, 1, 0, 0, 1, 1, 0, 1, 0, 0, 0, 0,
    1, 1, 0, 1, 0, 1, 0, 0, 0, 0, 0, 1, 1, 0, 0, 0, 0, 0, 0, 1, 1, 0, 1, 1, 0, 0, 0, 1, 0, 1, 0, 0,
    0, 1, 0, 1, 1, 1, 0, 0, 1, 0, 1, 0, 1, 0, 0, 1, 1, 1, 0, 1, 1, 0, 0, 1, 1, 1, 0, 1, 0, 1, 0, 0,
    0, 0, 0, 0, 1, 1, 0, 0, 0, 1, 1, 1, 1, 1, 0, 0, 0, 0, 0, 1, 1, 0, 0, 1, 1, 1, 1, 0, 1, 1, 1, 0,
    0, 0, 0, 0, 0, 1, 0, 0, 0, 1, 1, 1, 0, 0, 0, 0, 0, 0, 1, 0, 1, 0, 0, 0, 0, 1, 1, 0, 0, 1, 0, 0,
    0, 0, 0, 0, 1, 0, 0, 0, 1, 1, 1, 1, 0, 0, 0, 0, 0, 0, 1, 0, 0, 1, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 1, 1, 0, 0, 1, 0, 1, 1, 0, 0, 1, 4, 19, 1, 5, 1, 0, 1, 0, 1, 0, 1, 1, 1, 1, 0, 0,
    0, 1, 0, 1, 1, 1, 1, 0, 1, 0, 0, 0, 1, 0, 0, 1, 0, 1, 1, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 1,
    0, 0, 1, 0, 1, 0, 1, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 1, 0, 1, 1, 0, 1, 0, 0, 1, 0, 0,
    0, 0, 0, 1, 1, 0, 0, 0, 0, 0, 0, 0, 1, 0, 1, 0, 0, 0, 1, 1, 0, 0, 0, 0, 1, 1, 0, 1, 0, 1, 0, 1,
    0, 0, 0, 0, 1, 1, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 1, 1, 1, 0, 1, 1, 0, 1, 0, 0, 0, 0, 0, 1, 0, 0,
    0, 0, 0, 0, 0, 1, 1, 1, 0, 0, 0, 0, 1, 0, 0, 0, 1, 1, 0, 0, 0, 0, 1, 1, 0, 1, 0, 0, 0, 1, 0, 1,
    0, 1, 0, 0, 1, 1, 0, 0, 0, 0, 0, 1, 1, 0, 0, 0, 0, 0, 1, 0, 1, 0, 0, 0, 1, 1, 0, 0, 1, 1, 1, 1,
    0, 0, 0, 1, 1, 1, 1, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1,
];

/// When the host had each picture `shown`, `delays` (0.1 ms) later.
fn handed_over(shown: &[f64], delays: &[u16]) -> Vec<f64> {
    let delays = delays.iter().map(|delay| f64::from(*delay) / 10.);
    shown
        .iter()
        .zip(delays)
        .map(|(at, late)| at + late)
        .collect()
}
/// When each picture of a 120 fps stream went out, and which, once the first
/// 0.8 s are over, with the encoder's output `output` ms after a claim.
fn sent(captured: &[f64], ready: &[f64], output: f64) -> Vec<(f64, usize)> {
    let stream = vrr(120);
    let still = |start| StillRefresh::new(start, &stream, "", false);
    let until = *ready.last().unwrap();
    let encodes = session_captured(
        still,
        false,
        &stream,
        Pacing::Arrival,
        captured,
        ready,
        output,
        until,
    );
    let sent: Vec<(f64, usize)> = encodes
        .iter()
        .filter_map(|(at, picture)| picture.map(|picture| (*at, picture)))
        .filter(|(at, _)| *at > 800.)
        .collect();
    assert!(sent.len() > 100, "{} pictures", sent.len());
    sent
}
/// How many of them went out more than one and a half periods after the one
/// before.
fn late(captured: &[f64], ready: &[f64]) -> usize {
    sent(captured, ready, 0.)
        .windows(2)
        .filter(|pair| pair[1].0 - pair[0].0 > 12.5)
        .count()
}
/// How long they waited with the host, in milliseconds on average.
fn waited(sent: &[(f64, usize)], ready: &[f64]) -> f64 {
    sent.iter().map(|(at, i)| at - ready[*i]).sum::<f64>() / sent.len() as f64
}

#[test]
fn a_picture_on_time_goes_out_however_far_its_slot_is() {
    // The slots had drifted midway between the pictures: every other one was
    // passed over, and none came in between to take its place.
    let ready = recorded(&NONE_TO_SPARE);
    let late = late(&ready, &ready);
    assert!(late <= 2, "{late} late");
}

#[test]
fn one_late_picture_does_not_make_the_next_ones_late() {
    // Every third picture was handed over late. The one before it, passed over
    // for it, waited two of the source's intervals, which threw the next
    // choices off as well, over and over.
    let shown = recorded(&SHOWN);
    let late = late(&shown, &handed_over(&shown, &HANDED_OVER));
    assert!(late <= 4, "{late} late");
}

#[test]
fn a_picture_right_behind_another_leaves_the_slot_to_the_next() {
    // The second of the three took the slot 3.75 ms after the first went out,
    // the third was too close to it, and the next one came 13 ms later.
    let shown = recorded(&BUNCHED);
    let late = late(&shown, &handed_over(&shown, &BUNCHED_HANDED_OVER));
    assert!(late <= 4, "{late} late");
}

#[test]
fn a_picture_that_waits_is_not_on_time_later() {
    // The host decides again when the encoder's output is ready. The picture
    // passed over for the next one counted as on time by then and went out old.
    let shown = recorded(&SHOWN);
    let ready = handed_over(&shown, &HANDED_OVER);
    let waited = waited(&sent(&shown, &ready, 7.5), &ready);
    assert!(waited < 1., "{waited} ms");
}

#[test]
fn a_steady_delay_does_not_send_the_picture_passed_over() {
    // Every picture of a 138 fps source is handed over 5 ms late. Counted from
    // when it was shown, the wait for the next one was over before that came.
    let shown: Vec<f64> = (0..500).map(|i| f64::from(i) * 1000. / 138.).collect();
    let ready: Vec<f64> = shown.iter().map(|at| at + 5.).collect();
    let waited = waited(&sent(&shown, &ready, 0.), &ready);
    assert!(waited < 0.5, "{waited} ms");
}

/// `base` fps doubled by frame generation, each generated picture `gap` ms
/// behind the real one.
fn doubled(base: f64, gap: f64) -> Vec<f64> {
    (0..600)
        .map(|i| f64::from(i / 2) * 1000. / base + f64::from(i % 2) * gap)
        .collect()
}
/// How many pictures went out a second.
fn rate(sent: &[(f64, usize)]) -> f64 {
    (sent.len() - 1) as f64 * 1000. / (sent.last().unwrap().0 - sent[0].0)
}

#[test]
fn a_source_with_a_few_pictures_to_spare_keeps_them_fresh() {
    // 144 pictures a second, every fourth handed over 2.4 ms late: chosen by
    // the distance to the latest claim, they waited 2 ms longer on average.
    let shown = doubled(72., 3.);
    let delays: Vec<u16> = (0..600).map(|i| if i % 4 == 3 { 24 } else { 2 }).collect();
    let ready = handed_over(&shown, &delays);
    let waited = waited(&sent(&shown, &ready, 0.), &ready);
    assert!(waited < 1., "{waited} ms");
}

#[test]
fn doubled_frame_rates_keep_the_streams_rate() {
    // Without the second of each pair as too soon, what went out was the rate
    // without frame generation, from 90 fps on and at 65 and 70.
    let mut short = vec![];
    for base in (60..=120).step_by(5).map(f64::from) {
        for gap in [2., 3., 4., 500. / base] {
            let shown = doubled(base, gap);
            let rate = rate(&sent(&shown, &shown, 0.));
            // The slots alone don't fill these either.
            let least = match (base as u32, gap as u32) {
                (65, 2) => 107.,
                (65, 3) => 114.,
                (70, 2) => 111.,
                _ => 118.,
            };
            if rate < least {
                short.push(format!("{base} fps, {gap:.1} ms: {rate:.1}"));
            }
        }
    }
    assert!(short.is_empty(), "{short:#?}");
}
