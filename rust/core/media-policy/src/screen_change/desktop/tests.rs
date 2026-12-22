//! A Windows that refuses, does half of it or moves other displays.
use super::*;
use anyhow::bail;

const COVER: Size = (1972, 1248);
const INNER: Size = (2448, 1848);

#[derive(Default)]
struct Fake {
    now: Option<Shown>,
    sizes: Vec<Size>,
    calls: Vec<&'static str>,
    fail: Option<&'static str>,
    /// What a set really does, instead of taking the size.
    on_set: Option<fn(&mut Shown, Size)>,
    configured_scale: Option<u32>,
    /// (requested, size) as last written to disk.
    journal: Option<(bool, Size)>,
}

impl Fake {
    fn call(&mut self, name: &'static str) -> Result<()> {
        self.calls.push(name);
        if self.fail == Some(name) {
            bail!("{name} fails");
        }
        Ok(())
    }
    fn count(&self, name: &str) -> usize {
        self.calls.iter().filter(|call| **call == name).count()
    }
    fn shown(&mut self) -> &mut Shown {
        self.now.as_mut().unwrap()
    }
}

impl Desktop for Fake {
    fn look(&mut self) -> Result<Shown> {
        self.call("look")?;
        Ok(self.now.clone().unwrap())
    }
    fn lists(&mut self, size: Size, refresh: (u32, u32)) -> Result<bool> {
        self.call("lists")?;
        Ok(self.sizes.contains(&size) && refresh == (480, 1))
    }
    fn check(&mut self, _: &Shown, _: Size) -> Result<()> {
        self.call("check")
    }
    fn note_intent(&mut self, _: &Shown, size: Size) -> Result<()> {
        self.call("intent")?;
        self.journal = Some((true, size));
        Ok(())
    }
    fn note_result(&mut self, _: &Shown, size: Size) -> Result<()> {
        self.call("result")?;
        self.journal = Some((false, size));
        Ok(())
    }
    fn set(&mut self, from: &Shown, size: Size) -> Result<()> {
        assert_eq!(from.display.refresh, (480, 1), "the refresh stays");
        let noted = self.journal.is_some_and(|(requested, _)| requested);
        assert!(
            noted || self.fail == Some("intent"),
            "the way back is on disk before the display changes"
        );
        let refused = self.call("set");
        match self.on_set {
            Some(act) => act(self.shown(), size),
            None if refused.is_ok() => {
                let now = self.shown();
                now.display.size = size;
                now.active = size;
            }
            None => {}
        }
        refused
    }
    fn scale_at(&mut self, _: Size, before: Option<u32>) -> Option<u32> {
        self.configured_scale.or(before)
    }
    fn set_scale(&mut self, percent: u32) -> Result<()> {
        self.call("scale")?;
        self.shown().scale = Some(percent);
        Ok(())
    }
}

fn placed(id: &str, x: i32, y: i32, size: Size) -> Placed {
    Placed {
        id: id.into(),
        position: Position { x, y },
        size,
        refresh: (480, 1),
        primary: false,
    }
}

fn windows() -> Fake {
    Fake {
        now: Some(Shown {
            display: placed("own", 0, 0, COVER),
            active: COVER,
            hdr: true,
            scale: Some(150),
            others: Vec::new(),
        }),
        sizes: vec![COVER, INNER],
        ..Default::default()
    }
}

