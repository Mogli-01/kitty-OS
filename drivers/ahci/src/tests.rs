use super::*;

fn put(bytes: &mut [u8; 512], word: usize, value: u16) {
    bytes[word * 2..word * 2 + 2].copy_from_slice(&value.to_le_bytes());
}

fn identify(sectors: u64, sector_bytes: u32) -> [u8; 512] {
    let mut bytes = [0; 512];
    put(&mut bytes, 49, 0x0300);
    put(&mut bytes, 83, 0x4400);
    for index in 0..4 {
        put(&mut bytes, 100 + index, (sectors >> (16 * index)) as u16);
    }
    put(
        &mut bytes,
        106,
        if sector_bytes == 512 { 0x4000 } else { 0x5000 },
    );
    put(&mut bytes, 117, (sector_bytes / 2) as u16);
    bytes
}

#[test]
fn accepts_bounded_lba48_geometry_and_all_supported_logical_sector_sizes() {
    for size in [512, 1024, 2048, 4096] {
        let drive = Identify::parse(&identify(0x1234_5678_9ABC, size)).unwrap();
        assert_eq!(drive.sector_count(), 0x1234_5678_9ABC);
        assert_eq!(drive.sector_bytes(), size);
    }
    let mut legacy = identify(4096, 512);
    put(&mut legacy, 106, 0);
    assert_eq!(Identify::parse(&legacy).unwrap().sector_bytes(), 512);
}

#[test]
fn checks_length_packet_type_dma_lba_and_the_lba48_validity_bits() {
    let bytes = identify(4096, 512);
    for length in [0, 1, 510, 511] {
        assert_eq!(Identify::parse(&bytes[..length]), Err(Error::Length));
    }
    assert_eq!(Identify::parse(&[0; 513]), Err(Error::Length));
    for (word, value, error) in [
        (0, 0x8000, Error::PacketDevice),
        (49, 0x0200, Error::UnsupportedCommands),
        (49, 0x0100, Error::UnsupportedCommands),
        (83, 0x0400, Error::UnsupportedCommands),
        (83, 0xC400, Error::UnsupportedCommands),
        (83, 0x4000, Error::UnsupportedCommands),
    ] {
        let mut bad = bytes;
        put(&mut bad, word, value);
        assert_eq!(Identify::parse(&bad), Err(error));
    }
}

#[test]
fn refuses_zero_or_unaddressable_capacities_and_ambiguous_sector_geometry() {
    for sectors in [0, LBA_LIMIT + 1, u64::MAX] {
        assert_eq!(
            Identify::parse(&identify(sectors, 512)),
            Err(Error::Capacity)
        );
    }
    assert_eq!(
        Identify::parse(&identify(LBA_LIMIT, 4096))
            .unwrap()
            .sector_count(),
        LBA_LIMIT
    );
    for (geometry, words, high) in [
        (0x1000, 256, 0),
        (0xFFFF, 256, 0),
        (0x5000, 0, 0),
        (0x5000, 256, 0),
        (0x5000, 257, 0),
        (0x5000, 4096, 0),
        (0x5000, 0, 0x8000),
    ] {
        let mut bytes = identify(4096, 512);
        put(&mut bytes, 106, geometry);
        put(&mut bytes, 117, words);
        put(&mut bytes, 118, high);
        assert_eq!(Identify::parse(&bytes), Err(Error::SectorSize));
    }
}

#[test]
fn checks_optional_integrity_checksum_including_geometry_bytes() {
    let mut bytes = identify(4096, 512);
    bytes[510] = 0xA5;
    bytes[511] = 0u8.wrapping_sub(bytes.iter().fold(0u8, |sum, byte| sum.wrapping_add(*byte)));
    assert!(Identify::parse(&bytes).is_ok());
    bytes[200] ^= 1;
    assert_eq!(Identify::parse(&bytes), Err(Error::Checksum));
}

#[test]
fn encodes_only_read_dma_ext_with_all_six_lba_bytes_and_bounded_counts() {
    let drive = Identify::parse(&identify(LBA_LIMIT, 512)).unwrap();
    assert_eq!(
        drive.read_dma_ext(0x1234_5678_9ABC, 0x4321),
        Ok([
            0x27, 0x80, 0x25, 0, 0xBC, 0x9A, 0x78, 0x40, 0x56, 0x34, 0x12, 0, 0x21, 0x43, 0, 0, 0,
            0, 0, 0
        ])
    );
    assert!(drive.read_dma_ext(LBA_LIMIT - 1, 1).is_ok());
    for (first, count) in [(0, 0), (LBA_LIMIT, 1), (LBA_LIMIT - 1, 2), (u64::MAX, 1)] {
        assert_eq!(drive.read_dma_ext(first, count), Err(Error::Bounds));
    }
    let small = Identify::parse(&identify(10, 512)).unwrap();
    assert!(small.read_dma_ext(1, 9).is_ok());
    assert_eq!(small.read_dma_ext(1, 10), Err(Error::Bounds));
}
