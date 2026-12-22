//! Tests for the couch menu's geometry and drawing: every state keeps its
//! rows, words and controls apart at every size, rows stay where they are
//! when a message appears, the colours of each row state and control, and the
//! review dump (`dump`).
mod dump;

use std::time::Instant;

use super::super::model::tests::{snapshot, strings};
use super::super::model::{Snapshot, View};
use super::super::panel::Hit;
use super::super::theme::*;
use super::*;
use butterpollo_input_policy::couch_menu::Nav;

/// A menu opened on `snap`, driven by the helpers below.
pub(super) struct Driver {
    pub menu: Menu,
    pub snap: Snapshot,
    pub layout: Layout,
    now: Instant,
}

impl Driver {
    pub fn new(menu: Menu, snap: Snapshot, layout: Layout) -> Self {
        let mut driver = Self {
            menu,
            snap,
            layout,
            now: Instant::now(),
        };
        driver.nav(Nav::Opened);
        driver
    }
    pub fn nav(&mut self, nav: Nav) -> Option<super::super::Action> {
        self.menu.nav(nav, self.now, &self.snap, &self.layout)
    }
    pub fn view(&self) -> View {
        self.menu.view(&self.snap)
    }
    /// Moves the focus down to the row whose label starts with `label`.
    pub fn focus(&mut self, label: &str) {
        for _ in 0..64 {
            let view = self.view();
            if view.rows[view.focus].label.starts_with(label) {
                return;
            }
            self.nav(Nav::Down);
        }
        panic!("no row {label}");
    }
    pub fn panel(&self) -> Panel {
        Panel::new(self.view(), &self.layout)
    }
    pub fn frame(&self) -> Frame {
        render(&self.menu, &self.snap, &self.layout)
    }
}

fn open(target: [u32; 2]) -> Driver {
    let layout = Layout::for_stream(target[0], target[1]).unwrap();
    Driver::new(Menu::new(strings(false)), snapshot(), layout)
}

fn pixel(frame: &Frame, x: i32, y: i32) -> [u8; 4] {
    let width = (frame.size[0] / frame.scale) as i32;
    let at = ((y * width + x) * 4) as usize;
    frame.rgba[at..at + 4].try_into().unwrap()
}

fn colour(frame: &Frame, x: i32, y: i32) -> Rgb {
    let [r, g, b, a] = pixel(frame, x, y);
    assert_eq!(a, 255, "opaque at {x},{y}");
    [r, g, b]
}

const TARGETS: [[u32; 2]; 10] = [
    [288, 272],
    [640, 360],
    [1280, 720],
    [1280, 800],
    [1920, 1080],
    [2560, 1080],
    [2560, 1440],
    [3840, 2160],
    [7680, 4320],
    [1080, 2400],
];

#[test]
fn couch_menu_render_is_aligned_and_opaque_but_for_its_corners() {
    for target in TARGETS {
        let mut run = open(target);
        for _ in 0..2 {
            let frame = run.frame();
            let [w, h] = frame.size.map(|v| (v / frame.scale) as i32);
            assert_eq!(frame.rgba.len(), (w * h * 4) as usize);
            assert!(frame.origin.iter().chain(&frame.size).all(|v| v % 16 == 0));
            for i in 0..2 {
                assert!(frame.origin[i] + frame.size[i] <= target[i], "{target:?}");
            }
            assert_eq!(pixel(&frame, 0, 0), [0; 4], "outside the corner");
            for (x, y) in [(w / 2, 0), (0, h / 2), (w - 1, h / 2), (w / 2, h - 1)] {
                assert_eq!(colour(&frame, x, y), EDGE, "{target:?} at {x},{y}");
            }
            // Only the corners' squares hold transparent pixels.
            let corner = (19. * run.layout.unit).ceil() as i32;
            for y in 0..h {
                for x in 0..w {
                    let near = |v: i32, size: i32| v < corner || v >= size - corner;
                    if !(near(x, w) && near(y, h)) {
                        assert_eq!(pixel(&frame, x, y)[3], 255, "{target:?} at {x},{y}");
                    }
                }
            }
            run.focus("Radeon settings");
            run.nav(Nav::Accept);
        }
    }
}

