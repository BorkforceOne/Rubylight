//! Leaves out what an encoder writes after a picture only to keep a constant bitrate.
//!
//! Intel's encoder fills up a picture's share of the bitrate with zero bytes. A decoder skips them,
//! but the connection carries them: a stream with 14 Mbps of picture took 32. H.264 and HEVC allow
//! any number of zero bytes after a picture and filler units in it, and mean nothing by them. In AV1
//! they may be part of the last tile, whose size is then written anew.

use crate::dvr::av1;

/// OBUs that end in tile data, where zero bytes after the closing bit mean nothing.
const OBU_TILE_GROUP: u8 = 4;
const OBU_FRAME: u8 = 6;

/// Shortens `picture`, one encoded access unit, by the padding at its end. `real` is its length
/// without the zero bytes at the end. Anything it cannot read stays as it is.
pub fn cut(picture: &mut Vec<u8>, real: usize, codec: u8) {
    if real == 0 || real > picture.len() {
        return;
    }
    match codec {
        0 => picture.truncate(without_filler(&picture[..real], &[0x0C])),
        1 => picture.truncate(without_filler(&picture[..real], &[0x4C, 0x01])),
        2 => cut_av1(picture, real),
        _ => {}
    }
}

/// The length of an Annex-B picture without the filler units (`header`) that end it.
fn without_filler(picture: &[u8], header: &[u8]) -> usize {
    let mut rest = picture;
    while let [body @ .., 0x80] = rest {
        let ones = body.iter().rev().take_while(|&&byte| byte == 0xFF).count();
        let Some(before) = body[..body.len() - ones]
            .strip_suffix(header)
            .and_then(|before| before.strip_suffix(&[0, 0, 1]))
        else {
            break;
        };
        let zeros = before.iter().rev().take_while(|&&byte| byte == 0).count();
        if zeros == before.len() {
            break;
        }
        rest = &before[..before.len() - zeros];
    }
    rest.len()
}

