//! Clipboard HTTP bodies share the file-transfer pacer. Poll at most one slice
//! ahead so a slow or cancelled paste never queues a whole file on the host.
//! Both directions end within [`REFRESH`] once the device may not go on.

use crate::{
    state::Shared,
    stream::clipboard_blobs::{CLIPBOARD_BLOBS, CopyProgress},
};
use axum::{
    body::{Body, Bytes, HttpBody},
    http::StatusCode,
};
use butterpollo_input_policy::couch_menu::{Frame, Shared as Overlay};
use hyper::body::{Frame as HttpFrame, SizeHint};
use std::{
    pin::Pin,
    sync::Arc,
    task::{Context, Poll, ready},
    time::{Duration, Instant},
};
use tokio::{sync::SemaphorePermit, time::Sleep};

pub(super) const SLICE: usize = 64 * 1024;
const SHOW_AFTER: Duration = Duration::from_millis(400);
const REFRESH: Duration = Duration::from_millis(250);

pub(super) struct Transfer {
    host: Shared,
    device: String,
    source: Body,
    tail: Bytes,
    waiting: Option<Pin<Box<Sleep>>>,
    progress: CopyProgress,
    next_update: Instant,
    shown: Option<(Arc<Overlay>, Arc<Frame>)>,
    upload: bool,
    access: Option<Access>,
    /// When to check the access again, even while nothing arrives or the pacer holds a slice.
    tick: Option<Pin<Box<Sleep>>>,
}

/// What a running transfer must still have.
pub(super) struct Access {
    pub connection: super::Connection,
    /// The clipboard's files or their list, rather than an image.
    pub file: bool,
    /// The part of a paste that an upload is for.
    pub ticket: Option<String>,
    /// Held as long as the transfer runs.
    pub _permit: Option<SemaphorePermit<'static>>,
}

/// The device may not go on with this transfer, and what to answer.
#[derive(Debug)]
struct Ended(StatusCode);

impl std::fmt::Display for Ended {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("clipboard access ended")
    }
}

impl std::error::Error for Ended {}

