//! The controller in the remapping editor. Keep the physical labels and input positions
//! after a remap. A shorter screen gets a wider pad, with room for a press on every arrow.

use super::*;
use crate::gamepad_types::{AXIS_NAMES, BUTTON_NAMES};
use crate::ui::widgets::{button_with, clicked_for};

#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub(in crate::ui) enum Point {
    Button(usize),
    Trigger(usize),
}

impl Point {
    pub(in crate::ui) fn label(self, layout: StudioLayout) -> &'static str {
        match self {
            Self::Button(i @ 0..4)
                if matches!(layout, StudioLayout::PlayStation | StudioLayout::Nintendo) =>
            {
                layout.face_labels(false)[i]
            }
            Self::Button(i) => tr(BUTTON_NAMES[i]),
            Self::Trigger(i) => tr(AXIS_NAMES[4 + i]),
        }
    }

    pub(in crate::ui) fn id(self) -> Id {
        Id::unique(("remap-control", self))
    }
}

/// Positions in button widths. The narrow pad stacks the grips under the two clusters,
/// instead of shrinking the face buttons or letting D-pad hit regions overlap.
struct Diagram {
    layout: StudioLayout,
    wide: bool,
    pitch: f32,
    size: f32,
}

impl Diagram {
    fn new(layout: StudioLayout, width: f32, tv: bool) -> Self {
        let target = if tv { 72.0 } else { BUTTON_H };
        let wide = width >= 11.6 * (target + 4.0);
        let pitch = if wide {
            target + 4.0
        } else {
            (width / 6.2).min(target + 2.0)
        };
        Self {
            layout,
            wide,
            pitch,
            size: target.min(pitch).floor(),
        }
    }

    fn height(&self) -> f32 {
        self.pitch
            * match (self.wide, self.layout) {
                (false, _) => 6.85,
                (true, StudioLayout::SteamDeck) => 5.1,
                _ => 6.3,
            }
    }

    fn shell(&self, painter: &Painter, origin: Pos2) {
        let fill = if high_contrast() {
            *SURFACE_LOWEST
        } else {
            shade::TINT_SELECTED_FILL.get()
        };
        let stroke = Stroke::new(1.5, *OUTLINE);
        let p = |x, y| origin + vec2(x, y) * self.pitch;
        if self.wide && self.layout != StudioLayout::SteamDeck {
            paint_grips(
                painter,
                |x, y| p(x * 0.06, 1.1 + (y + 32.0) * 0.063),
                fill,
                stroke,
            );
        } else {
            let (w, bottom) = if self.wide { (5.7, 4.88) } else { (3.1, 6.74) };
            painter.rect(
                Rect::from_min_max(p(-w, 1.1), p(w, bottom)),
                28,
                fill,
                stroke,
                StrokeKind::Inside,
            );
            if self.wide {
                painter.rect(
                    Rect::from_min_max(p(-1.38, 1.56), p(1.38, 3.32)),
                    6,
                    group_fill(),
                    stroke,
                    StrokeKind::Inside,
                );
            }
        }
    }

