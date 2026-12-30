//! Test only the selected virtual microphone. Never open a physical input,
//! install drivers or change recording levels.
use super::{Policy, check_matched, describe_format, endpoints_for, enumerator};
use crate::{
    mic::Render,
    os_helpers::{ComGuard, qpc_ms},
};
use anyhow::{Context, Result, ensure};
use butterpollo_session::mic::{
    Playout, RATE,
    check::{detect, stimulus},
};
use std::{
    sync::{Mutex, MutexGuard},
    time::{Duration, Instant},
};
use windows::{
    Win32::{Media::Audio::*, System::Com::CLSCTX_ALL},
    core::PCWSTR,
};

static USE: Mutex<()> = Mutex::new(());
const BUSY: &str = "Microphone in use. Close voice apps and stop forwarding before testing.";

pub fn forwarding() -> MutexGuard<'static, ()> {
    USE.lock().unwrap_or_else(|e| e.into_inner())
}

#[derive(Default, Debug, serde::Serialize)]
pub struct Report {
    pub endpoint: Option<String>,
    pub format: Option<String>,
    pub peak_db: Option<f32>,
    pub clipped: bool,
    pub delay_ms: Option<f64>,
    pub error: Option<String>,
}

pub fn steam_available() -> Result<bool> {
    for flow in [eCapture, eRender] {
        if !endpoints_for(flow)?
            .iter()
            .any(|e| e.adapter.eq_ignore_ascii_case("Steam Streaming Microphone"))
        {
            return Ok(false);
        }
    }
    Ok(true)
}

pub fn run(choice: &str) -> Report {
    let mut report = Report::default();
    if let Err(e) = measure(&mut report, choice) {
        tracing::debug!(error = %format!("{e:#}"), "microphone check failed");
        report.error = Some(e.to_string());
    }
    report
}

fn idle(id: &str) -> Result<IMMDevice> {
    let wide: Vec<_> = id.encode_utf16().chain([0]).collect();
    // SAFETY: COM is initialized and the terminated ID lives through GetDevice.
    unsafe {
        let device = enumerator()?.GetDevice(PCWSTR(wide.as_ptr()))?;
        let manager: IAudioSessionManager2 = device.Activate(CLSCTX_ALL, None)?;
        let sessions = manager.GetSessionEnumerator()?;
        for i in 0..sessions.GetCount()? {
            ensure!(
                sessions.GetSession(i)?.GetState()? != AudioSessionStateActive,
                BUSY
            );
        }
        Ok(device)
    }
}

