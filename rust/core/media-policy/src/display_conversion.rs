//! Direct conversion: the display driver turns a virtual display's picture into the encoder's format
//! itself, instead of copying it as RGB. This decides whether a display may be asked for it, and
//! says in the stream's details whether it is in use and what stands in its way.
//!
//! Nothing here applies, and nothing is said, unless a person chose it. Streams can share a capture
//! and differ in that choice, so the capture keeps the [`State`], and each stream asks and speaks for
//! itself.

use crate::encoder_gpu::{is_amd, is_nvidia};

/// The code of the note in the stream's details.
pub const NOTE: &str = "display_conversion";

/// What a virtual display's capture offers.
#[derive(Clone, Copy, Debug)]
pub struct Offer {
    /// The PCI vendor of the card that draws the display.
    pub vendor: u32,
    /// The display's swap chain is on D3D12.
    pub d3d12: bool,
    /// The installed driver can convert.
    pub driver: bool,
    /// The encoder reads the display's textures in place.
    pub in_place: bool,
}

/// Why the driver copies RGB although direct conversion was chosen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Why {
    /// Neither a Radeon nor an NVIDIA card: their encoders are the only ones that can take it.
    Card,
    /// The display is on D3D11, or its pictures are copied once more.
    SwapChain,
    /// The installed display driver can't convert.
    Driver,
    /// The driver could not prepare the conversion, or gave up on it.
    Refused,
    /// The host could not make or hand over the textures.
    Setup,
    /// The display's size or format changed.
    Changed,
    /// No converted picture arrived.
    NoPicture,
    /// The card needed far too long for the conversions.
    Slow,
    /// Something needs the original picture again.
    Needed,
}

/// What keeps a stream from asking for it. Ends by itself, or with the setting it names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wait {
    /// The display shows more pictures than the stream sends.
    Rate,
    /// The host measures each picture for HDR dynamic metadata.
    HdrMetadata,
    /// The pointer is drawn into the picture.
    Pointer,
    /// A menu, encoder focus, Frame Warp or an enhancement works on the picture.
    Effect,
    /// The stream's size or color format is not the display's, or its encoder can't take it.
    Format,
}

/// Where a capture stands.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum State {
    /// Not chosen.
    #[default]
    Off,
    /// Allowed; RGB so far.
    Ready,
    /// Converted pictures arrive.
    Active,
    /// Back to RGB, or never away from it.
    Back(Why),
}

impl State {
    /// Before the first picture.
    pub fn at_start(chosen: bool, offer: Offer) -> Self {
        if !chosen {
            Self::Off
        } else if !is_amd(offer.vendor) && !is_nvidia(offer.vendor) {
            Self::Back(Why::Card)
        } else if !offer.d3d12 || !offer.in_place {
            Self::Back(Why::SwapChain)
        } else if !offer.driver {
            Self::Back(Why::Driver)
        } else {
            Self::Ready
        }
    }

    /// Whether the driver may be asked. After a failure it is not asked again by the same capture.
    pub fn allows(self) -> bool {
        match self {
            Self::Ready | Self::Active | Self::Back(Why::Needed) => true,
            Self::Off | Self::Back(_) => false,
        }
    }
}

/// One stream's part in it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Stream {
    /// Its device, game or host chose direct conversion.
    pub chosen: bool,
    /// It shows a virtual display through the display driver.
    pub captured: bool,
    /// Its capture's.
    pub state: State,
    /// What keeps it from asking now.
    pub wait: Option<Wait>,
    /// It had its one try, and something needed RGB before the driver was ready.
    pub refused: bool,
}

