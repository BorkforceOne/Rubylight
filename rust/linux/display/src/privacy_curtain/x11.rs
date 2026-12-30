//! Input-transparent X11 covers with a server-side backing pixmap.
use super::{Poster, Ready, desktop, rows};
use anyhow::{Result, ensure};
use desktop::x11rb::{
    connection::Connection,
    protocol::{
        Event,
        randr::{ConnectionExt as _, NotifyMask},
        shape::{ConnectionExt as _, SK, SO},
        xproto::{
            ClipOrdering, ConnectionExt as _, CreateGCAux, CreateWindowAux, EventMask, ImageFormat,
            MapState, Rectangle, Visibility, WindowClass,
        },
    },
    rust_connection::RustConnection,
};

pub(super) fn run(
    connection: RustConnection,
    screen: usize,
    poster: Option<Poster>,
    ready: &mut Ready,
    cancel: &std::os::unix::net::UnixStream,
    stop: &super::Stop,
) -> Result<()> {
    let c = &connection;
    let screen = &c.setup().roots[screen];
    let (root, depth) = (screen.root, screen.root_depth);
    c.randr_query_version(1, 3)?.reply()?;
    c.randr_select_input(
        root,
        NotifyMask::SCREEN_CHANGE | NotifyMask::OUTPUT_CHANGE | NotifyMask::CRTC_CHANGE,
    )?
    .check()?;
    let outputs = desktop::x11::read(c, root)?;
    let names = outputs.iter().map(|o| o.name.as_str()).collect::<Vec<_>>();
    let targets = ready.plan(&names)?;
    let paint = |backing, gc, w, h, poster: Option<&Poster>| -> Result<()> {
        c.poly_fill_rectangle(
            backing,
            gc,
            &[Rectangle {
                x: 0,
                y: 0,
                width: w,
                height: h,
            }],
        )?;
        if let Some(image) = poster
            && matches!(depth, 24 | 32)
            && c.setup()
                .pixmap_formats
                .iter()
                .any(|f| f.depth == depth && f.bits_per_pixel == 32)
        {
            rows(image, w.into(), h.into(), |y, row| {
                c.put_image(
                    ImageFormat::Z_PIXMAP,
                    backing,
                    gc,
                    w,
                    1,
                    0,
                    y as i16,
                    0,
                    depth,
                    row,
                )?;
                Ok(())
            })?;
        }
        Ok(())
    };
    let mut surfaces = Vec::new();
    for target in targets {
        ensure!(
            outputs.iter().any(|o| o.name == target.display_name
                && (
                    o.rect.left,
                    o.rect.top,
                    o.rect.right - o.rect.left,
                    o.rect.bottom - o.rect.top
                ) == (
                    target.x,
                    target.y,
                    target.width as i32,
                    target.height as i32
                )),
            "privacy output moved"
        );
        let w = u16::try_from(target.width)?;
        let h = u16::try_from(target.height)?;
        ensure!(w <= 16384 && h <= 16384, "invalid privacy window size");
        let (window, backing, gc) = (c.generate_id()?, c.generate_id()?, c.generate_id()?);
        c.create_pixmap(depth, backing, root, w, h)?.check()?;
        c.create_gc(
            gc,
            backing,
            &CreateGCAux::new().foreground(screen.black_pixel),
        )?
        .check()?;
        surfaces.push((window, backing, gc, w, h));
        let attributes = CreateWindowAux::new()
            .override_redirect(1)
            .background_pixmap(backing)
            .event_mask(EventMask::STRUCTURE_NOTIFY | EventMask::VISIBILITY_CHANGE);
        c.create_window(
            depth,
            window,
            root,
            target.x.try_into()?,
            target.y.try_into()?,
            w,
            h,
            0,
            WindowClass::INPUT_OUTPUT,
            screen.root_visual,
            &attributes,
        )?
        .check()?;
        c.shape_rectangles(
            SO::SET,
            SK::INPUT,
            ClipOrdering::UNSORTED,
            window,
            0,
            0,
            &[],
        )?
        .check()?;
        paint(backing, gc, w, h, poster.as_ref())?;
        c.map_window(window)?.check()?;
        let rect = c.get_geometry(window)?.reply()?;
        anyhow::ensure!(
            c.get_window_attributes(window)?.reply()?.map_state == MapState::VIEWABLE
                && (
                    i32::from(rect.x),
                    i32::from(rect.y),
                    rect.width,
                    rect.height
                ) == (target.x, target.y, w, h),
            "privacy window is not covering the output"
        );
    }
    // Complete a round trip, then drain changes queued during setup.
    c.get_input_focus()?.reply()?;
    loop {
        let Some(event) = c.poll_for_event()? else {
            if ready.sender.is_some() {
                ready.mapped()?;
            }
            match super::wait(c.stream(), cancel, stop)? {
                super::Event::Stop => return Ok(()),
                super::Event::Display => {}
                super::Event::Paint(poster) => {
                    for &(window, backing, gc, w, h) in &surfaces {
                        paint(backing, gc, w, h, poster.as_ref())?;
                        c.clear_area(false, window, 0, 0, w, h)?;
                    }
                    c.flush()?;
                }
            }
            continue;
        };
        match event {
            Event::ConfigureNotify(_)
            | Event::UnmapNotify(_)
            | Event::DestroyNotify(_)
            | Event::RandrNotify(_)
            | Event::RandrScreenChangeNotify(_)
            | Event::Error(_) => return Ok(()),
            Event::VisibilityNotify(changed) if changed.state != Visibility::UNOBSCURED => {
                return Ok(());
            }
            _ => {}
        }
    }
}