fn ready(fake: &mut Fake) -> Change {
    match prepare(fake, INNER) {
        Ok(Prepared::Ready(change)) => *change,
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_change_sets_the_display_once() {
    let mut fake = windows();
    let change = ready(&mut fake);
    assert_eq!(fake.count("set"), 0, "nothing changes before it is allowed");
    assert_eq!(fake.journal, Some((true, INNER)));
    apply(&mut fake, &change).unwrap();
    assert_eq!((fake.count("set"), fake.count("scale")), (1, 0));
    assert_eq!(fake.journal, Some((false, INNER)));
    let mut expected = change.from.clone();
    (expected.display.size, expected.active) = (INNER, INNER);
    assert_eq!(fake.now, Some(expected));
}

#[test]
fn nothing_is_set_or_noted_when_the_checks_refuse() {
    let refused = |fake: &mut Fake, reason| {
        let before = fake.now.clone();
        assert_eq!(prepare(fake, INNER), Err(reason));
        assert_eq!((fake.count("set"), fake.journal), (0, None));
        assert_eq!(fake.now, before);
    };
    for (fail, reason) in [
        ("look", Reason::Busy),
        ("lists", Reason::UnavailableTiming),
        ("check", Reason::WindowsRefused),
        ("intent", Reason::JournalFailure),
    ] {
        let mut fake = windows();
        fake.fail = Some(fail);
        refused(&mut fake, reason);
    }
    let mut fake = windows();
    fake.sizes = vec![COVER];
    refused(&mut fake, Reason::UnavailableTiming);
    // Listed, but not at the refresh the display runs at: no slower rate is taken for it.
    let mut fake = windows();
    fake.shown().display.refresh = (120, 1);
    refused(&mut fake, Reason::UnavailableTiming);
}

#[test]
fn a_display_at_that_size_is_left_alone() {
    let mut fake = windows();
    assert_eq!(prepare(&mut fake, COVER), Ok(Prepared::There));
    assert_eq!(fake.calls, ["look"]);
    // The desktop has the size but the display is driven with other pixels: not there.
    fake.shown().active = INNER;
    assert_ne!(prepare(&mut fake, COVER), Ok(Prepared::There));
}

#[test]
fn windows_doing_something_else_is_noticed_and_put_back() {
    type Act = fn(&mut Shown, Size);
    let acts: [(&str, Act, Reason); 7] = [
        ("nothing", |_, _| {}, Reason::WindowsRefused),
        (
            "another size",
            |now, _| {
                now.display.size = (1920, 1080);
                now.active = (1920, 1080);
            },
            Reason::WindowsRefused,
        ),
        (
            "a scaled desktop",
            |now, size| now.display.size = size,
            Reason::WindowsRefused,
        ),
        (
            "a slower refresh",
            |now, size| {
                (now.display.size, now.active) = (size, size);
                now.display.refresh = (120, 1);
            },
            Reason::WindowsRefused,
        ),
        (
            "SDR",
            |now, size| {
                (now.display.size, now.active) = (size, size);
                now.hdr = false;
            },
            Reason::Drift,
        ),
        (
            "another place",
            |now, size| {
                (now.display.size, now.active) = (size, size);
                now.display.position.x = 100;
            },
            Reason::Drift,
        ),
        (
            "another display on",
            |now, size| {
                (now.display.size, now.active) = (size, size);
                now.others.push(placed("tv", 9000, 0, COVER));
            },
            Reason::Drift,
        ),
    ];
    for (what, act, reason) in acts {
        let mut fake = windows();
        let change = ready(&mut fake);
        fake.on_set = Some(act);
        assert_eq!(apply(&mut fake, &change), Err(reason), "{what}");
        // Windows does as it is told on the way back.
        fake.on_set = Some(|now, size| {
            now.display = placed("own", 0, 0, size);
            now.active = size;
            now.hdr = true;
            now.others.clear();
        });
        assert_eq!(restore(&mut fake, &change), Ok(()), "{what}");
        assert_eq!(fake.now, Some(change.from.clone()), "{what}");
        assert_eq!(fake.journal, Some((false, COVER)), "{what}");
        let sets = if what == "nothing" { 1 } else { 2 };
        assert_eq!(fake.count("set"), sets, "{what}: no needless mode change");
    }
}

#[test]
fn a_monitor_that_arrives_meanwhile_does_not_spoil_the_way_back() {
    let mut fake = windows();
    let change = ready(&mut fake);
    fake.on_set = Some(|now, size| {
        (now.display.size, now.active) = (size, size);
        now.others = vec![placed("tv", 9000, 0, COVER)];
    });
    assert_eq!(apply(&mut fake, &change), Err(Reason::Drift));
    assert_eq!(restore(&mut fake, &change), Ok(()));
    assert_eq!(fake.shown().display, change.from.display);
    assert_eq!(fake.shown().others.len(), 1, "it stays on");
    assert_eq!(fake.journal, Some((false, COVER)));
    // Only the monitor came: the display is as it was, and is not set again.
    let sets = fake.count("set");
    assert_eq!(restore(&mut fake, &change), Ok(()));
    assert_eq!(fake.count("set"), sets);
}

#[test]
fn a_display_somebody_else_changed_is_left_to_them() {
    let mut fake = windows();
    let change = ready(&mut fake);
    assert_eq!(untouched(&mut fake, &change), Ok(()));
    fake.shown().display.size = (1920, 1080);
    assert_eq!(untouched(&mut fake, &change), Err(Reason::Drift));
    assert_eq!(fake.count("set"), 0);
}

#[test]
fn the_same_rate_as_another_fraction_is_the_same() {
    assert_eq!(millihertz((60_000, 1001)), 59_940);
    assert_eq!(millihertz((480, 1)), 480_000);
    assert_eq!(millihertz((0, 0)), 0);
    let mut fake = windows();
    let change = ready(&mut fake);
    fake.on_set = Some(|now, size| {
        (now.display.size, now.active) = (size, size);
        now.display.refresh = (480_000, 1000);
    });
    assert_eq!(apply(&mut fake, &change), Ok(()));
}

#[test]
fn an_error_from_windows_does_not_hide_that_it_was_done() {
    let mut fake = windows();
    let change = ready(&mut fake);
    fake.fail = Some("set");
    fake.on_set = Some(|now, size| (now.display.size, now.active) = (size, size));
    assert_eq!(apply(&mut fake, &change), Ok(()));
}

#[test]
fn a_display_that_does_not_come_back_is_not_called_restored() {
    let mut fake = windows();
    let change = ready(&mut fake);
    apply(&mut fake, &change).unwrap();
    fake.on_set = Some(|_, _| {});
    assert_eq!(restore(&mut fake, &change), Err(Reason::RollbackUnverified));
    // The way back stays noted for after a crash.
    assert_eq!(fake.journal, Some((true, COVER)));
}

#[test]
fn a_full_disk_stops_a_change_but_never_the_way_back() {
    let mut fake = windows();
    let change = ready(&mut fake);
    fake.fail = Some("result");
    assert_eq!(apply(&mut fake, &change), Ok(()));
    assert_eq!(fake.journal, Some((true, INNER)), "still leads back");
    fake.fail = Some("intent");
    assert_eq!(restore(&mut fake, &change), Ok(()));
    assert_eq!(fake.now, Some(change.from));
}

#[test]
fn the_scale_follows_its_setting_and_comes_back() {
    // Windows picks its own scale for the new size.
    let rescales = |now: &mut Shown, size: Size| {
        (now.display.size, now.active) = (size, size);
        now.scale = Some(if size == INNER { 200 } else { 150 });
    };
    for (configured, expected) in [(None, 150), (Some(175), 175), (Some(200), 200)] {
        let mut fake = windows();
        fake.configured_scale = configured;
        fake.on_set = Some(rescales);
        let change = ready(&mut fake);
        apply(&mut fake, &change).unwrap();
        assert_eq!(fake.shown().scale, Some(expected));
        restore(&mut fake, &change).unwrap();
        assert_eq!(fake.shown().scale, Some(150));
    }
    // A scale Windows does not take is no silent change.
    let mut fake = windows();
    fake.on_set = Some(rescales);
    let change = ready(&mut fake);
    fake.fail = Some("scale");
    assert_eq!(apply(&mut fake, &change), Err(Reason::Drift));
}

#[test]
fn other_displays_keep_their_place() {
    let beside = |other: Placed, from: Size, to: Size| {
        let mut fake = windows();
        let now = fake.shown();
        (now.display.size, now.active) = (from, from);
        now.others = vec![other];
        prepare(&mut fake, to).map(|_| ())
    };
    let right_of = |size: Size| placed("tv", size.0 as i32, 0, (1920, 1080));
    let left = || placed("tv", -1920, 0, (1920, 1080));
    assert_eq!(beside(left(), COVER, INNER), Ok(()));
    assert_eq!(beside(left(), INNER, COVER), Ok(()));
    // Growing would cover it, shrinking would leave a gap.
    assert_eq!(beside(right_of(COVER), COVER, INNER), Err(Reason::Drift));
    assert_eq!(beside(right_of(INNER), INNER, COVER), Err(Reason::Drift));
    // It touches neither edge of this display: not its concern.
    let away = placed("tv", 9000, 9000, (1920, 1080));
    assert_eq!(beside(away, COVER, INNER), Ok(()));
}
