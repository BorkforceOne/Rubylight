//! Either endpoint of a host-side feed can end its lifetime. Dropping
//! the feed releases the pipe. A policy fence closes it even when the
//! caller is stalled with a queued frame and never polls the feed again.
//! The place is taken before the worker opens the pipe, so a fence that comes
//! meanwhile closes it as well.

use super::{Port, ProviderError, Result, require};
use crate::workstation::{Attachment, AttachmentId, PresentationId, Workstation};
use std::sync::{Arc, Mutex, Weak};

enum State {
    Opening,
    Open(Box<dyn Port + Send>),
    Closed,
}

type Slot = Mutex<State>;

struct Entry {
    application: Option<u64>,
    publisher: AttachmentId,
    presentation: PresentationId,
    slot: Weak<Slot>,
}

#[derive(Default)]
pub(in crate::workstation) struct Leases(Vec<Entry>);

impl Leases {
    /// Take a place for the pipe that this member's window is about to get.
    pub(in crate::workstation) fn reserve(
        &mut self,
        publisher: &Attachment,
        application: Option<u64>,
    ) -> Result<Reserved> {
        self.0.retain(|entry| entry.slot.strong_count() > 0);
        require(self.0.len() < 16)?;
        let slot = Arc::new(Mutex::new(State::Opening));
        self.0.push(Entry {
            application,
            publisher: publisher.id,
            presentation: publisher.presentation,
            slot: Arc::downgrade(&slot),
        });
        Ok(Reserved { slot, application })
    }

    pub(in crate::workstation) fn reconcile(&mut self, policy: Option<&Workstation>) {
        self.keep(|entry| {
            policy.is_some_and(|ws| ws.accepts_publisher(entry.publisher, entry.presentation))
        });
    }

    pub(in crate::workstation) fn withdraw_application(&mut self, id: u64) {
        self.keep(|entry| entry.application != Some(id));
    }

    fn keep(&mut self, valid: impl Fn(&Entry) -> bool) {
        self.0.retain(|entry| {
            let Some(slot) = entry.slot.upgrade() else {
                return false;
            };
            if valid(entry) {
                return true;
            }
            let old = std::mem::replace(
                &mut *slot.lock().unwrap_or_else(|e| e.into_inner()),
                State::Closed,
            );
            drop(old);
            false
        });
    }
}

impl Drop for Leases {
    fn drop(&mut self) {
        self.reconcile(None);
    }
}

/// A place whose pipe is still being opened. The leases can close it at any time.
pub(in crate::workstation) struct Reserved {
    slot: Arc<Slot>,
    application: Option<u64>,
}

impl Reserved {
    /// Refused, and the pipe closed with it, if the place was closed meanwhile.
    pub(super) fn open(
        self,
        application: Option<u64>,
        port: impl Port + Send + 'static,
    ) -> Result<Lease> {
        require(self.application == application)?;
        {
            let mut state = self.slot.lock().map_err(|_| ProviderError::Unavailable)?;
            require(matches!(*state, State::Opening))?;
            *state = State::Open(Box::new(port));
        }
        Ok(Lease(self.slot))
    }
}

pub(super) struct Lease(Arc<Slot>);

impl Lease {
    fn with<T>(&self, run: impl FnOnce(&mut dyn Port) -> Result<T>) -> Result<T> {
        match &mut *self.0.lock().map_err(|_| ProviderError::Unavailable)? {
            State::Open(port) => run(port.as_mut()),
            State::Opening | State::Closed => Err(ProviderError::Unavailable),
        }
    }
}

impl Port for Lease {
    fn try_send(&mut self, data: &[u8]) -> Result<bool> {
        self.with(|port| port.try_send(data))
    }
    fn try_receive(&mut self) -> Result<Option<Vec<u8>>> {
        self.with(|port| port.try_receive())
    }
}
