//! Folding earlier multi-key settings into their current single-setting representations.
use super::super::retired_gen::{FOLDED_KEYS, LIBRARY_SYNC_OPTIONS, MIN_QP, RENAMED_KEYS};
use super::super::{parse_boolean, parse_integer, unquote};
use std::collections::BTreeMap;

/// Display HDR, which holds all four HDR choices: Match the stream (`auto`),
/// Always on (`force_on`), Always off (`force_off`) and Don't change HDR
/// (`disabled`).
pub const HDR_OPTION: &str = "dd_hdr_option";
/// The HDR request (follow the device, always on, always off) folded into Display HDR.
pub const HDR_REQUEST: &str = "dd_hdr_request_override";
/// Adaptive bitrate (`off`, `on`, `delay`).
pub const BITRATE_ADAPTATION: &str = "bitrate_adaptation";
/// The two switches folded into [`BITRATE_ADAPTATION`].
pub const LINK_RATE: &str = "link_rate_adaptation";
pub const CONGESTION: &str = "congestion_control";
/// Packet pacing (`auto`, `always`, `off`, or a fixed rate in kbps).
pub const PACKET_PACING: &str = "packet_pacing";
/// The pacing rate and adaptive pacing switches folded into [`PACKET_PACING`].
pub const PACING_RATE: &str = "pacing_max_bitrate_kbps";
pub const HOST_PACING: &str = "host_adaptive_pacing";
pub const WIRELESS_PACING: &str = "wireless_adaptive_pacing";
/// When a remote monitor is removed from Windows (`never`, `stream_end`, `disconnect`).
pub const REMOVE_REMOTE_MONITOR: &str = "remove_remote_monitor";
/// The two switches folded into [`REMOVE_REMOTE_MONITOR`].
pub const REMOTE_STREAM_END: &str = "remote_monitor_disconnect_on_stream_end";
pub const REMOTE_CLIENT_DISCONNECT: &str = "remote_monitor_disconnect_on_client_disconnect";
/// Confirmation before another device quits or replaces the running app (`always`, `quit_only`, `replace_only`, `never`).
pub const REMOTE_TAKEOVER_CONFIRM: &str = "remote_takeover_confirm";
/// The two switches folded into [`REMOTE_TAKEOVER_CONFIRM`].
pub const REMOTE_TERMINATE_FIRST: &str = "remote_monitor_terminate_on_first_request";
pub const REMOTE_CONFIRM_REPLACE: &str = "remote_monitor_confirm_app_replacement";
/// Virtual display mode (`""`, `disabled`, `per_client`, `shared`).
pub const VIRTUAL_DISPLAY_MODE: &str = "virtual_display_mode";
/// The retired force switch folded into [`VIRTUAL_DISPLAY_MODE`].
pub const DD_ACTIVATE_VIRTUAL_DISPLAY: &str = "dd_activate_virtual_display";
/// Emergency display restore hotkey chord.
pub const DD_RESTORE_HOTKEY: &str = "dd_snapshot_restore_hotkey";
/// The retired modifier key list folded into [`DD_RESTORE_HOTKEY`].
pub const DD_RESTORE_HOTKEY_MODIFIERS: &str = "dd_snapshot_restore_hotkey_modifiers";
/// Automatic DualSense emulation for motion sensors and touchpads.
pub const AUTO_DUALSENSE_FEATURES: &str = "auto_dualsense_features";
/// The two switches folded into [`AUTO_DUALSENSE_FEATURES`].
pub const MOTION_AS_DS4: &str = "motion_as_ds4";
pub const TOUCHPAD_AS_DS4: &str = "touchpad_as_ds4";
/// NVENC multi-pass mode (`disabled`, `below_120`, `quarter_res`, `full_res`).
pub const NVENC_TWOPASS: &str = "nvenc_twopass";
/// The retired high-refresh switch folded into [`NVENC_TWOPASS`].
pub const NVENC_HIGH_REFRESH: &str = "nvenc_high_refresh";
/// What happens to a device's display when it disconnects (`restore`, `keep_while_paused`).
pub const DD_DISCONNECT_BEHAVIOR: &str = "dd_disconnect_behavior";
/// The setting folded into [`DD_DISCONNECT_BEHAVIOR`].
pub const DD_REVERT_ON_DISCONNECT: &str = "dd_config_revert_on_disconnect";
const MIN_QP_SWITCH: &str = "nvenc_enable_min_qp";
/// Updates (`off`, `tell_me`, `install`).
pub const UPDATES: &str = "updates";
pub const AUTO_UPDATE: &str = "auto_update";
/// How often to check, in seconds.
pub const UPDATE_CHECK_INTERVAL: &str = "update_check_interval";

