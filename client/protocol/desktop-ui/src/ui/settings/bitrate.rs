//! One selector for the saved bitrate target and the PC's adjustment policy. Older combinations
//! stay visible as Custom and survive focusing, opening and dismissing the selector.

use super::*;

fn adjusts(tv: bool) -> bool {
    !(tv && tv::hides("lower_bitrate"))
}

fn mode(s: &Settings, tv: bool) -> BitrateMode {
    if adjusts(tv) {
        BitrateMode::from_saved(s.bitrate_kbps, s.lower_bitrate)
    } else if s.bitrate_kbps == 0 {
        BitrateMode::Auto
    } else {
        BitrateMode::Manual
    }
}

fn label(mode: BitrateMode) -> &'static str {
    match mode {
        BitrateMode::Auto => tr("Auto"),
        BitrateMode::Sooner => tr("Adjust sooner"),
        BitrateMode::Manual => tr("Manual"),
        BitrateMode::Custom => tr("Custom"),
    }
}

fn target(s: &Settings, display: Display) -> u32 {
    if s.bitrate_kbps == 0 {
        stream_mode_default_bitrate(s, display)
    } else {
        s.bitrate_kbps
    }
}

/// A layer's pin and reset action say which rate they will keep or restore.
pub(super) fn value(s: &Settings, display: Display, tv: bool) -> String {
    let current = mode(s, tv);
    match current {
        BitrateMode::Manual | BitrateMode::Custom => {
            format!(
                "{} · {}",
                label(current),
                rows::megabits(target(s, display))
            )
        }
        _ => label(current).to_owned(),
    }
}

fn select(s: &mut Settings, display: Display, tv: bool, selected: BitrateMode) {
    if selected == mode(s, tv) || (!adjusts(tv) && selected == BitrateMode::Sooner) {
        return;
    }
    if let Some((kbps, lower)) = selected.settings(target(s, display)) {
        s.bitrate_kbps = kbps;
        if adjusts(tv) {
            s.lower_bitrate = lower;
        }
    }
}

pub(super) fn row(ui: &mut Ui, s: &mut Settings, rows: &mut Rows<'_>, display: Display) {
    if !rows.accepts("bitrate_kbps") {
        return;
    }
    let tv = rows.tv;
    let (keys, help): (&[&str], _) = if adjusts(tv) {
        (
            &["bitrate_kbps", "lower_bitrate"],
            en(
                "Auto uses recent connection measurements. Adjust sooner reacts faster to stutter. Manual keeps your bitrate on compatible PCs.",
            ),
        )
    } else {
        (
            &["bitrate_kbps"],
            en(
                "Auto picks a bitrate for your display and stream. Choose Manual to set the bitrate yourself.",
            ),
        )
    };
    let (w, h, fps, _) = stream_mode(s, display);
    if let Some(warning) = pyrowave_bitrate_warning(s, w, h, fps) {
        rows.note(warning, *WARN);
    }
    setting_row(ui, s, rows, keys, "Bitrate", help, |ui, s| {
        let mut selected = mode(s, tv);
        let text = if selected == BitrateMode::Custom {
            value(s, display, tv)
        } else {
            label(selected).to_owned()
        };
        let options = [BitrateMode::Auto, BitrateMode::Sooner, BitrateMode::Manual]
            .into_iter()
            .filter(|v| adjusts(tv) || *v != BitrateMode::Sooner);
        let (mut response, picked) =
            widgets::choice_with_text(ui, "bitrate-mode", text, &mut selected, options, |v| {
                label(v).to_owned()
            });
        if picked && selected != mode(s, tv) {
            select(s, display, tv, selected);
            response.mark_changed();
        }
        if selected == BitrateMode::Manual {
            let slider = manual_rate(ui, s);
            name_for_readers(ui, &slider, en("Bitrate"), help);
            response = response.union(slider);
        }
        response
    });
}

fn manual_rate(ui: &mut Ui, s: &mut Settings) -> Response {
    // A saved rate need not be on a half-megabit step. Never round it just by visiting this row.
    let saved = s.bitrate_kbps;
    let codec_max = nightjar_policy::bitrate::max_bitrate_kbps(s.codec.is_pyrowave());
    let max = crate::stream_overlay_widgets::slider_ceiling(ui.ctx(), codec_max, saved);
    let mut mbps = f64::from(saved) / 1000.0;
    let response = log_slider(
        ui,
        &mut mbps,
        0.5..=f64::from(max) / 1000.0,
        0.5,
        mbps_text,
        |rail| {
            rail.logarithmic(true)
                .step_by(0.5)
                .clamping(egui::SliderClamping::Edits)
        },
        |field| {
            field
                .suffix(" Mbps")
                .min_decimals(1)
                .max_decimals(3)
                .speed(0.5)
                .clamp_existing_to_range(false)
        },
    );
    if response.changed() {
        s.bitrate_kbps = (mbps * 1000.0).round() as u32;
    }
    response
}

#[cfg(test)]
mod tests {
    use super::*;
    use BitrateMode::{Auto, Custom, Manual, Sooner};
    use LowerBitrate::{Keep, Off, WhenFramesLost};

    fn display() -> Display {
        Display {
            width: 1920,
            height: 1080,
            refresh_hz: 60.0,
            refresh_reported: true,
        }
    }

    #[test]
    fn a_choice_keeps_exact_rates_until_a_different_mode_is_selected() {
        for (rate, lower, choice) in [
            (0, Off, Auto),
            (0, WhenFramesLost, Sooner),
            (0, Keep, Custom),
            (23_456, Off, Custom),
            (23_456, WhenFramesLost, Custom),
            (23_456, Keep, Manual),
        ] {
            let mut s = Settings {
                bitrate_kbps: rate,
                lower_bitrate: lower,
                ..Settings::default()
            };
            let saved = s.clone();
            assert_eq!(mode(&s, false), choice);
            if rate > 0 {
                assert!(value(&s, display(), false).contains("23.456 Mbps"));
            }
            select(&mut s, display(), false, choice);
            assert_eq!(s, saved);
            let manual = target(&s, display());
            select(&mut s, display(), false, Manual);
            assert_eq!((s.bitrate_kbps, s.lower_bitrate), (manual, Keep));
            select(&mut s, display(), false, Sooner);
            assert_eq!((s.bitrate_kbps, s.lower_bitrate), (0, WhenFramesLost));
            select(&mut s, display(), false, Auto);
            assert_eq!((s.bitrate_kbps, s.lower_bitrate), (0, Off));
        }
    }

    #[test]
    #[cfg(not(target_os = "tvos"))]
    fn webos_never_changes_the_unsupported_adjustment_policy() {
        let mut s = Settings {
            lower_bitrate: WhenFramesLost,
            ..Settings::default()
        };
        assert_eq!(mode(&s, true), Auto);
        select(&mut s, display(), true, Manual);
        assert!(s.bitrate_kbps > 0);
        let manual = s.clone();
        select(&mut s, display(), true, Sooner);
        assert_eq!(s, manual);
        select(&mut s, display(), true, Auto);
        assert_eq!((s.bitrate_kbps, s.lower_bitrate), (0, WhenFramesLost));
    }
}
