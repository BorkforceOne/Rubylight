//! One isolated Xvfb round trip. Never point the fixture at a user's display.
use super::*;
use desktop::windows::{x11_focused, x11_window, x11_windows};
use x11rb::{
    protocol::xproto::{AtomEnum, ConfigureWindowAux, CreateWindowAux, InputFocus, WindowClass},
    wrapper::ConnectionExt as _,
};

fn picture(capture: &mut Capture) -> Frame {
    capture
        .next(Some(Instant::now() + Duration::from_secs(2)))
        .unwrap()
        .expect("no X11 picture")
}

#[test]
#[ignore = "set RUBYLIGHT_TEST_XVFB to the disposable Xvfb DISPLAY"]
fn only_the_verified_window_and_its_cursor() -> Result<()> {
    assert_eq!(
        std::env::var("DISPLAY")?,
        std::env::var("RUBYLIGHT_TEST_XVFB")?
    );
    let (c, root) = root_connection()?;
    let create = |color| -> Result<u32> {
        let w = c.generate_id()?;
        c.create_window(
            0,
            w,
            root,
            50,
            40,
            120,
            80,
            2,
            WindowClass::INPUT_OUTPUT,
            0,
            &CreateWindowAux::new().background_pixel(color),
        )?;
        c.map_window(w)?.check()?;
        Ok(w)
    };
    let w = create(0x112233)?;
    let id = u64::from(w);
    c.set_input_focus(InputFocus::NONE, w, x11rb::CURRENT_TIME)?
        .check()?;
    assert_eq!(x11_focused(), Some(id));
    let pid = std::process::id();
    let forged = pid + 1;
    let key = c.intern_atom(false, b"_NET_WM_PID")?.reply()?.atom;
    c.change_property32(
        x11rb::protocol::xproto::PropMode::REPLACE,
        w,
        key,
        AtomEnum::CARDINAL,
        &[forged],
    )?
    .check()?;
    assert_eq!(
        x11_windows().iter().find(|win| win.id == id).unwrap().pid,
        pid
    );
    assert!(x11_window(id, forged).is_none());
    assert_eq!(x11_window(id, pid).unwrap().rect.left, 52);
    assert!(Capture::open("", Some((id, forged)), false, 60000).is_err());
    assert!(Capture::open("missing-output", None, false, 60000).is_err());

    let cover = create(0x223344)?;
    let mut capture = Capture::open("", Some((id, pid)), false, 60000)?;
    let held = picture(&mut capture);
    assert_eq!((held.width(), held.height(), held.stride()), (120, 80, 480));
    assert_eq!(&held.bytes().unwrap()[..3], &[0x33, 0x22, 0x11]);
    c.change_window_attributes(
        w,
        &ChangeWindowAttributesAux::new().background_pixel(0x556677),
    )?;
    c.clear_area(false, w, 0, 0, 0, 0)?.check()?;
    let covered = picture(&mut capture);
    assert_eq!(&covered.bytes().unwrap()[..3], &[0x77, 0x66, 0x55]);
    assert_eq!(&held.bytes().unwrap()[..3], &[0x33, 0x22, 0x11]);
    assert!(
        capture
            .next(Some(Instant::now() + Duration::from_millis(40)))?
            .is_none()
    );

    let mut desktop = Capture::open("", None, false, 60000)?;
    let screen = picture(&mut desktop);
    let g = c.get_geometry(root)?.reply()?;
    assert_eq!(
        (screen.width(), screen.height()),
        (g.width.into(), g.height.into())
    );
    let at = (screen.stride() * 60 + 70 * 4) as usize;
    assert_eq!(&screen.bytes().unwrap()[at..at + 3], &[0x44, 0x33, 0x22]);

    c.warp_pointer(x11rb::NONE, w, 0, 0, 0, 0, 60, 40)?
        .check()?;
    let mut cursor = Capture::open("", Some((id, pid)), true, 60000)?;
    assert!(picture(&mut cursor).bytes() == covered.bytes());
    c.destroy_window(cover)?.check()?;
    let visible = picture(&mut cursor);
    assert!(visible.bytes() != covered.bytes());
    c.warp_pointer(x11rb::NONE, w, 0, 0, 0, 0, 0, 0)?.check()?;
    assert!(picture(&mut cursor).bytes() != visible.bytes());
    c.configure_window(w, &ConfigureWindowAux::new().width(150))?
        .check()?;
    assert!(matches!(cursor.next(None), Err(Error::Changed)));
    let mut resized = Capture::open("", Some((id, pid)), false, 60000)?;
    assert_eq!(picture(&mut resized).width(), 150);
    c.destroy_window(w)?.check()?;
    assert!(matches!(resized.next(None), Err(Error::OutputGone)));
    assert!(x11_window(id, pid).is_none());
    Ok(())
}
