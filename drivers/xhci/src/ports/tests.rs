use super::*;
use core::cell::Cell;

struct Controller {
    usb_status: u32,
    port_status: [u32; 3],
    visited: Cell<usize>,
}

impl RegisterBlock for Controller {
    fn read32(&self, offset: u64) -> Option<u32> {
        Some(match offset {
            0x00 => 0x0100_0040,
            0x04 => 0x0300_1040,
            0x10 => 1,
            0x14 => 0x2000,
            0x18 => 0x1000,
            0x44 => self.usb_status,
            0x440 | 0x450 | 0x460 => {
                let index = ((offset - 0x440) / 16) as usize;
                assert_eq!(self.visited.get(), index);
                self.visited.set(index + 1);
                self.port_status[index]
            }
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
fn scans_only_implemented_ports_and_keeps_speed_ids_raw() {
    let controller = Controller {
        usb_status: 0,
        port_status: [
            CONNECTED | ENABLED | (7 << SPEED_SHIFT) | (1 << 17),
            3 << SPEED_SHIFT,
            CONNECTED,
        ],
        visited: Cell::new(0),
    };
    let mut samples = [None; 3];
    assert_eq!(
        scan_ports(&controller, 0x4000, |sample| {
            samples[usize::from(sample.number - 1)] = Some(sample);
        }),
        Ok(())
    );
    assert_eq!(controller.visited.get(), 3);
    assert_eq!(
        samples,
        [
            Some(PortStatus {
                number: 1,
                connected: true,
                enabled: true,
                speed_id: Some(7),
            }),
            Some(PortStatus {
                number: 2,
                connected: false,
                enabled: false,
                speed_id: None,
            }),
            Some(PortStatus {
                number: 3,
                connected: true,
                enabled: false,
                speed_id: None,
            }),
        ]
    );
}

#[test]
fn stops_on_unavailable_controller_or_port() {
    let mut controller = Controller {
        usb_status: NOT_READY,
        port_status: [0, u32::MAX, 0],
        visited: Cell::new(0),
    };
    assert_eq!(
        scan_ports(&controller, 0x4000, |_| panic!("unexpected sample")),
        Err(PortError::ControllerUnavailable)
    );
    assert_eq!(controller.visited.get(), 0);

    controller.usb_status = 0;
    assert_eq!(
        scan_ports(&controller, 0x4000, |sample| assert_eq!(sample.number, 1)),
        Err(PortError::RegisterUnavailable(0x450))
    );
    assert_eq!(controller.visited.get(), 2);
}

const PORTSC: u64 = 0x440;

struct ResetPort {
    bits: Cell<u32>,
    writes: Cell<[Option<u32>; 3]>,
}

impl RegisterBlock for ResetPort {
    fn read32(&self, offset: u64) -> Option<u32> {
        assert_eq!(offset, PORTSC);
        Some(self.bits.get())
    }

    fn write32(&self, offset: u64, value: u32) -> Option<()> {
        assert_eq!(offset, PORTSC);
        let mut writes = self.writes.get();
        let index = writes.iter().position(Option::is_none).unwrap();
        writes[index] = Some(value);
        self.writes.set(writes);
        let bits = self.bits.get() & !(value & ALL_CHANGES);
        self.bits.set(bits | (value & RESET));
        Some(())
    }

    fn read64(&self, _: u64) -> Option<u64> {
        panic!("unexpected 64-bit MMIO read");
    }

    fn write64(&self, _: u64, _: u64) -> Option<()> {
        panic!("unexpected 64-bit MMIO write");
    }
}

#[test]
fn resets_only_after_clearing_old_notifications_and_waits_for_a_new_event() {
    const SETTINGS: u32 = POWERED | (1 << 14) | (1 << 27);
    let port = ResetPort {
        bits: Cell::new(SETTINGS | CONNECTED | ENABLED | CONNECT_CHANGE | RESET_CHANGE),
        writes: Cell::new([None; 3]),
    };
    assert_eq!(begin_reset(&port, PORTSC), Ok(()));
    assert_eq!(
        port.writes.get(),
        [
            Some(SETTINGS | CONNECT_CHANGE | RESET_CHANGE),
            Some(SETTINGS | RESET),
            None
        ]
    );
    assert_eq!(check_reset(&port, PORTSC, 1, true), Ok(None));

    port.bits
        .set(SETTINGS | CONNECTED | ENABLED | RESET_CHANGE | (1 << SPEED_SHIFT));
    assert_eq!(check_reset(&port, PORTSC, 1, false), Ok(None));
    assert_eq!(port.writes.get()[2], None);
    assert_eq!(
        check_reset(&port, PORTSC, 1, true),
        Ok(Some(PortStatus {
            number: 1,
            connected: true,
            enabled: true,
            speed_id: Some(1),
        }))
    );
    assert_eq!(port.writes.get()[2], Some(SETTINGS | RESET_CHANGE));
}

#[test]
fn refuses_unavailable_busy_or_changed_ports_without_writes() {
    let port = ResetPort {
        bits: Cell::new(0),
        writes: Cell::new([None; 3]),
    };
    for (bits, expected) in [
        (POWERED, PortError::Unavailable),
        (CONNECTED, PortError::Unavailable),
        (CONNECTED | POWERED | OVER_CURRENT, PortError::Unavailable),
        (CONNECTED | POWERED | WARM_RESET, PortError::Changed),
        (CONNECTED | POWERED | (1 << 20), PortError::Changed),
    ] {
        port.bits.set(bits);
        assert_eq!(begin_reset(&port, PORTSC), Err(expected));
    }
    port.bits
        .set(CONNECTED | POWERED | CONNECT_CHANGE | RESET_CHANGE);
    assert_eq!(check_reset(&port, PORTSC, 1, true), Err(PortError::Changed));
    port.bits.set(CONNECTED | POWERED | RESET_CHANGE);
    assert_eq!(
        check_reset(&port, PORTSC, 1, true),
        Err(PortError::ResetFailed)
    );
    assert_eq!(port.writes.get(), [None; 3]);
}
