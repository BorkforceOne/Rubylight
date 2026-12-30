//! The monitor a launch names (`rlLaunchMonitor`): which of the PC's displays it may name, which one
//! it means, and whether a kept display still shows it.
use crate::display_policy::VirtualDisplayRequest;
use crate::monitor_switch::order_active_displays;

/// The longest name of a monitor a launch may carry.
const MAX_ID_BYTES: usize = 512;

/// A display that is on, as the operating system lists it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Shown {
    /// The same after the monitors are plugged in again.
    pub id: String,
    /// The display's device name, such as `\\.\DISPLAY1`.
    pub name: String,
    pub friendly_name: String,
    pub width: u32,
    pub height: u32,
    pub refresh_millihz: u32,
    pub primary: bool,
    /// One of the host's own virtual displays.
    pub own: bool,
}

/// A monitor a launch can name, and its place among the displays that are on.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Monitor {
    pub index: u8,
    pub shown: Shown,
}

/// What a launch streams that leaves the display to the host.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// One of the PC's monitors.
    Monitor,
    /// A virtual display, unless the device asks for the PC's own.
    Virtual,
    /// What the host or the app fixes: a window, a background desktop, a display named by hand.
    Fixed,
}

/// The monitors a launch can name, numbered as the shortcut to change them during a stream numbers
/// them. Displays that show the same picture count once, and the host's own virtual displays, which
/// come and go with their streams, are left out.
pub fn selectable(shown: &[Shown]) -> Vec<Monitor> {
    let names: Vec<&str> = shown.iter().map(|d| d.name.as_str()).collect();
    let on: Vec<(usize, &Shown)> = order_active_displays(&names)
        .iter()
        .enumerate()
        .filter_map(|(at, name)| {
            let first = shown.iter().find(|d| d.name.eq_ignore_ascii_case(name))?;
            Some((at + 1, first))
        })
        .collect();
    on.iter()
        .filter(|(_, d)| !d.own)
        .map(|&(at, d)| {
            // Two screens of one kind that tell no serial number may share an id.
            let twin = d.id.trim().is_empty()
                || on
                    .iter()
                    .any(|&(other, o)| other != at && o.id.eq_ignore_ascii_case(&d.id));
            let mut shown = d.clone();
            if twin {
                shown.id = shown.name.clone();
            }
            Monitor {
                index: u8::try_from(at).unwrap_or(u8::MAX),
                shown,
            }
        })
        .collect()
}

/// The monitor a launch names, if it names one as a list of [`selectable`] monitors would.
pub fn named(option: Option<&str>) -> Option<&str> {
    option.map(str::trim).filter(|id| {
        !id.is_empty() && id.len() <= MAX_ID_BYTES && !id.chars().any(char::is_control)
    })
}

/// Which of `monitors` is `named`: by its id, else by its device name.
pub fn find<'a>(monitors: &'a [Monitor], named: &str) -> Option<&'a Monitor> {
    let by = |of: fn(&Shown) -> &str| {
        monitors
            .iter()
            .find(|m| of(&m.shown).eq_ignore_ascii_case(named))
    };
    by(|d| &d.id).or_else(|| by(|d| &d.name))
}

/// What a launch streams that leaves the display to the host. `fixed`: the host's or the app's
/// settings stream no display of the desktop that a device could change.
pub fn kind(fixed: bool, request: &VirtualDisplayRequest<'_>) -> Kind {
    if fixed || request.output_virtual() {
        Kind::Fixed
    } else if request.requested() {
        Kind::Virtual
    } else {
        Kind::Monitor
    }
}

/// The monitor a physical display was prepared for, which decides whether a later launch takes it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Prepared {
    /// What the launch named.
    pub named: Option<String>,
    /// The device name that monitor had, such as `\\.\DISPLAY1`. `None`: it was not there, so the
    /// display is the host's choice.
    pub shown_as: Option<String>,
}

impl Prepared {
    /// Whether a launch that names `named` may take the display: one made on that monitor while it
    /// is still there under the same device name, and one that got the host's choice because the
    /// monitor was missing while it still is. A monitor that comes back after it was unplugged can
    /// have another device name, and its old one can be another monitor's, which the display would
    /// then show. `now` is the name it has, or that it is not on; without, the monitors cannot be
    /// read, which changes nothing.
    pub fn serves(&self, named: Option<&str>, now: Option<Option<&str>>) -> bool {
        let same = |now: Option<&str>| match (self.shown_as.as_deref(), now) {
            (Some(then), Some(now)) => then.eq_ignore_ascii_case(now),
            (then, now) => then.is_none() && now.is_none(),
        };
        self.is_for(named) && (named.is_none() || now.is_none_or(same))
    }

    /// Whether the launch named a monitor that was not there.
    pub fn missed(&self) -> bool {
        self.named.is_some() && self.shown_as.is_none()
    }

