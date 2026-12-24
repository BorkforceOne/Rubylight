//! XFixes supplies a premultiplied cursor. XI2 also wakes capture during pointer grabs.
use super::{Event, Result, RustConnection, Target, x11rb};
use rubylight_linux_convert::{XBGR8888, XBGR2101010, XRGB2101010};
use x11rb::protocol::{
    xfixes::{ConnectionExt as _, CursorNotifyMask, GetCursorImageReply},
    xinput::{ConnectionExt as _, Device, EventMask, XIEventMask},
    xproto::{ConnectionExt as _, NotifyDetail},
};

pub(super) struct Cursor {
    image: Option<GetCursorImageReply>,
    inside: bool,
    position: Option<(i32, i32)>,
}

impl Cursor {
    pub(super) fn open(c: &RustConnection, root: u32, window: u32) -> Result<Self> {
        c.xfixes_query_version(5, 0)?.reply()?;
        c.xfixes_select_cursor_input(root, CursorNotifyMask::DISPLAY_CURSOR)?
            .check()?;
        c.xinput_xi_query_version(2, 1)?.reply()?;
        c.xinput_xi_select_events(
            root,
            &[EventMask {
                deviceid: Device::ALL_MASTER.into(),
                mask: vec![XIEventMask::RAW_MOTION | XIEventMask::MOTION],
            }],
        )?
        .check()?;
        // A window manager may have reparented the client. Check the pointer's actual path,
        // not just its coordinates: an overlapping window has its own cursor.
        let mut under = root;
        for _ in 0..16 {
            if under == window || under == x11rb::NONE {
                break;
            }
            under = c.query_pointer(under)?.reply()?.child;
        }
        Ok(Self {
            image: None,
            inside: under == window,
            position: None,
        })
    }

    pub(super) fn event(&mut self, event: &Event) -> bool {
        match event {
            Event::EnterNotify(_) => self.inside = true,
            Event::LeaveNotify(e) if e.detail != NotifyDetail::INFERIOR => {
                self.inside = false;
                return self.position.take().is_some();
            }
            Event::XfixesCursorNotify(_) => self.image = None,
            Event::ConfigureNotify(_)
            | Event::MotionNotify(_)
            | Event::XinputRawMotion(_)
            | Event::XinputMotion(_) => (),
            _ => return false,
        }
        self.position = None;
        self.inside
    }

    pub(super) fn update(&mut self, c: &RustConnection, target: &Target) -> Result<()> {
        if !self.inside || self.position.is_some() {
            return Ok(());
        }
        let pointer = c.query_pointer(target.window)?;
        if self.image.is_none() {
            self.image = Some(c.xfixes_get_cursor_image()?.reply()?);
        }
        let p = pointer.reply()?;
        let (mut x, mut y) = (i32::from(p.win_x), i32::from(p.win_y));
        if !target.is_window() {
            x -= i32::from(target.rect.x);
            y -= i32::from(target.rect.y);
        }
        self.position = p.same_screen.then_some((x, y));
        Ok(())
    }

    pub(super) fn paint(&self, bytes: &mut [u8], width: u32, fourcc: u32) {
        let (Some((x, y)), Some(image)) = (self.position, &self.image) else {
            return;
        };
        let left = x - i32::from(image.xhot);
        let top = y - i32::from(image.yhot);
        let bits = if matches!(fourcc, XRGB2101010 | XBGR2101010) {
            10
        } else {
            8
        };
        let max = (1_u32 << bits) - 1;
        let rgb = matches!(fourcc, XBGR8888 | XBGR2101010);
        let stride = width as usize * 4;
        let rows = bytes.len() / stride;
        let pitch = usize::from(image.width);
        if pitch == 0 {
            return;
        }
        for (row, pixels) in image.cursor_image.chunks_exact(pitch).enumerate() {
            let y = (top + row as i32) as usize;
            if y >= rows {
                continue;
            }
            for (column, &src) in pixels.iter().enumerate() {
                let x = (left + column as i32) as usize;
                let alpha = src >> 24;
                if alpha == 0 || x >= width as usize {
                    continue;
                }
                let index = y * stride + x * 4;
                let dst = &mut bytes[index..index + 4];
                let bg = u32::from_le_bytes(dst[..].try_into().unwrap());
                let mut out = 0;
                for i in 0..3 {
                    let fg = (src >> (8 * if rgb { 2 - i } else { i })) & 255;
                    let shift = i * bits;
                    let old = (bg >> shift) & max;
                    let mixed = (fg * max + old * (255 - alpha) + 127) / 255;
                    out |= mixed.min(max) << shift;
                }
                dst.copy_from_slice(&out.to_le_bytes());
            }
        }
    }
}