    fn controls(&self, origin: Pos2, mut add: impl FnMut(Point, Rect, ControlTarget)) {
        use ControlTarget::{Dpad, Face, Menu, Shoulder, Stick, Touchpad, Trigger};
        use StudioLayout::*;
        let s = self.pitch;
        let size = self.size;
        let wide = self.wide;
        let mut place = |control: ControlTarget, x: f32, y: f32, width: f32| {
            let point = match control {
                Face(i) => Point::Button(i),
                Menu(i) => Point::Button(4 + i),
                Stick(i) => Point::Button(7 + i),
                Shoulder(i) => Point::Button(9 + i),
                Dpad(i) => Point::Button(11 + i),
                Touchpad(_) => Point::Button(20),
                Trigger(i) => Point::Trigger(i),
            };
            let at = origin + vec2(x, y) * s;
            // Whole logical points keep a 48-point button exactly 48 points across
            // even after a fractional scroll or when the column width is odd.
            let rect =
                Rect::from_center_size(pos2(at.x.round(), at.y.round()), vec2(width * size, size));
            add(point, rect, control);
        };
        let (face, dpad, sticks, menu, home) = match (wide, self.layout) {
            (true, SteamDeck) => ((3.96, 2.9), (-3.96, 2.9), [(2.60, 1.70); 2], 1.55, 3.96),
            (true, PlayStation) => ((3.48, 2.85), (-3.48, 2.85), [(1.72, 3.89); 2], 1.72, 3.72),
            (true, _) => (
                (3.48, 2.85),
                (-2.05, 3.02),
                [(3.54, 2.00), (1.85, 3.89)],
                1.04,
                1.82,
            ),
            (false, SteamDeck) => ((1.55, 3.98), (-1.55, 3.98), [(2.56, 2.86); 2], 1.12, 5.86),
            (false, PlayStation) => ((1.55, 3.98), (-1.55, 3.98), [(1.49, 6.08); 2], 1.64, 5.86),
            (false, _) => (
                (1.55, 3.98),
                (-1.55, 3.98),
                [(2.56, 2.86), (1.49, 6.08)],
                1.12,
                1.82,
            ),
        };
        for (i, sign) in [-1.0, 1.0].into_iter().enumerate() {
            place(
                Trigger(i),
                sign * if wide { 3.84 } else { 2.16 },
                0.55,
                1.36,
            );
            place(
                Shoulder(i),
                sign * if wide { 2.31 } else { 0.74 },
                0.55,
                1.36,
            );
            place(Menu(i * 2), sign * menu, 1.82, 1.0);
            let (x, y) = sticks[i];
            place(Stick(i), x * sign, y, 1.0);
            if self.layout == SteamDeck {
                let (x, y) = if wide { (2.11, 4.0) } else { (1.49, 6.08) };
                place(Touchpad(i), sign * x, y, 1.0);
            }
        }
        place(Menu(1), 0.0, home, 1.0);
        if self.layout == PlayStation {
            place(Touchpad(0), 0.0, 1.82, 2.0);
        }
        for (i, (x, y)) in [(0.0, 1.0), (1.0, 0.0), (-1.0, 0.0), (0.0, -1.0)]
            .into_iter()
            .enumerate()
        {
            place(Face(i), face.0 + x, face.1 + y, 1.0);
        }
        for (i, (x, y)) in [(0.0, -1.0), (0.0, 1.0), (-1.0, 0.0), (1.0, 0.0)]
            .into_iter()
            .enumerate()
        {
            place(Dpad(i), dpad.0 + x, dpad.1 + y, 1.0);
        }
    }
}

