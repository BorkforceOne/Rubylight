//! What an assistant may read of the people using this PC: nothing by name.
//!
//! Two gates, one behind the other. Answers are built from fields picked one by
//! one ([`super::measured`], [`super::Service`]) and name devices and games by
//! mark: `device-2`, `app-3`. Then [`Names::scrub`] passes every string of every
//! answer through the support bundle's redactor with some patterns of its own,
//! so a name that reached a warning or a log line goes too.
use super::{App, Device};
use crate::log_redact::Redactor;
use regex::Regex;
use serde_json::Value;
use std::{borrow::Cow, collections::BTreeMap, sync::LazyLock};

/// A device that is no longer paired.
pub const GONE_DEVICE: &str = "device-unpaired";
/// A game that is no longer in the library.
pub const GONE_APP: &str = "app-removed";

/// Patterns a support bundle leaves in, since its reader needs them, and an
/// assistant does not: IDs, fingerprints and names of computers and networks.
static PATTERNS: LazyLock<Vec<(Regex, &'static str)>> = LazyLock::new(|| {
    [
        (
            r"(?i)\b[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}\b",
            "[id]",
        ),
        (r"(?i)\b[0-9a-f]{32,}\b", "[hex]"),
        (r"\b7656119[0-9]{10}\b", "[steam-id]"),
        (
            r"(?i)\b(pin|otp|passcode|pairing code)\b([^0-9A-Za-z\r\n]{0,4}(?:(?:is|was|code)\s+)?)[0-9]{4,8}\b",
            "$1$2[redacted]",
        ),
        (
            r#"(?i)\b(ssid|bssid)(\s*[=:]\s*)("[^"\r\n]*"|[^\s,;}]+)"#,
            "$1$2[network]",
        ),
        (
            r"(?i)\b[a-z0-9][a-z0-9-]*(?:\.[a-z0-9-]+)*\.(?:local|lan|home|internal|fritz\.box|ts\.net)\b",
            "[host]",
        ),
        (r"\bS-1-5-21(?:-[0-9]+){3,}\b", "[sid]"),
    ]
    .into_iter()
    .map(|(pattern, mark)| (Regex::new(pattern).expect("privacy pattern"), mark))
    .collect()
});

/// The words that tell what a device is. Only these leave the PC of a name.
const KINDS: [(&str, &[&str]); 6] = [
    (
        "tv",
        &[
            "tv",
            "bravia",
            "shield",
            "chromecast",
            "firetv",
            "webos",
            "tizen",
            "googletv",
            "appletv",
            "androidtv",
            "projector",
            "beamer",
            "television",
            "fernseher",
        ],
    ),
    (
        "handheld",
        &[
            "deck",
            "steamdeck",
            "ally",
            "legion",
            "odin",
            "retroid",
            "handheld",
            "ayaneo",
            "logitech",
            "portal",
            "anbernic",
        ],
    ),
    ("tablet", &["ipad", "tablet", "tab"]),
    (
        "phone",
        &[
            "phone",
            "iphone",
            "pixel",
            "galaxy",
            "handy",
            "smartphone",
            "oneplus",
            "xiaomi",
        ],
    ),
    (
        "browser",
        &["browser", "chrome", "firefox", "safari", "edge"],
    ),
    (
        "computer",
        &[
            "pc",
            "laptop",
            "notebook",
            "macbook",
            "mac",
            "imac",
            "desktop",
            "computer",
            "nuc",
            "workstation",
            "linux",
            "windows",
        ],
    ),
];

/// What kind of device `name` sounds like, from a fixed list of words.
pub fn kind(name: &str) -> Option<&'static str> {
    let lower = name.to_lowercase();
    let words: Vec<&str> = lower
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .collect();
    KINDS
        .iter()
        .find(|(_, known)| words.iter().any(|word| known.contains(word)))
        .map(|(kind, _)| *kind)
}

