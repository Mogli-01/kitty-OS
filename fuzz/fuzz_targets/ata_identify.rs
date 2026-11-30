#![no_main]

use kitty_ahci::Identify;
use libfuzzer_sys::fuzz_target;

fn exercise(bytes: &[u8], input: &[u8]) {
    let Ok(drive) = Identify::parse(bytes) else {
        return;
    };
    assert!(matches!(drive.sector_bytes(), 512 | 1024 | 2048 | 4096));
    assert!((1..=1u64 << 48).contains(&drive.sector_count()));
    assert!(drive.read_dma_ext(drive.sector_count() - 1, 1).is_ok());
    assert!(drive.read_dma_ext(drive.sector_count(), 1).is_err());
    assert!(drive.read_dma_ext(0, 0).is_err());
    let mut address = [0; 8];
    for (out, byte) in address.iter_mut().zip(input.iter()) {
        *out = *byte;
    }
    let first = u64::from_le_bytes(address);
    let count = u16::from_le_bytes([
        input.first().copied().unwrap_or(1),
        input.get(1).copied().unwrap_or(0),
    ]);
    if let Ok(fis) = drive.read_dma_ext(first, count) {
        assert_eq!(&fis[..4], &[0x27, 0x80, 0x25, 0]);
        assert_eq!(fis[7], 0x40);
        let encoded = u64::from_le_bytes([fis[4], fis[5], fis[6], fis[8], fis[9], fis[10], 0, 0]);
        assert_eq!(encoded, first);
        assert_eq!(u16::from_le_bytes([fis[12], fis[13]]), count);
        assert!(count > 0 && first + u64::from(count) <= drive.sector_count());
        assert!(fis[14..].iter().all(|byte| *byte == 0));
    }
}

fuzz_target!(|input: &[u8]| {
    exercise(input, input);
    let mut bytes = [0; 512];
    bytes[98..100].copy_from_slice(&0x0300u16.to_le_bytes());
    bytes[166..168].copy_from_slice(&0x4400u16.to_le_bytes());
    bytes[200..208].copy_from_slice(&4096u64.to_le_bytes());
    bytes[212..214].copy_from_slice(&0x4000u16.to_le_bytes());
    let selector = input.first().copied().unwrap_or(0);
    let start = match selector % 6 {
        0 => 0,
        1 => 98,
        2 => 166,
        3 => 200,
        4 => 212,
        _ => 234,
    };
    for (out, byte) in bytes[start..].iter_mut().zip(input.iter().skip(1)) {
        *out = *byte;
    }
    if selector & 0x80 != 0 {
        bytes[510] = 0xA5;
        bytes[511] = 0;
        bytes[511] = 0u8.wrapping_sub(bytes.iter().fold(0u8, |sum, byte| sum.wrapping_add(*byte)));
    }
    exercise(&bytes, input);
});
