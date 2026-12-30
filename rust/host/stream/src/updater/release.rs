//! Release metadata parsing, repository allowlist, and HTTPS download client.

use anyhow::{Context, Result, bail};
use serde_json::Value;
use std::time::Duration;

/// The repository was RamazanKara/Butterpollo until the product became
/// Rubylight. Before the rename only the old name answers; after it, the old
/// name redirects to an API address `client` refuses, so the new one is first.
pub(crate) const REPOSITORIES: [&str; 2] = ["RamazanKara/Rubylight", "RamazanKara/Butterpollo"];
/// Installer names, current first. Releases also carry the old name so that
/// hosts from before the rename find them.
const INSTALLERS: &[&str] = &["rubylight-setup", "butterpollo-setup"];

/// What this copy installs from a release. A Linux copy without a release package never installs
/// anything, so there the names only matter to tests.
fn names(version: &str) -> Vec<String> {
    #[cfg(target_os = "linux")]
    if let Some(format) = super::package::Format::installed() {
        return vec![format.asset(version)];
    }
    if cfg!(target_os = "macos") {
        return vec![format!("rubylight-{version}-macos-arm64.dmg")];
    }
    INSTALLERS
        .iter()
        .map(|prefix| format!("{prefix}-{version}.exe"))
        .collect()
}
pub(super) const MAX_INSTALLER: u64 = 512 * 1024 * 1024;

#[derive(Clone, Debug)]
pub struct Installer {
    pub version: String,
    pub url: String,
    pub digest: String,
    pub size: u64,
}

/// The newest releases, as GitHub lists them.
pub async fn release_list(client: &reqwest::Client) -> Result<Vec<Value>> {
    let mut response = releases(client).await?;
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await? {
        if bytes.len() + chunk.len() > 4 * 1024 * 1024 {
            bail!("release response exceeds the limit");
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(serde_json::from_slice(&bytes)?)
}

/// The release list from the first repository name GitHub knows.
async fn releases(client: &reqwest::Client) -> Result<reqwest::Response> {
    let mut repositories = REPOSITORIES.iter().peekable();
    while let Some(repository) = repositories.next() {
        let response = client
            .get(format!(
                "https://api.github.com/repos/{repository}/releases?per_page=30"
            ))
            .send()
            .await?;
        if response.status() == reqwest::StatusCode::NOT_FOUND && repositories.peek().is_some() {
            continue;
        }
        return Ok(response.error_for_status()?);
    }
    unreachable!("REPOSITORIES is not empty")
}

pub fn installer(release: &Value) -> Result<Installer> {
    named_installer(release, names)
}

pub(super) fn named_installer(
    release: &Value,
    names: impl Fn(&str) -> Vec<String>,
) -> Result<Installer> {
    let tag = release["tag_name"]
        .as_str()
        .context("release has no version")?;
    let version = tag.trim_start_matches('v');
    if version.is_empty()
        || !version
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b".-+".contains(&b))
    {
        bail!("invalid release version");
    }
    let assets = release["assets"]
        .as_array()
        .context("release has no assets")?;
    let (name, asset) = names(version)
        .into_iter()
        .find_map(|name| {
            let asset = assets.iter().find(|asset| asset["name"] == name)?;
            Some((name, asset))
        })
        .context("release has no installer for this PC")?;
    let url = REPOSITORIES
        .iter()
        .map(|repository| format!("https://github.com/{repository}/releases/download/{tag}/{name}"))
        .find(|url| asset["browser_download_url"] == *url)
        .context("installer is not from the Rubylight release repository")?;
    let digest = asset["digest"]
        .as_str()
        .and_then(|s| s.strip_prefix("sha256:"))
        .filter(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
        .context("GitHub has not supplied a SHA-256 digest for this installer")?;
    let size = asset["size"]
        .as_u64()
        .filter(|s| *s > 0 && *s <= MAX_INSTALLER)
        .context("installer size is invalid")?;
    Ok(Installer {
        version: tag.into(),
        url,
        digest: digest.to_ascii_lowercase(),
        size,
    })
}

pub fn client(timeout: Duration) -> Result<reqwest::Client> {
    client_with(Some(timeout))
}
/// The release client, with a deadline for each whole request or none (`None`, for the
/// installer download, which [`idle`] limits instead).
pub(super) fn client_with(timeout: Option<Duration>) -> Result<reqwest::Client> {
    let mut builder = crate::outbound::builder()
        .https_only(true)
        .connect_timeout(Duration::from_secs(15));
    if let Some(timeout) = timeout {
        builder = builder.timeout(timeout);
    }
    Ok(builder
        .user_agent("Rubylight")
        .redirect(reqwest::redirect::Policy::custom(|attempt| {
            let url = attempt.url();
            if attempt.previous().len() < 5
                && url.scheme() == "https"
                && matches!(
                    url.host_str(),
                    Some(
                        "github.com"
                            | "release-assets.githubusercontent.com"
                            | "objects.githubusercontent.com"
                    )
                )
            {
                attempt.follow()
            } else {
                attempt.error("unexpected release download redirect")
            }
        }))
        .build()?)
}
