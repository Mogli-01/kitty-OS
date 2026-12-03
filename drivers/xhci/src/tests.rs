use super::{
    AddressContextError, Capabilities, Error, PortStatus, Usb2Speed, write_usb2_address_context,
};
use kitty_hal::RegisterBlock;

struct Header([u32; 8]);

impl RegisterBlock for Header {
    fn read32(&self, offset: u64) -> Option<u32> {
        assert!(offset.is_multiple_of(4));
        self.0.get(usize::try_from(offset / 4).ok()?).copied()
    }

    fn write32(&self, offset: u64, _: u32) -> Option<()> {
        panic!("unexpected write at {offset:#x}");
    }

    fn read64(&self, offset: u64) -> Option<u64> {
        panic!("unexpected 64-bit read at {offset:#x}");
    }

    fn write64(&self, offset: u64, _: u64) -> Option<()> {
        panic!("unexpected write at {offset:#x}");
    }
}

fn header() -> Header {
    // Capability registers read from BAR0 of QEMU 10.0.13 qemu-xhci on q35.
    Header([
        0x0100_0040, // Interface 1.0 at an operational bank starting at 0x40.
        0x0800_1040, // Eight ports, 16 interrupters, 64 device slots.
        0x0000_000f,
        0,
        0x0008_7001, // 64-bit addresses and 32-byte contexts.
        0x2000,      // Doorbells.
        0x1000,      // Runtime registers.
        0,
    ])
}

#[test]
fn encodes_an_address_context_and_preserves_bytes_outside_it() {
    let mut caps = Capabilities::read(&header(), 0x2104).unwrap();
    let port = PortStatus {
        number: 7,
        connected: true,
        enabled: true,
        speed_id: Some(5),
    };
    let mut context = [0xff; 2113];
    assert_eq!(
        write_usb2_address_context(&caps, port, Usb2Speed::Full, 0x0010_0200, &mut context),
        Ok(1056)
    );
    let mut expected = [0; 1056];
    expected[4] = 3;
    expected[34..36].copy_from_slice(&[0x50, 0x08]);
    expected[38] = 7;
    expected[68..72].copy_from_slice(&[0x26, 0, 8, 0]);
    expected[72..80].copy_from_slice(&0x0010_0201u64.to_le_bytes());
    expected[80] = 8;
    assert_eq!(context[..1056], expected);
    assert!(context[1056..].iter().all(|&byte| byte == 0xff));

    caps.context_bytes = 64;
    assert_eq!(
        write_usb2_address_context(&caps, port, Usb2Speed::High, 0x1_0010_0200, &mut context),
        Ok(2112)
    );
    assert_eq!(&context[66..68], &[0x50, 0x08]);
    assert_eq!(context[70], 7);
    assert_eq!(&context[132..136], &[0x26, 0, 64, 0]);
    assert_eq!(&context[136..144], &0x1_0010_0201u64.to_le_bytes());
    assert_eq!(context[144], 8);
    assert_eq!(context[2112], 0xff);
}

#[test]
fn refuses_an_unusable_port_or_dma_range_before_changing_the_buffer() {
    let mut caps = Capabilities::read(&header(), 0x2104).unwrap();
    caps.supports_64_bit_addresses = false;
    let port = PortStatus {
        number: 1,
        connected: true,
        enabled: true,
        speed_id: Some(2),
    };
    let mut context = [0xff; 1056];
    for (port, ring, bytes, error) in [
        (
            PortStatus {
                enabled: false,
                ..port
            },
            0x1000,
            1056,
            AddressContextError::Port,
        ),
        (
            PortStatus { number: 9, ..port },
            0x1000,
            1056,
            AddressContextError::Port,
        ),
        (
            PortStatus {
                speed_id: Some(16),
                ..port
            },
            0x1000,
            1056,
            AddressContextError::Port,
        ),
        (port, 0, 1056, AddressContextError::RingAddress),
        (port, 0x1008, 1056, AddressContextError::RingAddress),
        (port, 1 << 32, 1056, AddressContextError::RingAddress),
        (port, 0x1000, 1055, AddressContextError::BufferTooSmall),
    ] {
        assert_eq!(
            write_usb2_address_context(&caps, port, Usb2Speed::Low, ring, &mut context[..bytes]),
            Err(error)
        );
        assert_eq!(context, [0xff; 1056]);
    }
}

