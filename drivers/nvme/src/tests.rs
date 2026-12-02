use super::*;

fn identify() -> [u8; IDENTIFY_BYTES] {
    let mut bytes = [0; IDENTIFY_BYTES];
    bytes[..8].copy_from_slice(&0x0102_0304_0506u64.to_le_bytes());
    bytes[8..16].copy_from_slice(&1500u64.to_le_bytes());
    bytes[16..24].copy_from_slice(&1234u64.to_le_bytes());
    format(&mut bytes, 0, 0, 9);
    bytes
}

fn format(bytes: &mut [u8; IDENTIFY_BYTES], index: usize, metadata: u16, exponent: u8) {
    let at = FORMAT_TABLE + index * FORMAT_BYTES;
    let [low, high] = metadata.to_le_bytes();
    bytes[at..at + 4].copy_from_slice(&[low, high, exponent, 0]);
}

#[test]
fn uses_namespace_size_for_thin_provisioned_storage() {
    let namespace = Namespace::from_identify(&identify()).unwrap();
    assert_eq!(namespace.sector_count(), 0x0102_0304_0506);
    assert_eq!(namespace.sector_bytes(), 512);
}

#[test]
fn selects_legacy_and_extended_lba_formats() {
    let mut bytes = identify();
    bytes[25] = 15;
    bytes[26] = 0x7f; // High index and metadata mode bits are immaterial.
    format(&mut bytes, 15, 0, 10);
    assert_eq!(
        Namespace::from_identify(&bytes).unwrap().sector_bytes(),
        1024
    );

    bytes[26] = 0x6f;
    bytes[82] = 48; // Formats 16 through 63 have unique attributes.
    format(&mut bytes, 63, 0, 12);
    assert_eq!(
        Namespace::from_identify(&bytes).unwrap().sector_bytes(),
        4096
    );
}

#[test]
fn rejects_truncated_and_inconsistent_namespace_capacity() {
    let mut bytes = identify();
    assert_eq!(
        Namespace::from_identify(&bytes[..IDENTIFY_BYTES - 1]),
        Err(NamespaceError::Length)
    );
    assert_eq!(
        Namespace::from_identify(&[0; IDENTIFY_BYTES + 1]),
        Err(NamespaceError::Length)
    );
    assert_eq!(
        Namespace::from_identify(&[0; IDENTIFY_BYTES]),
        Err(NamespaceError::Capacity)
    );
    bytes[..8].copy_from_slice(&1499u64.to_le_bytes());
    assert_eq!(
        Namespace::from_identify(&bytes),
        Err(NamespaceError::Capacity)
    );
    bytes[..8].copy_from_slice(&2000u64.to_le_bytes());
    bytes[16..24].copy_from_slice(&1501u64.to_le_bytes());
    assert_eq!(
        Namespace::from_identify(&bytes),
        Err(NamespaceError::Capacity)
    );
    bytes[16..24].copy_from_slice(&1234u64.to_le_bytes());
    bytes[..8].copy_from_slice(&u64::MAX.to_le_bytes());
    assert_eq!(
        Namespace::from_identify(&bytes),
        Err(NamespaceError::Capacity)
    );
}

#[test]
fn rejects_indices_outside_the_advertised_format_table() {
    let mut bytes = identify();
    for (count, unique, selected) in [
        (0, 0, 1),
        (64, 0, 0),
        (63, 1, 0),
        (15, 1, 0x21),
        (0, 0, 0x80),
    ] {
        bytes[25] = count;
        bytes[26] = selected;
        bytes[82] = unique;
        assert_eq!(
            Namespace::from_identify(&bytes),
            Err(NamespaceError::Format)
        );
    }
}

#[test]
fn requires_an_available_plain_data_format_supported_by_the_vfs() {
    let mut bytes = identify();
    for exponent in [0, 8, 13, u8::MAX] {
        format(&mut bytes, 0, 0, exponent);
        assert_eq!(
            Namespace::from_identify(&bytes),
            Err(NamespaceError::SectorSize)
        );
    }
    for mode in [0, 0x10] {
        bytes[26] = mode;
        format(&mut bytes, 0, 8, 12);
        assert_eq!(
            Namespace::from_identify(&bytes),
            Err(NamespaceError::Metadata)
        );
    }
    format(&mut bytes, 0, 0, 12);
    bytes[29] = 1;
    assert_eq!(
        Namespace::from_identify(&bytes),
        Err(NamespaceError::Protection)
    );
}
