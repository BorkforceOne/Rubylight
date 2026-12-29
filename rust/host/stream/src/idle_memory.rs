//! Gives memory back once no stream needs it: after the last stream and after the encoder probes.

/// Frees the kept frame buffers while no stream runs, and returns what glibc still holds of them
/// to the system: each encoder thread leaves its freed memory in an arena of its own.
pub(crate) fn release() {
    use butterpollo_win_graphics::timing::StreamingScope;
    butterpollo_media_policy::frame_pool::clear_after_stream(StreamingScope::active());
    // Asked again: a stream that started meanwhile does not wait for the trim's arena locks.
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    if StreamingScope::active() == 0 {
        // SAFETY: malloc_trim takes no pointers, locks each arena itself and frees only unused pages.
        unsafe { libc::malloc_trim(0) };
    }
}
