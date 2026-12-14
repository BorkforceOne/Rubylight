//! The host's log filter. It follows the console's log level without a
//! restart; RUST_LOG, when set, stays in charge instead.

use std::sync::OnceLock;
use tracing_subscriber::{EnvFilter, Registry, reload};

static FILTER: OnceLock<reload::Handle<EnvFilter, Registry>> = OnceLock::new();

/// Debug applies to Rubylight's own crates, so the HTTP, TLS and discovery
/// libraries do not flood a debug log.
fn directives(level: &str) -> &str {
    match level {
        "debug" => {
            "info,butterpollo=debug,butterpollo_stream=debug,butterpollo_webrtc=debug,butterpollo_web=debug,butterpollo_crypto=debug,butterpollo_config=debug,butterpollo_media_policy=debug,butterpollo_input_policy=debug,butterpollo_session=debug,butterpollo_win_abi=debug,butterpollo_win_graphics=debug,butterpollo_win_display=debug,butterpollo_win_io=debug"
        }
        level => level,
    }
}

/// The filter layer for the subscriber, from RUST_LOG, an optional CLI override, or the saved level.
pub fn layer(level: &str) -> reload::Layer<EnvFilter, Registry> {
    layer_with_override(level, None)
}

/// The filter layer for the subscriber, preferring `RUST_LOG`, then `rust_log`, then `level`.
pub fn layer_with_override(
    level: &str,
    rust_log: Option<&str>,
) -> reload::Layer<EnvFilter, Registry> {
    let environment = EnvFilter::try_from_default_env().ok().or_else(|| {
        rust_log
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .and_then(|s| match EnvFilter::try_new(s) {
                Ok(filter) => Some(filter),
                Err(error) => {
                    eprintln!("ignoring invalid --rust-log filter {s:?}: {error}");
                    None
                }
            })
    });
    let fixed = environment.is_some();
    let (layer, handle) =
        reload::Layer::new(environment.unwrap_or_else(|| EnvFilter::new(directives(level))));
    if !fixed {
        let _ = FILTER.set(handle);
    }
    layer
}

/// Applies a newly saved log level to the running host.
pub fn apply(level: &str) {
    if let Some(handle) = FILTER.get() {
        let filter = EnvFilter::new(directives(level));
        let max = filter
            .max_level_hint()
            .unwrap_or(tracing::level_filters::LevelFilter::TRACE);
        if let Err(error) = handle.reload(filter) {
            tracing::warn!(%error, "the new log level could not be applied; it applies after a restart");
        } else {
            log::set_max_level(match max {
                tracing::level_filters::LevelFilter::OFF => log::LevelFilter::Off,
                tracing::level_filters::LevelFilter::ERROR => log::LevelFilter::Error,
                tracing::level_filters::LevelFilter::WARN => log::LevelFilter::Warn,
                tracing::level_filters::LevelFilter::INFO => log::LevelFilter::Info,
                tracing::level_filters::LevelFilter::DEBUG => log::LevelFilter::Debug,
                _ => log::LevelFilter::Trace,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn debug_stays_on_the_hosts_own_crates() {
        assert_eq!(super::directives("info"), "info");
        assert_eq!(super::directives("trace"), "trace");
        assert!(super::directives("debug").starts_with("info,butterpollo=debug,butterpollo_stream=debug,butterpollo_webrtc=debug,butterpollo_web=debug"));
    }

    #[test]
    fn layer_with_override_accepts_valid_filter_and_ignores_invalid() {
        let _valid = super::layer_with_override("info", Some("info,pacing=trace"));
        let _invalid = super::layer_with_override("info", Some("invalid[[filter"));
    }
}
