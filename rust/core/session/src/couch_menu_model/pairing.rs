//! Fixed logical panel for the full-screen PIN prompt. Painting and touch
//! targets share one grid. The renderer never receives the entered digits.
use super::{
    theme::*,
    widgets::{self, Canvas},
};
use crate::pairing_popup::PopupFocus;
use butterpollo_input_policy::couch_menu::font::{Type, Weight::*};

pub const SIZE: [i32; 2] = [760, 920];
const MARGIN: f32 = 40.;
const WIDTH: f32 = SIZE[0] as f32 - 2. * MARGIN;

fn controls() -> impl Iterator<Item = (PopupFocus, [f32; 4])> {
    PopupFocus::ALL.into_iter().enumerate().map(|(i, key)| {
        let (row, column, columns) = if i < 12 {
            (i / 3, i % 3, 3)
        } else {
            (4, i - 12, 2)
        };
        let stride = (WIDTH + 16.) / columns as f32;
        (
            key,
            [
                MARGIN + column as f32 * stride,
                334. + row as f32 * 100.,
                stride - 16.,
                84.,
            ],
        )
    })
}

pub fn hit_test(x: f32, y: f32) -> Option<PopupFocus> {
    controls()
        .find(|(_, [left, top, w, h])| {
            (*left..*left + w).contains(&x) && (*top..*top + h).contains(&y)
        })
        .map(|(key, _)| key)
}

pub struct Panel {
    canvas: Canvas,
    previous: Option<(PopupFocus, usize)>,
}

impl Panel {
    pub fn new(device: &str, source: &str) -> Self {
        let mut canvas = Canvas::panel(SIZE, 1.);
        widgets::gem(&mut canvas, [MARGIN, 32.], 36.);
        canvas.text("Rubylight", Type::new(Bold, 27.), [88., 60.], INK);
        canvas.text(
            "Pair this device?",
            Type::new(Bold, 45.),
            [MARGIN, 128.],
            INK,
        );
        let name = Type::new(Semibold, 31.);
        canvas.text(&name.fit(device, WIDTH), name, [MARGIN, 175.], INK);
        let detail = Type::new(Regular, 25.);
        canvas.text(
            &detail.fit(&format!("From {source}"), WIDTH),
            detail,
            [MARGIN, 211.],
            INK_2,
        );
        canvas.text(
            "Enter the PIN it shows to allow streaming.",
            detail,
            [MARGIN, 255.],
            INK_2,
        );
        canvas.text(
            "A / Enter   Select        X / Backspace   Erase        Esc   Deny",
            Type::new(Semibold, 22.),
            [MARGIN, 878.],
            MUTED,
        );
        Self {
            canvas,
            previous: None,
        }
    }

    pub fn draw(&mut self, focus: PopupFocus, filled: usize, seconds: u64) -> &[u8] {
        let canvas = &mut self.canvas;
        let timer = format!("{}:{:02} left", seconds / 60, seconds % 60);
        let style = Type::new(Semibold, 25.);
        canvas.rounded([510., 28., 210., 46.], 0., PANEL);
        canvas.text(
            &timer,
            style,
            [MARGIN + WIDTH - style.width(&timer), 60.],
            MUTED,
        );
        // The timer is the only changing part while the user is idle.
        if self.previous == Some((focus, filled)) {
            return &canvas.rgba;
        }
        let previous = self.previous.replace((focus, filled));
        canvas.rounded([280., 278., 200., 34.], 0., PANEL);
        for i in 0..4 {
            let at = [302. + i as f32 * 52., 295.];
            canvas.circle(at, 12., OUTLINE);
            canvas.circle(at, 9., if i < filled { INK } else { PANEL });
        }
        for (key, rect) in controls() {
            if let Some((old, count)) = previous
                && key != old
                && key != focus
                && !(key == PopupFocus::Approve && (count == 4) != (filled == 4))
            {
                continue;
            }
            let [x, y, w, h] = rect;
            let selected = focus == key;
            let (label, colour, background, px) = match key {
                PopupFocus::Keypad(d) => {
                    let digits = ["0", "1", "2", "3", "4", "5", "6", "7", "8", "9"];
                    (digits[usize::from(d)], INK, KEYCAP, 40.)
                }
                PopupFocus::Backspace => ("Erase", INK_2, KEYCAP, 29.),
                PopupFocus::Clear => ("Clear", INK_2, KEYCAP, 29.),
                PopupFocus::Deny => ("Deny", DANGER, DANGER_SOFT, 31.),
                PopupFocus::Approve if filled == 4 => ("Approve", ACCENT_INK, ACCENT, 31.),
                PopupFocus::Approve => ("Approve", MUTED, QUIET, 31.),
            };
            canvas.rounded(rect, 0., PANEL);
            if selected {
                canvas.outlined(rect, 15., 4., FOCUS, background);
            } else {
                canvas.rounded(rect, 15., background);
            }
            let style = Type::new(Semibold, px);
            canvas.text(
                label,
                style,
                [x + (w - style.width(label)) / 2., y + h / 2. + px * 0.35],
                colour,
            );
        }
        &canvas.rgba
    }
}