pub(in crate::ui) fn picture(
    ui: &mut Ui,
    layout: StudioLayout,
    pad: Option<&PadEntry>,
    key: &str,
    selected: Option<Point>,
) -> Option<Point> {
    let width = ui.available_width();
    let diagram = Diagram::new(layout, width, crate::ui::safe_area::is_tv(ui.ctx()));
    let (_, rect) = ui.allocate_space(vec2(width, diagram.height()));
    let origin = rect.center_top();
    let painter = ui.painter().clone();
    if ui.is_rect_visible(rect) {
        diagram.shell(&painter, origin);
    }
    let raw = pad
        .and_then(|p| p.read_raw.as_ref())
        .map(|read| read())
        .unwrap_or_default();
    let mut pressed = None;
    let mut check = |response: egui::Response, point: Point| {
        if response.has_focus() || response.hovered() || selected == Some(point) {
            let ink = if selected == Some(point) {
                *ACCENT_TEXT
            } else {
                *ON_SURFACE
            };
            painter.rect_stroke(response.rect, 9, Stroke::new(2.0, ink), StrokeKind::Inside);
        }
        if clicked_for(&response, (key, selected, point)) {
            pressed = Some(point);
        }
    };
    diagram.controls(origin, |point, hit, target| {
        // Both Deck trackpads send the same button but have distinct focus stops.
        let id = match target {
            ControlTarget::Touchpad(1) => point.id().with(1),
            _ => point.id(),
        };
        let response = ui
            .interact(hit, id, Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text(point.label(layout));
        response.widget_info(|| {
            egui::WidgetInfo::labeled(egui::Role::Button, response.enabled(), point.label(layout))
        });
        if ui.is_rect_visible(hit) {
            let down = match point {
                Point::Button(i) => raw.0 & (1 << i) != 0,
                Point::Trigger(i) => raw.1[i + 4] > 3276,
            };
            let active = down || selected == Some(point);
            let fill = if active { *MOON } else { group_fill() };
            let ink = if active { *ON_MOON } else { *ON_SURFACE };
            let stroke = Stroke::new(1.3, *OUTLINE);
            let cap = hit.shrink(4.0);
            match target {
                ControlTarget::Face(_) | ControlTarget::Stick(_) => {
                    painter.circle(cap.center(), cap.height() / 2.0, fill, stroke);
                    if matches!(target, ControlTarget::Stick(_)) {
                        painter.circle_stroke(cap.center(), cap.height() / 2.0 - 4.0, stroke);
                    }
                }
                _ => {
                    painter.rect(cap, 7, fill, stroke, StrokeKind::Inside);
                }
            }
            badge(&painter, hit.center(), layout, target, ink);
        }
        check(response, point);
    });
    // Buttons on the back of a controller, and the touchpad on a model without one.
    ui.horizontal_wrapped(|ui| {
        let end = if matches!(layout, StudioLayout::PlayStation | StudioLayout::SteamDeck) {
            20
        } else {
            21
        };
        for i in 15..end {
            let point = Point::Button(i);
            let response = button_with(
                ui,
                Some(point.id()),
                None,
                point.label(layout),
                None,
                Tone::Quiet,
                Size::CONTROL,
            );
            check(response, point);
        }
    });
    pressed
}

fn badge(
    painter: &Painter,
    at: Pos2,
    layout: StudioLayout,
    target: ControlTarget,
    ink: egui::Color32,
) {
    use crate::ui::icons::{self, Icon};
    use ControlTarget::{Dpad, Menu, Shoulder, Touchpad, Trigger};
    use StudioLayout::{Nintendo, PlayStation, SteamDeck};
    let icon = match target {
        Dpad(i) => Some([Icon::Up, Icon::Down, Icon::Back, Icon::Right][i]),
        Menu(1) => Some(Icon::Gamepad),
        Menu(0) if layout != Nintendo => Some(Icon::Grid),
        Menu(2) if layout != Nintendo => Some(Icon::Dots),
        Touchpad(_) => Some(Icon::Touch),
        _ => None,
    };
    if let Some(icon) = icon {
        icons::paint(
            painter,
            icon,
            Rect::from_center_size(at, Vec2::splat(22.0)),
            ink,
        );
        return;
    }
    let glyph = match (layout, target) {
        (PlayStation | SteamDeck, Trigger(i)) => ["L2", "R2"][i],
        (PlayStation | SteamDeck, Shoulder(i)) => ["L1", "R1"][i],
        (Nintendo, Trigger(i)) => ["ZL", "ZR"][i],
        (Nintendo, Shoulder(i)) => ["L", "R"][i],
        (Nintendo, Menu(0)) => Style::Nintendo.select(),
        (Nintendo, Menu(2)) => Style::Nintendo.start(),
        _ => target.short_badge(layout, false),
    };
    painter.text(at, Align2::CENTER_CENTER, glyph, semibold(16.0), ink);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn each_control_has_its_own_touch_target_at_every_size() {
        for (width, tv) in [
            (300.0, false),
            (388.0, false),
            (600.0, false),
            (804.0, false),
            (1200.0, false),
            (600.0, true),
            (1280.0, true),
        ] {
            for layout in StudioLayout::ALL {
                let d = Diagram::new(layout, width, tv);
                let mut hits = vec![];
                let bounds = Rect::from_min_size(Pos2::ZERO, vec2(width, d.height())).expand(0.01);
                d.controls(
                    bounds.center_top() + vec2(0.0, 0.01),
                    |point, rect, control| {
                        let min = if tv { 72.0 } else { 48.0 };
                        assert!(
                            rect.width() >= min && rect.height() >= min,
                            "{width} {layout:?} {control:?} {:?} × {:?}",
                            rect.width(),
                            rect.height()
                        );
                        assert!(
                            bounds.contains_rect(rect),
                            "{width} {layout:?} {control:?} {rect:?}"
                        );
                        for (prev, other) in &hits {
                            assert!(
                                !rect.intersect(*other).is_positive(),
                                "{width} {layout:?} {control:?} {rect:?} with {prev:?} {other:?}"
                            );
                        }
                        hits.push((point, rect));
                    },
                );
                for point in (0..15).map(Point::Button).chain((0..2).map(Point::Trigger)) {
                    assert!(hits.iter().any(|(p, _)| *p == point));
                }
            }
        }
    }
}
