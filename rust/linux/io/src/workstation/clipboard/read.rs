//! Each conversion has a fresh requestor on the same pinned X server. Closing
//! the connection also cancels a late or incomplete incremental transfer.
use super::{Bytes, Item, Kind, Owner, Payload, bulk, clipboard_image, window};
use crate::workstation::supervisor::service::bulk::{MAX_IMAGE_RGBA_BYTES, MAX_TEXT_UTF16_BYTES};
use anyhow::{Context, Result, ensure};
use rustix::event::{PollFd, PollFlags, poll};
use std::time::{Duration, Instant};
use x11rb::{
    connection::Connection,
    protocol::{
        Event,
        xproto::{AtomEnum, ConnectionExt as _, GetPropertyReply, Property},
    },
};

pub(super) fn offer(owner: &Owner, source: u32) -> Result<Option<(Kind, u32)>> {
    let a = owner.atoms;
    let reply = receive(owner, source, a.TARGETS, 4096)?;
    let targets = reply
        .value32()
        .context("invalid clipboard targets")?
        .collect::<Vec<_>>();
    if targets.contains(&a.SECRET) {
        return Ok(None);
    }
    // A file offer often includes a text copy of its paths or an image
    // preview. Never let a different clipboard grant fetch those instead.
    if let Some(target) = [a.FILES, a.GNOME].into_iter().find(|t| targets.contains(t)) {
        return Ok(Some((Kind::Files, target)));
    }
    if targets.contains(&a.KDE) || targets.contains(&a.PORTAL) {
        return Ok(None);
    }
    if targets.contains(&a.PNG) {
        return Ok(Some((Kind::Image, a.PNG)));
    }
    Ok([a.UTF8_STRING, a.TEXT, a.PLAIN]
        .into_iter()
        .find(|t| targets.contains(t))
        .map(|t| (Kind::Text, t)))
}

pub(super) fn copy(owner: &Owner, source: u32, kind: Kind, target: u32) -> Result<Payload> {
    let max = match kind {
        Kind::Text => MAX_TEXT_UTF16_BYTES * 3 / 2,
        Kind::Image => MAX_IMAGE_RGBA_BYTES + (1 << 20),
        Kind::Files => MAX_TEXT_UTF16_BYTES,
    };
    let mut bytes = Bytes(receive(owner, source, target, max)?.value);
    if kind == Kind::Files {
        let list = if target == owner.atoms.GNOME {
            bytes
                .0
                .strip_prefix(b"copy\n")
                .context("expected a file copy")?
        } else {
            &bytes.0
        };
        let paths = bulk::decode(list)?;
        bulk::verify_files(&paths)?;
        return bulk::paths(&paths);
    }
    let mut item = if kind == Kind::Text {
        std::str::from_utf8(&bytes.0)?;
        Item::Text(String::from_utf8(std::mem::take(&mut bytes.0))?)
    } else {
        // The general clipboard decoder accepts larger images than a
        // workstation transfer. Bound decoded pixels before allocating.
        ensure!(clipboard_image::png_extent(&bytes.0) == Some(bytes.0.len()));
        let [_, _, _, kind, width, height, ..] = bytes.0.as_chunks::<4>().0 else {
            anyhow::bail!("missing PNG dimensions");
        };
        let pixels = u64::from(u32::from_be_bytes(*width)) * u64::from(u32::from_be_bytes(*height));
        ensure!(kind == b"IHDR" && pixels <= (MAX_IMAGE_RGBA_BYTES / 4) as u64);
        let image = clipboard_image::decode_png(&bytes.0)?;
        Item::Image {
            width: image.width,
            height: image.height,
            rgba: image.rgba,
        }
    };
    Payload::from_item(&mut item)
}

fn receive(owner: &Owner, source: u32, target: u32, limit: usize) -> Result<GetPropertyReply> {
    let a = owner.atoms;
    let (c, root) = owner.worker.display().connect()?;
    let id = window(&c, root)?;
    ensure!(source != 0 && c.get_selection_owner(a.CLIPBOARD)?.reply()?.owner == source);
    let metadata = target == a.TARGETS;
    let patience = if metadata {
        Duration::from_millis(150)
    } else {
        Duration::from_secs(2)
    };
    let end = Instant::now() + patience;
    c.convert_selection(id, a.CLIPBOARD, target, target, x11rb::CURRENT_TIME)?
        .check()?;
    let mut incremental = None;
    let mut fds = [PollFd::new(c.stream(), PollFlags::IN)];
    for _ in 0..4096 {
        ensure!(!super::fenced(), "clipboard transfer cancelled");
        let left = end.saturating_duration_since(Instant::now());
        ensure!(!left.is_zero(), "private clipboard owner took too long");
        let Some(event) = c.poll_for_event()? else {
            let wait = left.min(Duration::from_millis(50));
            ensure!(
                poll(&mut fds, Some(&wait.try_into()?))? == 0 || fds[0].revents() == PollFlags::IN
            );
            continue;
        };
        match event {
            Event::SelectionNotify(e) if incremental.is_none() => {
                ensure!(
                    e.requestor == id
                        && e.selection == a.CLIPBOARD
                        && e.target == target
                        && e.property == target
                );
            }
            Event::PropertyNotify(e)
                if incremental.is_some()
                    && e.window == id
                    && e.atom == target
                    && e.state == Property::NEW_VALUE => {}
            Event::Error(_) | Event::DestroyNotify(_) => anyhow::bail!("clipboard transfer failed"),
            _ => continue,
        }
        owner.check()?;
        let mut reply = c
            .get_property(true, id, target, AtomEnum::ANY, 0, limit.div_ceil(4) as u32)?
            .reply()?;
        ensure!(reply.bytes_after == 0 && reply.value.len() <= limit);
        if reply.type_ == a.INCR && incremental.is_none() && !metadata {
            ensure!(
                reply.value_len == 1
                    && reply
                        .value32()
                        .and_then(|mut n| n.next())
                        .is_some_and(|size| size as usize <= limit)
            );
            incremental = Some(Bytes(Vec::new()));
            continue;
        }
        if metadata {
            ensure!(reply.type_ == u32::from(AtomEnum::ATOM) && reply.format == 32);
        } else {
            ensure!(reply.type_ == target && reply.format == 8);
        }
        let Some(bytes) = &mut incremental else {
            return Ok(reply);
        };
        ensure!(bytes.0.len() + reply.value.len() <= limit);
        if reply.value.is_empty() {
            reply.value = std::mem::take(&mut bytes.0);
            reply.value_len = reply.value.len() as u32;
            return Ok(reply);
        }
        bytes.0.append(&mut reply.value);
    }
    anyhow::bail!("private clipboard transfer exceeded event limit")
}
