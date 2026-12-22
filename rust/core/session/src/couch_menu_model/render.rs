//! Draws a page into the panel the encoder composites
//! (`docs/couch-menu-design.md` section 6.5), at the size the viewer sees.
//! [`super::panel`] says where everything is and [`super::theme`] holds the
//! colours.
use butterpollo_input_policy::couch_menu::{Frame, Layout, font::Type};

use super::model::{Line, Menu, Snapshot, Tint, Widget};
use super::panel::{
    BANNER_LINE, BANNER_TEXT, CHEVRON, CHEVRON_GAP, FOOT, Panel, Placed, RAIL, Types,
};
use super::theme::{
    DANGER, DANGER_SOFT, FOCUS, INFO_SOFT, INK, INK_2, KEYCAP, MUTED, OUTLINE, ROW_FOCUS, Rgb,
    WARN, WARN_SOFT,
};
use super::widgets::{self, Canvas, Tone};

/// Draws `menu`'s current page for `snap`, centred on `layout`'s stream.
pub fn render(menu: &Menu, snap: &Snapshot, layout: &Layout) -> Frame {
    let panel = Panel::new(menu.view(snap), layout);
    let mut pen = Pen {
        canvas: Canvas::panel(panel.size, layout.unit),
        types: Types::new(layout),
        u: layout.unit,
        content: panel.content.map(|v| v as f32),
    };
    pen.header(&panel);
    for row in &panel.rows {
        pen.row(
            row,
            &panel.view.rows[row.index],
            row.index == panel.view.focus,
        );
    }
    pen.scroll_bar(&panel);
    pen.banner(&panel);
    pen.footer(&panel);
    if let Some((x, y)) = menu.hover() {
        widgets::pointer(&mut pen.canvas, panel.position([x, y]), pen.u);
    }
    Frame {
        origin: panel.rect.origin,
        size: panel.rect.size,
        target: layout.target,
        scale: layout.scale,
        rgba: pen.canvas.rgba.into(),
    }
}

/// The baseline that centres capitals on `middle`.
fn baseline(style: Type, middle: f32) -> f32 {
    // Figtree's capitals are 0.7 em tall.
    (middle + 0.35 * style.px).round()
}

struct Pen {
    canvas: Canvas,
    types: Types,
    u: f32,
    content: [f32; 2],
}

impl Pen {
    fn header(&mut self, panel: &Panel) {
        let [left, right] = self.content;
        let gem = (30. * self.u).round();
        let top = (panel.header - gem / 2.).round();
        widgets::gem(&mut self.canvas, [left, top], gem);
        let title = left + gem + (12. * self.u).round();
        let line = baseline(self.types.title, panel.header);
        let style = self.types.title;
        let words = style.fit(&panel.view.title, right - title);
        self.canvas.text(&words, style, [title, line], INK);

        // Whole facts that fit beside the title, on its baseline.
        let start = title + style.width(&words) + 24. * self.u;
        let style = self.types.note;
        let mut facts = panel.view.info.as_str();
        while style.width(facts) > right - start {
            match facts.rsplit_once(" · ") {
                Some((kept, _)) => facts = kept,
                None => break,
            }
        }
        let facts = style.fit(facts, right - start);
        let x = right - style.width(&facts);
        self.canvas.text(&facts, style, [x, line], MUTED);
    }

    fn row(&mut self, placed: &Placed, row: &Line, focused: bool) {
        let u = self.u;
        let [x, y, w, h] = placed.area.map(|v| v as f32);
        if focused {
            let ring = (2. * u).round().max(2.);
            self.canvas
                .outlined([x, y, w, h], 12. * u, ring, FOCUS, ROW_FOCUS);
        }
        let tone = match (&row.locked, focused) {
            (Some(_), _) => Tone::Locked,
            (None, true) => Tone::Focused,
            (None, false) => Tone::Normal,
        };
        let label = match (tone, focused) {
            (Tone::Locked, false) => MUTED,
            (Tone::Locked, true) => INK_2,
            _ if row.danger => DANGER,
            (_, true) => INK,
            (_, false) => INK_2,
        };
        let middle = y + h / 2.;
        let [left, _] = self.content;
        let style = self.types.label;
        match &placed.note {
            None => {
                let at = [left, baseline(style, middle)];
                self.canvas.text(&placed.label, style, at, label);
            }
            Some(note) => {
                let at = [left, (middle - 3. * u).round()];
                self.canvas.text(&placed.label, style, at, label);
                let at = [left, (middle + 17. * u).round()];
                self.canvas.text(note, self.types.note, at, MUTED);
            }
        }
        self.value(placed, row, tone, middle);
    }

