//! Decode a grant record after the syscall has copied it into kernel memory.

pub(crate) fn decode_grant(bytes: &[u8; 16]) -> Option<[u32; 3]> {
    let words = bytes.as_chunks::<4>().0;
    let reserved = u32::from_le_bytes(words[3]);
    (reserved == 0).then(|| core::array::from_fn(|index| u32::from_le_bytes(words[index])))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_three_little_endian_words_and_checks_the_reserved_word() {
        let mut record = [
            0x44, 0x33, 0x22, 0x11, 0x88, 0x77, 0x66, 0x55, 0x04, 0x03, 0x02, 0x01, 0, 0, 0, 0,
        ];
        assert_eq!(
            decode_grant(&record),
            Some([0x1122_3344, 0x5566_7788, 0x0102_0304])
        );
        for reserved in 12..16 {
            record[reserved] = 1;
            assert_eq!(decode_grant(&record), None);
            record[reserved] = 0;
        }
    }
}
