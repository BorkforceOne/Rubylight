//! Draws captured pictures into the encoder's own input, with the pointer and the couch menu
//! where they belong.
use super::{tone::Tone, worker::Job};
use crate::{capture::Pixel, cursor::Cursor, overlay::Overlay};
use anyhow::{Context, Result, anyhow};
use butterpollo_media_policy::rtsp::Negotiated;
use rubylight_linux_convert::{self as convert, Converter, Format, Matrix, Raster, Source, Target};
use rubylight_linux_encode as native;

pub(super) struct Writer {
    target: Target,
    packing: u8,
    chroma: [Vec<u8>; 2],
    threads: usize,
    main: Option<Converter>,
    /// For the parts drawn over the picture.
    patch: Option<Converter>,
    tone: Tone,
    /// The part of the picture under the pointer, or a changed copy of all of it.
    scratch: Vec<u8>,
    cursor_rows: Vec<u8>,
    tone_map: bool,
}
type Planes<'a> = [native::Plane<'a>];

impl Writer {
    pub fn new(settings: &native::Settings, stream: &Negotiated) -> Self {
        let on_gpu = settings.backend != native::Backend::Software
            && settings.codec != native::Codec::PyroWave;
        let format = match (
            settings.yuv444 || stream.chroma_packing != 0,
            settings.ten_bit,
        ) {
            (true, false) => Format::I444,
            (true, true) if on_gpu => Format::I410Msb,
            (true, true) => Format::I410,
            (false, false) if settings.interleaved_chroma() => Format::Nv12,
            (false, false) => Format::I420,
            (false, true) if on_gpu => Format::P010,
            (false, true) => Format::I010,
        };
        let cores = std::thread::available_parallelism().map_or(1, usize::from);
        Self {
            packing: stream.chroma_packing,
            chroma: Default::default(),
            target: Target {
                format,
                width: stream.width as usize,
                height: stream.height as usize,
                matrix: match stream.color_matrix() {
                    0 => Matrix::Bt601,
                    2 => Matrix::Bt2020,
                    _ => Matrix::Bt709,
                },
                full_range: stream.full_range(),
            },
            threads: cores.div_ceil(2).min(4),
            main: None,
            patch: None,
            tone: Tone::new(stream),
            scratch: Vec::new(),
            cursor_rows: Vec::new(),
            tone_map: stream.sdr_tone_map && !stream.hdr,
        }
    }
    /// The same display metadata snapshot drives conversion and repeat-frame identity.
    pub fn tone_map_peak(&self, job: &Job) -> u16 {
        if self.tone_map && job.image.pixel == Pixel::Rgba10Pq {
            butterpollo_media_policy::hdr::color::tone_map_peak(
                (job.metadata.max_luminance / 10_000) as u16,
            )
        } else {
            0
        }
    }

