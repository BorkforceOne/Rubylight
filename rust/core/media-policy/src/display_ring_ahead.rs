//! Textures made on another thread while a capture goes on taking pictures.
//!
//! A capture asks for them with a key that says what they must fit, and takes them once they are
//! ready. One set is in the making at a time. A set nobody wants any more is dropped off the capture
//! thread too, since freeing textures can block as making them does.

use std::sync::mpsc::{Receiver, TryRecvError, sync_channel};
use std::thread::{Builder, JoinHandle};

/// What [`Ahead::poll`] found.
#[derive(Debug, PartialEq, Eq)]
pub enum Poll<T> {
    /// Still in the making.
    Pending,
    Ready(T),
    /// The thread could not start, or died.
    Failed,
}

pub struct Ahead<K, T> {
    made: Option<(K, Receiver<T>)>,
    /// The last thread, which has to end before the next one makes anything.
    thread: Option<JoinHandle<()>>,
}

impl<K, T> Default for Ahead<K, T> {
    fn default() -> Self {
        Self {
            made: None,
            thread: None,
        }
    }
}

impl<K: PartialEq, T: Send + 'static> Ahead<K, T> {
    /// What was made for `key`; the first call for a key starts it with `make`. Never waits.
    pub fn poll(&mut self, key: K, make: impl FnOnce() -> T + Send + 'static) -> Poll<T> {
        if self.made.as_ref().is_some_and(|(made, _)| *made != key) {
            self.forget();
        }
        if let Some((_, made)) = &self.made {
            let found = match made.try_recv() {
                Ok(value) => Poll::Ready(value),
                Err(TryRecvError::Empty) => return Poll::Pending,
                Err(TryRecvError::Disconnected) => Poll::Failed,
            };
            self.made = None;
            return found;
        }
        if self.busy() {
            return Poll::Pending;
        }
        let (send, made) = sync_channel(1);
        if !self.spawn(move || {
            // Nobody left to take it: it is dropped here.
            let _ = send.send(make());
        }) {
            return Poll::Failed;
        }
        self.made = Some((key, made));
        Poll::Pending
    }

    /// Nobody wants it any more. What is still in the making is dropped by its own thread.
    pub fn forget(&mut self) {
        let Some((_, made)) = self.made.take() else {
            return;
        };
        let last = self.thread.take();
        self.spawn(move || {
            drop(made);
            if let Some(last) = last {
                let _ = last.join();
            }
        });
    }

    fn busy(&self) -> bool {
        self.thread
            .as_ref()
            .is_some_and(|thread| !thread.is_finished())
    }

    fn spawn(&mut self, run: impl FnOnce() + Send + 'static) -> bool {
        self.thread = Builder::new().name("ring-ahead".into()).spawn(run).ok();
        self.thread.is_some()
    }
}