fn with_joined_key<R>(a: &str, b: &str, f: impl FnOnce(&str) -> R) -> R {
    let total = a.len() + 1 + b.len();
    if total <= 64 {
        let mut buf = [0u8; 64];
        buf[..a.len()].copy_from_slice(a.as_bytes());
        buf[a.len()] = b'_';
        buf[a.len() + 1..total].copy_from_slice(b.as_bytes());
        let key = std::str::from_utf8(&buf[..total]).expect("valid UTF-8");
        f(key)
    } else {
        let key = format!("{a}_{b}");
        f(&key)
    }
}

/// Fold the launchers' `<launcher>_<option>` settings into the shared
/// `library_<option>` one (`LIBRARY_SYNC_OPTIONS`).
pub fn fold_library_sync(values: &mut BTreeMap<String, String>, old_file: bool) -> bool {
    if values.is_empty() {
        return false;
    }
    let mut changed = false;
    if old_file {
        for &(option, default, _) in LIBRARY_SYNC_OPTIONS {
            if !matches!(option, "auto_sync" | "autosync_remove_uninstalled") {
                continue;
            }
            let off = with_joined_key("library", option, |shared| {
                values.get(shared).and_then(|value| parse_boolean(value)) == Some(false)
            });
            if off {
                for prefix in ["steam", "playnite"] {
                    let exists = with_joined_key(prefix, option, |k| values.contains_key(k));
                    if !exists {
                        values.insert(format!("{prefix}_{option}"), default.to_owned());
                    }
                    changed = true;
                }
            }
        }
    }
    for &(option, default, prefixes) in LIBRARY_SYNC_OPTIONS {
        let any_present = prefixes
            .iter()
            .any(|prefix| with_joined_key(prefix, option, |k| values.contains_key(k)));
        if !any_present {
            continue;
        }
        let shared = format!("library_{option}");
        let keys: Vec<(String, String)> = prefixes
            .iter()
            .filter_map(|prefix| {
                with_joined_key(prefix, option, |key| {
                    values.get(key).map(|value| (key.to_owned(), value.clone()))
                })
            })
            .collect();
        let effective: Vec<String> = prefixes
            .iter()
            .map(|prefix| {
                with_joined_key(prefix, option, |key| {
                    values
                        .get(key)
                        .cloned()
                        .unwrap_or_else(|| default.to_owned())
                })
            })
            .collect();
        let agreed = effective
            .iter()
            .all(|value| value == &effective[0])
            .then(|| effective[0].clone());
        let shared_value = values
            .get(&shared)
            .cloned()
            .unwrap_or_else(|| agreed.unwrap_or_else(|| default.to_owned()));
        if shared_value != default && !values.contains_key(&shared) {
            values.insert(shared, shared_value.clone());
            changed = true;
        }
        for (key, value) in &keys {
            if value == &shared_value {
                values.remove(key);
                changed = true;
            }
        }
    }
    changed
}

/// A switch's value in a JSON layer as text: a non-empty string as it is,
/// anything but null as its JSON, and null/blank (or nothing) as not saved.
fn layer_text(layer: &serde_json::Map<String, serde_json::Value>, key: &str) -> Option<String> {
    match layer.get(key) {
        Some(serde_json::Value::String(text)) => {
            (!unquote(text.trim()).trim().is_empty()).then(|| text.clone())
        }
        Some(serde_json::Value::Null) | None => None,
        Some(other) => Some(other.to_string()),
    }
}

fn layer_has_value(layer: &serde_json::Map<String, serde_json::Value>, key: &str) -> bool {
    layer_text(layer, key).is_some()
}

/// Removing a remote monitor for the two switches saved in one layer.
pub fn folded_remove_remote_monitor_below(
    stream_end: Option<&str>,
    client_disconnect: Option<&str>,
    below: Option<&str>,
) -> Option<&'static str> {
    if stream_end.is_none() && client_disconnect.is_none() {
        return None;
    }
    let below = below.map(|below| unquote(below.trim()));
    let read =
        |value: Option<&str>, default: bool| value.and_then(parse_boolean).unwrap_or(default);
    Some(if read(client_disconnect, below == Some("disconnect")) {
        "disconnect"
    } else if read(
        stream_end,
        matches!(below, Some("stream_end" | "disconnect")),
    ) {
        "stream_end"
    } else {
        "never"
    })
}

/// [`folded_remove_remote_monitor_below`] without layers below.
pub fn folded_remove_remote_monitor(
    stream_end: Option<&str>,
    client_disconnect: Option<&str>,
) -> Option<&'static str> {
    folded_remove_remote_monitor_below(stream_end, client_disconnect, None)
}

