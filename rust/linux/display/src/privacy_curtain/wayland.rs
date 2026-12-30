//! One non-interactive layer surface per selected output. The compositor
//! keeps a static buffer until a resize. There is no per-frame work.
use super::{Poster, Ready, desktop, rows};
use anyhow::{Context, Result, ensure};
use desktop::wayland_client::{
    Connection, Dispatch, QueueHandle, delegate_noop,
    globals::{GlobalListContents, registry_queue_init},
    protocol::{
        wl_buffer::{self, WlBuffer},
        wl_compositor::WlCompositor,
        wl_output::{self, WlOutput},
        wl_region::WlRegion,
        wl_registry::{self, WlRegistry},
        wl_shm::{self, WlShm},
        wl_shm_pool::WlShmPool,
        wl_surface::WlSurface,
    },
};
use desktop::wayland_protocols_wlr::layer_shell::v1::client::{
    zwlr_layer_shell_v1::{Layer, ZwlrLayerShellV1},
    zwlr_layer_surface_v1::{self as layer, Anchor, ZwlrLayerSurfaceV1},
};
use std::{
    fs::File,
    os::fd::{AsFd, FromRawFd},
    os::unix::fs::FileExt,
};

struct Cover {
    surface: WlSurface,
    size: (u32, u32),
    visible: bool,
}
struct State {
    shm: WlShm,
    poster: Option<Poster>,
    outputs: Vec<(WlOutput, String, u32)>,
    covers: Vec<Cover>,
    closed: bool,
    failure: Option<anyhow::Error>,
}

impl Dispatch<WlOutput, usize> for State {
    fn event(
        state: &mut Self,
        _: &WlOutput,
        event: wl_output::Event,
        index: &usize,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_output::Event::Name { name } = event {
            state.outputs[*index].1 = name;
        }
    }
}

impl Dispatch<WlRegistry, GlobalListContents> for State {
    fn event(
        state: &mut Self,
        _: &WlRegistry,
        event: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        // Re-enumerate even if the departing output was excluded from capture.
        state.closed |= match event {
            wl_registry::Event::Global { interface, .. } => interface == "wl_output",
            wl_registry::Event::GlobalRemove { name } => state.outputs.iter().any(|o| o.2 == name),
            _ => false,
        };
    }
}

impl Dispatch<ZwlrLayerSurfaceV1, usize> for State {
    fn event(
        state: &mut Self,
        role: &ZwlrLayerSurfaceV1,
        event: layer::Event,
        index: &usize,
        _: &Connection,
        q: &QueueHandle<Self>,
    ) {
        match event {
            layer::Event::Configure {
                serial,
                width,
                height,
            } => {
                role.ack_configure(serial);
                let cover = &mut state.covers[*index];
                let width = if width == 0 { cover.size.0 } else { width };
                let height = if height == 0 { cover.size.1 } else { height };
                if cover.visible && cover.size == (width, height) {
                    return;
                }
                match buffer(&state.shm, q, width, height, state.poster.as_ref()) {
                    Ok(buffer) => {
                        cover.surface.attach(Some(&buffer), 0, 0);
                        cover.surface.damage(0, 0, width as i32, height as i32);
                        cover.surface.commit();
                        cover.size = (width, height);
                        cover.visible = true;
                    }
                    Err(error) => {
                        state.failure = Some(error);
                        state.closed = true;
                    }
                }
            }
            layer::Event::Closed => state.closed = true,
            _ => {}
        }
    }
}

fn buffer(
    shm: &WlShm,
    q: &QueueHandle<State>,
    width: u32,
    height: u32,
    poster: Option<&Poster>,
) -> Result<WlBuffer> {
    ensure!(
        (1..=16384).contains(&width) && (1..=16384).contains(&height),
        "invalid curtain size"
    );
    let stride = width as i32 * 4;
    let size = height as i32 * stride;
    // SAFETY: the name is NUL-terminated. Take ownership exactly once on success.
    let fd = unsafe { libc::memfd_create(c"rubylight-curtain".as_ptr(), libc::MFD_CLOEXEC) };
    if fd < 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    // SAFETY: memfd_create returned this unowned descriptor.
    let file = unsafe { File::from_raw_fd(fd) };
    file.set_len(size as u64)?;
    if let Some(image) = poster {
        rows(image, width, height, |y, row| {
            Ok(file.write_all_at(row, y as u64 * stride as u64)?)
        })?;
    }
    let pool = shm.create_pool(file.as_fd(), size, q, ());
    let buffer = pool.create_buffer(
        0,
        width as i32,
        height as i32,
        stride,
        wl_shm::Format::Xrgb8888,
        q,
        (),
    );
    pool.destroy();
    Ok(buffer)
}

