//! Nia87 physical slots derived from our observed, vendor-default-checked base map.
//! This table is invariant under subsequent key remapping.

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum IdentityError {
    Length(usize),
    Opcode(u8),
    Board(u16),
}
impl std::fmt::Display for IdentityError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Length(length) => write!(f, "Keyboard identity requires 64 bytes, got {length}"),
            Self::Opcode(opcode) => write!(f, "Unrelated keyboard identity response: {opcode:02x}"),
            Self::Board(board) => write!(f, "Unsupported keyboard board ID: {board:04x}"),
        }
    }
}
impl std::error::Error for IdentityError {}

pub fn validate_board_identity(payload: &[u8]) -> Result<(), IdentityError> {
    if payload.len() != 64 {
        return Err(IdentityError::Length(payload.len()));
    }
    if payload[0] != 0x8f {
        return Err(IdentityError::Opcode(payload[0]));
    }
    let board = u16::from_le_bytes([payload[1], payload[2]]);
    if board != 0x095f {
        return Err(IdentityError::Board(board));
    }
    Ok(())
}

/// The active profile selects the base matrix. Preserve both observed values
/// for diagnostic snapshots even when this board cannot be configured.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FirmwareProfile {
    pub firmware: u16,
    pub profile: u8,
}

impl FirmwareProfile {
    pub const SUPPORTED: Self = Self {
        firmware: 0x0100,
        profile: 0,
    };

    pub fn decode(version: &[u8; 64], profile: &[u8; 64]) -> Result<Self, String> {
        if version[0] != 0x80 || profile[0] != 0x85 {
            return Err("Unexpected Nia87 firmware or profile response".into());
        }
        Ok(Self {
            firmware: u16::from_le_bytes([version[1], version[2]]),
            profile: profile[1],
        })
    }

    pub fn validate(self) -> Result<(), String> {
        if self != Self::SUPPORTED {
            return Err(format!(
                "Unsupported Nia87 firmware 0x{:04x}, profile {}. Expected firmware 0x{:04x}, profile {}.",
                self.firmware,
                self.profile,
                Self::SUPPORTED.firmware,
                Self::SUPPORTED.profile
            ));
        }
        Ok(())
    }
}

pub fn slot_for_usage(usage: u8) -> Option<usize> {
    match usage {
        0x29 => Some(0),
        0x35 => Some(1),
        0x2b => Some(2),
        0x39 => Some(3),
        0xe1 => Some(4),
        0xe0 => Some(5),
        0x1e => Some(7),
        0x14 => Some(8),
        0x04 => Some(9),
        0x64 => Some(10),
        0x3a => Some(12),
        0x1f => Some(13),
        0x1a => Some(14),
        0x16 => Some(15),
        0x1d => Some(16),
        0xe3 => Some(17),
        0x3b => Some(18),
        0x20 => Some(19),
        0x08 => Some(20),
        0x07 => Some(21),
        0x1b => Some(22),
        0xe2 => Some(23),
        0x3c => Some(24),
        0x21 => Some(25),
        0x15 => Some(26),
        0x09 => Some(27),
        0x06 => Some(28),
        0x3d => Some(30),
        0x22 => Some(31),
        0x17 => Some(32),
        0x0a => Some(33),
        0x19 => Some(34),
        0x3e => Some(36),
        0x23 => Some(37),
        0x1c => Some(38),
        0x0b => Some(39),
        0x05 => Some(40),
        0x2c => Some(41),
        0x3f => Some(42),
        0x24 => Some(43),
        0x18 => Some(44),
        0x0d => Some(45),
        0x11 => Some(46),
        0x40 => Some(48),
        0x25 => Some(49),
        0x0c => Some(50),
        0x0e => Some(51),
        0x10 => Some(52),
        0xe6 => Some(53),
        0x41 => Some(54),
        0x26 => Some(55),
        0x12 => Some(56),
        0x0f => Some(57),
        0x36 => Some(58),
        0x42 => Some(60),
        0x27 => Some(61),
        0x13 => Some(62),
        0x33 => Some(63),
        0x37 => Some(64),
        0x65 => Some(65),
        0x43 => Some(66),
        0x2d => Some(67),
        0x2f => Some(68),
        0x34 => Some(69),
        0x38 => Some(70),
        0xe4 => Some(71),
        0x44 => Some(72),
        0x2e => Some(73),
        0x30 => Some(74),
        0x32 => Some(75),
        0xe5 => Some(76),
        0x50 => Some(77),
        0x45 => Some(78),
        0x2a => Some(79),
        0x31 => Some(80),
        0x28 => Some(81),
        0x52 => Some(82),
        0x51 => Some(83),
        0x46 => Some(84),
        0x49 => Some(85),
        0x4c => Some(86),
        0x4a => Some(87),
        0x4d => Some(88),
        0x4f => Some(89),
        0x47 => Some(90),
        0x48 => Some(91),
        0x4b => Some(92),
        0x4e => Some(93),
        0xff => Some(59), // Physical Fn, not a HID usage.
        _ => None,
    }
}

/// Writable picture slots for the observed physical Nia87 layout. Other
/// matrix entries are retained in snapshots but are not editable colors.
pub fn physical_slot_mask() -> [bool; 128] {
    let mut mask = [false; 128];
    for key in super::layout::nia87_keys() {
        if let Some(slot) = slot_for_usage(key.usage) {
            mask[slot] = true;
        }
    }
    mask
}

/// Ordinary keymap slots in the observed default matrix. The ANSI drawing
/// omits two ISO positions, while its physical Fn key has a special binding
/// that is preserved but not offered as an ordinary remap target.
pub fn writable_keymap_slot_mask() -> [bool; 128] {
    let mut mask = physical_slot_mask();
    mask[59] = false; // Fn
    mask[10] = true; // Non-US backslash
    mask[75] = true; // Non-US hash
    mask
}

/// Official “System Key” positions plus Fn+Esc, protected by the user's
/// pre-alpha policy because it is the factory-reset combination.
pub const FN_SYSTEM_SLOTS: [usize; 21] = [
    0, 1, 7, 13, 19, 25, 79, 85, 86, 16, 22, 28, 34, 76, 82, 17, 59, 71, 77, 83, 89,
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identity_requires_both_matching_replies_and_preserves_unknown_values() {
        let mut version = [0; 64];
        version[..3].copy_from_slice(&[0x80, 0x00, 0x01]);
        let mut profile = [0; 64];
        profile[0] = 0x85;
        let observed = FirmwareProfile::decode(&version, &profile).unwrap();
        assert_eq!(observed, FirmwareProfile::SUPPORTED);
        assert!(observed.validate().is_ok());
        assert!(FirmwareProfile::decode(&profile, &profile).is_err());
        assert!(FirmwareProfile::decode(&version, &version).is_err());
        version[1] = 0x23;
        profile[1] = 7;
        let unknown = FirmwareProfile::decode(&version, &profile).unwrap();
        assert_eq!(unknown.firmware, 0x0123);
        assert_eq!(unknown.profile, 7);
        assert!(unknown.validate().is_err());
    }

    #[test]
    fn keymap_mask_preserves_iso_positions_but_protects_fn_and_empty_slots() {
        let mask = writable_keymap_slot_mask();
        assert_eq!(mask.iter().filter(|&&writable| writable).count(), 88);
        assert!(mask[10] && mask[75] && mask[42]);
        assert!(!mask[6] && !mask[59] && !mask[94] && !mask[126]);
    }
}
