//! Trust policy for outbound web requests. Pairing and pinned connections have their own TLS.
use reqwest::{Certificate, Client, ClientBuilder};

pub fn builder() -> ClientBuilder {
    // Add platform roots only here. Enabling reqwest's native roots feature would
    // change the default for every other client linked into the executable.
    let mut builder = Client::builder();
    for der in rustls_native_certs::load_native_certs().certs {
        if rustls::server::ParsedCertificate::try_from(&der).is_ok()
            && let Ok(cert) = Certificate::from_der(&der)
        {
            builder = builder.add_root_certificate(cert);
        }
    }
    // reqwest already handles HTTP(S)_PROXY, ALL_PROXY and NO_PROXY. An explicit
    // environment proxy takes precedence over the desktop user's settings.
    #[cfg(windows)]
    if !["HTTPS_PROXY", "https_proxy", "ALL_PROXY", "all_proxy"]
        .iter()
        .any(|key| std::env::var_os(key).is_some_and(|v| !v.is_empty()))
    {
        let exceptions = std::env::var("NO_PROXY")
            .or_else(|_| std::env::var("no_proxy"))
            .unwrap_or_default();
        builder = builder.proxy(reqwest::Proxy::custom(move |url| {
            user_proxy(url, &exceptions)
        }));
    }
    builder
}

#[cfg(windows)]
fn user_proxy(url: &url::Url, exceptions: &str) -> Option<String> {
    // The host may have started before sign-in. Resolve the active user on
    // each connection, including for the long-lived cover clients.
    let sid = butterpollo_win_io::process::user_sid()?;
    let key = windows_registry::USERS
        .open(format!(
            r"{sid}\Software\Microsoft\Windows\CurrentVersion\Internet Settings"
        ))
        .ok()?;
    if key.get_u32("ProxyEnable").ok()? == 0 {
        return None;
    }
    proxy_for(
        url,
        &key.get_string("ProxyServer").ok()?,
        &key.get_string("ProxyOverride").unwrap_or_default(),
        exceptions,
    )
}

#[cfg(any(windows, test))]
fn proxy_for(url: &url::Url, servers: &str, bypass: &str, exceptions: &str) -> Option<String> {
    let host = url.host_str()?;
    if bypass.split(';').any(|entry| {
        let pattern = entry.trim().to_ascii_lowercase();
        match pattern.as_str() {
            "<local>" => !host.contains(['.', ':']),
            "*" => true,
            _ => {
                pattern
                    .strip_prefix("*.")
                    .is_some_and(|tail| host.ends_with(&format!(".{tail}")))
                    || pattern
                        .strip_suffix(".*")
                        .is_some_and(|prefix| host.starts_with(&format!("{prefix}.")))
                    || host == pattern
            }
        }
    }) {
        return None;
    }
    let proxy = servers.split(';').find_map(|server| {
        let value = match server.trim().split_once('=') {
            Some((scheme, value)) if scheme.trim().eq_ignore_ascii_case(url.scheme()) => value,
            Some(_) => return None,
            None => server,
        }
        .trim();
        (!value.is_empty()).then(|| value.to_owned())
    })?;
    // reqwest 0.12's custom callback does not apply NoProxy. Use its own
    // underlying matcher for the environment's domains, IPs and subnets.
    let matcher = hyper_util::client::proxy::matcher::Matcher::builder()
        .all(proxy)
        .no(exceptions)
        .build();
    Some(
        matcher
            .intercept(&url.as_str().parse().ok()?)?
            .uri()
            .to_string(),
    )
}

#[cfg(test)]
mod tests;