/// Everything a page places is inside the panel and apart from its
/// neighbours, in every state of the review dump.
#[test]
fn couch_menu_panel_keeps_everything_apart_in_every_state() {
    for target in TARGETS {
        let layout = Layout::for_stream(target[0], target[1]).unwrap();
        for (name, run) in dump::states(layout) {
            let at = format!("{name} at {target:?}");
            let panel = run.panel();
            let types = Types::new(&layout);
            let [left, right] = panel.content.map(|v| v as f32);
            let mut below = panel.header + types.title.px / 2.;
            for row in &panel.rows {
                let [x, y, w, h] = row.area;
                assert!(y as f32 >= below, "{at}: {} overlaps", row.label);
                assert!(x > 0 && x + w < panel.size[0], "{at}: {}", row.label);
                below = (y + h) as f32;
                let words = types
                    .label
                    .width(&row.label)
                    .max(row.note.as_ref().map_or(0., |note| types.note.width(note)));
                assert!(!row.label.is_empty(), "{at}");
                assert!(
                    left + words + 8. * layout.unit <= right - row.side,
                    "{at}: {} touches its value",
                    row.label
                );
            }
            assert!(panel.rows.iter().any(|row| row.index == panel.view.focus));
            if let Some(banner) = &panel.banner {
                let [_, y, _, h] = banner.area;
                assert!(y as f32 > below, "{at}: banner");
                below = (y + h) as f32;
            }
            assert!(panel.footer - types.note.px > below, "{at}: footer");
            assert!(panel.footer + types.note.px < panel.size[1] as f32, "{at}");
            // The hints fit whole, and so does the title.
            let mut wide = 0.;
            for (keys, action) in hints(&panel.view.hint) {
                let caps: f32 = keys
                    .iter()
                    .map(|key| (types.key.width(key) + 16. * layout.unit).max(27. * layout.unit))
                    .sum();
                wide += caps + types.note.width(&action) + 30. * layout.unit;
            }
            assert!(
                wide > 0. && wide <= right - left + 22. * layout.unit,
                "{at}"
            );
            assert!(types.title.width(&panel.view.title) < (right - left) * 0.7);
        }
    }
}

#[test]
fn couch_menu_panel_rows_stay_when_a_message_appears() {
    for target in TARGETS {
        let mut run = open(target);
        for label in ["End session", "Quit game"] {
            run.focus(label);
            let places = |run: &Driver| {
                let panel = run.panel();
                let rows = panel.rows.iter().map(|row| (row.index, row.area));
                (panel.rect.origin, rows.collect::<Vec<_>>())
            };
            let before = places(&run);
            assert!(run.panel().banner.is_none());
            run.nav(Nav::Accept);
            assert!(run.panel().banner.is_some());
            assert_eq!(places(&run), before, "confirm at {target:?}");
            assert!(run.nav(Nav::Accept).is_some());
            let long = "The host could not write its driver settings journal. ".repeat(6);
            run.menu.finish(Err(long));
            let panel = run.panel();
            assert_eq!(panel.banner.unwrap().lines.len(), 3);
            assert_eq!(places(&run), before, "error at {target:?}");
            let rect = panel.rect;
            assert!(rect.origin[1] + rect.size[1] <= target[1], "{target:?}");
            run.nav(Nav::Closed);
            run.nav(Nav::Opened);
        }
    }
}