    /// One compute dispatch handles scaling, colour, the pointer and the panel.
    pub fn view<'a>(&self, job: &'a Job) -> Result<native::View<'a>> {
        let target = (self.target.width as u32, self.target.height as u32);
        let source = (job.image.width, job.image.height);
        let (x, y, w, h) = butterpollo_media_policy::display_policy::letterbox(source, target);
        let menu = job.overlay.as_ref();
        if let Some(menu) = menu {
            menu.validate([target.0, target.1])?;
        }
        Ok(native::View {
            active: [x, y, w, h],
            packing: self.packing,
            visible: [target.0, target.1],
            source_pq: job.image.pixel == Pixel::Rgba10Pq,
            tone_map_peak: self.tone_map_peak(job),
            white_nits: job.white_nits,
            cursor: job.image.cursor.as_ref().map(|cursor| native::Layer {
                at: cursor.position,
                size: [cursor.width, cursor.height],
                rgba: &cursor.pixels,
            }),
            menu: menu.map(|menu| native::Layer {
                at: menu.origin.map(|v| v as i32),
                size: menu.image_size(),
                rgba: &menu.rgba,
            }),
            menu_scale: menu.map_or(1, |menu| menu.scale),
            revision: menu.map_or(0, |menu| menu.revision),
        })
    }
    /// Draws the job's picture into the encoder's planes.
    pub fn write(&mut self, job: &Job, planes: &mut Planes<'_>) -> Result<()> {
        if self.packing == 0 {
            return self.write_image(job, planes);
        }
        let mut chroma = std::mem::take(&mut self.chroma);
        let result = super::packed::write(self.packing, self.target, &mut chroma, planes, |to| {
            self.write_image(job, to)
        });
        self.chroma = chroma;
        result
    }
    fn write_image(&mut self, job: &Job, planes: &mut Planes<'_>) -> Result<()> {
        let image = &job.image;
        let picture = &image.texture;
        let fourcc = picture.fourcc();
        let size = (image.width, image.height);
        let same_size = (self.target.width, self.target.height)
            == (image.width as usize, image.height as usize);
        let toned = self.tone.needed(image.pixel);
        let pq_white = (image.pixel == Pixel::Rgba10Pq).then_some(job.white_nits);
        let done = picture.with_bytes(|bytes, stride| {
            let (width, height) = (size.0 as usize, size.1 as usize);
            let mut source = Raster::new(bytes, stride, width, height)?;
            if !toned && same_size {
                self.convert(fourcc, size, &source, planes)?;
                return match &image.cursor {
                    Some(cursor) => self.pointer(cursor, &source, fourcc, size, pq_white, planes),
                    None => Ok(()),
                };
            }
            // Composite before filtering, but keep the unchanged rows in the capture.
            let row = width * 4;
            let mut patch = std::mem::take(&mut self.cursor_rows);
            if let Some(cursor) = &image.cursor
                && let Some([_, top, _, bottom]) = cursor.covers(size)
            {
                patch.clear();
                patch.reserve(row * (bottom - top) as usize);
                for y in top..bottom {
                    patch.extend_from_slice(source.row(y as usize));
                }
                cursor.draw(
                    &mut patch,
                    row,
                    (size.0, bottom - top),
                    [0, top],
                    fourcc,
                    pq_white,
                );
                source.replace_rows(top as usize, &patch)?;
            }
            let result = if toned {
                let mut scratch = std::mem::take(&mut self.scratch);
                scratch.resize(row * height, 0);
                let peak = self.tone_map_peak(job);
                let fourcc = if peak != 0 {
                    self.tone.map(&mut scratch, row, fourcc, peak, &source)
                } else {
                    self.tone.run(
                        &mut scratch,
                        row,
                        fourcc,
                        image.pixel,
                        job.white_nits,
                        Some(&source),
                    )
                };
                let result = self.convert(
                    fourcc,
                    size,
                    &Raster::new(&scratch, row, width, height)?,
                    planes,
                );
                self.scratch = scratch;
                result
            } else {
                self.convert(fourcc, size, &source, planes)
            };
            self.cursor_rows = patch;
            result
        })?;
        done.context("the capture gives GPU buffers, which this encoder cannot read")??;
        if let Some(overlay) = &job.overlay {
            self.menu(overlay, job, planes)?;
        }
        Ok(())
    }
    fn convert(
        &mut self,
        fourcc: u32,
        size: (u32, u32),
        raster: &Raster<'_>,
        planes: &mut Planes<'_>,
    ) -> Result<()> {
        let source = Source {
            fourcc,
            width: size.0 as usize,
            height: size.1 as usize,
        };
        let converter = cached(&mut self.main, source, self.target, self.threads)?;
        let mut planes: Vec<_> = planes
            .iter_mut()
            .map(|plane| convert::Plane {
                data: &mut *plane.data,
                stride: plane.stride,
            })
            .collect();
        converter
            .run_raster(raster, &mut planes)
            .map_err(|error| anyhow!("the picture could not be converted: {error}"))
    }
    /// Converts a packed picture into the part of the planes that starts at `at`, which is even.
    fn draw(
        &mut self,
        fourcc: u32,
        at: [u32; 2],
        size: [u32; 2],
        bytes: &[u8],
        planes: &mut Planes<'_>,
    ) -> Result<()> {
        let source = Source {
            fourcc,
            width: size[0] as usize,
            height: size[1] as usize,
        };
        let target = Target {
            width: source.width,
            height: source.height,
            ..self.target
        };
        let format = target.format;
        let converter = cached(&mut self.patch, source, target, 1)?;
        let mut parts = Vec::with_capacity(planes.len());
        for (index, plane) in planes.iter_mut().enumerate() {
            // The bytes and rows before the part are those of a picture that ends where it
            // starts.
            let (left, above) = format.plane_size(index, at[0] as usize, at[1] as usize);
            let from = above * plane.stride + left;
            parts.push(convert::Plane {
                data: plane
                    .data
                    .get_mut(from..)
                    .context("a part drawn over the picture lies outside it")?,
                stride: plane.stride,
            });
        }
        converter
            .run(bytes, source.width * 4, &mut parts)
            .map_err(|error| anyhow!("a part of the picture could not be converted: {error}"))
    }
    fn pointer(
        &mut self,
        cursor: &Cursor,
        source: &Raster<'_>,
        fourcc: u32,
        size: (u32, u32),
        pq_white: Option<f32>,
        planes: &mut Planes<'_>,
    ) -> Result<()> {
        let Some([left, top, right, bottom]) = cursor.covers(size) else {
            return Ok(());
        };
        // Whole blocks of chroma; the stream's size is even.
        let (left, top) = (left & !1, top & !1);
        let (right, bottom) = (
            right.next_multiple_of(2).min(size.0),
            bottom.next_multiple_of(2).min(size.1),
        );
        let part = [right - left, bottom - top];
        let row = part[0] as usize * 4;
        let mut scratch = std::mem::take(&mut self.scratch);
        scratch.clear();
        for y in top..bottom {
            let from = left as usize * 4;
            scratch.extend_from_slice(&source.row(y as usize)[from..from + row]);
        }
        cursor.draw(
            &mut scratch,
            row,
            (part[0], part[1]),
            [left, top],
            fourcc,
            pq_white,
        );
        let result = self.draw(fourcc, [left, top], part, &scratch, planes);
        self.scratch = scratch;
        result
    }
    /// The couch menu's panel, in the stream's own pixels.
    fn menu(&mut self, overlay: &Overlay, job: &Job, planes: &mut Planes<'_>) -> Result<()> {
        overlay.validate([self.target.width as u32, self.target.height as u32])?;
        let (scale, [width, height]) = (overlay.scale as usize, overlay.size);
        let across = width as usize / scale * 4;
        let mut scratch = std::mem::take(&mut self.scratch);
        scratch.clear();
        for line in overlay.rgba.chunks_exact(across.max(4)) {
            let start = scratch.len();
            for pixel in line.as_chunks::<4>().0 {
                for _ in 0..scale {
                    scratch.extend_from_slice(pixel);
                }
            }
            let end = scratch.len();
            for _ in 1..scale {
                scratch.extend_from_within(start..end);
            }
        }
        scratch.resize(width as usize * height as usize * 4, 0);
        // The opaque panel replaced the cursor in this region. Put the visible part
        // back on this layer only, before converting the panel to the stream's colour.
        if let Some(cursor) = &job.image.cursor
            && let Some(main) = &self.main
        {
            menu_pointer(&mut scratch, overlay, cursor, main, &self.tone);
        }
        let mut fourcc = convert::XBGR8888;
        if self.tone.needed(Pixel::Bgra8) {
            let row = width as usize * 4;
            fourcc = self.tone.run(
                &mut scratch,
                row,
                fourcc,
                Pixel::Bgra8,
                job.white_nits,
                None,
            );
        }
        let result = self.draw(fourcc, overlay.origin, overlay.size, &scratch, planes);
        self.scratch = scratch;
        result
    }
}

