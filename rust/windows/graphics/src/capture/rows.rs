//! A few rows of an FP16 picture for the CPU, about one picture a second
//! (`butterpollo_media_policy::hdr_picture::Check`): copied on the GPU and read once the copy is
//! done, so nothing waits for it and a 4K picture costs 16 rows instead of 2160.
use super::*;

/// Rows copied, spread evenly from top to bottom.
const ROWS: u32 = 16;
/// Pixels read of each row, spread evenly from side to side.
const COLUMNS: u32 = 256;

#[derive(Default)]
pub struct Rows {
    stage: Option<Stage>,
}
struct Stage {
    /// The device the copy ran on, by [`Device::key`].
    device: usize,
    texture: ID3D11Texture2D,
    width: u32,
    rows: u32,
    pending: bool,
}

/// The rows read of a picture `height` rows tall: the middles of equal bands.
fn picked(height: u32) -> impl Iterator<Item = u32> {
    let rows = height.min(ROWS);
    (0..rows).map(move |row| ((2 * row + 1) * height) / (2 * rows))
}

impl Rows {
    /// Whether a copy waits to be read.
    pub fn pending(&self) -> bool {
        self.stage.as_ref().is_some_and(|stage| stage.pending)
    }
    /// Copies `image`'s rows; true when it did. An image in another format is left alone.
    pub fn copy(&mut self, image: &GpuImage) -> Result<bool> {
        if image.pixel != Pixel::RgbaF16 || image.width == 0 || image.height == 0 {
            return Ok(false);
        }
        let rows = image.height.min(ROWS);
        let device = image.gpu.key();
        let fits = |stage: &Stage| {
            stage.device == device && stage.width == image.width && stage.rows == rows
        };
        if !self.stage.as_ref().is_some_and(fits) {
            let desc = D3D11_TEXTURE2D_DESC {
                Width: image.width,
                Height: rows,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_R16G16B16A16_FLOAT,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                Usage: D3D11_USAGE_STAGING,
                CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                ..Default::default()
            };
            let mut texture = None;
            // SAFETY: `desc` and the out-pointer are live for the call.
            unsafe {
                image
                    .gpu
                    .device
                    .CreateTexture2D(&desc, None, Some(&mut texture))?;
            }
            self.stage = Some(Stage {
                device,
                texture: texture.context("no texture for the picture's rows")?,
                width: image.width,
                rows,
                pending: false,
            });
        }
        image.order_d3d11()?;
        let stage = self.stage.as_mut().context("no rows to copy into")?;
        for (row, y) in picked(image.height).enumerate() {
            let area = D3D11_BOX {
                left: 0,
                top: y,
                front: 0,
                right: image.width,
                bottom: y + 1,
                back: 1,
            };
            // SAFETY: both textures are of the same live device and format, and `area` lies
            // inside the source: `picked` stays below its height.
            unsafe {
                image.gpu.context.CopySubresourceRegion(
                    &stage.texture,
                    0,
                    0,
                    row as u32,
                    0,
                    &*image.texture,
                    0,
                    Some(&area),
                );
            }
        }
        stage.pending = true;
        Ok(true)
    }
    /// The copied pixels in scRGB, once the GPU is done; `None` before that.
    pub fn read(&mut self, gpu: &Device) -> Result<Option<Vec<[f32; 3]>>> {
        let Some(stage) = self.stage.as_mut().filter(|stage| stage.pending) else {
            return Ok(None);
        };
        if stage.device != gpu.key() {
            // The capture moved to a new device; the copy went with the old one.
            self.stage = None;
            return Ok(None);
        }
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        // SAFETY: `texture` is a live staging texture of `gpu`, and `mapped` a live local.
        match unsafe {
            gpu.context.Map(
                &stage.texture,
                0,
                D3D11_MAP_READ,
                D3D11_MAP_FLAG_DO_NOT_WAIT.0 as u32,
                Some(&mut mapped),
            )
        } {
            Ok(()) => {}
            Err(error) if error.code() == DXGI_ERROR_WAS_STILL_DRAWING => return Ok(None),
            Err(error) => {
                self.stage = None;
                return Err(error.into());
            }
        }
        let columns = stage.width.min(COLUMNS);
        let mut pixels = Vec::with_capacity((stage.rows * columns) as usize);
        for row in 0..stage.rows {
            for column in 0..columns {
                let x = (2 * column + 1) * stage.width / (2 * columns);
                let at = row as usize * mapped.RowPitch as usize + x as usize * 8;
                // SAFETY: `x < width` and `row < rows`, so these eight bytes lie inside the
                // mapped `RowPitch * rows` bytes; an unaligned read of plain numbers.
                let half: [u16; 4] = unsafe {
                    mapped
                        .pData
                        .cast::<u8>()
                        .add(at)
                        .cast::<[u16; 4]>()
                        .read_unaligned()
                };
                pixels.push([half[0], half[1], half[2]].map(|v| half::f16::from_bits(v).to_f32()));
            }
        }
        // SAFETY: mapped above and no longer read.
        unsafe { gpu.context.Unmap(&stage.texture, 0) };
        stage.pending = false;
        Ok(Some(pixels))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_spread_over_the_picture_and_stay_inside_it() {
        for height in [1, 2, 15, 16, 17, 1080, 2160] {
            let rows: Vec<_> = picked(height).collect();
            assert_eq!(rows.len() as u32, height.min(ROWS));
            assert!(rows.iter().all(|row| *row < height), "{height}: {rows:?}");
            assert!(rows.windows(2).all(|pair| pair[0] < pair[1]), "{height}");
        }
    }

    #[test]
    fn a_pictures_rows_come_back_as_they_went_in() -> Result<()> {
        let gpu = Device::warp_for_test()?;
        let (width, height) = (300u32, 32u32);
        let mut bytes = Vec::new();
        for y in 0..height {
            for x in 0..width {
                for value in [x as f32 / 300., y as f32, -0.5, 1.] {
                    bytes.extend_from_slice(&half::f16::from_f32(value).to_le_bytes());
                }
            }
        }
        let image = GpuImage::upload(
            &gpu,
            &Image {
                width,
                height,
                stride: width as usize * 8,
                bytes,
                captured: Instant::now(),
                pixel: Pixel::RgbaF16,
            },
        )?;
        let mut rows = Rows::default();
        assert!(rows.read(&gpu)?.is_none(), "nothing copied yet");
        assert!(rows.copy(&image)?);
        assert!(rows.pending());
        let deadline = Instant::now() + Duration::from_secs(10);
        let pixels = loop {
            if let Some(pixels) = rows.read(&gpu)? {
                break pixels;
            }
            assert!(Instant::now() < deadline, "the copy never finished");
            std::thread::sleep(Duration::from_millis(1));
        };
        assert!(!rows.pending());
        assert_eq!(pixels.len(), 16 * 256);
        assert_eq!(pixels[0][1], 1., "the first band's middle row");
        assert_eq!(pixels[15 * 256][1], 31.);
        assert!(pixels.iter().all(|pixel| pixel[2] == -0.5));
        assert!(pixels[255][0] > 0.99);
        // A labelled picture is not checked again, nor an 8-bit one.
        let labelled = image.read_as_hdr10().unwrap();
        assert!(!rows.copy(&labelled)?);
        assert_eq!(labelled.in_hdr(), Some(true));
        assert!(labelled.read_as_hdr10().is_none());
        Ok(())
    }
}
