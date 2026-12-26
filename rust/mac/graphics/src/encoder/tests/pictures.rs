//! Synthetic pictures: colour bars, and a moving scene that is hard to encode.
use super::*;
use crate::capture::Pixel;

pub fn image(width: u32, height: u32, colour: impl Fn(u32, u32) -> [u8; 3]) -> Image {
    let mut bytes = Vec::with_capacity((width * height * 4) as usize);
    for y in 0..height {
        for x in 0..width {
            let [red, green, blue] = colour(x, y);
            bytes.extend_from_slice(&[blue, green, red, 255]);
        }
    }
    Image {
        width,
        height,
        stride: width as usize * 4,
        bytes,
        captured: Instant::now(),
        pixel: Pixel::Bgra8,
    }
}

pub fn upload(image: &Image) -> GpuImage {
    GpuImage::upload(&Device::none(), image).unwrap()
}

pub const BARS: [[u8; 3]; 8] = [
    [255, 255, 255],
    [255, 255, 0],
    [0, 255, 255],
    [0, 255, 0],
    [255, 0, 255],
    [255, 0, 0],
    [0, 0, 255],
    [40, 90, 160],
];

pub fn bars(width: u32, height: u32) -> Image {
    image(width, height, |x, _| BARS[(x * 8 / width) as usize])
}

/// Detail at every scale with grain on top, moving with `turn`. `scene` changes all of it.
pub fn busy(width: u32, height: u32, turn: u32, scene: u32) -> Image {
    let blocks = |x: u32, y: u32, size: u32| {
        let mixed = (x / size).wrapping_mul(73_856_093)
            ^ (y / size).wrapping_mul(19_349_663)
            ^ (size + scene * 977).wrapping_mul(83_492_791);
        ((mixed ^ (mixed >> 13)).wrapping_mul(1_274_126_177) >> 24) as i32
    };
    image(width, height, |x, y| {
        let (x, y) = (x + turn * 11, y + turn * 5);
        let shade = [16, 32, 64, 128]
            .map(|size| blocks(x, y, size))
            .iter()
            .sum::<i32>()
            / 4;
        let grain = blocks(x, y, 1) / 8 - 16;
        [
            shade * 3 / 5 + grain + (y / 32 % 64) as i32,
            shade * 4 / 5 + grain + (x / 32 % 64) as i32,
            shade + grain + ((x * 7 + y * 3) / 16 % 32) as i32,
        ]
        .map(|value| value.clamp(0, 255) as u8)
    })
}

/// Eight bars that spell `number`, black or white, over the whole picture.
pub fn numbered(width: u32, height: u32, number: u8) -> Image {
    image(width, height, |x, _| {
        [if number >> (x * 8 / width) & 1 == 1 {
            230
        } else {
            20
        }; 3]
    })
}
