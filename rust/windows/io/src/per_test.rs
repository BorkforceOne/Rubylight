//! What tests that run at the same time in one process must not share.

/// A static that the host has once and every test has for itself. A test's thread sees its own;
/// a thread the test starts sees another one.
pub(crate) struct PerTest<T: 'static>(pub(crate) fn() -> &'static T);
impl<T> std::ops::Deref for PerTest<T> {
    type Target = T;
    fn deref(&self) -> &T {
        (self.0)()
    }
}
macro_rules! per_test {
    ($vis:vis $name:ident: $type:ty) => {
        $vis static $name: crate::per_test::PerTest<$type> = crate::per_test::PerTest(|| {
            thread_local!(static OWN: &'static $type = Box::leak(Box::default()));
            OWN.with(|own| *own)
        });
    };
}
pub(crate) use per_test;

/// Runs `test` with `subscriber` for its log lines. Another one stays for good: while there is
/// only one, `tracing` asks just the thread that reaches a line first whether anybody listens,
/// and another test's thread would say no for this one too.
pub(crate) fn heard_by<T>(subscriber: impl Into<tracing::Dispatch>, test: impl FnOnce() -> T) -> T {
    static ANOTHER: std::sync::LazyLock<tracing::Dispatch> =
        std::sync::LazyLock::new(|| tracing_subscriber::registry().into());
    std::sync::LazyLock::force(&ANOTHER);
    tracing::dispatcher::with_default(&subscriber.into(), test)
}
