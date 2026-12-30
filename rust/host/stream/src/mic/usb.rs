//! USB input is clocked by the Windows recorder. No second render clock or
//! resampling queue between the existing adaptive playout and the USB frames.
use super::*;
use butterpollo_session::session::Warnings;
use std::path::Path;

/// Keep Steam's existing install path unless the user explicitly chose USB.
/// A disabled recording side also makes the Steam cable unusable.
pub(super) fn steam_endpoint(
    choice: &str,
    open: impl FnOnce() -> Result<String>,
    available: impl FnOnce() -> Result<bool>,
) -> Result<Option<String>> {
    match choice {
        "rubylight" => Ok(None),
        "steam" => open().map(Some),
        _ => match open() {
            Ok(id) if available()? => Ok(Some(id)),
            Ok(_) => Ok(None),
            Err(error) => {
                tracing::info!(%error, "Steam microphone unavailable");
                Ok(None)
            }
        },
    }
}

pub(super) struct Selection<'a>(&'a Warnings);
impl<'a> Selection<'a> {
    pub(super) fn new(warnings: &'a Warnings, name: &str) -> Self {
        tracing::info!(device = name, "microphone forwarding");
        warnings.note("microphone_device", Some(name.into()));
        Self(warnings)
    }
}
impl Drop for Selection<'_> {
    fn drop(&mut self) {
        self.0.note("microphone_device", None);
    }
}

pub(super) fn play(
    directory: &Path,
    decoder: &Arc<Mutex<Option<OpusDecoder>>>,
    playout: &Arc<Mutex<Playout>>,
    stop: &Arc<AtomicBool>,
    opened: &AtomicBool,
    warnings: &Warnings,
) -> Result<()> {
    let source = playout.clone();
    let decoder = decoder.clone();
    let muted = stop.clone();
    let mut samples = Vec::with_capacity(48);
    let mut warned = None;
    let device = audio_route::UsbMicrophone::attach(move |out| {
        if muted.load(Ordering::Acquire) || out.is_empty() {
            return;
        }
        source
            .lock()
            .unwrap()
            .pull_concealing(out.len(), 0, out.len(), &mut samples, &mut |buf| {
                conceal_frame(&decoder, buf, &mut warned, Instant::now())
            });
        out[..samples.len()].copy_from_slice(&samples);
    })?;
    if stop.load(Ordering::Acquire) {
        return Ok(());
    }
    let _route = match audio_route::MicrophoneRoute::acquire_endpoint(directory, Some(&device.id)) {
        Ok(route) => {
            warnings.clear(ROUTING_WARNING);
            Some(route)
        }
        Err(error) => {
            tracing::warn!(%error, "Windows could not select Rubylight Microphone");
            warnings.set(ROUTING_WARNING, "Select Rubylight Microphone in your app.");
            None
        }
    };
    let _note = Selection::new(warnings, "Rubylight Microphone");
    opened.store(true, Ordering::Release);
    let mut level = audio_route::SteamMicrophoneGain::for_endpoint(&device.id);
    let mut next = Instant::now();
    while !stop.load(Ordering::Acquire) {
        anyhow::ensure!(
            device.linked(),
            "Rubylight Microphone disconnected. Check USB audio support in Rubylight Setup."
        );
        if Instant::now() >= next {
            if let Ok(gain) = &level
                && let Err(error) = gain.limit()
            {
                level = Err(error);
            }
            if let Err(error) = &level {
                tracing::warn!(%error,"Rubylight Microphone level check failed");
                warnings.set(
                    GAIN_WARNING,
                    "Check the Rubylight Microphone recording level in Windows Sound settings.",
                );
                next = Instant::now() + GAIN_CHECK;
                level = audio_route::SteamMicrophoneGain::for_endpoint(&device.id);
                continue;
            }
            warnings.clear(GAIN_WARNING);
            next = Instant::now() + GAIN_CHECK;
        }
        thread::sleep(Duration::from_millis(25));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn automatic_prefers_a_complete_cable_and_honours_explicit_choices() {
        let open = || Ok(String::from("steam"));
        let missing = || anyhow::bail!("no cable");
        assert_eq!(
            steam_endpoint("auto", open, || Ok(true))
                .unwrap()
                .as_deref(),
            Some("steam")
        );
        assert!(
            steam_endpoint("auto", open, || Ok(false))
                .unwrap()
                .is_none()
        );
        assert!(
            steam_endpoint("auto", missing, || unreachable!())
                .unwrap()
                .is_none()
        );
        assert!(steam_endpoint("steam", missing, || unreachable!()).is_err());
        assert!(
            steam_endpoint(
                "rubylight",
                || panic!("must not install Steam"),
                || unreachable!()
            )
            .unwrap()
            .is_none()
        );
    }

    #[test]
    fn selected_device_shows_only_while_forwarding() {
        let warnings = Warnings::default();
        let selection = Selection::new(&warnings, "Rubylight Microphone");
        assert_eq!(warnings.notes()[0].message, "Rubylight Microphone");
        drop(selection);
        assert!(warnings.notes().is_empty());
    }
}
