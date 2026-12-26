//! Media thread priority guards.

/// Guard for a media thread; no-op until macOS streaming threads are wired.
pub struct Priority(());
// Its owner ends it by dropping it, as on the other systems.
impl Drop for Priority {
    fn drop(&mut self) {}
}

impl Default for Priority {
    fn default() -> Self {
        Self::new()
    }
}

impl Priority {
    pub fn new() -> Self {
        Self(())
    }

    pub fn scoped() -> Self {
        Self(())
    }

    pub fn input() -> Self {
        Self(())
    }
}