fn measure(report: &mut Report, choice: &str) -> Result<()> {
    let _guard = USE.try_lock().map_err(|_| anyhow::anyhow!(BUSY))?;
    let _com = ComGuard::new()?;
    // A user can rename any endpoint. Never accept a friendly name alone.
    let steam = |flow| -> Result<_> {
        endpoints_for(flow)?.into_iter().find(|e| e.adapter.eq_ignore_ascii_case("Steam Streaming Microphone"))
            .context("Steam Streaming Microphone unavailable. Install or enable both sides in Windows Sound settings.")
    };
    let usb = match choice {
        "rubylight" => true,
        "steam" => false,
        _ => !steam_available()?,
    };
    let queue = std::sync::Arc::new(Mutex::new(Playout::default()));
    let source = queue.clone();
    let attached = usb
        .then(|| {
            super::usb::Usb::attach(move |out| {
                source.lock().unwrap().take(out);
            })
        })
        .transpose()?;
    let input = if let Some(mic) = &attached {
        endpoints_for(eCapture)?
            .into_iter()
            .find(|e| e.id == mic.id)
            .context("Rubylight Microphone disconnected.")?
    } else {
        steam(eCapture)?
    };
    report.endpoint = Some(input.name);
    let policy = Policy::new()?;
    let recording = policy.format(&input.id)?;
    report.format = Some(describe_format(&recording));
    let device = idle(&input.id)?;
    let client = capture(&device)
        .context("Allow desktop apps to use the microphone in Windows Privacy settings.")?;
    let mut render = if usb {
        None
    } else {
        let output = steam(eRender)?;
        check_matched(&policy.format(&output.id)?, &recording)
            .context("Choose the same playback and recording format in Windows Sound settings.")?;
        idle(&output.id)?;
        Some(Render::open(&output.id).context("Enable playback on Steam Streaming Microphone.")?)
    };
    let tone = stimulus();
    let mut samples = Vec::new();
    let mut times = Vec::new();
    // SAFETY: The capture service belongs to the initialized mono float client.
    // Copy only the reported frames while each buffer is held.
    unsafe {
        let reader: IAudioCaptureClient = client.GetService()?;
        #[cfg(not(test))]
        let _priority = crate::os_helpers::InputPriority::enter();
        client
            .Start()
            .context("Allow desktop apps to use the microphone in Windows Privacy settings.")?;
        let start = Instant::now();
        let mut sent = None;
        while start.elapsed() < Duration::from_millis(450) {
            if let Some(r) = &render {
                r.wait(Duration::from_millis(10));
            } else {
                std::thread::sleep(Duration::from_millis(5));
            }
            if sent.is_none() && start.elapsed() >= Duration::from_millis(80) {
                sent = Some(qpc_ms());
                queue.lock().unwrap().push(&tone);
            }
            if let Some(r) = &mut render {
                r.fill(&mut queue.lock().unwrap())?;
            }
            while reader.GetNextPacketSize()? > 0 && samples.len() < RATE {
                let (mut data, mut n, mut flags, mut stamp) = (std::ptr::null_mut(), 0, 0, 0);
                reader.GetBuffer(&mut data, &mut n, &mut flags, None, Some(&mut stamp))?;
                let valid = flags & AUDCLNT_BUFFERFLAGS_TIMESTAMP_ERROR.0 as u32 == 0;
                times.push((samples.len(), valid.then_some(stamp as f64 / 10_000.)));
                if data.is_null() || flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0 {
                    samples.resize(samples.len() + n as usize, 0.);
                } else {
                    samples.extend_from_slice(std::slice::from_raw_parts(
                        data.cast::<f32>(),
                        n as usize,
                    ));
                }
                reader.ReleaseBuffer(n)?;
            }
        }
        client.Stop()?;
        drop(render);
        let signal = detect(&samples).context(
            "No test signal. Unmute the virtual microphone and check both volume sliders.",
        )?;
        report.peak_db = Some(signal.peak_db);
        report.clipped = signal.clipped;
        if let Some((at, Some(time))) = times.iter().rev().find(|(at, _)| *at <= signal.offset)
            && let Some(sent) = sent
        {
            let delay = time + (signal.offset - at) as f64 * 1000. / RATE as f64 - sent;
            report.delay_ms = (0.0..450.).contains(&delay).then_some(delay.round());
        }
    }
    Ok(())
}

fn capture(device: &IMMDevice) -> Result<IAudioClient> {
    let format = WAVEFORMATEX {
        wFormatTag: 3,
        nChannels: 1,
        nSamplesPerSec: RATE as u32,
        nAvgBytesPerSec: RATE as u32 * 4,
        nBlockAlign: 4,
        wBitsPerSample: 32,
        cbSize: 0,
    };
    // SAFETY: The endpoint and format are live throughout initialization.
    unsafe {
        let client: IAudioClient = device.Activate(CLSCTX_ALL, None)?;
        client.Initialize(
            AUDCLNT_SHAREMODE_SHARED,
            AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY,
            1_000_000,
            0,
            &format,
            None,
        )?;
        Ok(client)
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn microphone_check_never_opens_audio_while_forwarding() {
        let _forwarding = super::forwarding();
        let report = super::run("auto");
        assert_eq!(report.error.as_deref(), Some(super::BUSY));
        assert!(report.endpoint.is_none());
        assert!(report.peak_db.is_none());
    }
}