fn menu_pointer(bytes: &mut [u8], menu: &Overlay, cursor: &Cursor, main: &Converter, tone: &Tone) {
    let source = main.source();
    let Some([left, top, right, bottom]) =
        cursor.covers((source.width as u32, source.height as u32))
    else {
        return;
    };
    let active = main.active();
    // Invert rgb.glsl's nearest sampling at target pixel centres, then visit only
    // the intersection with the expanded panel. The cursor never covers a bar.
    let axis = |i: usize, first: u32, end: u32| {
        let (origin, span) = (active[i], active[i + 2]);
        let length = [source.width, source.height][i];
        let base = menu.origin[i] as usize;
        let edge = |v: u32| {
            let at = origin + (v as usize * span + (length - 1) / 2) / length;
            at.clamp(base, base + menu.size[i] as usize)
        };
        (edge(first)..edge(end)).map(move |at| {
            let pixel = ((at - origin) * 2 + 1) * length / (span * 2);
            (
                at - base,
                (pixel as i64 - i64::from(cursor.position[i])) as usize,
            )
        })
    };
    let columns = axis(0, left, right);
    let menu_pixels = bytes.as_chunks_mut::<4>().0;
    let pointer = cursor.pixels.as_chunks::<4>().0;
    for (row, y) in axis(1, top, bottom) {
        for (column, x) in columns.clone() {
            let to = row * menu.size[0] as usize + column;
            tone.blend_menu(&mut menu_pixels[to], pointer[y * cursor.width as usize + x]);
        }
    }
}

fn cached(
    kept: &mut Option<Converter>,
    source: Source,
    target: Target,
    threads: usize,
) -> Result<&mut Converter> {
    if kept
        .as_ref()
        .is_none_or(|old| old.source() != source || old.target() != target)
    {
        *kept = None;
        let made = Converter::new(source, target, threads)
            .map_err(|error| anyhow!("the picture's format cannot be converted: {error}"))?;
        *kept = Some(made);
    }
    kept.as_mut().context("no converter")
}

#[test]
fn scaled_cursor_over_panel_stays_out_of_letterbox() {
    let source = Source {
        width: 4,
        height: 2,
        fourcc: convert::XRGB8888,
    };
    let target = Target {
        width: 32,
        height: 32,
        format: Format::Nv12,
        matrix: Matrix::Bt709,
        full_range: false,
    };
    let main = Converter::new(source, target, 1).unwrap();
    // Only the pointer's bottom-right pixel lands on the panel, below the top bar.
    let menu = Overlay::new(1, [16, 0], [16, 16], 2, vec![0; 8 * 8 * 4].into());
    let mut pixels = [0; 16];
    pixels[14..].fill(128); // Half-transparent red in premultiplied BGRA.
    let cursor = Cursor::from_premultiplied((2, 2, 8), &pixels, [1, -1], [0, 0]);
    for (hdr, red) in [(false, 128), (true, 188)] {
        let tone = Tone::new(&Negotiated {
            hdr,
            ..Default::default()
        });
        let mut panel = [[0u8; 4]; 16 * 16];
        menu_pointer(panel.as_flattened_mut(), &menu, &cursor, &main, &tone);
        for (i, pixel) in panel.iter().enumerate() {
            let covered = i % 16 < 8 && i / 16 >= 8;
            assert_eq!(pixel[0], if covered { red } else { 0 });
        }
    }
}