#[test]
fn couch_menu_panel_hits_what_is_drawn() {
    for target in TARGETS {
        let run = open(target);
        let panel = run.panel();
        let hit = |x: i32, y: i32| {
            let at = [x, y].map(|v| (v as f32 + 0.5) * run.layout.scale as f32);
            panel.hit([0, 1].map(|i| (panel.rect.origin[i] as f32 + at[i]) / target[i] as f32))
        };
        for row in &panel.rows {
            let [x, y, w, h] = row.area;
            for (px, py) in [(x, y), (x + w - 1, y + h - 1), (x + w / 2, y + h / 2)] {
                assert_eq!(hit(px, py), Hit::Row(row.index), "{target:?}");
            }
            assert_eq!(hit(x - 1, y + h / 2), Hit::Panel);
        }
        assert_eq!(hit(-1, 40), Hit::Outside);
        assert_eq!(hit(panel.size[0], 40), Hit::Outside);
        assert_eq!(hit(panel.size[0] / 2, panel.footer as i32), Hit::Panel);
    }
}

#[test]
fn couch_menu_panel_scrolls_whole_rows_and_shows_a_locked_reason_in_the_row() {
    let mut run = open([1920, 1080]);
    run.focus("Radeon settings");
    run.nav(Nav::Accept);
    run.focus("Radeon Chill");
    let reason = |run: &Driver| {
        let panel = run.panel();
        let row = panel.rows.iter().find(|row| row.index == panel.view.focus);
        (
            row.unwrap().note.clone(),
            panel.banner.map(|banner| banner.lines.join(" ")),
        )
    };
    let short = "Not supported on this GPU".to_owned();
    assert_eq!(reason(&run), (Some(short), None));
    // One too long for the row goes under the rows, whole.
    let long =
        "This setting is managed by the graphics driver as long as another app on this PC uses it.";
    let page = run.snap.radeon.as_mut().unwrap();
    page.settings[2].availability = super::super::Availability::Locked(long.into());
    assert_eq!(reason(&run), (None, Some(long.to_owned())));

    let mut run = open([1920, 1080]);
    run.snap.commands = (0..20).map(|i| format!("Command {i}")).collect();
    run.nav(Nav::End);
    let panel = run.panel();
    assert_eq!(panel.rows.len(), Panel::rows_per_page(&run.layout));
    assert_eq!(panel.rows.last().unwrap().index, panel.view.rows.len() - 1);
    let [[track, length], [thumb, height]] = panel.scroll.unwrap();
    assert!(thumb > track && thumb + height <= track + length);
    // A command whose name is cut in its row shows it whole below.
    let name = "Start the backup of every game folder and then lock this PC";
    run.snap.commands[19] = name.into();
    run.focus(name);
    assert_eq!(reason(&run).1.as_deref(), Some(name));
}

