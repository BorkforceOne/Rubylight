//! Map pointer coordinates between a display and a letterboxed stream.
use super::Record;

#[derive(Clone, Copy, Debug, Default)]
pub struct Rect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}
pub type Size = (u32, u32);
pub type Picture = (u32, u32, u32, u32);
pub struct Mapping {
    pub display: Rect,
    pub screen: Rect,
    pub picture: Option<(Size, Picture)>,
}

impl Rect {
    pub(super) fn size(self) -> Option<Size> {
        Some((
            u32::try_from(self.right - self.left).ok()?,
            u32::try_from(self.bottom - self.top).ok()?,
        ))
    }
    pub fn picture(self, stream: Option<Size>) -> Option<(Size, Picture)> {
        let stream = stream?;
        butterpollo_media_policy::display_policy::picture(self.size()?, stream).map(|p| (stream, p))
    }
    /// A desktop point as fractions of the stream, when it is on the display at
    /// `rect` whose picture sits at `picture` in the stream (None: it fills it).
    pub fn cursor(
        self,
        [px, py]: [i32; 2],
        picture: Option<(Size, Picture)>,
    ) -> Option<(f32, f32)> {
        let on = |value: i32, start: i32, end: i32| {
            (start < end && (start..end).contains(&value))
                .then(|| f64::from(value - start) / f64::from(end - start))
        };
        let (x, y) = (
            on(px, self.left, self.right)?,
            on(py, self.top, self.bottom)?,
        );
        let (x, y) = match picture {
            Some((stream, (left, top, width, height))) => (
                (f64::from(left) + x * f64::from(width)) / f64::from(stream.0),
                (f64::from(top) + y * f64::from(height)) / f64::from(stream.1),
            ),
            None => (x, y),
        };
        Some((x as f32, y as f32))
    }
}
/// A point on the stream as fractions of the display.
pub fn on_display(x: f32, y: f32, picture: Option<(Size, Picture)>) -> (f32, f32) {
    match picture {
        Some((stream, picture)) => {
            let (x, y) = butterpollo_media_policy::display_policy::stream_to_picture(
                (f64::from(x), f64::from(y)),
                stream,
                picture,
            );
            (x as f32, y as f32)
        }
        None => (x, y),
    }
}

impl Mapping {
    /// The desktop pixel for tap notifications and the normalized absolute report.
    pub(super) fn absolute(self, x: i16, y: i16, width: i16, height: i16) -> ([i32; 2], Record) {
        let Mapping {
            display: rect,
            screen,
            picture,
        } = self;
        let left = screen.left;
        let top = screen.top;
        let w = (screen.right - screen.left).max(1);
        let h = (screen.bottom - screen.top).max(1);
        // The client's far edge is the display's last pixel, not the
        // first pixel of its neighbour.
        let (width, height) = (i64::from(width).max(1), i64::from(height).max(1));
        let (span_x, span_y) = (
            i64::from((rect.right - rect.left - 1).max(0)),
            i64::from((rect.bottom - rect.top - 1).max(0)),
        );
        let (px, py) = match picture {
            // The client's size is the stream's picture with its bars.
            Some((stream, picture)) => {
                let (fx, fy) = butterpollo_media_policy::display_policy::stream_to_picture(
                    (
                        i64::from(x).clamp(0, width) as f64 / width as f64,
                        i64::from(y).clamp(0, height) as f64 / height as f64,
                    ),
                    stream,
                    picture,
                );
                (
                    rect.left + (fx * span_x as f64).round() as i32,
                    rect.top + (fy * span_y as f64).round() as i32,
                )
            }
            None => (
                rect.left + ((i64::from(x).clamp(0, width) * span_x + width / 2) / width) as i32,
                rect.top + ((i64::from(y).clamp(0, height) * span_y + height / 2) / height) as i32,
            ),
        };
        let denom_x = i64::from((w - 1).max(1));
        let denom_y = i64::from((h - 1).max(1));
        let rx = i64::from(px - left).clamp(0, denom_x);
        let ry = i64::from(py - top).clamp(0, denom_y);
        (
            [px, py],
            Record::Absolute {
                x: ((rx * 65535 + denom_x / 2) / denom_x) as i32,
                y: ((ry * 65535 + denom_y / 2) / denom_y) as i32,
            },
        )
    }
}
