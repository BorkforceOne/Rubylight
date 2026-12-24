//! Run capture cleanup at reduced priority while another stream starts.

pub use butterpollo_media_policy::capture_ahead::{
    Early, Waited, any, early, wait_gone, wait_side_gone,
};

/// Runs `work`, which owns a device of the running stream, on a thread of its own below normal
/// priority: it runs beside the game. The device counts as an older one until `work` is over. An
/// error means that there is no thread, and `work` is dropped.
pub fn on_the_side(name: &str, work: impl FnOnce() + Send + 'static) -> std::io::Result<()> {
    butterpollo_media_policy::capture_ahead::on_the_side(name, move || {
        lower_current_thread();
        work();
    })
}

fn lower_current_thread() {
    // SAFETY: nice adjusts the calling thread only, and takes no pointers.
    unsafe {
        libc::nice(5);
    }
}