fn cut_av1(picture: &mut Vec<u8>, real: usize) {
    let base = picture.as_ptr().addr();
    let mut end = 0;
    // The OBU with the last byte that is not zero: only zero bytes follow it.
    let Some((start, header, payload, kind)) = av1::obus(picture).find_map(|obu| {
        let start = end;
        let payload = obu.payload.as_ptr().addr() - base;
        end = payload + obu.payload.len();
        (end >= real).then_some((start, obu.header.len(), payload, obu.kind))
    }) else {
        return;
    };
    if kind == av1::OBU_PADDING && start > 0 {
        picture.truncate(start);
        return;
    }
    if end == real || real <= payload || !matches!(kind, OBU_TILE_GROUP | OBU_FRAME) {
        picture.truncate(end);
        return;
    }
    let mut at = start + header;
    if payload > at {
        // Never longer than the size it replaces, which was of more bytes.
        let mut size = real - payload;
        loop {
            let more = size > 0x7F;
            picture[at] = (size & 0x7F) as u8 | if more { 0x80 } else { 0 };
            at += 1;
            size >>= 7;
            if !more {
                break;
            }
        }
        picture.copy_within(payload..real, at);
    }
    picture.truncate(at + real - payload);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// As the encoder's session counts it.
    fn cut_all(mut picture: Vec<u8>, codec: u8) -> Vec<u8> {
        let real = picture.iter().rposition(|&byte| byte != 0);
        cut(&mut picture, real.map_or(0, |last| last + 1), codec);
        picture
    }

    fn padded(picture: &[u8], zeros: usize) -> Vec<u8> {
        [picture, &vec![0; zeros]].concat()
    }

    #[test]
    fn zero_bytes_and_filler_units_after_a_picture_go() {
        let h264 = [
            0, 0, 0, 1, 0x67, 0x64, 0, 0x28, 0, 0, 1, 0x65, 0x88, 0, 0, 3, 0x80,
        ];
        let hevc = [
            0, 0, 0, 1, 0x40, 1, 0x0C, 0, 0, 1, 0x26, 1, 0xAF, 0xFF, 0x80,
        ];
        for (codec, picture, filler) in [
            (
                0,
                &h264[..],
                &[0, 0, 0, 1, 0x0C, 0xFF, 0xFF, 0xFF, 0x80][..],
            ),
            (1, &hevc[..], &[0, 0, 1, 0x4C, 1, 0xFF, 0xFF, 0x80][..]),
        ] {
            for zeros in [0, 1, 3, 40_000] {
                assert_eq!(cut_all(padded(picture, zeros), codec), picture);
                let filled = padded(&[picture, filler, filler].concat(), zeros);
                assert_eq!(cut_all(filled, codec), picture);
            }
            // Nothing is left of a unit that is all filler, so it stays.
            assert_eq!(cut_all(filler.to_vec(), codec), filler);
        }
        // The other codec's filler header is a picture's own data.
        let other = [&hevc[..], &[0, 0, 1, 0x0C, 0xFF, 0x80]].concat();
        assert_eq!(cut_all(other.clone(), 1), other);
        assert_eq!(cut_all(vec![0; 40], 1), [0; 40]);
    }

    /// An OBU with its size in as few bytes as it takes, or none.
    fn obu(kind: u8, payload: &[u8], sized: bool) -> Vec<u8> {
        let mut out = vec![kind << 3 | u8::from(sized) << 1];
        if sized {
            av1::write_leb128(&mut out, payload.len() as u64);
        }
        out.extend_from_slice(payload);
        out
    }

    #[test]
    fn av1_padding_goes_from_behind_the_picture_and_from_its_last_tile() {
        let delimiter = obu(av1::OBU_TEMPORAL_DELIMITER, &[], true);
        // Sizes with one, two and three bytes, each padded to one with more.
        for real in [1, 100, 127, 128, 9_000, 16_383, 16_384, 70_000] {
            let mut tile: Vec<u8> = (0..real).map(|n| (n % 251) as u8).collect();
            tile[real - 1] = 0x80;
            for kind in [OBU_FRAME, OBU_TILE_GROUP] {
                let picture = [&delimiter[..], &obu(kind, &tile, true)].concat();
                for zeros in [0, 1, 30, 20_000, 3_000_000] {
                    let behind = padded(&picture, zeros);
                    assert_eq!(cut_all(behind, 2), picture, "{real} {zeros} behind");
                    let inside = obu(kind, &padded(&tile, zeros), true);
                    let inside = [&delimiter[..], &inside].concat();
                    assert_eq!(cut_all(inside.clone(), 2), picture, "{real} {zeros} inside");
                    assert_eq!(cut_all(padded(&inside, 9), 2), picture);
                    let unsized_obu = [&delimiter[..], &obu(kind, &tile, false)].concat();
                    assert_eq!(cut_all(padded(&unsized_obu, zeros), 2), unsized_obu);
                }
            }
        }
    }

    #[test]
    fn av1_units_that_are_no_tiles_keep_their_size() {
        let frame = obu(OBU_FRAME, &[1, 2, 0x80], true);
        let padding = obu(av1::OBU_PADDING, &[7, 0x80], true);
        assert_eq!(cut_all([&frame[..], &padding].concat(), 2), frame);
        assert_eq!(cut_all(padding.clone(), 2), padding);
        // The size of an empty unit is a zero byte.
        let empty = obu(av1::OBU_TEMPORAL_DELIMITER, &[], true);
        assert_eq!(cut_all(padded(&empty, 5), 2), empty);
        let metadata = obu(5, &[1, 0x80, 0, 0], true);
        assert_eq!(cut_all(padded(&metadata, 5), 2), metadata);
        // One that claims to be longer than the data stays.
        let broken = [OBU_FRAME << 3 | 2, 90, 1, 0x80, 0, 0].to_vec();
        assert_eq!(cut_all(broken.clone(), 2), broken);
    }
}
