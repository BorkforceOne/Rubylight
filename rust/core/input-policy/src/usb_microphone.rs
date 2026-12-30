//! A local USB Audio Class 1 microphone. The same USB/IP clock as DualSense
//! drives capture, one 48-frame packet per millisecond, including silence.
use crate::usbip::{Device, Setup, UsbDevice};

pub const NAME: &str = "Rubylight Microphone";
// Software-only device. No physical vendor identity is claimed.
const VENDOR: u16 = 0;
const PRODUCT: u16 = 0x52b3;
const CONFIG: &[u8] = &[
    9, 2, 100, 0, 2, 1, 0, 0x80, 50, 9, 4, 0, 0, 0, 1, 1, 0, 0, // AudioControl
    9, 0x24, 1, 0, 1, 30, 0, 1, 1, 12, 0x24, 2, 1, 1, 2, 0, 1, 0, 0, 0,
    0, // microphone terminal
    9, 0x24, 3, 2, 1, 1, 0, 1, 0, // USB streaming terminal
    9, 4, 1, 0, 0, 1, 2, 0, 0, // zero bandwidth
    9, 4, 1, 1, 1, 1, 2, 0, 0, 7, 0x24, 1, 2, 1, 1, 0, 11, 0x24, 2, 1, 1, 2, 16, 1, 0x80, 0xbb, 0,
    9, 5, 0x82, 0x0d, 96, 0, 1, 0, 0, // synchronous IN at full speed
    7, 0x25, 1, 0, 0, 0, 0,
];

pub struct Microphone<F> {
    configured: bool,
    alternate: u8,
    read: F,
}
impl<F: FnMut(&mut [f32]) + Send + 'static> Microphone<F> {
    pub fn new(read: F) -> Self {
        Self {
            configured: true,
            alternate: 0,
            read,
        }
    }
}

impl<F: FnMut(&mut [f32]) + Send + 'static> Device for Microphone<F> {
    fn describe(&self) -> UsbDevice {
        UsbDevice {
            speed: 2,
            vendor: VENDOR,
            product: PRODUCT,
            release: 0x100,
            interfaces: vec![(1, 1, 0), (1, 2, 0)],
        }
    }
    fn control(&mut self, s: &Setup, _: &[u8]) -> Option<Vec<u8>> {
        let v = s.value;
        Some(match (s.request_type, s.request, v) {
            (0x80, 6, 0x100) => {
                let mut d = vec![18, 1, 0x10, 1, 0, 0, 0, 64];
                d.extend(VENDOR.to_le_bytes());
                d.extend(PRODUCT.to_le_bytes());
                d.extend([0, 1, 1, 2, 3, 1]);
                d
            }
            (0x80, 6, 0x200) => CONFIG.to_vec(),
            (0x80, 6, 0x300) => vec![4, 3, 9, 4],
            (0x80, 6, 0x301..=0x303) => {
                let text = ["Rubylight", NAME, "RUBYLIGHTMIC01"][(v - 0x301) as usize];
                let mut d = vec![(2 + 2 * text.len()) as u8, 3];
                d.extend(text.encode_utf16().flat_map(u16::to_le_bytes));
                d
            }
            (0x80..=0x82, 0, _) => vec![0, 0],
            (0..=2, 1 | 3 | 5, _) => vec![],
            (0, 9, 0..=1) | (0x23, 3, 4) => {
                self.configured = v != 0;
                self.alternate = 0;
                vec![]
            }
            (0x80, 8, _) => vec![u8::from(self.configured)],
            (1, 11, 0..=1) if s.index == 1 => {
                self.alternate = v as u8;
                vec![]
            }
            (1, 11, 0) if s.index == 0 => vec![],
            (0x81, 10, _) if s.index <= 1 => vec![if s.index == 0 { 0 } else { self.alternate }],
            _ => return None,
        })
    }
    fn interrupt(&mut self, _: u8) -> Option<Vec<u8>> {
        None
    }
    fn iso_layout(&self, ep: u8, input: bool) -> Option<(usize, usize)> {
        (self.configured && ep == 2 && input).then_some((96, 2))
    }
    fn iso(&mut self, ep: u8, input: bool, _: &[u8], length: usize) -> Option<Vec<u8>> {
        self.iso_layout(ep, input)?;
        if length > 96 || !length.is_multiple_of(2) {
            return None;
        }
        let mut frame = [0.; 48];
        let samples = &mut frame[..length / 2];
        (self.read)(samples);
        Some(
            samples
                .iter()
                .flat_map(|x| ((x * 32768.) as i16).to_le_bytes())
                .collect(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn configuration_lengths_and_audio_format() {
        assert_eq!(
            u16::from_le_bytes([CONFIG[2], CONFIG[3]]) as usize,
            CONFIG.len()
        );
        let mut d = CONFIG;
        let mut frames = 0;
        while !d.is_empty() {
            assert_ne!(d[0], 0);
            if d[1] == 5 {
                frames += 1;
                assert_eq!(&d[..9], &[9, 5, 0x82, 13, 96, 0, 1, 0, 0]);
            }
            d = &d[d[0] as usize..];
        }
        assert_eq!(frames, 1);
    }
    #[test]
    fn one_millisecond_mono_saturates_and_zero_fills() {
        let mut mic = Microphone::new(|out| out[..3].copy_from_slice(&[-2., 0.5, 2.]));
        let packet = mic.iso(2, true, &[], 96).unwrap();
        assert_eq!(packet.len(), 96);
        assert_eq!(&packet[..6], &[0, 128, 0, 64, 255, 127]);
        assert!(packet[6..].iter().all(|&b| b == 0));
        assert!(mic.iso(2, true, &[], 97).is_none());
        assert!(mic.iso(2, false, &[], 96).is_none());
        assert!(mic.iso(1, true, &[], 96).is_none());
    }
}