impl Dispatch<WlBuffer, ()> for State {
    fn event(
        _: &mut Self,
        buffer: &WlBuffer,
        event: wl_buffer::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if matches!(event, wl_buffer::Event::Release) {
            buffer.destroy();
        }
    }
}
delegate_noop!(State: ignore WlCompositor);
delegate_noop!(State: ignore WlSurface);
delegate_noop!(State: ignore WlRegion);
delegate_noop!(State: ignore WlShm);
delegate_noop!(State: ignore WlShmPool);
delegate_noop!(State: ignore ZwlrLayerShellV1);

pub(super) fn run(
    connection: Connection,
    poster: Option<Poster>,
    ready: &mut Ready,
    cancel: &std::os::unix::net::UnixStream,
    stop: &super::Stop,
) -> Result<()> {
    let (globals, mut events) = registry_queue_init::<State>(&connection)?;
    let q = events.handle();
    let compositor: WlCompositor = globals.bind(&q, 1..=4, ())?;
    let mut state = State {
        shm: globals.bind(&q, 1..=1, ())?,
        poster,
        outputs: Vec::new(),
        covers: Vec::new(),
        closed: false,
        failure: None,
    };
    for global in globals.contents().clone_list() {
        if global.interface == "wl_output" {
            ensure!(global.version >= 4, "cannot verify unnamed Wayland output");
            let output = globals
                .registry()
                .bind(global.name, 4, &q, state.outputs.len());
            state.outputs.push((output, String::new(), global.name));
        }
    }
    events.roundtrip(&mut state)?;
    ensure!(!state.closed, "outputs changed during curtain setup");
    let names = state
        .outputs
        .iter()
        .map(|o| o.1.as_str())
        .collect::<Vec<_>>();
    let targets = ready.plan(&names)?;
    let layer: Option<ZwlrLayerShellV1> = (!targets.is_empty())
        .then(|| globals.bind(&q, 1..=4, ()))
        .transpose()
        .context("this compositor needs the exclusive display layout for privacy")?;
    let region = compositor.create_region(&q, ());
    for target in targets {
        let (output, _, _) = state
            .outputs
            .iter()
            .find(|(_, name, _)| *name == target.display_name)
            .context("privacy output no longer available")?;
        let surface = compositor.create_surface(&q, ());
        let role = layer
            .as_ref()
            .context("missing layer shell")?
            .get_layer_surface(
                &surface,
                Some(output),
                Layer::Overlay,
                "rubylight".into(),
                &q,
                state.covers.len(),
            );
        role.set_size(0, 0);
        role.set_anchor(Anchor::Top | Anchor::Bottom | Anchor::Left | Anchor::Right);
        role.set_exclusive_zone(-1);
        surface.set_input_region(Some(&region));
        surface.commit();
        state.covers.push(Cover {
            surface,
            size: (target.width, target.height),
            visible: false,
        });
    }
    region.destroy();
    let mut mapped = false;
    while !state.closed {
        events.dispatch_pending(&mut state)?;
        connection.flush()?;
        if state.closed {
            break;
        }
        if !mapped && state.covers.iter().all(|c| c.visible) {
            events.roundtrip(&mut state)?;
            if !state.closed {
                ready.mapped()?;
            }
            mapped = true;
        }
        if state.closed {
            break;
        }
        if let Some(read) = events.prepare_read() {
            match super::wait(&connection, cancel, stop)? {
                super::Event::Stop => return Ok(()),
                super::Event::Display => {
                    read.read()?;
                }
                super::Event::Paint(poster) => {
                    drop(read);
                    state.poster = poster;
                    for cover in &state.covers {
                        let (width, height) = cover.size;
                        let next = buffer(&state.shm, &q, width, height, state.poster.as_ref())?;
                        cover.surface.attach(Some(&next), 0, 0);
                        cover.surface.damage(0, 0, width as i32, height as i32);
                        cover.surface.commit();
                    }
                }
            }
        }
    }
    match state.failure {
        Some(error) => Err(error),
        None => Ok(()),
    }
}
