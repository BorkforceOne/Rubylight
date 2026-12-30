//! Cursor and absolute coordinates on the encoded picture.
use super::*;
#[test]
fn the_cursor_maps_onto_the_stream_bars_included() {
    // A 1920x1080 display right of the primary one.
    let rect = Rect {
        left: 2560,
        top: 0,
        right: 4480,
        bottom: 1080,
    };
    let at = |x, y, picture| rect.cursor([x, y], picture);
    assert_eq!(at(2560, 0, None), Some((0., 0.)));
    assert_eq!(at(2560 + 960, 540, None), Some((0.5, 0.5)));
    // Off the display, its right and bottom edges included.
    for (x, y) in [(2559, 10), (4480, 10), (3000, -1), (3000, 1080), (100, 100)] {
        assert_eq!(at(x, y, None), None, "{x},{y}");
    }
    // The display letterboxed into a 4:3 stream: its 16:9 picture in
    // 1600x1200 sits at (0, 150).
    let stream = (1600, 1200);
    let picture = butterpollo_media_policy::display_policy::picture((1920, 1080), stream).unwrap();
    assert_eq!(picture, (0, 150, 1600, 900));
    assert_eq!(
        at(2560, 0, Some((stream, picture))),
        Some((0., 150. / 1200.))
    );
    assert_eq!(
        at(2560 + 960, 540, Some((stream, picture))),
        Some((0.5, 0.5))
    );
    // The stream point maps back onto the same display point, as absolute
    // input does.
    let (x, y) = at(2560 + 480, 270, Some((stream, picture))).unwrap();
    let back = butterpollo_media_policy::display_policy::stream_to_picture(
        (f64::from(x), f64::from(y)),
        stream,
        picture,
    );
    assert!(
        (back.0 - 0.25).abs() < 1e-6 && (back.1 - 0.25).abs() < 1e-6,
        "{back:?}"
    );
    // A degenerate rectangle is no display.
    let empty = Rect {
        right: 2560,
        ..rect
    };
    assert_eq!(empty.cursor([2560, 0], None), None);
}

#[test]
fn a_capped_stream_maps_absolute_input_onto_the_whole_display() {
    let at = |stream: (u32, u32)| {
        let mut injector = recording();
        injector.0.rect = Some(Rect {
            left: 0,
            top: 0,
            right: 3840,
            bottom: 2160,
        });
        injector.0.stream = Some(stream);
        injector
            .apply(&Event::Absolute {
                x: 50,
                y: 50,
                width: 100,
                height: 100,
            })
            .unwrap();
        calls().into_iter().flatten().collect::<Vec<_>>()
    };
    // A 4K display coded at 1440p keeps its shape, so the picture fills the
    // coded frame: the same stream point is the same display point as at native
    // 4K, never a point of the 2560x1440 frame taken as the display itself.
    assert_eq!(at((2560, 1440)), at((3840, 2160)));
    assert_eq!(at((2560, 1440)).len(), 1, "one absolute move");
}

#[test]
fn a_turned_portrait_display_maps_the_stream_upright() {
    // A 2560x1440 monitor turned to portrait left of the primary one: Windows
    // gives its desktop the turned size, and capture streams it upright.
    let rect = Rect {
        left: -1440,
        top: 0,
        right: 0,
        bottom: 2560,
    };
    let at = |x, y, picture| rect.cursor([x, y], picture);
    assert_eq!(at(-1440, 0, None), Some((0., 0.)));
    assert_eq!(at(-720, 1280, None), Some((0.5, 0.5)));
    assert_eq!(at(-1440, 1920, None), Some((0., 0.75)));
    // Its old landscape extent is off the display now.
    assert_eq!(at(-1440, 2560, None), None);
    assert_eq!(at(1000, 100, None), None);
    // A portrait phone's 1080x2400 stream holds the 9:16 desktop with bars
    // above and below, and a point maps there and back.
    let stream = (1080, 2400);
    let picture = butterpollo_media_policy::display_policy::picture((1440, 2560), stream).unwrap();
    assert_eq!(picture, (0, 240, 1080, 1920));
    assert_eq!(at(-1440, 0, Some((stream, picture))), Some((0., 0.1)));
    let (x, y) = at(-1440 + 360, 1920, Some((stream, picture))).unwrap();
    let back = butterpollo_media_policy::display_policy::stream_to_picture(
        (f64::from(x), f64::from(y)),
        stream,
        picture,
    );
    assert!(
        (back.0 - 0.25).abs() < 1e-6 && (back.1 - 0.75).abs() < 1e-6,
        "{back:?}"
    );
}

#[test]
fn classic_fullscreen_pointer_maps_between_the_pillars() {
    for (width, height) in [(800, 600), (1024, 768), (1440, 1080)] {
        let display = Rect {
            left: -width,
            top: 0,
            right: 0,
            bottom: height,
        };
        let picture = display.picture(Some((1920, 1080)));
        assert_eq!(picture, Some(((1920, 1080), (240, 0, 1440, 1080))));
        assert_eq!(display.cursor([-width, 0], picture), Some((0.125, 0.)));
        for (x, expected) in [
            (0, -width),
            (240, -width),
            (960, -width / 2),
            (1680, -1),
            (1920, -1),
        ] {
            let map = super::super::coordinates::Mapping {
                display,
                screen: display,
                picture,
            };
            assert_eq!(map.absolute(x, 540, 1920, 1080).0, [expected, height / 2]);
        }
    }
}