fn fold_remote_monitor_layer(
    layer: &mut serde_json::Map<String, serde_json::Value>,
    below: Option<&str>,
) -> bool {
    if !layer.contains_key(REMOTE_STREAM_END) && !layer.contains_key(REMOTE_CLIENT_DISCONNECT) {
        return false;
    }
    let stream_end = layer_text(layer, REMOTE_STREAM_END);
    let client_disconnect = layer_text(layer, REMOTE_CLIENT_DISCONNECT);
    let decided = layer_has_value(layer, REMOVE_REMOTE_MONITOR)
        || client_disconnect.as_deref().and_then(parse_boolean) == Some(true)
        || (stream_end.is_some() && client_disconnect.is_some());
    if below.is_none() && !decided {
        return false;
    }
    layer.remove(REMOTE_STREAM_END);
    layer.remove(REMOTE_CLIENT_DISCONNECT);
    if !layer_has_value(layer, REMOVE_REMOTE_MONITOR)
        && let Some(folded) = folded_remove_remote_monitor_below(
            stream_end.as_deref(),
            client_disconnect.as_deref(),
            below,
        )
    {
        layer.insert(REMOVE_REMOTE_MONITOR.to_owned(), folded.into());
    }
    true
}

/// [`folded_remove_remote_monitor_below`] over a JSON layer with `below`.
pub fn fold_remove_remote_monitor(
    layer: &mut serde_json::Map<String, serde_json::Value>,
    below: &str,
) -> bool {
    fold_remote_monitor_layer(layer, Some(below))
}

/// [`fold_remove_remote_monitor`] at migration when layers below are not known.
pub fn fold_remove_remote_monitor_decided(
    layer: &mut serde_json::Map<String, serde_json::Value>,
) -> bool {
    fold_remote_monitor_layer(layer, None)
}

/// Adaptive bitrate for the two switches saved in one layer.
pub fn folded_bitrate_adaptation_below(
    link: Option<&str>,
    congestion: Option<&str>,
    below: Option<&str>,
) -> Option<&'static str> {
    if link.is_none() && congestion.is_none() {
        return None;
    }
    let below = below.map(|below| unquote(below.trim()));
    let read =
        |value: Option<&str>, default: bool| value.and_then(parse_boolean).unwrap_or(default);
    Some(if read(congestion, below == Some("delay")) {
        "delay"
    } else if !read(link, below != Some("off")) {
        "off"
    } else {
        "on"
    })
}

/// [`folded_bitrate_adaptation_below`] without layers below.
pub fn folded_bitrate_adaptation(
    link: Option<&str>,
    congestion: Option<&str>,
) -> Option<&'static str> {
    folded_bitrate_adaptation_below(link, congestion, None)
}

fn fold_bitrate_layer(
    layer: &mut serde_json::Map<String, serde_json::Value>,
    below: Option<&str>,
) -> bool {
    if !layer.contains_key(LINK_RATE) && !layer.contains_key(CONGESTION) {
        return false;
    }
    let link = layer_text(layer, LINK_RATE);
    let congestion = layer_text(layer, CONGESTION);
    let decided = layer_has_value(layer, BITRATE_ADAPTATION)
        || congestion.as_deref().and_then(parse_boolean) == Some(true)
        || (link.is_some() && congestion.is_some());
    if below.is_none() && !decided {
        return false;
    }
    layer.remove(LINK_RATE);
    layer.remove(CONGESTION);
    if !layer_has_value(layer, BITRATE_ADAPTATION)
        && let Some(folded) =
            folded_bitrate_adaptation_below(link.as_deref(), congestion.as_deref(), below)
    {
        layer.insert(BITRATE_ADAPTATION.to_owned(), folded.into());
    }
    true
}

/// [`folded_bitrate_adaptation_below`] over a JSON layer with `below`.
pub fn fold_bitrate_adaptation(
    layer: &mut serde_json::Map<String, serde_json::Value>,
    below: &str,
) -> bool {
    fold_bitrate_layer(layer, Some(below))
}

/// [`fold_bitrate_adaptation`] at migration when layers below are not known.
pub fn fold_bitrate_adaptation_decided(
    layer: &mut serde_json::Map<String, serde_json::Value>,
) -> bool {
    fold_bitrate_layer(layer, None)
}

/// Packet pacing for the retired pacing settings saved in one layer.
pub fn folded_packet_pacing_below(
    rate: Option<&str>,
    host: Option<&str>,
    wireless: Option<&str>,
    below: Option<&str>,
) -> Option<String> {
    if rate.is_none() && host.is_none() && wireless.is_none() {
        return None;
    }
    let below = below.map(|below| unquote(below.trim()));
    let read =
        |value: Option<&str>, default: bool| value.and_then(parse_boolean).unwrap_or(default);
    let positive = |value: &str| parse_integer(value).is_some_and(|rate| rate > 0);
    let rate = match rate {
        Some(rate) => positive(rate).then_some(rate),
        None => below.filter(|below| positive(below)),
    };
    if let Some(rate) = rate {
        return Some(rate.to_owned());
    }
    if read(host, below == Some("always")) {
        return Some("always".to_owned());
    }
    if !read(wireless, below != Some("off")) {
        return Some("off".to_owned());
    }
    None
}