impl Stream {
    /// The sentence in its details.
    pub fn note(self) -> Option<&'static str> {
        if !self.chosen || !self.captured {
            return None;
        }
        Some(match (self.state, self.wait) {
            (State::Off, _) => {
                "Direct conversion is not in use: another stream opened this display without it. End all streams and connect again."
            }
            (State::Active, _) => "Direct conversion is in use.",
            (State::Ready, Some(Wait::Rate)) => {
                "Direct conversion is not in use: the virtual display runs faster than the stream. Set Virtual display refresh rate to Off (match stream rate)."
            }
            (State::Ready, Some(Wait::HdrMetadata)) => {
                "Direct conversion is not in use: HDR dynamic metadata needs the original picture. Turn it off to use direct conversion in HDR."
            }
            (State::Ready, Some(Wait::Pointer)) => {
                "Direct conversion is not in use while the PC draws the mouse pointer into the picture."
            }
            (State::Ready, Some(Wait::Effect)) => {
                "Direct conversion is not in use while a menu, Static area sharpening, Frame Warp or another picture effect needs the original picture."
            }
            (State::Ready, Some(Wait::Format)) => {
                "Direct conversion is not in use: it does not support this stream's resolution, color format or encoder."
            }
            (State::Ready, None) if self.refused => {
                "Direct conversion is not in use: another device, the mouse pointer, a menu or a changed setting needed the original picture. Reconnect to try again."
            }
            (State::Ready, None) => "Direct conversion is being prepared.",
            (State::Back(Why::Card), _) => {
                "Direct conversion is not available for this graphics card."
            }
            (State::Back(Why::SwapChain), _) => {
                "Direct conversion is not in use: this virtual display does not use D3D12."
            }
            (State::Back(Why::Driver), _) => {
                "Direct conversion is not in use: the installed display driver does not offer it."
            }
            // The log tells the two apart.
            (State::Back(Why::Refused | Why::Setup), _) => {
                "Direct conversion stopped because of an error. The stream continues without it."
            }
            (State::Back(Why::Changed), _) => {
                "Direct conversion stopped because the display's resolution or format changed. The stream continues without it."
            }
            (State::Back(Why::NoPicture), _) => {
                "Direct conversion stopped because no picture arrived. The stream continues without it."
            }
            (State::Back(Why::Slow), _) => {
                "Direct conversion stopped because the graphics card was too slow with it. The stream continues without it."
            }
            (State::Back(Why::Needed), _) => {
                "Direct conversion stopped because another device, the mouse pointer, a menu or a changed setting needs the original picture. The stream continues without it."
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::encoder_gpu::{AMD_VENDOR, INTEL_VENDOR, NVIDIA_VENDOR};

    const GOOD: Offer = Offer {
        vendor: AMD_VENDOR,
        d3d12: true,
        driver: true,
        in_place: true,
    };

    fn note(state: State, wait: Option<Wait>) -> &'static str {
        let (chosen, captured, refused) = (true, true, false);
        let stream = Stream {
            chosen,
            captured,
            state,
            wait,
            refused,
        };
        stream.note().unwrap()
    }

    #[test]
    fn who_did_not_choose_it_gets_no_conversion_and_no_sentence_about_it() {
        for vendor in [AMD_VENDOR, NVIDIA_VENDOR, INTEL_VENDOR] {
            let state = State::at_start(false, Offer { vendor, ..GOOD });
            assert_eq!(state, State::Off);
            assert!(!state.allows());
        }
        // Nor beside a stream that did, on the same capture.
        for state in [
            State::Off,
            State::Ready,
            State::Active,
            State::Back(Why::Slow),
        ] {
            let stream = Stream {
                captured: true,
                state,
                ..Default::default()
            };
            assert_eq!(stream.note(), None);
            // A monitor has no display driver of ours.
            let monitor = Stream {
                chosen: true,
                captured: false,
                state,
                ..stream
            };
            assert_eq!(monitor.note(), None);
        }
    }

    #[test]
    fn a_chosen_conversion_starts_ready_or_with_what_is_missing() {
        let start = |offer| State::at_start(true, offer);
        for vendor in [AMD_VENDOR, NVIDIA_VENDOR] {
            assert_eq!(start(Offer { vendor, ..GOOD }), State::Ready);
        }
        for (offer, why) in [
            (
                Offer {
                    vendor: INTEL_VENDOR,
                    ..GOOD
                },
                Why::Card,
            ),
            (Offer { vendor: 0, ..GOOD }, Why::Card),
            (
                Offer {
                    d3d12: false,
                    ..GOOD
                },
                Why::SwapChain,
            ),
            (
                Offer {
                    in_place: false,
                    ..GOOD
                },
                Why::SwapChain,
            ),
            (
                Offer {
                    driver: false,
                    ..GOOD
                },
                Why::Driver,
            ),
        ] {
            assert_eq!(start(offer), State::Back(why));
            assert!(!start(offer).allows());
            assert!(note(start(offer), None).contains("Direct conversion is not "));
        }
    }

    #[test]
    fn a_failure_is_final_and_says_that_the_stream_goes_on() {
        for why in [
            Why::Refused,
            Why::Setup,
            Why::Changed,
            Why::NoPicture,
            Why::Slow,
        ] {
            let state = State::Back(why);
            assert!(!state.allows(), "{why:?}");
            assert!(note(state, None).contains("continues without it"));
            // Not hidden behind what would keep it from asking as well.
            assert_eq!(note(state, Some(Wait::Rate)), note(state, None));
        }
        assert!(State::Back(Why::Needed).allows() && State::Active.allows());
    }

    #[test]
    fn stream_details_name_each_state_and_what_the_person_can_do() {
        let chosen = Stream {
            chosen: true,
            captured: true,
            ..Default::default()
        };
        let said = |state, wait| {
            Stream {
                state,
                wait,
                ..chosen
            }
            .note()
            .unwrap()
        };
        assert_eq!(
            said(State::Off, None),
            "Direct conversion is not in use: another stream opened this display without it. End all streams and connect again."
        );
        assert_eq!(
            said(State::Ready, None),
            "Direct conversion is being prepared."
        );
        assert_eq!(said(State::Active, None), "Direct conversion is in use.");
        assert_eq!(
            said(State::Ready, Some(Wait::Rate)),
            "Direct conversion is not in use: the virtual display runs faster than the stream. Set Virtual display refresh rate to Off (match stream rate)."
        );
        assert_eq!(
            said(State::Ready, Some(Wait::HdrMetadata)),
            "Direct conversion is not in use: HDR dynamic metadata needs the original picture. Turn it off to use direct conversion in HDR."
        );
        assert_eq!(
            said(State::Ready, Some(Wait::Pointer)),
            "Direct conversion is not in use while the PC draws the mouse pointer into the picture."
        );
        assert_eq!(
            said(State::Ready, Some(Wait::Effect)),
            "Direct conversion is not in use while a menu, Static area sharpening, Frame Warp or another picture effect needs the original picture."
        );
        assert_eq!(
            said(State::Ready, Some(Wait::Format)),
            "Direct conversion is not in use: it does not support this stream's resolution, color format or encoder."
        );
        assert_eq!(
            said(State::Back(Why::Card), None),
            "Direct conversion is not available for this graphics card."
        );
        assert_eq!(
            said(State::Back(Why::SwapChain), None),
            "Direct conversion is not in use: this virtual display does not use D3D12."
        );
        assert_eq!(
            said(State::Back(Why::Driver), None),
            "Direct conversion is not in use: the installed display driver does not offer it."
        );
        for why in [Why::Refused, Why::Setup] {
            assert_eq!(
                said(State::Back(why), None),
                "Direct conversion stopped because of an error. The stream continues without it."
            );
        }
        assert_eq!(
            said(State::Back(Why::Changed), None),
            "Direct conversion stopped because the display's resolution or format changed. The stream continues without it."
        );
        assert_eq!(
            said(State::Back(Why::NoPicture), None),
            "Direct conversion stopped because no picture arrived. The stream continues without it."
        );
        assert_eq!(
            said(State::Back(Why::Slow), None),
            "Direct conversion stopped because the graphics card was too slow with it. The stream continues without it."
        );
        assert_eq!(
            said(State::Back(Why::Needed), None),
            "Direct conversion stopped because another device, the mouse pointer, a menu or a changed setting needs the original picture. The stream continues without it."
        );
        // One try per connection, said in the details before the capture gives its reason.
        let refused = Stream {
            state: State::Ready,
            refused: true,
            ..chosen
        };
        assert_eq!(
            refused.note().unwrap(),
            "Direct conversion is not in use: another device, the mouse pointer, a menu or a changed setting needed the original picture. Reconnect to try again."
        );
    }

    #[test]
    fn the_two_limits_name_the_setting_that_ends_them() {
        let rate = note(State::Ready, Some(Wait::Rate));
        assert!(
            rate.contains("faster than the stream")
                && rate.contains("Virtual display refresh rate")
        );
        assert!(note(State::Ready, Some(Wait::HdrMetadata)).contains("HDR dynamic metadata"));
        let stream = Stream {
            chosen: true,
            captured: true,
            state: State::Ready,
            ..Default::default()
        };
        let refused = Stream {
            refused: true,
            ..stream
        };
        assert!(refused.note().unwrap().contains("another device"));
        assert_ne!(stream.note(), refused.note());
    }
}