/// The streaming app and version a device signed in with, when it is one of ours
/// or Moonlight. Nothing else of the text, which a device chooses itself.
pub fn client_app(agent: &str) -> Option<String> {
    static APP: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)\b(nightjar|moonlight)(?:[ /-]+v?([0-9]{1,4}(?:\.[0-9]{1,4}){0,2}))?")
            .expect("client app pattern")
    });
    let found = APP.captures(agent)?;
    let name = if found[1].eq_ignore_ascii_case("nightjar") {
        "Nightjar"
    } else {
        "Moonlight"
    };
    Some(match found.get(2) {
        Some(version) => format!("{name} {}", version.as_str()),
        None => name.to_owned(),
    })
}

/// The marks in force and the redactor that knows every name behind them.
pub struct Names {
    devices: BTreeMap<String, String>,
    apps: BTreeMap<u32, String>,
    redactor: Redactor,
}

impl Names {
    /// `redactor` already knows the users and the PC. `past` are names of devices
    /// and games of ended streams, which may be gone from the lists since.
    pub fn new<'a>(
        mut redactor: Redactor,
        devices: &[Device],
        apps: &[App],
        past: impl IntoIterator<Item = (&'a str, &'a str)>,
    ) -> Self {
        let mut marks = BTreeMap::new();
        for (index, device) in devices.iter().enumerate() {
            let mark = format!("device-{}", index + 1);
            redactor.named(&device.name, &mark);
            redactor.named(&device.uuid, &mark);
            own_name(&mut redactor, &device.name);
            marks.insert(device.uuid.clone(), mark);
        }
        let mut titles = BTreeMap::new();
        for (index, app) in apps.iter().enumerate() {
            let mark = if Redactor::public_app(&app.name) {
                app.name.trim().to_owned()
            } else {
                let mark = format!("app-{}", index + 1);
                redactor.named(&app.name, &mark);
                mark
            };
            titles.insert(app.id, mark);
        }
        for (device, app) in past {
            redactor.named(device, GONE_DEVICE);
            own_name(&mut redactor, device);
            if !Redactor::public_app(app) {
                redactor.named(app, GONE_APP);
            }
        }
        Self {
            devices: marks,
            apps: titles,
            redactor,
        }
    }

    pub fn device(&self, uuid: &str) -> &str {
        self.devices
            .get(crate::state::device_uuid(uuid))
            .map_or(GONE_DEVICE, String::as_str)
    }

    pub fn app(&self, id: u32) -> &str {
        self.apps.get(&id).map_or(GONE_APP, String::as_str)
    }

    /// The device behind `mark`.
    pub fn device_of(&self, mark: &str) -> Option<&str> {
        self.devices
            .iter()
            .find(|(_, own)| *own == mark)
            .map(|(uuid, _)| uuid.as_str())
    }

    /// `text` with every name, address and secret gone.
    pub fn line(&self, text: &str) -> String {
        let mut text = Cow::Owned(self.redactor.line(text));
        for (pattern, mark) in PATTERNS.iter() {
            if let Cow::Owned(changed) = pattern.replace_all(&text, *mark) {
                text = Cow::Owned(changed);
            }
        }
        text.into_owned()
    }

    /// The last gate: every string in `value`.
    pub fn scrub(&self, value: &mut Value) {
        match value {
            Value::String(text) => {
                let clean = self.line(text);
                if clean != *text {
                    *text = clean;
                }
            }
            Value::Array(items) => items.iter_mut().for_each(|item| self.scrub(item)),
            Value::Object(fields) => fields.values_mut().for_each(|field| self.scrub(field)),
            Value::Null | Value::Bool(_) | Value::Number(_) => {}
        }
    }
}

/// "Anna's phone" names a person: that word goes on its own as well.
fn own_name(redactor: &mut Redactor, device: &str) {
    for mark in ["'s ", "’s "] {
        if let Some((owner, _)) = device.split_once(mark)
            && let Some(name) = owner.split_whitespace().next_back()
        {
            redactor.user(name);
        }
    }
}
