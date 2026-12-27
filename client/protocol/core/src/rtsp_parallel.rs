//! SETUP requests at the same time. Every RTSP request has its own TCP connection, two round trips
//! each, and Moonlight sends its three or four SETUPs one after the other. None needs another's
//! answer. A host that lists [`DESCRIBE_ATTRIBUTE`] takes them together and in any order; ANNOUNCE
//! still follows all of them, and PLAY follows ANNOUNCE.

/// RTSP `DESCRIBE` attribute of a host that takes a launch's SETUP requests together.
pub const DESCRIBE_ATTRIBUTE: &str = "x-rl-rtsp-parallel";
/// The version this crate speaks, and the attribute's value.
pub const VERSION: u8 = 1;

/// Whether the attribute's `value` offers it: this version or a later one.
pub fn offered(value: &str) -> bool {
    value.parse::<u8>().is_ok_and(|version| version >= VERSION)
}

/// In version 1 the session token is fixed, just as in the separate SETUP answers.
pub const SESSION: &str = "DEADBEEFCAFE";
pub const SETUP_HEADER: &str = "X-RL-Setup";

/// A launch's three read-only SETUP answers in encrypted DESCRIBE. The microphone
/// needs its own SETUP because that request switches it on at the host.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Setup {
    pub audio: u16,
    pub video: u16,
    pub control: u16,
    pub connect_data: u32,
    pub ping: [u8; 16],
}

impl Setup {
    pub fn header_value(&self) -> Option<alloc::string::String> {
        if !self.valid() {
            return None;
        }
        Some(alloc::format!(
            "1 {} {} {} {} {}",
            self.audio,
            self.video,
            self.control,
            self.connect_data,
            core::str::from_utf8(&self.ping).ok()?
        ))
    }

    fn valid(&self) -> bool {
        self.audio != 0
            && self.video != 0
            && self.control != 0
            && self.audio != self.video
            && self.video != self.control
            && self.audio != self.control
            && self.ping.iter().all(u8::is_ascii_hexdigit)
    }

    /// Unknown versions and incomplete answers leave the normal SETUP path intact.
    pub fn from_header(value: &str) -> Option<Self> {
        let mut fields = value.split_ascii_whitespace();
        if fields.next()? != "1" {
            return None;
        }
        let setup = Self {
            audio: fields.next()?.parse().ok()?,
            video: fields.next()?.parse().ok()?,
            control: fields.next()?.parse().ok()?,
            connect_data: fields.next()?.parse().ok()?,
            ping: fields.next()?.as_bytes().try_into().ok()?,
        };
        (fields.next().is_none() && setup.valid()).then_some(setup)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_complete_unambiguous_launch_data_replaces_setup() {
        let line = "1 48100 48101 48102 4294967295 ABCDabcd12345678";
        let setup = Setup::from_header(line).unwrap();
        assert_eq!(setup.header_value().as_deref(), Some(line));
        for bad in [
            line.repeat(2),
            line.replacen("1 ", "2 ", 1),
            line.replace("48100", "0"),
            line.replace("48101", "48102"),
            line.replace("48102", "65536"),
            line.replace("4294967295", "4294967296"),
            line.replace("12345678", "1234567"),
            line.replace("ABCD", "AB G"),
            line.replace("ABCD", "ABCG"),
            line.replace("12345678", "12345678 1"),
        ] {
            assert_eq!(Setup::from_header(&bad), None);
        }
    }

    #[test]
    fn only_a_version_from_one_on_offers_it() {
        assert!(offered("1") && offered("2"));
        assert!(!offered("0") && !offered("") && !offered("yes") && !offered("-1"));
    }
}
