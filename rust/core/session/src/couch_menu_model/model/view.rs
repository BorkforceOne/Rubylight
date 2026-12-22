//! What a page shows, in words: the title, every row with its value and
//! control, the message and the hint. `super::super::panel` measures and
//! places it.
use super::{Applies, Control, Page, Row, RowId, Snapshot, State, Strings};

/// A page's content, before layout.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct View {
    pub title: String,
    /// The stream's facts, joined with " · ", or what the page is about.
    pub info: String,
    /// Every row, also those that will be scrolled out.
    pub rows: Vec<Line>,
    pub focus: usize,
    pub message: Option<(Tint, String)>,
    pub hint: String,
}

/// One row.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct Line {
    pub label: String,
    /// The muted line under the label.
    pub note: Option<String>,
    pub value: String,
    pub widget: Widget,
    /// Why the row cannot change, shown while it has focus.
    pub locked: Option<String>,
    /// Ends the stream or the game.
    pub danger: bool,
    /// Rows of one group stand together; a new number starts a new one.
    pub group: u8,
}

/// What a message is about.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Tint {
    /// A press to repeat.
    Confirm,
    Error,
    /// What does not fit into the focused row.
    Info,
}

/// What a row draws beside or in place of [`Line::value`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) enum Widget {
    /// The value's text (also "Working..." and a PC command's "Run").
    #[default]
    Text,
    Switch(bool),
    /// A slider before the value's text.
    Slider {
        value: i64,
        min: i64,
        max: i64,
    },
    /// The value between chevrons, dim on a side it cannot step to.
    Choice {
        back: bool,
        forward: bool,
    },
    /// A page link: a chevron.
    Link,
}

impl Widget {
    fn of(control: &Control) -> Self {
        match control {
            Control::Toggle(on) => Self::Switch(*on),
            Control::Integer { value, range, .. } => Self::Slider {
                value: *value,
                min: range.min,
                max: range.max,
            },
            Control::Choice { index, options } => Self::Choice {
                back: *index > 0,
                forward: index + 1 < options.len(),
            },
            Control::Action(_) | Control::Text(_) => Self::Text,
        }
    }
}

fn shown(s: &Strings, control: &Control) -> String {
    match control {
        Control::Toggle(true) => s.on.clone(),
        Control::Toggle(false) => s.off.clone(),
        Control::Choice { index, options } => options
            .get(*index)
            .map_or_else(String::new, |o| o.label.clone()),
        Control::Integer { value, unit, .. } => match unit {
            Some(unit) => format!("{value} {unit}"),
            None => value.to_string(),
        },
        Control::Action(text) | Control::Text(text) => text.clone(),
    }
}

/// The group a row stands in: back, settings, PC commands, leaving, ending.
fn group(id: &RowId) -> u8 {
    match id {
        RowId::BackToGame | RowId::BackToMain => 0,
        RowId::Radeon | RowId::Preset | RowId::Item(_) | RowId::RadeonSetting(_) => 1,
        RowId::Command(_) => 2,
        RowId::Disconnect | RowId::Restore => 3,
        RowId::End | RowId::CloseGame => 4,
    }
}

fn line(s: &Strings, state: &State, row: &Row) -> Line {
    let (value, widget) = match row.setting {
        _ if state.busy.as_ref() == Some(&row.id) => (s.working.clone(), Widget::Text),
        Some(setting) => {
            let widget = match Widget::of(&setting.control) {
                // Nothing to step through while it is locked.
                Widget::Choice { .. } if row.locked.is_some() => Widget::Text,
                widget => widget,
            };
            (shown(s, &setting.control), widget)
        }
        None if row.id == RowId::Radeon => (String::new(), Widget::Link),
        None if matches!(row.id, RowId::Command(_)) => (s.run.clone(), Widget::Text),
        None => (String::new(), Widget::Text),
    };
    Line {
        label: row.label.to_owned(),
        note: row
            .setting
            .filter(|setting| setting.applies == Applies::NextStream)
            .map(|_| s.next_stream.clone()),
        value,
        widget,
        locked: row.locked.map(str::to_owned),
        danger: matches!(row.id, RowId::End | RowId::CloseGame),
        group: group(&row.id),
    }
}

pub(super) fn view(s: &Strings, state: &State, snap: &Snapshot, rows: &[Row]) -> View {
    let focus = state.focus_index(rows);
    let (title, info) = match (state.page, &snap.radeon) {
        (Page::Radeon, Some(page)) => (
            &s.radeon,
            match &page.profile {
                Some(profile) => format!("{}{profile}", s.profile),
                None => page.name.clone(),
            },
        ),
        _ => (&s.title, snap.status.clone()),
    };
    let armed = |(id, _): &(RowId, _)| *id == rows[focus].id;
    let message = if let Some(error) = &state.error {
        Some((Tint::Error, format!("{}{error}", s.failed)))
    } else if state.confirm.as_ref().is_some_and(armed) {
        Some((Tint::Confirm, s.confirm.clone()))
    } else if state.confirm_expired {
        Some((Tint::Confirm, s.confirm_expired.clone()))
    } else {
        None
    };
    View {
        title: title.clone(),
        info,
        rows: rows.iter().map(|row| line(s, state, row)).collect(),
        focus,
        message,
        hint: if state.first_hint {
            s.hint_first.clone()
        } else {
            s.hint.clone()
        },
    }
}
