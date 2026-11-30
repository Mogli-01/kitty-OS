//! Bounded offsets for the twelve-byte conventional MSI-X capability.

pub fn registers(cap: u8) -> Option<[u8; 3]> {
    if cap < 0x40 || cap & 3 != 0 {
        return None;
    }
    Some([cap, cap.checked_add(4)?, cap.checked_add(8)?])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_the_last_complete_capability_and_refuses_truncated_tail_offsets() {
        assert_eq!(registers(0x40), Some([0x40, 0x44, 0x48]));
        assert_eq!(registers(0xF4), Some([0xF4, 0xF8, 0xFC]));
        for cap in [0, 0x3C, 0x41, 0xF5, 0xF8, 0xFC, 0xFF] {
            assert_eq!(registers(cap), None);
        }
    }

    #[test]
    fn every_accepted_register_fits_a_complete_dword_inside_conventional_space() {
        for cap in u8::MIN..=u8::MAX {
            if let Some(offsets) = registers(cap) {
                assert!(
                    offsets
                        .iter()
                        .all(|offset| *offset >= 0x40 && offset & 3 == 0)
                );
                assert!(offsets.iter().all(|offset| u16::from(*offset) + 4 <= 256));
                assert_eq!(
                    offsets.map(u16::from),
                    [u16::from(cap), u16::from(cap) + 4, u16::from(cap) + 8]
                );
            }
        }
    }
}
