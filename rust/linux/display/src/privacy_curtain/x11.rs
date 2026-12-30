//! Input-transparent X11 covers with a server-side backing pixmap.
use super::{MonitorRect, PosterBitmap, Ready, desktop, rows};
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
    targets: &[MonitorRect],
    poster: Option<PosterBitmap>,
    ready: &mut Ready,
    cancel: &std::os::unix::net::UnixStream,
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
    for target in targets {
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
        if let Some(image) = &poster
            && matches!(depth, 24 | 32)
            && c.setup()
                .pixmap_formats
                .iter()
                .any(|f| f.depth == depth && f.bits_per_pixel == 32)
        {
            rows(image, target.width, target.height, |y, row| {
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
        c.free_gc(gc)?;
        c.free_pixmap(backing)?;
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
    ready.mapped()?;
    loop {
        let Some(event) = c.poll_for_event()? else {
            if !super::wait(c.stream(), cancel)? {
                return Ok(());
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