#[test]
fn decodes_banks_and_context_formats() {
    let mut registers = header();
    assert_eq!(
        Capabilities::read(&registers, 0x2104),
        Ok(Capabilities {
            version: 0x0100,
            max_slots: 64,
            max_ports: 8,
            max_interrupters: 16,
            supports_64_bit_addresses: true,
            context_bytes: 32,
            operational: 0x40..0x4c0,
            runtime: 0x1000..0x1220,
            doorbells: 0x2000..0x2104,
            first_extended: 0x20,
        })
    );
    registers.0[4] = 4;
    registers.0[5] |= 3;
    registers.0[6] |= 31;
    let caps = Capabilities::read(&registers, 0x2104).unwrap();
    assert_eq!(caps.doorbells.start, 0x2000);
    assert_eq!(caps.runtime.start, 0x1000);
    assert_eq!(caps.context_bytes, 64);
    assert!(!caps.supports_64_bit_addresses);
}

#[test]
fn rejects_invalid_versions_lengths_and_counts() {
    let mut registers = header();
    for bad_header in [0x0096_0040, 0x0110_001c, 0x0110_0041, u32::MAX] {
        registers.0[0] = bad_header;
        assert_eq!(
            Capabilities::read(&registers, 0x4000),
            Err(Error::InvalidHeader)
        );
    }
    registers = header();
    for bad_limits in [0x0800_1000, 0x0000_1040, 0x0800_0040, 0x0804_0140] {
        registers.0[1] = bad_limits;
        assert_eq!(
            Capabilities::read(&registers, 0x4000),
            Err(Error::InvalidLimits)
        );
    }
}

#[test]
fn requires_every_advertised_register_to_fit() {
    assert_eq!(
        Capabilities::read(&header(), 0x1f),
        Err(Error::WindowTooSmall)
    );
    assert_eq!(
        Capabilities::read(&header(), 0x2103),
        Err(Error::WindowTooSmall)
    );
    let mut registers = header();
    registers.0[6] = 0xffff_ffe0;
    assert_eq!(
        Capabilities::read(&registers, u32::MAX.into()),
        Err(Error::WindowTooSmall)
    );
}

#[test]
fn rejects_overlapping_register_banks_and_accepts_adjacent_banks() {
    for (doorbell, runtime) in [
        (0x20, 0x1000),
        (0x2000, 0),
        (0x2000, 0x4a0),
        (0x4bc, 0x1000),
        (0x121c, 0x1000),
        (0xf00, 0x1000),
    ] {
        let mut registers = header();
        registers.0[5] = doorbell;
        registers.0[6] = runtime;
        assert_eq!(
            Capabilities::read(&registers, 0x4000),
            Err(Error::OverlappingBanks)
        );
    }
    let mut registers = header();
    registers.0[5] = 0x1220;
    assert!(Capabilities::read(&registers, 0x1324).is_ok());
}

#[test]
fn refuses_missing_mmio_grants() {
    struct Unmapped;

    impl RegisterBlock for Unmapped {
        fn read32(&self, offset: u64) -> Option<u32> {
            assert_eq!(offset, 0);
            None
        }

        fn write32(&self, _: u64, _: u32) -> Option<()> {
            panic!("unexpected write");
        }

        fn read64(&self, _: u64) -> Option<u64> {
            panic!("unexpected 64-bit read");
        }

        fn write64(&self, _: u64, _: u64) -> Option<()> {
            panic!("unexpected write");
        }
    }

    assert_eq!(
        Capabilities::read(&Unmapped, 0x4000),
        Err(Error::RegisterUnavailable(0))
    );
}
