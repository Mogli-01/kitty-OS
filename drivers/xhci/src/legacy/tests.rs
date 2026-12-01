use core::cell::Cell;

use super::*;

const LEGACY: u64 = 0x28;
const CONTROL: u64 = 0x2c;
const RESERVED: u32 = 0x0002_0022;
const ENABLES: u32 = 0x0000_e011;
const WINDOW: u64 = 0x4000;

struct Controller<'a> {
    start: u64,
    entries: &'a [(u64, u32)],
    ownership: Cell<u32>,
    release_after: Option<u32>,
    ownership_reads: Cell<u32>,
    request: Cell<Option<u8>>,
    control: Cell<Option<u32>>,
    smi_stuck: bool,
}

impl<'a> Controller<'a> {
    fn new(start: u64, entries: &'a [(u64, u32)]) -> Self {
        Self {
            start,
            entries,
            ownership: Cell::new(1 | BIOS_OWNED),
            release_after: Some(2),
            ownership_reads: Cell::new(0),
            request: Cell::new(None),
            control: Cell::new(None),
            smi_stuck: false,
        }
    }

    fn assert_read_only(&self) {
        assert_eq!(self.request.get(), None);
        assert_eq!(self.control.get(), None);
    }
}

impl RegisterBlock for Controller<'_> {
    fn read32(&self, offset: u64) -> Option<u32> {
        assert!(offset.is_multiple_of(4));
        match offset {
            0x00 => Some(0x0100_0040),
            0x04 => Some(0x0800_1040),
            0x10 => Some(((self.start as u32 / 4) << 16) | 1),
            0x14 => Some(0x2000),
            0x18 => Some(0x1000),
            LEGACY => {
                if self.request.get().is_some() {
                    let reads = self.ownership_reads.get() + 1;
                    self.ownership_reads.set(reads);
                    if self.release_after == Some(reads) {
                        self.ownership.set(self.ownership.get() & !BIOS_OWNED);
                    }
                }
                Some(self.ownership.get())
            }
            CONTROL if self.control.get().is_none() || self.smi_stuck => {
                Some(RESERVED | ENABLES | (1 << 30))
            }
            CONTROL => Some(RESERVED),
            _ => self
                .entries
                .iter()
                .find_map(|&(at, value)| (at == offset).then_some(value)),
        }
    }

    fn write32(&self, offset: u64, value: u32) -> Option<()> {
        assert_eq!(offset, CONTROL);
        assert_eq!(self.ownership.get() & (BIOS_OWNED | OS_OWNED), OS_OWNED);
        assert!(self.control.replace(Some(value)).is_none());
        Some(())
    }

    fn write8(&self, offset: u64, value: u8) -> Option<()> {
        assert_eq!(offset, LEGACY + 3);
        assert!(self.request.replace(Some(value)).is_none());
        let mut ownership = self.ownership.get() & 0x00ff_ffff;
        if self.release_after == Some(0) {
            ownership &= !BIOS_OWNED;
        }
        self.ownership.set(ownership | (u32::from(value) << 24));
        Some(())
    }

    fn read64(&self, _: u64) -> Option<u64> {
        panic!("unexpected 64-bit read");
    }

    fn write64(&self, _: u64, _: u64) -> Option<()> {
        panic!("unexpected 64-bit write");
    }
}

#[test]
fn controllers_without_legacy_support_require_no_writes() {
    for controller in [
        Controller::new(0, &[]),
        Controller::new(0x20, &[(0x20, 0x0402), (0x30, 2)]),
    ] {
        assert_eq!(
            take_ownership(&controller, WINDOW, 2),
            Ok(Handoff::NotRequired)
        );
        controller.assert_read_only();
    }
}

#[test]
fn waits_for_bios_release_before_disabling_smis() {
    let controller = Controller::new(0x20, &[(0x20, 0x0202)]);
    assert_eq!(
        take_ownership(&controller, WINDOW, 2),
        Ok(Handoff::Acquired)
    );
    assert_eq!(controller.request.get(), Some(1));
    assert_eq!(controller.ownership_reads.get(), 2);
    assert_eq!(controller.control.get(), Some(RESERVED | 0xe000_0000));
}

#[test]
fn requesting_ownership_preserves_a_concurrent_firmware_release() {
    let mut controller = Controller::new(LEGACY, &[]);
    controller.ownership.set(0x8000_0001 | BIOS_OWNED);
    controller.release_after = Some(0);
    assert_eq!(
        take_ownership(&controller, WINDOW, 1),
        Ok(Handoff::Acquired)
    );
    assert_eq!(controller.request.get(), Some(0x81));
    assert_eq!(controller.ownership.get() & BIOS_OWNED, 0);
}

#[test]
fn an_already_owned_controller_does_not_repeat_the_request() {
    let controller = Controller::new(LEGACY, &[]);
    controller.ownership.set(1 | OS_OWNED);
    assert_eq!(
        take_ownership(&controller, WINDOW, 1),
        Ok(Handoff::Acquired)
    );
    assert_eq!(controller.request.get(), None);
    assert_eq!(controller.control.get(), Some(RESERVED | 0xe000_0000));
}

#[test]
fn timeout_does_not_force_release_or_change_smi_controls() {
    let mut controller = Controller::new(LEGACY, &[]);
    assert_eq!(
        take_ownership(&controller, WINDOW, 0),
        Err(HandoffError::OwnershipTimeout)
    );
    controller.assert_read_only();
    controller.release_after = None;
    assert_eq!(
        take_ownership(&controller, WINDOW, 3),
        Err(HandoffError::OwnershipTimeout)
    );
    assert_eq!(controller.ownership_reads.get(), 3);
    assert_ne!(controller.ownership.get() & BIOS_OWNED, 0);
    assert_eq!(controller.control.get(), None);
}

#[test]
fn an_ignored_smi_disable_fails_the_handoff() {
    let mut controller = Controller::new(LEGACY, &[]);
    controller.ownership.set(1 | OS_OWNED);
    controller.smi_stuck = true;
    assert_eq!(
        take_ownership(&controller, WINDOW, 1),
        Err(HandoffError::SmiStillEnabled)
    );
}

#[test]
fn validates_the_whole_chain_before_writing() {
    for (options, error) in [
        (0x0100, HandoffError::InvalidCapabilityId(LEGACY)),
        (0x0101, HandoffError::InvalidOffset(CONTROL)),
        (0x0201, HandoffError::DuplicateLegacy),
        (0x0601, HandoffError::InvalidOffset(0x40)),
    ] {
        let controller = Controller::new(LEGACY, &[(0x30, 1)]);
        controller.ownership.set(options | BIOS_OWNED);
        assert_eq!(take_ownership(&controller, WINDOW, 2), Err(error));
        controller.assert_read_only();
    }
    for offset in [0x10, 0x40, 0x1000, 0x2000, WINDOW - 4, WINDOW] {
        let controller = Controller::new(offset, &[(WINDOW - 4, 1)]);
        assert_eq!(
            take_ownership(&controller, WINDOW, 2),
            Err(HandoffError::InvalidOffset(offset))
        );
        controller.assert_read_only();
    }
}

#[test]
fn a_long_chain_has_a_fixed_read_budget() {
    const START: u64 = 0x3000;
    let entries: [_; MAX_EXTENDED_CAPABILITIES] =
        core::array::from_fn(|index| (START + index as u64 * 4, 0x0102));
    let controller = Controller::new(START, &entries);
    assert_eq!(
        take_ownership(&controller, WINDOW, 2),
        Err(HandoffError::CapabilityLimit)
    );
    controller.assert_read_only();
}