impl<K, T> Drop for Ahead<K, T> {
    /// A closing capture doesn't wait for the thread: it owns all it uses, and finds nobody to give
    /// it to.
    fn drop(&mut self) {
        self.made = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::sync::{Arc, mpsc};
    use std::thread::{ThreadId, current, yield_now};

    /// Textures that say on which thread they went away.
    struct Set(u32, mpsc::Sender<(u32, ThreadId)>);
    impl Drop for Set {
        fn drop(&mut self) {
            let _ = self.1.send((self.0, current().id()));
        }
    }

    /// Makes set `id` once the test lets it.
    fn make(
        id: u32,
        gone: &mpsc::Sender<(u32, ThreadId)>,
    ) -> (mpsc::Sender<()>, impl FnOnce() -> Set + Send + 'static) {
        let (go, wait) = mpsc::channel();
        let gone = gone.clone();
        (go, move || {
            let _ = wait.recv();
            Set(id, gone)
        })
    }

    fn take(ahead: &mut Ahead<u32, Set>, key: u32) -> Set {
        loop {
            match ahead.poll(key, || panic!("already in the making")) {
                Poll::Ready(set) => return set,
                Poll::Pending => yield_now(),
                Poll::Failed => panic!("the thread failed"),
            }
        }
    }

    #[test]
    fn pictures_go_on_until_the_set_is_ready() {
        let (gone, _dropped) = mpsc::channel();
        let mut ahead = Ahead::default();
        let (go, first) = make(1, &gone);
        assert!(matches!(ahead.poll(1, first), Poll::Pending));
        for _ in 0..100 {
            let polled = ahead.poll(1, || panic!("one set at a time"));
            assert!(matches!(polled, Poll::Pending));
        }
        go.send(()).unwrap();
        assert_eq!(take(&mut ahead, 1).0, 1);
    }

    #[test]
    fn a_set_for_an_old_shape_is_never_handed_out_and_the_next_waits_for_it() {
        let (gone, dropped) = mpsc::channel();
        let mut ahead = Ahead::default();
        let (go, old) = make(1, &gone);
        assert!(matches!(ahead.poll(1, old), Poll::Pending));
        // The display changed shape, or its ring was renewed.
        let started = Arc::new(AtomicU32::new(0));
        let next = |started: &Arc<AtomicU32>| {
            let (started, gone) = (started.clone(), gone.clone());
            move || {
                started.fetch_add(1, Ordering::SeqCst);
                Set(2, gone)
            }
        };
        assert!(matches!(ahead.poll(2, next(&started)), Poll::Pending));
        assert_eq!(started.load(Ordering::SeqCst), 0, "two sets at once");
        go.send(()).unwrap();
        let set = loop {
            match ahead.poll(2, next(&started)) {
                Poll::Ready(set) => break set,
                Poll::Pending => yield_now(),
                Poll::Failed => panic!("the thread failed"),
            }
        };
        assert_eq!((set.0, started.load(Ordering::SeqCst)), (2, 1));
        let (id, thread) = dropped.recv().unwrap();
        assert_eq!(id, 1);
        assert_ne!(thread, current().id(), "freed on the capture thread");
    }

    #[test]
    fn a_set_nobody_wants_any_more_is_dropped_elsewhere_whether_ready_or_not() {
        for ready in [false, true] {
            let (gone, dropped) = mpsc::channel();
            let mut ahead = Ahead::default();
            let (go, first) = make(1, &gone);
            assert!(matches!(ahead.poll(1, first), Poll::Pending));
            if ready {
                go.send(()).unwrap();
                while ahead.busy() {
                    yield_now();
                }
            }
            // A second viewer joined.
            ahead.forget();
            let _ = go.send(());
            let (id, thread) = dropped.recv().unwrap();
            assert_eq!(id, 1);
            assert_ne!(thread, current().id());
            ahead.forget();
        }
    }

    #[test]
    fn closing_the_capture_waits_for_nothing() {
        let (gone, dropped) = mpsc::channel();
        let mut ahead = Ahead::default();
        let (go, first) = make(1, &gone);
        assert!(matches!(ahead.poll(1, first), Poll::Pending));
        drop(ahead);
        assert!(dropped.try_recv().is_err());
        go.send(()).unwrap();
        assert_eq!(dropped.recv().unwrap().0, 1);
    }

    #[test]
    fn a_thread_that_dies_is_told_once_and_can_be_tried_again() {
        let mut ahead = Ahead::<u32, u32>::default();
        assert_eq!(ahead.poll(1, || panic!("lost the card")), Poll::Pending);
        let failed = loop {
            match ahead.poll(1, || 7) {
                Poll::Pending => yield_now(),
                found => break found,
            }
        };
        assert_eq!(failed, Poll::Failed);
        let again = loop {
            match ahead.poll(1, || 7) {
                Poll::Pending => yield_now(),
                found => break found,
            }
        };
        assert_eq!(again, Poll::Ready(7));
    }
}
