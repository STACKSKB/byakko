//! Nia87 wired, receiver and Bluetooth host-frame encoders.
//! These encode frames only; they do not sample audio or capture a screen.

pub enum Frame {
    Screen([u8; 3]),
    Music([u8; 32]),
}

impl Frame {
    pub fn wired(self) -> [u8; 64] {
        match self {
            Self::Screen(rgb) => screen_report(rgb),
            Self::Music(bands) => music_report(bands),
        }
    }

    /// The Nia87 receiver expects a separate, unchecksummed next-length
    /// command. Music counts packed band bytes, excluding the opcode.
    pub fn receiver(self) -> ([u8; 64], [u8; 64]) {
        let mut length = [0; 64];
        length[0] = 0xfe;
        let payload = match self {
            Self::Screen(rgb) => {
                length[1] = 8;
                screen_report(rgb)
            }
            Self::Music(bands) => {
                length[1] = 16;
                let mut report = [0; 64];
                report[..33].copy_from_slice(&packed_music(bands));
                report
            }
        };
        (length, payload)
    }

    /// Experimental Bluetooth command body. The raw driver request adds
    /// 56 0C before checksum insertion. Only unused music padding is omitted
    /// to fit the existing 64-byte command inside the numbered HID report.
    pub fn bluetooth(self) -> [u8; 64] {
        let mut payload = [0; 64];
        payload[..2].copy_from_slice(&[0x56, 0x0c]);
        match self {
            Self::Screen(rgb) => {
                payload[2] = 0x0e;
                payload[3..6].copy_from_slice(&rgb);
                // Match the captured RGB sample's zero fourth color byte.
                bit7(&mut payload);
            }
            Self::Music(bands) => payload[2..35].copy_from_slice(&packed_music(bands)),
        }
        payload
    }
}

fn packed_music(bands: [u8; 32]) -> [u8; 33] {
    let mut report = [0; 33];
    report[0] = 0x0d;
    // The vendor path overwrites the first half of its original band buffer
    // in place. Preserve the remaining bytes too.
    report[17..].copy_from_slice(&bands[16..]);
    for (byte, &[low, high]) in report[1..17].iter_mut().zip(bands.as_chunks::<2>().0) {
        *byte = low.min(15) | (high.min(15) << 4);
    }
    report
}

/// A screen sample is one RGB pixel, matching the captured Nia87 helper frame.
pub fn screen_report(rgb: [u8; 3]) -> [u8; 64] {
    let mut report = [0; 64];
    report[0] = 0x0e;
    report[1..4].copy_from_slice(&rgb);
    bit7(&mut report);
    report
}

/// Ordinary USB music frame: exactly 32 already-scaled intensity values.
/// This is not the nibble-packed wireless format or an audio transform.
pub fn music_report(intensities: [u8; 32]) -> [u8; 64] {
    let mut report = [0; 64];
    report[0] = 0x0d;
    report[8..40].copy_from_slice(&intensities);
    bit7(&mut report);
    report
}

fn bit7(report: &mut [u8; 64]) {
    report[7] = !report[..7]
        .iter()
        .fold(0u8, |sum, value| sum.wrapping_add(*value));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bluetooth_screen_checksums_the_prefixed_header_inside_the_hid_envelope() {
        let report = crate::nia87::bluetooth::command(&Frame::Screen([1, 2, 3]).bluetooth());
        assert_eq!(
            &report[..10],
            &[6, 0x55, 0x56, 0x0c, 0x0e, 1, 2, 3, 0, 0x89]
        );
        assert_eq!(&report[10..], &[0; 56]);
    }

    #[test]
    fn bluetooth_music_preserves_all_pairs_and_tail_without_a_checksum() {
        let bands = std::array::from_fn(|i| (i % 16) as u8);
        let report = crate::nia87::bluetooth::command(&Frame::Music(bands).bluetooth());
        assert_eq!(&report[..5], &[6, 0x55, 0x56, 0x0c, 0x0d]);
        assert_eq!(
            &report[5..21],
            &[0x10, 0x32, 0x54, 0x76, 0x98, 0xba, 0xdc, 0xfe].repeat(2)
        );
        assert_eq!(&report[21..37], &bands[16..]);
        assert_eq!(&report[37..], &[0; 29]);
    }

    #[test]
    fn receiver_screen_keeps_the_rgb_checksum() {
        let (length, payload) = Frame::Screen([1, 2, 3]).receiver();
        assert_eq!(&length[..2], &[0xfe, 8]);
        assert_eq!(&payload[..8], &[0x0e, 1, 2, 3, 0, 0, 0, 0xeb]);
        assert_eq!(&length[2..], &[0; 62]);
        assert_eq!(&payload[8..], &[0; 56]);
    }

    #[test]
    fn receiver_music_packs_low_first_without_overwriting_band_data_at_byte_seven() {
        let bands = std::array::from_fn(|i| (i % 16) as u8);
        let (length, payload) = Frame::Music(bands).receiver();
        assert_eq!(&length[..2], &[0xfe, 16]);
        assert_eq!(&length[2..], &[0; 62]);
        assert_eq!(payload[0], 0x0d);
        assert_eq!(
            &payload[1..17],
            &[0x10, 0x32, 0x54, 0x76, 0x98, 0xba, 0xdc, 0xfe].repeat(2)
        );
        assert_eq!(&payload[17..33], &bands[16..]);
        assert_eq!(&payload[33..], &[0; 31]);
    }

    #[test]
    fn screen_header_checksum_wraps_without_consuming_pixel_fields() {
        let report = screen_report([223, 223, 223]);
        assert_eq!(&report[..8], &[0x0e, 223, 223, 223, 0, 0, 0, 0x54]);
        assert!(report[8..].iter().all(|byte| *byte == 0));
        assert_eq!(
            report[..8]
                .iter()
                .fold(0u8, |sum, byte| sum.wrapping_add(*byte)),
            255
        );
    }

    #[test]
    fn music_preserves_all_32_bands_and_zero_pads_tail() {
        let bands = std::array::from_fn(|index| index as u8 * 8);
        let report = music_report(bands);
        assert_eq!(&report[..8], &[0x0d, 0, 0, 0, 0, 0, 0, 0xf2]);
        assert_eq!(&report[8..40], &bands);
        assert!(report[40..].iter().all(|byte| *byte == 0));
    }
}
