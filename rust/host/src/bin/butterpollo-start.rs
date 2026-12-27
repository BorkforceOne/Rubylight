#![windows_subsystem = "windows"]
//! Windowed launcher entrypoint that starts the Rubylight host and reports startup errors.
fn main() {
    #[cfg(windows)]
    let result = butterpollo_win_io::launcher::run(
        butterpollo_stream::state::Host::reset_credentials_in_profile,
    );
    #[cfg(target_os = "linux")]
    let result = butterpollo_win_io::launcher::run();
    if let Err(error) = result {
        butterpollo_win_io::launcher::show_error(&format!("{error:#}"));
    }
}