/// [`folded_packet_pacing_below`] without layers below.
pub fn folded_packet_pacing(
    rate: Option<&str>,
    host: Option<&str>,
    wireless: Option<&str>,
) -> Option<String> {
    folded_packet_pacing_below(rate, host, wireless, None)
}

fn fold_pacing_layer(
    layer: &mut serde_json::Map<String, serde_json::Value>,
    below: Option<&str>,
) -> bool {
    if ![PACING_RATE, HOST_PACING, WIRELESS_PACING]
        .iter()
        .any(|key| layer.contains_key(*key))
    {
        return false;
    }
    let rate = layer_text(layer, PACING_RATE);
    let host = layer_text(layer, HOST_PACING);
    let wireless = layer_text(layer, WIRELESS_PACING);
    let rate_val = rate.as_deref().and_then(parse_integer);
    let host_bool = host.as_deref().and_then(parse_boolean);
    let wireless_bool = wireless.as_deref().and_then(parse_boolean);
    let decided = layer_has_value(layer, PACKET_PACING)
        || rate_val.is_some_and(|rate| rate > 0)
        || host_bool == Some(true)
        || (rate_val.is_some() && host_bool.is_some() && wireless_bool.is_some());
    if below.is_none() && !decided {
        return false;
    }
    layer.remove(PACING_RATE);
    layer.remove(HOST_PACING);
    layer.remove(WIRELESS_PACING);
    if !layer_has_value(layer, PACKET_PACING)
        && (rate.is_some() || host.is_some() || wireless.is_some())
    {
        match folded_packet_pacing_below(
            rate.as_deref(),
            host.as_deref(),
            wireless.as_deref(),
            below,
        ) {
            Some(folded) => {
                layer.insert(PACKET_PACING.to_owned(), folded.into());
            }
            None if below.is_none_or(|below| unquote(below.trim()) != "auto") => {
                layer.insert(PACKET_PACING.to_owned(), "auto".into());
            }
            None => {}
        }
    }
    true
}

/// [`folded_packet_pacing_below`] over a JSON layer with `below`.
pub fn fold_packet_pacing(
    layer: &mut serde_json::Map<String, serde_json::Value>,
    below: &str,
) -> bool {
    fold_pacing_layer(layer, Some(below))
}

/// [`fold_packet_pacing`] at migration when layers below are not known.
pub fn fold_packet_pacing_decided(layer: &mut serde_json::Map<String, serde_json::Value>) -> bool {
    fold_pacing_layer(layer, None)
}

/// Virtual display mode when the retired `dd_activate_virtual_display` switch is on.
pub fn folded_activate_virtual_display_below(
    activate: Option<&str>,
    mode: Option<&str>,
    below: Option<&str>,
) -> Option<&'static str> {
    if activate.and_then(parse_boolean) != Some(true) {
        return None;
    }
    let effective = mode
        .map(|value| unquote(value.trim()).trim())
        .filter(|value| !value.is_empty())
        .or_else(|| {
            below
                .map(|value| unquote(value.trim()).trim())
                .filter(|value| !value.is_empty())
        });
    match effective {
        None => Some("per_client"),
        Some(value) if value.eq_ignore_ascii_case("disabled") => Some("per_client"),
        Some(_) => None,
    }
}

fn fold_activate_virtual_display_layer(
    layer: &mut serde_json::Map<String, serde_json::Value>,
    below: Option<&str>,
) -> bool {
    if !layer.contains_key(DD_ACTIVATE_VIRTUAL_DISPLAY) {
        return false;
    }
    let activate = layer_text(layer, DD_ACTIVATE_VIRTUAL_DISPLAY);
    let activate_bool = activate.as_deref().and_then(parse_boolean);
    let has_mode = layer_has_value(layer, VIRTUAL_DISPLAY_MODE);
    // When `dd_activate_virtual_display = true` appears without a `virtual_display_mode`
    // in the same layer, we cannot fold it without knowing `below` (e.g. a host or client
    // set to `shared` must stay `shared`, not be downgraded to `per_client`).
    let decided = activate_bool != Some(true) || has_mode;
    if below.is_none() && !decided {
        return false;
    }
    let mode = layer_text(layer, VIRTUAL_DISPLAY_MODE);
    layer.remove(DD_ACTIVATE_VIRTUAL_DISPLAY);
    if let Some(folded) =
        folded_activate_virtual_display_below(activate.as_deref(), mode.as_deref(), below)
    {
        layer.insert(VIRTUAL_DISPLAY_MODE.to_owned(), folded.into());
    }
    true
}

/// [`folded_activate_virtual_display_below`] over a JSON layer with `below`.
pub fn fold_activate_virtual_display(
    layer: &mut serde_json::Map<String, serde_json::Value>,
    below: &str,
) -> bool {
    fold_activate_virtual_display_layer(layer, Some(below))
}

