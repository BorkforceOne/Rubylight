//! Private Linux PyroWave worker. The host owns the other end of socket 3.
#[cfg(target_os = "linux")]
fn main() {
    rubylight_linux_encode::run_worker();
}

#[cfg(not(target_os = "linux"))]
fn main() {}