/// The row states and controls at 1920x1080, where one design pixel is one
/// panel pixel: sampled where each colour must be exact.
#[test]
fn couch_menu_render_draws_focus_switches_sliders_and_messages() {
    let mut run = open([1920, 1080]);
    let area = |run: &Driver, label: &str| {
        let panel = run.panel();
        let row = panel.rows.iter().find(|row| row.label == label);
        row.unwrap().area
    };
    let right = run.panel().content[1];
    let frame = run.frame();
    let [x, y, w, h] = area(&run, "Back to game");
    assert_eq!(colour(&frame, x + w / 2, y), FOCUS, "ring");
    assert_eq!(colour(&frame, x + w / 2, y + 1), FOCUS, "ring");
    assert_eq!(colour(&frame, x + w / 2, y + 2), ROW_FOCUS);
    assert_eq!(colour(&frame, x + 1, y + h / 2), FOCUS, "ring");
    assert_eq!(colour(&frame, x + w / 2, y + h), PANEL);
    // Other rows have no box.
    let [x, y, w, h] = area(&run, "End session");
    for (px, py) in [(x, y + h / 2), (x + w / 2, y), (x + w / 2, y + h / 2)] {
        assert_eq!(colour(&frame, px, py), PANEL);
    }
    // Its words are in the danger colour, the others' are not.
    let uses = |frame: &Frame, [x, y, w, h]: [i32; 4], ink: Rgb| {
        (y..y + h).any(|py| (x..x + w).any(|px| colour(frame, px, py) == ink))
    };
    assert!(uses(&frame, [x, y, w, h], DANGER));
    let disconnect = area(&run, "Disconnect (game keeps running)");
    assert!(uses(&frame, disconnect, INK_2) && !uses(&frame, disconnect, DANGER));

    // Night mode, off: an outline with a quiet knob on the left.
    let [_, y, _, h] = area(&run, "Night mode");
    let middle = y + h / 2;
    assert_eq!(colour(&frame, right - 36, middle), INK_2, "knob");
    assert_eq!(colour(&frame, right - 2, middle), OUTLINE);
    assert_eq!(colour(&frame, right - 10, middle), PANEL);
    run.focus("Night mode");
    let frame = run.frame();
    assert_eq!(
        colour(&frame, right - 2, middle),
        MUTED,
        "clear on the fill"
    );

    run.focus("Radeon settings");
    run.nav(Nav::Accept);
    let frame = run.frame();
    let [_, y, _, h] = area(&run, "Anti-Lag");
    let middle = y + h / 2;
    assert_eq!(colour(&frame, right - 14, middle), ACCENT_INK, "knob");
    assert_eq!(colour(&frame, right - 40, middle), ACCENT);
    // Image sharpening at 80 of 0 to 100.
    let [_, y, _, h] = area(&run, "Image sharpening");
    let middle = y + h / 2;
    let rail = right - 58 - 16 - 168;
    assert_eq!(colour(&frame, rail + 20, middle), ACCENT, "filled");
    assert_eq!(colour(&frame, rail + 10 + 118, middle), INK, "knob");
    assert_eq!(colour(&frame, rail + 160, middle), OUTLINE, "rail");
    // A locked switch has no ruby.
    let [x, y, w, h] = area(&run, "Radeon Chill");
    assert!(uses(&frame, [x, y, w, h], MUTED) && !uses(&frame, [x, y, w, h], ACCENT));

    // A confirmation, then a failure.
    run.focus("Restore Radeon settings");
    for (ground, mark) in [(WARN_SOFT, WARN), (DANGER_SOFT, DANGER)] {
        let action = run.nav(Nav::Accept);
        if ground == DANGER_SOFT {
            assert!(action.is_some());
            run.menu.finish(Err("no answer".into()));
        }
        let [x, y, w, h] = run.panel().banner.unwrap().area;
        let frame = run.frame();
        assert_eq!(colour(&frame, x + w - 20, y + h / 2), ground);
        assert_eq!(colour(&frame, x + 22, y + h / 2), mark);
    }
}

#[test]
fn couch_menu_render_pointer_follows_the_mouse() {
    for target in [[1920, 1080], [3840, 2160], [7680, 4320]] {
        let mut run = open(target);
        run.nav(Nav::Hover { x: 0.5, y: 0.5 });
        let frame = run.frame();
        let at = [0, 1].map(|i| ((target[i] / 2 - frame.origin[i]) / frame.scale) as i32);
        assert_eq!(colour(&frame, at[0], at[1]), BRAND, "{target:?}");
    }
}

#[test]
fn couch_menu_render_reads_the_hints_of_every_language() {
    let hint = |keys: &[&'static str], action: &str| (keys.to_vec(), action.to_owned());
    assert_eq!(
        hints("Chord: beenden A: wählen B: zurück"),
        [
            hint(&["Chord"], "beenden"),
            hint(&["A"], "wählen"),
            hint(&["B"], "zurück")
        ]
    );
    assert_eq!(
        hints("Enter/A: go on  Esc/B: back"),
        [hint(&["Enter", "A"], "go on"), hint(&["Esc", "B"], "back")]
    );
    assert!(hints("press a key").is_empty());
}