/// [`fold_activate_virtual_display`] at migration when layers below are not known.
pub fn fold_activate_virtual_display_decided(
    layer: &mut serde_json::Map<String, serde_json::Value>,
) -> bool {
    fold_activate_virtual_display_layer(layer, None)
}

fn has_chord_separator(value: &str) -> bool {
    value
        .chars()
        .any(|c| c.is_whitespace() || matches!(c, '+' | '|' | ',' | ';'))
}

fn canonical_restore_modifiers(value: &str) -> String {
    let lower = unquote(value.trim()).trim().to_ascii_lowercase();
    match lower.as_str() {
        "default" => return "Ctrl+Alt+Shift".to_owned(),
        "" | "disabled" | "none" | "off" => return "None".to_owned(),
        _ => {}
    }
    let (mut ctrl, mut alt, mut shift, mut win) = (false, false, false, false);
    for token in lower.split(|c: char| c.is_whitespace() || matches!(c, '+' | '|' | ',' | ';')) {
        match token {
            "ctrl" | "control" => ctrl = true,
            "alt" => alt = true,
            "shift" => shift = true,
            "win" | "windows" | "meta" => win = true,
            _ => {}
        }
    }
    let mut parts = Vec::with_capacity(4);
    if ctrl {
        parts.push("Ctrl");
    }
    if alt {
        parts.push("Alt");
    }
    if shift {
        parts.push("Shift");
    }
    if win {
        parts.push("Win");
    }
    if parts.is_empty() {
        "None".to_owned()
    } else {
        parts.join("+")
    }
}

/// Combine an earlier `dd_snapshot_restore_hotkey` key and
/// `dd_snapshot_restore_hotkey_modifiers` into a single chord string.
pub fn folded_restore_hotkey(hotkey: Option<&str>, modifiers: Option<&str>) -> Option<String> {
    let modifiers = modifiers?;
    let key = unquote(hotkey?.trim()).trim();
    if matches!(
        key.to_ascii_lowercase().as_str(),
        "" | "0" | "disabled" | "none" | "off"
    ) || has_chord_separator(key)
    {
        return None;
    }
    Some(format!("{}+{key}", canonical_restore_modifiers(modifiers)))
}

/// [`folded_restore_hotkey`] over a JSON patch of the configuration.
pub fn fold_restore_hotkey(
    layer: &mut serde_json::Map<String, serde_json::Value>,
    held_hotkey: Option<&str>,
) -> bool {
    if !layer.contains_key(DD_RESTORE_HOTKEY_MODIFIERS) {
        return false;
    }
    let modifiers = layer_text(layer, DD_RESTORE_HOTKEY_MODIFIERS);
    layer.remove(DD_RESTORE_HOTKEY_MODIFIERS);
    let key = layer_text(layer, DD_RESTORE_HOTKEY).or_else(|| held_hotkey.map(str::to_owned));
    if let Some(folded) = folded_restore_hotkey(key.as_deref(), modifiers.as_deref()) {
        layer.insert(DD_RESTORE_HOTKEY.to_owned(), folded.into());
    }
    true
}

/// Automatic DualSense emulation for the two retired switches saved in one layer.
/// Folds to `false` only when both switches are `false`.
pub fn folded_auto_dualsense_below(
    motion: Option<&str>,
    touchpad: Option<&str>,
    below: Option<bool>,
) -> Option<bool> {
    if motion.is_none() && touchpad.is_none() {
        return None;
    }
    let default = below.unwrap_or(true);
    let m = motion.and_then(parse_boolean).unwrap_or(default);
    let t = touchpad.and_then(parse_boolean).unwrap_or(default);
    Some(m || t)
}

/// [`folded_auto_dualsense_below`] without layers below.
pub fn folded_auto_dualsense(motion: Option<&str>, touchpad: Option<&str>) -> Option<bool> {
    folded_auto_dualsense_below(motion, touchpad, None)
}

fn fold_auto_dualsense_layer(
    layer: &mut serde_json::Map<String, serde_json::Value>,
    below: Option<bool>,
) -> bool {
    if !layer.contains_key(MOTION_AS_DS4) && !layer.contains_key(TOUCHPAD_AS_DS4) {
        return false;
    }
    let motion = layer_text(layer, MOTION_AS_DS4);
    let touchpad = layer_text(layer, TOUCHPAD_AS_DS4);
    let m_bool = motion.as_deref().and_then(parse_boolean);
    let t_bool = touchpad.as_deref().and_then(parse_boolean);
    let decided = layer_has_value(layer, AUTO_DUALSENSE_FEATURES)
        || m_bool == Some(true)
        || t_bool == Some(true)
        || (m_bool.is_some() && t_bool.is_some());
    if below.is_none() && !decided {
        return false;
    }
    layer.remove(MOTION_AS_DS4);
    layer.remove(TOUCHPAD_AS_DS4);
    if !layer_has_value(layer, AUTO_DUALSENSE_FEATURES)
        && let Some(folded) =
            folded_auto_dualsense_below(motion.as_deref(), touchpad.as_deref(), below)
    {
        layer.insert(AUTO_DUALSENSE_FEATURES.to_owned(), folded.into());
    }
    true
}