    /// A row's right side: its value and control, ending at the content edge.
    fn value(&mut self, placed: &Placed, row: &Line, tone: Tone, middle: f32) {
        let u = self.u;
        let right = self.content[1];
        let left = right - placed.side;
        let style = self.types.value;
        let line = baseline(style, middle);
        let ink = if tone == Tone::Focused { INK_2 } else { MUTED };
        let width = style.width(&placed.value);
        let half = CHEVRON * u / 2.;
        match row.widget {
            Widget::Switch(on) => {
                widgets::switch(&mut self.canvas, left.round(), middle, u, on, tone);
            }
            Widget::Slider { value, min, max } => {
                let span = max.saturating_sub(min).max(1) as f32;
                let fraction = value.saturating_sub(min) as f32 / span;
                let rail = [left.round(), (RAIL * u).round()];
                widgets::slider(&mut self.canvas, rail, middle, u, fraction, tone);
                self.canvas
                    .text(&placed.value, style, [right - width, line], ink);
            }
            Widget::Choice { back, forward } => {
                let colour = |on: bool| if on { ink } else { OUTLINE };
                let start = left + (CHEVRON + CHEVRON_GAP) * u;
                self.canvas.text(&placed.value, style, [start, line], ink);
                // The one at an end of the list is dim, so values line up.
                for (x, right, on) in [(left + half, false, back), (right - half, true, forward)] {
                    widgets::chevron(&mut self.canvas, [x, middle], u, right, colour(on));
                }
            }
            Widget::Link => {
                widgets::chevron(&mut self.canvas, [right - half, middle], u, true, ink);
            }
            Widget::Text => {
                self.canvas
                    .text(&placed.value, style, [right - width, line], ink);
            }
        }
    }

    fn scroll_bar(&mut self, panel: &Panel) {
        let Some([_, [top, height]]) = panel.scroll else {
            return;
        };
        let width = (4. * self.u).round().max(2.);
        let x = panel.size[0] as f32 - (5. * self.u).round() - width;
        let thumb = [x, top as f32, width, height as f32];
        self.canvas.rounded(thumb, width / 2., OUTLINE);
    }

    fn banner(&mut self, panel: &Panel) {
        let Some(banner) = &panel.banner else {
            return;
        };
        let u = self.u;
        let (ground, mark): (Rgb, Rgb) = match banner.tint {
            Tint::Confirm => (WARN_SOFT, WARN),
            Tint::Error => (DANGER_SOFT, DANGER),
            Tint::Info => (INFO_SOFT, MUTED),
        };
        let [x, y, w, h] = banner.area.map(|v| v as f32);
        self.canvas.rounded([x, y, w, h], 12. * u, ground);
        let step = (BANNER_LINE * u).round();
        let first = y + (h - step * banner.lines.len() as f32) / 2. + step / 2.;
        let dot = [self.content[0] + 4. * u, first];
        self.canvas.circle(dot, 4. * u, mark);
        let style = self.types.message;
        for (index, line) in banner.lines.iter().enumerate() {
            let at = [
                x + BANNER_TEXT * u,
                baseline(style, first + index as f32 * step),
            ];
            self.canvas.text(line, style, at, INK);
        }
    }

    /// The key hints: a cap for each key and what it does.
    fn footer(&mut self, panel: &Panel) {
        let u = self.u;
        let middle = panel.footer;
        let [left, right] = self.content;
        let note = self.types.note;
        let hints = hints(&panel.view.hint);
        if hints.is_empty() {
            let words = note.fit(&panel.view.hint, right - left);
            self.canvas
                .text(&words, note, [left, baseline(note, middle)], MUTED);
            return;
        }
        let key = self.types.key;
        let cap_height = (FOOT * u - 2. * u).round();
        let cap = |name: &str| (key.width(name) + 16. * u).round().max(cap_height);
        let (small, large) = ((8. * u).round(), (22. * u).round());
        let mut x = left;
        for (keys, action) in hints {
            let caps: f32 = keys.iter().map(|name| cap(name) + small).sum();
            if x + caps + note.width(&action) > right {
                break;
            }
            for name in keys {
                let area = [x, (middle - cap_height / 2.).round(), cap(name), cap_height];
                self.canvas.rounded(area, 6. * u, KEYCAP);
                let start = x + (area[2] - key.width(name)) / 2.;
                self.canvas
                    .text(name, key, [start, baseline(key, middle)], INK_2);
                x += area[2] + small;
            }
            self.canvas
                .text(&action, note, [x, baseline(note, middle)], MUTED);
            x += note.width(&action) + large;
        }
    }
}

/// `"Enter/A: select  Esc/B: back"` as keys and what they do; the languages
/// put one or two spaces between the parts. Empty for text of another shape.
fn hints(raw: &str) -> Vec<(Vec<&str>, String)> {
    let mut parts: Vec<(Vec<&str>, String)> = Vec::new();
    for word in raw.split_whitespace() {
        if let Some(keys) = word.strip_suffix(':').filter(|keys| !keys.is_empty()) {
            parts.push((keys.split('/').collect(), String::new()));
        } else if let Some((_, action)) = parts.last_mut() {
            if !action.is_empty() {
                action.push(' ');
            }
            action.push_str(word);
        } else {
            return Vec::new();
        }
    }
    parts.retain(|(_, action)| !action.is_empty());
    parts
}

#[cfg(test)]
mod tests;
