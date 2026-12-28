//! Compile on demand without pausing the display's RGB publications. Kept free of graphics
//! types so ordinary workspace tests exercise the actual scheduling policy.

use std::thread::{self, JoinHandle};

/// One job and one prepared variant per swap chain. Only immutable device
/// objects cross threads. No acquired surface, ring or command queue does.
pub(super) struct Warmup<T> {
    pub(super) task: Option<JoinHandle<Option<T>>>,
    /// Driver registration sequence and variant, never a recycled host ID.
    requested: (u64, bool),
    /// The prepared object and the variant it was built for.
    pub(super) ready: Option<(bool, T)>,
}

impl<T> Default for Warmup<T> {
    fn default() -> Self {
        Self {
            task: None,
            requested: (0, false),
            ready: None,
        }
    }
}

impl<T> Warmup<T> {
    pub(super) fn busy(&self) -> bool {
        self.task.as_ref().is_some_and(|job| !job.is_finished())
    }
}

impl<T: Send + 'static> Warmup<T> {
    /// None while a job is still working. A failed build only disables the
    /// requesting generation. The RGB ring is still valid. A fresh
    /// registration or variant builds again rather than inheriting an
    /// abandoned failure.
    pub(super) fn prepare<F>(&mut self, sequence: u64, ten_bit: bool, build: F) -> Option<bool>
    where
        F: FnOnce() -> Option<T> + Send + 'static,
    {
        if self.busy() {
            return None;
        }
        if let Some(task) = self.task.take() {
            match task.join().ok().flatten() {
                Some(pipeline) => self.ready = Some((self.requested.1, pipeline)),
                None if self.requested == (sequence, ten_bit) => return Some(false),
                // The old request was abandoned. An unsuccessful warmup
                // says nothing about the new generation or its format.
                None => {}
            }
        }
        if self
            .ready
            .as_ref()
            .is_some_and(|(variant, _)| *variant == ten_bit)
        {
            return Some(true);
        }
        let job = thread::Builder::new()
            .name("rlvd-color".into())
            .spawn(build);
        self.requested = (sequence, ten_bit);
        self.task = job.ok();
        self.task.is_none().then_some(false)
    }
}

impl<T> Drop for Warmup<T> {
    fn drop(&mut self) {
        // The reaper normally waits for completion before dropping a copier.
        // Never detach driver code into WUDFHost on an early return.
        if let Some(task) = self.task.take() {
            let _ = task.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::{Sender, channel};
    use std::thread;

    fn build(done: Sender<()>, result: Option<u32>) -> impl FnOnce() -> Option<u32> + Send {
        move || {
            done.send(()).unwrap();
            result
        }
    }

    fn wait_idle<T>(warmup: &Warmup<T>) {
        while warmup.busy() {
            thread::yield_now();
        }
    }

    #[test]
    fn a_matching_failed_job_disables_only_that_request() {
        let mut warmup = Warmup::<u32>::default();
        let (done, finished) = channel();
        assert_eq!(warmup.prepare(1, false, build(done, None)), None);
        finished.recv().unwrap();
        wait_idle(&warmup);
        assert_eq!(
            warmup.prepare(1, false, || panic!("a failed request must not rebuild")),
            Some(false)
        );
    }

    #[test]
    fn an_abandoned_failed_job_does_not_disable_a_new_registration_or_variant() {
        for variant in [false, true] {
            let mut warmup = Warmup::<u32>::default();
            let (done, finished) = channel();
            assert_eq!(warmup.prepare(1, false, build(done, None)), None);
            finished.recv().unwrap();
            wait_idle(&warmup);

            let (done, finished) = channel();
            assert_eq!(
                warmup.prepare(2, variant, build(done, Some(42))),
                None,
                "a new registration with variant {variant} must build"
            );
            finished.recv().unwrap();
            wait_idle(&warmup);
            assert_eq!(
                warmup.prepare(2, variant, || panic!("the new build must be reused")),
                Some(true)
            );
            assert_eq!(
                warmup.ready.as_ref().map(|(v, pipeline)| (*v, *pipeline)),
                Some((variant, 42))
            );
        }
    }
}
