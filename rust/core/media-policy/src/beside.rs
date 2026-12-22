//! Two independent halves of a launch at the same time, such as the frame limiter and the display.
//! Either half failing undoes the other before the launch reports the failure.

use anyhow::Result;
use std::sync::{Mutex, PoisonError};

/// Runs `side` on a thread called `name` while `main` runs on the caller's own, and returns once
/// both are done: what follows, such as starting the game, finds both in place.
///
/// When one fails, what the other made is dropped before this returns, so a lease `side` took is
/// given back although `main` never got to use it. With both failing, `main`'s error is returned.
/// Without a thread, `side` runs first and then `main`.
pub fn beside<M, S: Send>(
    name: &str,
    side: impl FnOnce() -> Result<S> + Send,
    main: impl FnOnce() -> Result<M>,
) -> Result<(M, S)> {
    let side = Mutex::new(Some(side));
    let take = || {
        side.lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
            .expect("each half runs once")
    };
    std::thread::scope(|scope| {
        let worker = std::thread::Builder::new()
            .name(name.into())
            .spawn_scoped(scope, || take()());
        let Ok(worker) = worker else {
            let side = take()()?;
            return Ok((main()?, side));
        };
        let main = main();
        let side = worker
            .join()
            .unwrap_or_else(|panic| std::panic::resume_unwind(panic));
        match (main, side) {
            (Ok(main), Ok(side)) => Ok((main, side)),
            (Err(error), side) => {
                drop(side);
                Err(error)
            }
            (Ok(main), Err(error)) => {
                drop(main);
                Err(error)
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::bail;
    use std::{
        sync::{
            atomic::{AtomicBool, Ordering},
            mpsc,
        },
        time::Duration,
    };

    /// Longer than any scheduling delay; only a half that waits for the other's end reaches it.
    const STUCK: Duration = Duration::from_secs(30);

    /// A lease that says when it was given back.
    #[derive(Debug)]
    struct Lease<'a>(&'a AtomicBool);
    impl Drop for Lease<'_> {
        fn drop(&mut self) {
            self.0.store(true, Ordering::Release);
        }
    }

    #[test]
    fn both_halves_run_at_the_same_time() {
        let (to_main, from_side) = mpsc::channel();
        let (to_side, from_main) = mpsc::channel();
        // Each half goes on only once the other has started: one after the other, neither would.
        let both = beside(
            "side",
            move || {
                to_main.send(())?;
                Ok(from_main.recv_timeout(STUCK)?)
            },
            move || {
                to_side.send(())?;
                Ok(from_side.recv_timeout(STUCK)?)
            },
        );
        assert!(both.is_ok(), "{both:?}");
    }

    #[test]
    fn the_limit_is_in_place_before_the_launch_goes_on() {
        let applied = AtomicBool::new(false);
        let (display_done, wait) = mpsc::channel();
        let limiter = &applied;
        // The display is ready first; the limiter only starts its work then.
        beside(
            "limiter",
            move || {
                wait.recv_timeout(STUCK)?;
                limiter.store(true, Ordering::Release);
                Ok(())
            },
            move || Ok(display_done.send(())?),
        )
        .unwrap();
        assert!(applied.load(Ordering::Acquire));
    }

    #[test]
    fn a_failed_display_gives_the_limiter_back() {
        let returned = AtomicBool::new(false);
        let (display_failed, wait) = mpsc::channel();
        let given_back = &returned;
        // The limiter is still being applied when the display fails, the case a launch meets.
        let result = beside(
            "limiter",
            move || {
                wait.recv_timeout(STUCK)?;
                Ok(Lease(given_back))
            },
            move || -> Result<()> {
                display_failed.send(())?;
                bail!("the display did not appear")
            },
        );
        assert_eq!(
            result.unwrap_err().to_string(),
            "the display did not appear"
        );
        assert!(returned.load(Ordering::Acquire));
    }

    #[test]
    fn a_failed_limiter_gives_the_display_back() {
        let returned = AtomicBool::new(false);
        let result = beside(
            "limiter",
            || -> Result<()> { bail!("the recovery journal is unreadable") },
            || Ok(Lease(&returned)),
        );
        assert_eq!(
            result.unwrap_err().to_string(),
            "the recovery journal is unreadable"
        );
        assert!(returned.load(Ordering::Acquire));
    }

    #[test]
    fn a_panicking_display_still_gives_the_limiter_back() {
        let returned = AtomicBool::new(false);
        let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            beside(
                "limiter",
                || Ok(Lease(&returned)),
                || -> Result<()> { panic!("display") },
            )
        }));
        assert!(panicked.is_err());
        assert!(returned.load(Ordering::Acquire));
    }
}