/// [`folded_auto_dualsense_below`] over a JSON layer with `below`.
pub fn fold_auto_dualsense(
    layer: &mut serde_json::Map<String, serde_json::Value>,
    below: bool,
) -> bool {
    fold_auto_dualsense_layer(layer, Some(below))
}

/// [`fold_auto_dualsense`] at migration when layers below are not known.
pub fn fold_auto_dualsense_decided(layer: &mut serde_json::Map<String, serde_json::Value>) -> bool {
    fold_auto_dualsense_layer(layer, None)
}

fn is_lowest_latency_preset(preset: Option<&str>) -> bool {
    preset.is_some_and(|value| {
        let trimmed = unquote(value.trim()).trim();
        trimmed.eq_ignore_ascii_case("lowest_latency")
            || trimmed.eq_ignore_ascii_case("lowest-latency")
            || trimmed.eq_ignore_ascii_case("lowest latency")
    })
}

/// NVENC multi-pass setting folded from retired `nvenc_high_refresh`.
/// An explicit `nvenc_twopass` or `stream_preset = lowest_latency` takes priority.
pub fn folded_nvenc_twopass(
    high_refresh: Option<&str>,
    twopass: Option<&str>,
    preset: Option<&str>,
) -> Option<&'static str> {
    if twopass.is_some_and(|value| !unquote(value.trim()).trim().is_empty()) {
        return None;
    }
    if high_refresh.and_then(parse_boolean) == Some(true) && !is_lowest_latency_preset(preset) {
        Some("below_120")
    } else {
        None
    }
}

fn fold_nvenc_twopass_layer(
    layer: &mut serde_json::Map<String, serde_json::Value>,
    below: Option<(&str, &str)>,
) -> bool {
    if !layer.contains_key(NVENC_HIGH_REFRESH) {
        return false;
    }
    let hr = layer_text(layer, NVENC_HIGH_REFRESH);
    let hr_bool = hr.as_deref().and_then(parse_boolean);
    let has_tp = layer_has_value(layer, NVENC_TWOPASS);
    let layer_preset = layer_text(layer, "stream_preset");
    // Without knowing the base layer's `nvenc_twopass` and `stream_preset`, a standalone
    // `nvenc_high_refresh` boolean cannot be folded eagerly: an explicit host `nvenc_twopass`
    // or `stream_preset = lowest_latency` takes priority over `nvenc_high_refresh = true`.
    let decided = has_tp || is_lowest_latency_preset(layer_preset.as_deref()) || hr_bool.is_none();
    if below.is_none() && !decided {
        return false;
    }
    layer.remove(NVENC_HIGH_REFRESH);
    if !has_tp {
        let below_tp = below
            .map(|(tp, _)| unquote(tp.trim()).trim())
            .unwrap_or_default();
        let effective_preset = layer_preset
            .as_deref()
            .or_else(|| below.map(|(_, preset)| preset));
        if hr_bool == Some(true) {
            if below_tp.is_empty() && !is_lowest_latency_preset(effective_preset) {
                layer.insert(NVENC_TWOPASS.to_owned(), "below_120".into());
            }
        } else if hr_bool == Some(false) && below_tp.eq_ignore_ascii_case("below_120") {
            layer.insert(NVENC_TWOPASS.to_owned(), "quarter_res".into());
        }
    }
    true
}

/// [`folded_nvenc_twopass`] over a JSON layer with `below`.
pub fn fold_nvenc_twopass(
    layer: &mut serde_json::Map<String, serde_json::Value>,
    below_twopass: &str,
    below_preset: &str,
) -> bool {
    fold_nvenc_twopass_layer(layer, Some((below_twopass, below_preset)))
}

/// [`fold_nvenc_twopass`] at migration when layers below are not known.
pub fn fold_nvenc_twopass_decided(layer: &mut serde_json::Map<String, serde_json::Value>) -> bool {
    fold_nvenc_twopass_layer(layer, None)
}

/// Takeover confirmation for the two retired switches saved in one layer.
pub fn folded_remote_takeover_confirm_below(
    terminate_first: Option<&str>,
    confirm_replace: Option<&str>,
    below: Option<&str>,
) -> Option<&'static str> {
    if terminate_first.is_none() && confirm_replace.is_none() {
        return None;
    }
    let below = below.unwrap_or("always");
    let below = unquote(below.trim()).to_ascii_lowercase();
    let instant_quit = terminate_first
        .and_then(parse_boolean)
        .unwrap_or(matches!(below.as_str(), "replace_only" | "never"));
    let replace = confirm_replace
        .and_then(parse_boolean)
        .unwrap_or(!matches!(below.as_str(), "quit_only" | "never"));
    Some(match (instant_quit, replace) {
        (false, true) => "always",
        (false, false) => "quit_only",
        (true, true) => "replace_only",
        (true, false) => "never",
    })
}