    /// Whether the display was prepared for a launch that names `named`.
    pub fn is_for(&self, named: Option<&str>) -> bool {
        match (self.named.as_deref(), named) {
            (None, None) => true,
            (Some(before), Some(now)) => before.eq_ignore_ascii_case(now),
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shown(id: &str, name: &str) -> Shown {
        Shown {
            id: id.into(),
            name: name.into(),
            ..Default::default()
        }
    }

    #[test]
    fn monitors_keep_the_shortcuts_numbers_without_mirrors_and_own_displays() {
        let list = selectable(&[
            shown("c", r"\\.\DISPLAY10"),
            Shown {
                own: true,
                ..shown("v", r"\\.\DISPLAY2")
            },
            shown("a", r"\\.\DISPLAY1"),
            // The same picture on a second screen.
            shown("mirror", r"\\.\display1"),
        ]);
        let numbered: Vec<_> = list
            .iter()
            .map(|m| (m.index, m.shown.id.as_str()))
            .collect();
        assert_eq!(numbered, [(1, "a"), (3, "c")]);
        assert!(selectable(&[]).is_empty());
    }

    #[test]
    fn twins_go_by_their_device_name() {
        let list = selectable(&[
            shown("same", "DP-1"),
            shown("SAME", "DP-2"),
            shown("", "DP-3"),
            shown("own", "DP-4"),
        ]);
        let ids: Vec<_> = list.iter().map(|m| m.shown.id.as_str()).collect();
        assert_eq!(ids, ["DP-1", "DP-2", "DP-3", "own"]);
    }

    #[test]
    fn a_name_finds_its_monitor_and_nothing_else() {
        let list = selectable(&[shown("{A}", r"\\.\DISPLAY1"), shown("{B}", r"\\.\DISPLAY2")]);
        let index = |name: &str| find(&list, name).map(|m| m.index);
        assert_eq!(index("{b}"), Some(2));
        assert_eq!(index(r"\\.\display1"), Some(1));
        assert_eq!(index("{C}"), None);
        assert_eq!(index(""), None);
    }

    #[test]
    fn only_a_plain_name_is_read() {
        assert_eq!(named(None), None);
        assert_eq!(named(Some("  ")), None);
        assert_eq!(named(Some(" {A} ")), Some("{A}"));
        assert_eq!(named(Some("a\nb")), None);
        assert_eq!(named(Some("a\0b")), None);
        assert!(named(Some(&"x".repeat(MAX_ID_BYTES))).is_some());
        assert_eq!(named(Some(&"x".repeat(MAX_ID_BYTES + 1))), None);
    }

    #[test]
    fn the_kind_follows_the_settings_and_never_opens_a_fixed_picture() {
        let monitor = VirtualDisplayRequest::default();
        assert_eq!(kind(false, &monitor), Kind::Monitor);
        assert_eq!(kind(true, &monitor), Kind::Fixed);
        let configured = VirtualDisplayRequest {
            configured: true,
            ..Default::default()
        };
        assert_eq!(kind(false, &configured), Kind::Virtual);
        // An app or a device tied to one monitor still streams a monitor.
        let tied = VirtualDisplayRequest {
            configured: true,
            output_override: Some(r"\\.\DISPLAY2"),
            ..Default::default()
        };
        assert_eq!(kind(false, &tied), Kind::Monitor);
        let by_name = VirtualDisplayRequest {
            configured_output: "sunshine:virtual_display",
            ..Default::default()
        };
        assert_eq!(kind(false, &by_name), Kind::Fixed);
    }

    #[test]
    fn a_kept_display_serves_only_the_monitor_it_was_made_for() {
        let (one, two) = (Some(r"\\.\DISPLAY1"), Some(r"\\.\DISPLAY2"));
        let host = Prepared::default();
        assert!(!host.missed());
        assert!(host.serves(None, None));
        assert!(!host.serves(Some("a"), Some(one)));
        let on_a = Prepared {
            named: Some("a".into()),
            shown_as: one.map(str::to_owned),
        };
        assert!(!on_a.missed());
        assert!(on_a.serves(Some("A"), Some(one)));
        assert!(!on_a.serves(Some("b"), Some(one)));
        assert!(!on_a.serves(None, None));
        // Its old name is another monitor's now.
        assert!(!on_a.serves(Some("a"), Some(two)));
        // Unplugged since: its picture is gone.
        assert!(!on_a.serves(Some("a"), Some(None)));
        // Monitors that cannot be read are no reason to leave a display that works.
        assert!(on_a.serves(Some("a"), None));
        // A reconnect keeps the host's choice until the monitor is back.
        let missed = Prepared {
            shown_as: None,
            ..on_a
        };
        assert!(missed.missed());
        assert!(missed.serves(Some("a"), Some(None)));
        assert!(missed.serves(Some("a"), None));
        assert!(!missed.serves(Some("a"), Some(one)));
    }
}
