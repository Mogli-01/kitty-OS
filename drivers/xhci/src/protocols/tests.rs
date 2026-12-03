use super::*;

const USB: u32 = u32::from_le_bytes(*b"USB ");
const WINDOW: u64 = 0x4000;
const SAMPLE: [u32; 8] = [0x0301_0402, USB, 0x0201, 3, 0x0200_0002, USB, 0x0303, 5];

struct Controller([u32; 8]);

impl RegisterBlock for Controller {
    fn read32(&self, offset: u64) -> Option<u32> {
        Some(match offset {
            0x00 => 0x0100_0040,
            0x04 => 0x0500_1040,
            0x10 => 0x0008_0001,
            0x14 => 0x2000,
            0x18 => 0x1000,
            0x20..0x40 if offset.is_multiple_of(4) => self.0[((offset - 0x20) / 4) as usize],
            _ => panic!("unexpected register read at {offset:#x}"),
        })
    }

    fn write32(&self, offset: u64, _: u32) -> Option<()> {
        panic!("unexpected MMIO write at {offset:#x}");
    }

    fn read64(&self, _: u64) -> Option<u64> {
        panic!("unexpected 64-bit MMIO read");
    }

    fn write64(&self, offset: u64, _: u64) -> Option<()> {
        panic!("unexpected MMIO write at {offset:#x}");
    }
}

#[test]
fn assigns_protocols_and_slot_types_by_port_number() {
    let map = PortProtocols::read(&Controller(SAMPLE), WINDOW).unwrap();
    assert_eq!(map.for_port(0), None);
    for (ports, major, minor, slot_type) in [(1..=2, 3, 1, 3), (3..=5, 2, 0, 5)] {
        for port in ports {
            assert_eq!(
                map.for_port(port),
                Some(PortProtocol {
                    name: *b"USB ",
                    major,
                    minor,
                    slot_type,
                })
            );
        }
    }
    assert_eq!(map.for_port(6), None);
    assert_eq!(map.usb2_speed(1, 1), None);
    assert_eq!(map.usb2_speed(3, 1), Some(Usb2Speed::Full));
    assert_eq!(map.usb2_speed(3, 2), Some(Usb2Speed::Low));
    assert_eq!(map.usb2_speed(3, 3), Some(Usb2Speed::High));
    assert_eq!(map.usb2_speed(3, 16), None);
}

#[test]
fn interprets_custom_usb2_speed_ids_without_falling_back_to_defaults() {
    let mut registers = Controller([
        0x0200_0002,
        USB,
        0x3000_0301,
        0,
        (1500 << 16) | (1 << 4) | 7,
        (12 << 16) | (2 << 4) | 8,
        (480 << 16) | (2 << 4) | 9,
        0,
    ]);
    let map = PortProtocols::read(&registers, WINDOW).unwrap();
    assert_eq!(map.usb2_speed(1, 1), None);
    assert_eq!(map.usb2_speed(1, 7), Some(Usb2Speed::Low));
    assert_eq!(map.usb2_speed(2, 8), Some(Usb2Speed::Full));
    assert_eq!(map.usb2_speed(3, 9), Some(Usb2Speed::High));
    assert_eq!(map.usb2_speed(4, 9), None);
    registers.0[6] = (registers.0[6] & !0xf) | 8;
    assert_eq!(
        PortProtocols::read(&registers, WINDOW).err(),
        Some(ProtocolError::InvalidUsb2SpeedId(8))
    );
}

#[test]
fn rejects_zero_out_of_range_and_overlapping_ports() {
    for (range, error) in [
        (
            0x0200,
            ProtocolError::InvalidPortRange { first: 0, count: 2 },
        ),
        (
            0x0003,
            ProtocolError::InvalidPortRange { first: 3, count: 0 },
        ),
        (
            0x0403,
            ProtocolError::InvalidPortRange { first: 3, count: 4 },
        ),
        (0x0302, ProtocolError::OverlappingPort(2)),
    ] {
        let mut registers = Controller(SAMPLE);
        registers.0[6] = range;
        assert_eq!(PortProtocols::read(&registers, WINDOW).err(), Some(error));
    }
}

#[test]
fn validates_payload_before_using_it() {
    let mut registers = Controller(SAMPLE);
    registers.0[0] = 0x0301_0302;
    assert_eq!(
        PortProtocols::read(&registers, WINDOW).err(),
        Some(ProtocolError::Extended(ExtendedError::InvalidOffset(0x2c)))
    );
    registers.0[0] = SAMPLE[0];
    registers.0[2] |= 1 << 28;
    assert_eq!(
        PortProtocols::read(&registers, WINDOW).err(),
        Some(ProtocolError::Extended(ExtendedError::InvalidOffset(0x30)))
    );
    registers.0[2] = SAMPLE[2];
    registers.0[6] |= 1 << 28;
    assert_eq!(
        PortProtocols::read(&registers, WINDOW).err(),
        Some(ProtocolError::Extended(ExtendedError::InvalidOffset(0x30)))
    );
}