/// The answer to a body that failed: what [`Ended`] says, else 400.
pub(super) fn answer(error: &axum::Error) -> StatusCode {
    let mut cause = Some(error as &(dyn std::error::Error + 'static));
    while let Some(error) = cause {
        if let Some(Ended(status)) = error.downcast_ref() {
            return *status;
        }
        cause = error.source();
    }
    StatusCode::BAD_REQUEST
}

impl Transfer {
    pub(super) fn new(
        host: &Shared,
        device: &str,
        source: Body,
        progress: CopyProgress,
        upload: bool,
    ) -> Self {
        Self {
            host: host.clone(),
            device: device.to_owned(),
            source,
            tail: Bytes::new(),
            waiting: None,
            next_update: progress.started + SHOW_AFTER,
            progress,
            shown: None,
            upload,
            access: None,
            tick: None,
        }
    }

    pub(super) fn while_allowed(mut self, access: Access) -> Body {
        self.access = Some(access);
        Body::new(self)
    }

    fn check(&self) -> Result<(), Ended> {
        let Some(access) = &self.access else {
            return Ok(());
        };
        let device =
            super::clipboard_device(&self.host, &access.connection, self.upload, access.file);
        if !matches!(device, Ok(id) if id == self.device) {
            return Err(Ended(StatusCode::FORBIDDEN));
        }
        if !access.file {
            super::image_access(&self.host, self.progress.total).map_err(Ended)?;
        }
        // A newer copy, on either side, gives the older paste up.
        if let Some(ticket) = &access.ticket
            && CLIPBOARD_BLOBS
                .chunk_progress(&self.device, ticket)
                .is_err()
        {
            return Err(Ended(StatusCode::NOT_FOUND));
        }
        Ok(())
    }

    pub(super) fn image(host: &Shared, device: &str, data: Bytes) -> Self {
        let progress = CopyProgress::new(data.len() as u64);
        Self::new(host, device, Body::from(data), progress, false)
    }

    fn update(&mut self) {
        let now = Instant::now();
        if now < self.next_update {
            return;
        }
        self.next_update = now + REFRESH;
        if !self.progress.update_due(now, REFRESH) {
            return;
        }
        let Some(stream) = crate::pc_access::own_streams(&self.host, &self.device)
            .into_iter()
            .next()
        else {
            return;
        };
        if let Some((old, frame)) = &self.shown
            && !Arc::ptr_eq(old, &stream.couch_menu)
        {
            old.progress(None, Some(frame));
            self.shown = None;
        }
        let Some(frame) = crate::couch_menu::clipboard_progress(
            &self.host,
            &stream,
            self.upload,
            self.progress.done,
            self.progress.total,
        ) else {
            return;
        };
        let frame = Arc::new(frame);
        if stream.couch_menu.progress(Some(frame.clone()), None) {
            self.shown = Some((stream.couch_menu.clone(), frame));
        }
    }
}

impl HttpBody for Transfer {
    type Data = Bytes;
    type Error = axum::Error;

    fn size_hint(&self) -> SizeHint {
        let mut hint = self.source.size_hint();
        let buffered = self.tail.len() as u64;
        if let Some(max) = hint.upper() {
            hint.set_upper(max.saturating_add(buffered));
        }
        hint.set_lower(hint.lower().saturating_add(buffered));
        hint
    }

    fn poll_frame(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<HttpFrame<Bytes>, Self::Error>>> {
        let this = &mut *self;
        while this
            .tick
            .as_mut()
            .is_none_or(|tick| tick.as_mut().poll(cx).is_ready())
        {
            if let Err(ended) = this.check() {
                return Poll::Ready(Some(Err(axum::Error::new(ended))));
            }
            this.tick = Some(Box::pin(tokio::time::sleep(REFRESH)));
        }
        if this.tail.is_empty() {
            let frame = match ready!(Pin::new(&mut this.source).poll_frame(cx)) {
                Some(Ok(frame)) => frame,
                other => return Poll::Ready(other),
            };
            this.tail = match frame.into_data() {
                Ok(data) => data,
                Err(other) => return Poll::Ready(Some(Ok(other))),
            };
        }
        let count = this.tail.len().min(SLICE);
        if this.waiting.is_none() {
            let delay = this.host.file_transfers.pace(&this.host, count as u64);
            this.progress.arrived(delay);
            if !delay.is_zero() {
                this.waiting = Some(Box::pin(tokio::time::sleep(delay)));
            }
        }
        if let Some(wait) = &mut this.waiting {
            ready!(wait.as_mut().poll(cx));
            this.waiting = None;
        }
        this.progress.done += count as u64;
        this.update();
        Poll::Ready(Some(Ok(HttpFrame::data(this.tail.split_to(count)))))
    }
}

impl Drop for Transfer {
    fn drop(&mut self) {
        let Some((overlay, frame)) = self.shown.take() else {
            return;
        };
        if self.progress.done < self.progress.total && self.tail.is_empty() {
            // Bridge successive range requests. Never clear a newer transfer.
            let frame = Arc::downgrade(&frame);
            tokio::spawn(async move {
                tokio::time::sleep(SHOW_AFTER).await;
                if let Some(frame) = frame.upgrade() {
                    overlay.progress(None, Some(&frame));
                }
            });
        } else {
            overlay.progress(None, Some(&frame));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::test_support::Fixture;
    use butterpollo_session::session::Role;

    async fn read(body: &mut Body) -> Bytes {
        std::future::poll_fn(|cx| Pin::new(&mut *body).poll_frame(cx))
            .await
            .unwrap()
            .unwrap()
            .into_data()
            .unwrap()
    }

    #[tokio::test]
    async fn clipboard_pacing_uses_small_slices_even_when_unlimited() {
        let f = Fixture::new();
        let host = &f.host;
        let payload = Bytes::from(vec![18; SLICE * 5 + 7]);
        let limit = |value: &str| {
            host.config
                .write()
                .unwrap()
                .values
                .insert("file_transfer_stream_mbps".into(), value.into());
            host.file_transfers.clear_pacing_check_for_test();
        };
        limit("1");
        let mut stream = None;
        for rate in [None, Some(125_000), None] {
            if rate.is_some() {
                stream = Some(f.session(f.client(u32::MAX), Role::Stream));
                host.file_transfers.clear_pacing_check_for_test();
            } else if stream.is_some() {
                limit("0");
            }
            let mut body = Body::new(Transfer::image(host, "other device", payload.clone()));
            assert_eq!(body.size_hint().exact(), Some(payload.len() as u64));
            let first = read(&mut body).await;
            assert_eq!(first.len(), SLICE);
            assert_eq!(first.as_ptr(), payload.as_ptr());
            assert_eq!(host.file_transfers.pacer_rate_for_test(), rate);
            assert_eq!(
                body.size_hint().exact(),
                Some((payload.len() - SLICE) as u64)
            );
            if rate.is_none() {
                for expected in [SLICE, SLICE, SLICE, SLICE, 7] {
                    assert_eq!(read(&mut body).await.len(), expected);
                }
            }
        }
    }

    #[tokio::test]
    async fn clipboard_pacing_releases_the_read_slot_on_cancellation() {
        static READS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(1);
        let f = Fixture::new();
        let len = 4 * SLICE;
        let copy = CopyProgress::new(len as u64);
        let body = Body::from(vec![42; len]);
        let stream = f.session(f.client(u32::MAX), Role::Stream);
        f.host
            .config
            .write()
            .unwrap()
            .values
            .insert("file_transfer".into(), "true".into());
        let mut transfer = Transfer::new(&f.host, &stream.launch.client.uuid, body, copy, false)
            .while_allowed(Access {
                connection: f.connection(true),
                file: true,
                ticket: None,
                _permit: Some(READS.try_acquire().unwrap()),
            });
        assert_eq!(read(&mut transfer).await.len(), SLICE);
        assert!(READS.try_acquire().is_err());
        stream.stop();
        tokio::time::sleep(REFRESH).await;
        assert!(
            std::future::poll_fn(|cx| Pin::new(&mut transfer).poll_frame(cx))
                .await
                .unwrap()
                .is_err()
        );
        drop(transfer);
        assert!(READS.try_acquire().is_ok());
    }

    #[tokio::test]
    async fn clipboard_pacing_stops_an_image_download_when_access_ends() {
        let f = Fixture::new();
        let stream = f.session(f.client(u32::MAX), Role::Stream);
        let mut body = Transfer::image(
            &f.host,
            &stream.launch.client.uuid,
            Bytes::from(vec![1; SLICE * 2]),
        )
        .while_allowed(Access {
            connection: f.connection(true),
            file: false,
            ticket: None,
            _permit: None,
        });
        assert_eq!(read(&mut body).await.len(), SLICE);
        stream.stop();
        tokio::time::sleep(REFRESH).await;
        assert!(
            std::future::poll_fn(|cx| Pin::new(&mut body).poll_frame(cx))
                .await
                .unwrap()
                .is_err()
        );
    }

    #[tokio::test]
    async fn clipboard_progress_moves_off_an_earlier_monitor() {
        let f = Fixture::new();
        let device = f.client(u32::MAX);
        let monitor = f.session(device.clone(), Role::RemoteMonitor);
        let mut progress = CopyProgress::new(100);
        progress.started -= SHOW_AFTER;
        let mut copy = Transfer::new(&f.host, &device.uuid, Body::empty(), progress, false);
        copy.update();
        assert!(monitor.couch_menu.frame().is_some());
        let game = f.session(device, Role::Stream);
        tokio::time::sleep(REFRESH).await;
        copy.update();
        assert!(monitor.couch_menu.frame().is_none());
        assert!(game.couch_menu.frame().is_some());
    }

    #[tokio::test]
    async fn clipboard_progress_survives_ticket_changes_and_clears_on_cancel() {
        let f = Fixture::new();
        let stream = f.session(f.client(u32::MAX), Role::Stream);
        let mut paste = CopyProgress::new(4 * SLICE as u64);
        paste.started -= SHOW_AFTER;
        paste.done = SLICE as u64;
        let next_ticket = paste.clone();
        let source = Body::from(vec![9; 3 * SLICE]);
        let mut body = Body::new(Transfer::new(
            &f.host,
            &stream.launch.client.uuid,
            source,
            paste,
            true,
        ));
        assert_eq!(read(&mut body).await.len(), SLICE);
        assert!(stream.couch_menu.frame().is_some());
        assert!(!Overlay::is_open(stream.couch_menu.load()));
        assert!(!next_ticket.update_due(Instant::now(), REFRESH));
        drop(body);
        assert!(stream.couch_menu.frame().is_none());
    }
}