/// [`folded_remote_takeover_confirm_below`] without layers below.
pub fn folded_remote_takeover_confirm(
    terminate_first: Option<&str>,
    confirm_replace: Option<&str>,
) -> Option<&'static str> {
    folded_remote_takeover_confirm_below(terminate_first, confirm_replace, None)
}

fn fold_remote_takeover_confirm_layer(
    layer: &mut serde_json::Map<String, serde_json::Value>,
    below: Option<&str>,
) -> bool {
    if !layer.contains_key(REMOTE_TERMINATE_FIRST) && !layer.contains_key(REMOTE_CONFIRM_REPLACE) {
        return false;
    }
    let terminate_first = layer_text(layer, REMOTE_TERMINATE_FIRST);
    let confirm_replace = layer_text(layer, REMOTE_CONFIRM_REPLACE);
    let decided = layer_has_value(layer, REMOTE_TAKEOVER_CONFIRM)
        || (terminate_first.is_some() && confirm_replace.is_some());
    if below.is_none() && !decided {
        return false;
    }
    layer.remove(REMOTE_TERMINATE_FIRST);
    layer.remove(REMOTE_CONFIRM_REPLACE);
    if !layer_has_value(layer, REMOTE_TAKEOVER_CONFIRM)
        && let Some(folded) = folded_remote_takeover_confirm_below(
            terminate_first.as_deref(),
            confirm_replace.as_deref(),
            below,
        )
    {
        layer.insert(REMOTE_TAKEOVER_CONFIRM.to_owned(), folded.into());
    }
    true
}

/// [`folded_remote_takeover_confirm_below`] over a JSON layer with `below`.
pub fn fold_remote_takeover_confirm(
    layer: &mut serde_json::Map<String, serde_json::Value>,
    below: &str,
) -> bool {
    fold_remote_takeover_confirm_layer(layer, Some(below))
}

/// [`fold_remote_takeover_confirm`] at migration when layers below are not known.
pub fn fold_remote_takeover_confirm_decided(
    layer: &mut serde_json::Map<String, serde_json::Value>,
) -> bool {
    fold_remote_takeover_confirm_layer(layer, None)
}

/// The disconnect behavior for Restore displays on disconnect as saved in one layer.
pub fn folded_disconnect_behavior(revert_on_disconnect: Option<&str>) -> Option<&'static str> {
    let revert = revert_on_disconnect?;
    Some(if parse_boolean(revert).unwrap_or(true) {
        "restore"
    } else {
        "keep_while_paused"
    })
}

/// [`folded_disconnect_behavior`] over a JSON layer.
pub fn fold_disconnect_behavior(layer: &mut serde_json::Map<String, serde_json::Value>) -> bool {
    let revert = layer_text(layer, DD_REVERT_ON_DISCONNECT);
    if layer.remove(DD_REVERT_ON_DISCONNECT).is_none() {
        return false;
    }
    if let Some(folded) = folded_disconnect_behavior(revert.as_deref())
        && !layer_has_value(layer, DD_DISCONNECT_BEHAVIOR)
    {
        layer.insert(DD_DISCONNECT_BEHAVIOR.to_owned(), folded.into());
    }
    true
}

/// The minimum QPs of a layer holding the retired Minimum quantizer switch.
pub fn fold_min_qp(
    layer: &mut serde_json::Map<String, serde_json::Value>,
    held: impl Fn(&str) -> bool,
    reset: bool,
) -> bool {
    let on = layer_text(layer, MIN_QP_SWITCH)
        .as_deref()
        .and_then(parse_boolean)
        == Some(true);
    if layer.remove(MIN_QP_SWITCH).is_none() {
        return false;
    }
    for &(key, default) in MIN_QP {
        if on {
            if !layer.contains_key(key) && !held(key) {
                layer.insert(key.to_owned(), default.into());
            }
        } else if reset {
            layer.insert(key.to_owned(), serde_json::Value::Null);
        } else {
            layer.insert(key.to_owned(), 0.into());
        }
    }
    true
}

