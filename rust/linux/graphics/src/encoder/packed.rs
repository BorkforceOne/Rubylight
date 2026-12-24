//! Pack the negotiated 4:4:4 layout into an ordinary 4:2:0 encoder's input.
//! Luma goes directly to its final rows. Only the two chroma planes need scratch space.
use anyhow::{Context, Result, ensure};
use rubylight_linux_convert::{Format, Target};
use rubylight_linux_encode::Plane;
use rubylight_protocol::packed444::{Geometry, LAYERED_VERSION};

pub(super) fn write(
    version: u8,
    target: Target,
    scratch: &mut [Vec<u8>; 2],
    planes: &mut [Plane<'_>],
    draw: impl FnOnce(&mut [Plane<'_>]) -> Result<()>,
) -> Result<()> {
    let (width, height) = (target.width, target.height);
    let geometry =
        Geometry::new(width as u32, height as u32).context("invalid packed 4:4:4 size")?;
    let (w, h) = (
        geometry.padded_width as usize,
        geometry.padded_height as usize,
    );
    let bytes = target.format.bytes_per_sample();
    let (y, chroma) = planes.split_first_mut().context("missing luma plane")?;
    let stride = y.stride;
    ensure!(
        stride >= w * bytes && y.data.len() >= stride * h * 2,
        "short packed luma plane"
    );
    let (base, extra) = y.data.split_at_mut(stride * h);
    let [u, v] = scratch;
    let row = width * bytes;
    u.resize(row * height, 0);
    v.resize(row * height, 0);
    draw(&mut [
        Plane { data: base, stride },
        Plane {
            data: u,
            stride: row,
        },
        Plane {
            data: v,
            stride: row,
        },
    ])?;
    // The aligned edges repeat the final visible column and row.
    if width != w {
        for line in base.chunks_exact_mut(stride).take(height) {
            for x in width..w {
                line.copy_within(row - bytes..row, x * bytes);
            }
        }
    }
    for y in height..h {
        let start = (height - 1) * stride;
        base.copy_within(start..start + w * bytes, y * stride);
    }
    let step = if chroma.len() == 1 { 2 } else { 1 };
    ensure!(
        chroma.len() == 3 - step,
        "invalid packed chroma plane count"
    );
    let layered = version == LAYERED_VERSION;
    let shift = if target.format == Format::I410Msb {
        6
    } else {
        0
    };
    for (plane, data) in scratch.iter().enumerate() {
        let to = &mut chroma[if step == 2 { 0 } else { plane }];
        ensure!(
            to.stride >= w / 2 * bytes * step && to.data.len() >= h * to.stride,
            "short packed chroma plane"
        );
        let pitch = to.stride;
        for y in 0..h {
            let from = y.min(height - 1) * row;
            let anchor = (y & !1).min(height - 1) * row;
            let uv_y = if layered {
                y / 2 + (y % 2) * (h / 2)
            } else {
                y
            };
            let uv = &mut to.data[uv_y * pitch..][..pitch];
            let odd = &mut extra[y * stride + plane * (w / 2) * bytes..][..(w / 2) * bytes];
            let read = |y: usize, x: usize| {
                let i = y + x.min(width - 1) * bytes;
                if bytes == 1 {
                    u16::from(data[i])
                } else {
                    u16::from_ne_bytes([data[i], data[i + 1]]) >> shift
                }
            };
            let put = |dst: &mut [u8], x: usize, value: u16| {
                if bytes == 1 {
                    dst[x] = value as u8;
                } else {
                    dst[x * 2..][..2].copy_from_slice(&(value << shift).to_ne_bytes());
                }
            };
            for x in 0..w / 2 {
                let mut even = read(from, x * 2);
                let mut right = read(from, x * 2 + 1);
                if layered {
                    let center = read(anchor, x * 2);
                    let max = if bytes == 1 { 255 } else { 1023 };
                    let detail = |value: u16| ((value + max + 2 - center) / 2).min(max);
                    if y % 2 == 1 {
                        even = detail(even);
                    }
                    right = detail(right);
                }
                put(uv, x * step + if step == 2 { plane } else { 0 }, even);
                put(odd, x, right);
            }
        }
    }
    Ok(())
}