/// Retired/renamed keys that already existed before v7.0.0 folded
/// `nvenc_enable_min_qp` and the per-launcher `library_*` sync switches.
/// Kept as a frozen list so keys retired in 7.1+ (such as
/// `playnite_focus_exit_on_first`) never mark a v7.0.x config as pre-7.0
/// and re-enable per-launcher sync.
const PRE_7_0_RETIRED_KEYS: &[&str] = &[
    // Folded before v7.0.0:
    "dd_hdr_request_override",
    "link_rate_adaptation",
    "congestion_control",
    "pacing_max_bitrate_kbps",
    "host_adaptive_pacing",
    "wireless_adaptive_pacing",
    "remote_monitor_disconnect_on_stream_end",
    "remote_monitor_disconnect_on_client_disconnect",
    "dd_config_revert_on_disconnect",
    "nvenc_enable_min_qp",
    "auto_update",
    // Renamed before v7.0.0:
    "rtss_path",
    "nvenc_force_split_encode",
    "rtx_hdr_peak_brightness",
    "frame_limiter_auto_virtual_framegen",
    "experimental_packed_444",
];

/// Whether a configuration file was written by an earlier release.
pub fn holds_retired_settings(values: &BTreeMap<String, String>) -> bool {
    values.keys().any(|key| {
        FOLDED_KEYS.contains(&key.as_str()) || RENAMED_KEYS.iter().any(|(old, _)| old == key)
    })
}

/// Whether `key` is a retired/renamed key that predates v7.0.0's `library_*` sync migrations.
pub fn is_pre_7_0_retired_key(key: &str) -> bool {
    PRE_7_0_RETIRED_KEYS.contains(&key)
}

/// Whether a configuration file predates v7.0.0's `library_*` sync migrations.
pub fn predates_7_0_migrations(values: &BTreeMap<String, String>) -> bool {
    if values.len() <= PRE_7_0_RETIRED_KEYS.len() {
        values.keys().any(|key| is_pre_7_0_retired_key(key))
    } else {
        PRE_7_0_RETIRED_KEYS
            .iter()
            .any(|&key| values.contains_key(key))
    }
}

/// The minimum QPs of a configuration file ([`fold_min_qp`] over its settings).
pub fn fold_min_qp_values(values: &mut BTreeMap<String, String>, old_file: bool) -> bool {
    let on = match values.remove(MIN_QP_SWITCH) {
        Some(switch) => parse_boolean(&switch).unwrap_or(false),
        None if old_file => false,
        None => return false,
    };
    for &(key, default) in MIN_QP {
        if on {
            values
                .entry(key.to_owned())
                .or_insert_with(|| default.to_string());
        } else {
            values.remove(key);
        }
    }
    true
}

/// Updates for what one layer saved.
pub fn folded_updates(interval: Option<&str>, auto_update: Option<&str>) -> Option<&'static str> {
    if interval
        .and_then(parse_integer)
        .is_some_and(|seconds| seconds <= 0)
    {
        Some("off")
    } else if auto_update.and_then(parse_boolean) == Some(true) {
        Some("install")
    } else {
        None
    }
}

/// [`folded_updates`] over a JSON patch of the configuration.
pub fn fold_updates(layer: &mut serde_json::Map<String, serde_json::Value>, held: &str) -> bool {
    let text = |value: &serde_json::Value| match value {
        serde_json::Value::String(text) => Some(text.clone()),
        serde_json::Value::Null => None,
        other => Some(other.to_string()),
    };
    let auto_update = layer.remove(AUTO_UPDATE);
    let auto = auto_update.as_ref().and_then(text);
    let interval = layer.get(UPDATE_CHECK_INTERVAL).and_then(text);
    let seconds = interval.as_deref().and_then(parse_integer);
    let mut changed = auto_update.is_some() || seconds.is_some_and(|seconds| seconds <= 0);
    let mut folded = folded_updates(interval.as_deref(), auto.as_deref());
    if folded.is_none() {
        let held = unquote(held.trim());
        let auto_off = auto.as_deref().and_then(parse_boolean) == Some(false);
        if (auto_off && held == "install")
            || (seconds.is_some_and(|seconds| seconds > 0) && held == "off")
        {
            folded = Some("tell_me");
        }
    }
    if seconds.is_some_and(|seconds| seconds <= 0) {
        layer.insert(UPDATE_CHECK_INTERVAL.to_owned(), serde_json::Value::Null);
    }
    if let Some(folded) = folded
        && !layer_has_value(layer, UPDATES)
    {
        layer.insert(UPDATES.to_owned(), folded.into());
        changed = true;
    }
    changed
}

/// Display HDR for a retired HDR `request` over the Display HDR `option`.
pub fn folded_hdr(option: Option<&str>, request: &str) -> Option<&'static str> {
    if option.is_some_and(|option| unquote(option.trim()) == "disabled") {
        return None;
    }
    match unquote(request.trim()) {
        "force_on" => Some("force_on"),
        "force_off" => Some("force_off"),
        _ => None,
    }
}

/// Display HDR for a retired HDR `request` saved in the same layer as Display HDR `option`.
pub fn folded_in_layer(option: &str, request: &str) -> Option<&'static str> {
    match unquote(option.trim()) {
        "force_on" | "force_off" => None,
        option => folded_hdr(Some(option), request),
    }
}
