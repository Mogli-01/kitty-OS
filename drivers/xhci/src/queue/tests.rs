extern crate std;

use self::std::vec;
use self::std::vec::Vec;
use core::cell::Cell;

use super::*;

const BASE: u64 = 0x0010_0000;
const WINDOW: u64 = 0x4000;

#[derive(Default)]
struct Controller {
    scratchpads: u32,
    no_4k_pages: bool,
    usb2: bool,
    context64: bool,
    command: Cell<u32>,
    writes: Cell<usize>,
    table: Cell<u32>,
    dequeue: Cell<u32>,
    doorbells: Cell<usize>,
}

impl RegisterBlock for Controller {
    fn read32(&self, offset: u64) -> Option<u32> {
        Some(match offset {
            0x00 => 0x0100_0040,
            0x04 => 0x0500_1040,
            0x08 => self.scratchpads,
            0x10 if self.usb2 => 0x0008_0001,
            0x10 if self.context64 => 1 | (1 << 2),
            0x10 => 1,
            0x14 => 0x2000,
            0x18 => 0x1000,
            0x40 => self.command.get(),
            0x44 if self.command.get() & RUN == 0 => HALTED,
            0x48 => {
                if self.no_4k_pages {
                    2
                } else {
                    1
                }
            }
            0x20 if self.usb2 => 0x0200_0002,
            0x24 if self.usb2 => u32::from_le_bytes(*b"USB "),
            0x28 if self.usb2 => 0x0501,
            0x440 if self.usb2 => (2 << 10) | (1 << 9) | 3,
            _ => 0,
        })
    }

    fn write32(&self, offset: u64, value: u32) -> Option<()> {
        self.writes.set(self.writes.get() + 1);
        match offset {
            0x40 => self.command.set(value),
            0x1030 => self.table.set(value),
            0x1038 => self.dequeue.set(value),
            0x2000 => self.doorbells.set(self.doorbells.get() + 1),
            _ => {}
        }
        Some(())
    }

    fn read64(&self, _: u64) -> Option<u64> {
        panic!("unexpected 64-bit MMIO read");
    }

    fn write64(&self, _: u64, value: u64) -> Option<()> {
        panic!("unexpected 64-bit MMIO write of {value}");
    }
}

struct Memory {
    address: u64,
    words: Vec<u64>,
    descriptor_response: Option<u64>,
    descriptor_tail: Option<u64>,
}

impl Memory {
    fn new(address: u64) -> Self {
        Self::with_len(address, DMA_BYTES)
    }

    fn with_len(address: u64, bytes: u64) -> Self {
        Self {
            address,
            words: vec![u64::MAX; (bytes / 8) as usize],
            descriptor_response: None,
            descriptor_tail: None,
        }
    }
}

impl DmaMemory for Memory {
    fn len(&self) -> u64 {
        self.words.len() as u64 * 8
    }

    fn device_address(&self, offset: u64) -> Option<u64> {
        (offset < self.len()).then_some(self.address + offset)
    }

    fn read8(&self, _: u64) -> Option<u8> {
        None
    }

    fn read16(&self, _: u64) -> Option<u16> {
        None
    }

    fn read32(&self, offset: u64) -> Option<u32> {
        let shift = (offset % 8) * 8;
        Some((self.read64(offset & !7)? >> shift) as u32)
    }

    fn read64(&self, offset: u64) -> Option<u64> {
        if offset == DMA_BYTES + 6400 && self.descriptor_response.is_some() {
            return self.descriptor_response;
        }
        if offset == DMA_BYTES + 6416 && self.descriptor_tail.is_some() {
            return self.descriptor_tail;
        }
        self.words.get((offset / 8) as usize).copied()
    }

    fn write8(&mut self, _: u64, _: u8) -> Option<()> {
        None
    }

    fn write16(&mut self, _: u64, _: u16) -> Option<()> {
        None
    }

    fn write32(&mut self, offset: u64, value: u32) -> Option<()> {
        let shift = (offset % 8) * 8;
        let word = self.words.get_mut((offset / 8) as usize)?;
        *word = (*word & !(u64::from(u32::MAX) << shift)) | (u64::from(value) << shift);
        Some(())
    }

    fn write64(&mut self, offset: u64, value: u64) -> Option<()> {
        *self.words.get_mut((offset / 8) as usize)? = value;
        Some(())
    }
}

fn prepare(controller: &Controller) -> CommandQueue<'_, Controller, Memory> {
    match CommandQueue::prepare(controller, WINDOW, Memory::new(BASE)) {
        Ok(queue) => queue,
        Err((_, error)) => panic!("queue setup failed: {error:?}"),
    }
}

#[test]
fn rejected_layout_leaves_the_controller_untouched() {
    let controller = Controller::default();
    for address in [0, BASE + 1, 1 << 32] {
        assert!(matches!(
            CommandQueue::prepare(&controller, WINDOW, Memory::new(address)),
            Err((_, QueueError::DmaMemory))
        ));
        assert_eq!(controller.writes.get(), 0);
    }
    for scratchpads in [1 << 21, 1 << 27] {
        let controller = Controller {
            scratchpads,
            ..Controller::default()
        };
        assert!(matches!(
            CommandQueue::prepare(&controller, WINDOW, Memory::new(BASE)),
            Err((_, QueueError::DmaMemory))
        ));
        assert_eq!(controller.writes.get(), 0);
    }
    let controller = Controller {
        no_4k_pages: true,
        ..Controller::default()
    };
    assert!(matches!(
        CommandQueue::prepare(&controller, WINDOW, Memory::new(BASE)),
        Err((_, QueueError::Unsupported))
    ));
    assert_eq!(controller.writes.get(), 0);
}

#[test]
fn decodes_both_parts_of_the_scratchpad_count() {
    let controller = Controller {
        scratchpads: (16 << 21) | (1 << 27),
        ..Controller::default()
    };
    // One queue page, two pages of pointers, then the scratchpads.
    assert_eq!(
        command_queue_dma_bytes(&controller, WINDOW),
        Ok((1 + 2 + 513) * DMA_BYTES)
    );
}

#[test]
fn publishes_scratchpads_only_with_a_complete_aligned_grant() {
    let controller = Controller {
        scratchpads: 2 << 27,
        ..Controller::default()
    };
    let bytes = 4 * DMA_BYTES;
    assert!(matches!(
        CommandQueue::prepare(
            &controller,
            WINDOW,
            Memory::with_len((1 << 32) - DMA_BYTES, bytes)
        ),
        Err((_, QueueError::DmaMemory))
    ));
    assert_eq!(controller.writes.get(), 0);
    let queue = match CommandQueue::prepare(&controller, WINDOW, Memory::with_len(BASE, bytes)) {
        Ok(queue) => queue,
        Err((_, error)) => panic!("queue setup failed: {error:?}"),
    };
    assert_eq!(queue.memory.read64(DEVICE_CONTEXTS), Some(BASE + DMA_BYTES));
    assert_eq!(queue.memory.read64(DEVICE_CONTEXTS + 8), Some(0));
    assert_eq!(queue.memory.read64(DMA_BYTES), Some(BASE + 2 * DMA_BYTES));
    assert_eq!(
        queue.memory.read64(DMA_BYTES + 8),
        Some(BASE + 3 * DMA_BYTES)
    );
    assert_eq!(queue.memory.read64(DMA_BYTES + 16), Some(0));
    assert_eq!(queue.memory.read64(bytes - 8), Some(0));
}

#[test]
fn start_publishes_the_event_table_and_acknowledges_a_matching_completion() {
    let controller = Controller::default();
    let mut queue = prepare(&controller);
    assert_eq!(controller.table.get(), 0);
    assert_eq!(queue.no_op(1), Err(QueueError::State));
    assert_eq!(queue.start(1), Ok(()));
    assert_eq!(controller.table.get(), (BASE + SEGMENT_TABLE) as u32);
    assert_eq!(queue.memory.write64(EVENT_RING, BASE), Some(()));
    assert_eq!(queue.memory.write32(EVENT_RING + 8, 1 << 24), Some(()));
    assert_eq!(
        queue.memory.write32(EVENT_RING + 12, (33 << 10) | 1),
        Some(())
    );
    assert_eq!(queue.no_op(1), Ok(()));
    assert_eq!(controller.doorbells.get(), 1);
    assert_eq!(
        controller.dequeue.get(),
        ((BASE + EVENT_RING + TRB_BYTES) | 8) as u32
    );
    assert_eq!(queue.stop(1), Ok(()));
    assert_eq!(queue.no_op(1), Err(QueueError::State));
}

#[test]
fn missing_or_mismatched_completions_prevent_further_submission() {
    for (event_cycle, error) in [
        (0, QueueError::CompletionTimeout),
        (1, QueueError::BadCompletion),
    ] {
        let controller = Controller::default();
        let mut queue = prepare(&controller);
        assert_eq!(queue.start(1), Ok(()));
        assert_eq!(queue.memory.write64(EVENT_RING, BASE + 16), Some(()));
        assert_eq!(queue.memory.write32(EVENT_RING + 8, 1 << 24), Some(()));
        assert_eq!(
            queue
                .memory
                .write32(EVENT_RING + 12, (33 << 10) | event_cycle),
            Some(())
        );
        assert_eq!(queue.no_op(1), Err(error));
        assert_eq!(controller.dequeue.get(), (BASE + EVENT_RING) as u32);
        assert_eq!(queue.no_op(1), Err(QueueError::State));
        assert_eq!(controller.doorbells.get(), 1);
        assert_eq!(queue.stop(1), Ok(()));
    }
}

fn completion<R: RegisterBlock>(queue: &mut OwnedCommandQueue<R, Memory>, code: u32, slot: u8) {
    let event = EVENT_RING + queue.event_index * TRB_BYTES;
    let command = BASE + queue.command_index * TRB_BYTES;
    assert_eq!(queue.memory.write64(event, command), Some(()));
    assert_eq!(queue.memory.write32(event + 8, code << 24), Some(()));
    assert_eq!(
        queue.memory.write32(
            event + 12,
            (u32::from(slot) << 24) | (33 << 10) | queue.event_cycle
        ),
        Some(())
    );
}

#[test]
fn enables_releases_and_reuses_slots() {
    let controller = Controller::default();
    let mut queue = prepare(&controller);
    assert_eq!(queue.start(1), Ok(()));
    assert_eq!(queue.enable_slot(32, 1), Err(QueueError::InvalidSlotType));
    assert_eq!(queue.disable_slot(0, 1), Err(QueueError::InvalidSlot));
    assert_eq!(queue.disable_slot(3, 1), Err(QueueError::InvalidSlot));
    assert_eq!(controller.doorbells.get(), 0);

    completion(&mut queue, 1, 3);
    assert_eq!(queue.enable_slot(5, 1), Ok(3));
    assert_eq!(queue.memory.read32(12), Some((5 << 16) | (9 << 10) | 1));
    completion(&mut queue, 1, 3);
    assert_eq!(queue.disable_slot(3, 1), Ok(()));
    assert_eq!(queue.memory.read32(28), Some((3 << 24) | (10 << 10) | 1));
    assert_eq!(queue.disable_slot(3, 1), Err(QueueError::InvalidSlot));
    assert_eq!(controller.doorbells.get(), 2);
    completion(&mut queue, 1, 3);
    assert_eq!(queue.enable_slot(5, 1), Ok(3));
}

#[test]
fn slot_exhaustion_preserves_command_order() {
    let controller = Controller::default();
    let mut queue = prepare(&controller);
    assert_eq!(queue.start(1), Ok(()));
    completion(&mut queue, 9, 0);
    assert_eq!(queue.enable_slot(0, 1), Err(QueueError::NoSlots));
    completion(&mut queue, 1, 1);
    assert_eq!(queue.enable_slot(0, 1), Ok(1));
}

#[test]
fn configuration_and_boot_protocol_use_status_only_control_requests() {
    let controller = Controller::default();
    let memory = Memory::with_len(BASE, DMA_BYTES + ADDRESS_DMA_BYTES);
    let mut queue = match CommandQueue::prepare(&controller, WINDOW, memory) {
        Ok(queue) => queue,
        Err((_, error)) => panic!("queue setup failed: {error:?}"),
    };
    queue.start(1).unwrap();
    queue.active_slots[1] = true;
    queue.devices[0] = Some(DeviceState::new(1, DMA_BYTES, crate::Usb2Speed::Full, 1));
    assert_eq!(
        queue.select_configuration(1, 0, 1),
        Err(QueueError::Unsupported)
    );
    for (request, expected) in [(0, 0x0000_0000_0003_0900u64), (1, 0x0000_0007_0000_0b21)] {
        let event = EVENT_RING + queue.event_index * TRB_BYTES;
        let ring = DMA_BYTES + 6144 + queue.device_mut(1).unwrap().transfer_index * TRB_BYTES;
        queue.memory.write64(event, BASE + ring + 16);
        queue.memory.write32(event + 8, 1 << 24);
        queue.memory.write32(
            event + 12,
            (1 << 24) | (1 << 16) | (32 << 10) | queue.event_cycle,
        );
        let result = if request == 0 {
            queue.select_configuration(1, 3, 1)
        } else {
            queue.select_boot_protocol(1, 7, 1)
        };
        assert_eq!(result, Ok(()));
        assert_eq!(queue.memory.read64(ring), Some(expected));
        assert_eq!(
            queue.memory.read32(ring + 12),
            Some((2 << 10) | (1 << 6) | 1)
        );
        assert_eq!(
            queue.memory.read32(ring + 28),
            Some((4 << 10) | (1 << 16) | (1 << 5) | 1)
        );
        assert_eq!(queue.memory.read32(ring + 44), Some((8 << 10) | 1));
    }
}

fn descriptor_completion(queue: &mut CommandQueue<'_, Controller, Memory>) {
    let event = EVENT_RING + queue.event_index * TRB_BYTES;
    let pointer =
        BASE + DMA_BYTES + 6144 + queue.device_mut(1).unwrap().transfer_index * TRB_BYTES + 32;
    queue.memory.write64(event, pointer);
    queue.memory.write32(event + 8, 1 << 24);
    queue.memory.write32(
        event + 12,
        (1 << 24) | (1 << 16) | (32 << 10) | queue.event_cycle,
    );
}

#[test]
fn repeated_descriptors_cross_the_transfer_and_event_ring_boundaries() {
    let controller = Controller::default();
    let memory = Memory::with_len(BASE, DMA_BYTES + ADDRESS_DMA_BYTES);
    let mut queue = match CommandQueue::prepare(&controller, WINDOW, memory) {
        Ok(queue) => queue,
        Err((_, error)) => panic!("queue setup failed: {error:?}"),
    };
    queue.start(1).unwrap();
    queue.active_slots[1] = true;
    queue.devices[0] = Some(DeviceState::new(1, DMA_BYTES, crate::Usb2Speed::Full, 1));
    queue.device_mut(1).unwrap().descriptor_read = true;
    queue.device_mut(1).unwrap().packet_bytes = 8;
    queue.device_mut(1).unwrap().descriptor_packet_bytes = 8;
    queue.memory.descriptor_response = Some(u64::from_le_bytes([18, 1, 0, 2, 0, 0, 0, 8]));
    queue.memory.descriptor_tail = Some(1 << 8);
    for _ in 0..21 {
        descriptor_completion(&mut queue);
        assert_eq!(queue.device_descriptor(1, 1).unwrap()[17], 1);
    }
    assert_eq!(queue.device_mut(1).unwrap().transfer_index, 3);
    assert_eq!(queue.device_mut(1).unwrap().transfer_cycle, 1);
    assert_eq!(queue.event_index, 5);
    assert_eq!(queue.event_cycle, 0);
}

#[test]
fn evaluates_the_new_packet_size_before_fetching_a_complete_descriptor() {
    let controller = Controller::default();
    let memory = Memory::with_len(BASE, DMA_BYTES + ADDRESS_DMA_BYTES);
    let mut queue = match CommandQueue::prepare(&controller, WINDOW, memory) {
        Ok(queue) => queue,
        Err((_, error)) => panic!("queue setup failed: {error:?}"),
    };
    queue.start(1).unwrap();
    queue.active_slots[1] = true;
    queue.devices[0] = Some(DeviceState::new(1, DMA_BYTES, crate::Usb2Speed::Full, 1));
    queue.device_mut(1).unwrap().descriptor_read = true;
    queue.device_mut(1).unwrap().packet_bytes = 8;
    queue.device_mut(1).unwrap().descriptor_packet_bytes = 64;
    queue.memory.descriptor_response = Some(u64::from_le_bytes([18, 1, 0, 2, 0, 0, 0, 64]));
    queue.memory.descriptor_tail = Some(1 << 8);
    // Simulate the controller publishing the output endpoint's new size.
    queue.memory.write32(DMA_BYTES + 4096 + 32 + 4, 64 << 16);
    completion(&mut queue, 1, 1);
    let event = EVENT_RING + TRB_BYTES;
    queue.memory.write64(event, BASE + DMA_BYTES + 6144 + 32);
    queue.memory.write32(event + 8, 1 << 24);
    queue
        .memory
        .write32(event + 12, (1 << 24) | (1 << 16) | (32 << 10) | 1);
    assert_eq!(queue.device_descriptor(1, 1).unwrap()[7], 64);
    assert_eq!(queue.device_mut(1).unwrap().packet_bytes, 64);
    assert_eq!(queue.memory.read32(DMA_BYTES + 4), Some(2));
    assert_eq!(queue.memory.read32(DMA_BYTES + 64 + 4), Some(64 << 16));
    assert_eq!(queue.memory.read32(12), Some((1 << 24) | (13 << 10) | 1));
}

#[test]
fn a_short_configuration_buffer_does_not_receive_a_partial_descriptor_set() {
    let controller = Controller::default();
    let memory = Memory::with_len(BASE, DMA_BYTES + ADDRESS_DMA_BYTES);
    let mut queue = match CommandQueue::prepare(&controller, WINDOW, memory) {
        Ok(queue) => queue,
        Err((_, error)) => panic!("queue setup failed: {error:?}"),
    };
    queue.start(1).unwrap();
    queue.active_slots[1] = true;
    queue.devices[0] = Some(DeviceState::new(1, DMA_BYTES, crate::Usb2Speed::Full, 1));
    queue.device_mut(1).unwrap().descriptor_read = true;
    queue.device_mut(1).unwrap().packet_bytes = 8;
    queue.device_mut(1).unwrap().descriptor_packet_bytes = 8;
    queue.memory.descriptor_response = Some(u64::from_le_bytes([9, 2, 100, 0, 1, 1, 0, 0x80]));
    descriptor_completion(&mut queue);
    let mut output = [0xff; 99];
    assert_eq!(
        queue.configuration_descriptor(1, 0, &mut output, 1),
        Err(QueueError::DmaMemory)
    );
    assert_eq!(output, [0xff; 99]);
    assert!(matches!(queue.state, State::Running));
    queue.memory.descriptor_response = Some(u64::from_le_bytes([9, 2, 1, 4, 1, 1, 0, 0x80]));
    descriptor_completion(&mut queue);
    assert_eq!(
        queue.configuration_descriptor(1, 0, &mut output, 1),
        Err(QueueError::BadCompletion)
    );
    assert!(matches!(queue.state, State::Unavailable));
}

#[test]
fn descriptor_completion_must_match_the_status_trb_and_slot() {
    let response = [18, 1, 0, 2, 0, 0, 0, 8];
    for (slot, pointer_delta, descriptor_type, succeeds) in [
        (1, 32, 1, true),
        (2, 32, 1, false),
        (1, 16, 1, false),
        (1, 32, 2, false),
    ] {
        let controller = Controller::default();
        let memory = Memory::with_len(BASE, DMA_BYTES + ADDRESS_DMA_BYTES);
        let mut queue = match CommandQueue::prepare(&controller, WINDOW, memory) {
            Ok(queue) => queue,
            Err((_, error)) => panic!("queue setup failed: {error:?}"),
        };
        queue.start(1).unwrap();
        queue.active_slots[1] = true;
        queue.devices[0] = Some(DeviceState::new(1, DMA_BYTES, crate::Usb2Speed::Full, 1));
        let mut descriptor = response;
        descriptor[1] = descriptor_type;
        queue.memory.descriptor_response = Some(u64::from_le_bytes(descriptor));
        queue
            .memory
            .write64(EVENT_RING, BASE + DMA_BYTES + 6144 + pointer_delta);
        queue.memory.write32(EVENT_RING + 8, 1 << 24);
        queue
            .memory
            .write32(EVENT_RING + 12, (slot << 24) | (1 << 16) | (32 << 10) | 1);
        let result = queue.device_descriptor_prefix(1, 1);
        if succeeds {
            assert_eq!(result, Ok(response));
            assert_eq!(
                queue.memory.read64(DMA_BYTES + 6144),
                Some(0x0008_0000_0100_0680)
            );
            assert_eq!(
                queue.device_descriptor_prefix(1, 1),
                Err(QueueError::InvalidSlot)
            );
        } else {
            assert_eq!(result, Err(QueueError::BadCompletion));
            assert_eq!(queue.no_op(1), Err(QueueError::State));
        }
    }
}

#[test]
fn address_command_parameters_and_slot_lifetime_are_preserved() {
    let controller = Controller::default();
    let mut queue = prepare(&controller);
    queue.start(1).unwrap();
    completion(&mut queue, 1, 3);
    assert_eq!(queue.enable_slot(0, 1), Ok(3));
    completion(&mut queue, 1, 3);
    assert_eq!(
        queue.submit(
            Command::AddressDevice {
                slot: 3,
                input: BASE + 4096
            },
            1
        ),
        Ok(3)
    );
    assert_eq!(queue.memory.read64(16), Some(BASE + 4096));
    assert_eq!(queue.memory.read32(28), Some((3 << 24) | (11 << 10) | 1));
    queue.devices[0] = Some(DeviceState::new(3, DMA_BYTES, crate::Usb2Speed::Full, 3));
    completion(&mut queue, 1, 3);
    assert_eq!(queue.disable_slot(3, 1), Ok(()));
    assert_eq!(queue.memory.read64(32), Some(0));
    assert!(queue.devices.iter().all(Option::is_none));
    assert_eq!(queue.memory.read64(DEVICE_CONTEXTS + 3 * 8), Some(0));
}

#[test]
fn address_refuses_short_grants_and_busy_contexts_without_a_doorbell() {
    let controller = Controller {
        usb2: true,
        ..Controller::default()
    };
    let mut queue = prepare(&controller);
    assert_eq!(queue.address_usb2_device(1, 1, 1), Err(QueueError::State));
    queue.start(1).unwrap();
    completion(&mut queue, 1, 1);
    assert_eq!(queue.enable_slot(0, 1), Ok(1));
    assert_eq!(
        queue.address_usb2_device(2, 1, 1),
        Err(QueueError::InvalidSlot)
    );
    assert_eq!(
        queue.address_usb2_device(1, 0, 1),
        Err(PortError::InvalidNumber.into())
    );
    assert_eq!(
        queue.address_usb2_device(1, 1, 1),
        Err(QueueError::DmaMemory)
    );
    queue.devices = [
        Some(DeviceState::new(2, DMA_BYTES, crate::Usb2Speed::Full, 2)),
        Some(DeviceState::new(
            3,
            DMA_BYTES + ADDRESS_DMA_BYTES,
            crate::Usb2Speed::Full,
            3,
        )),
    ];
    assert_eq!(
        queue.address_usb2_device(1, 1, 1),
        Err(QueueError::DeviceCapacity)
    );
    assert_eq!(controller.doorbells.get(), 1);
    assert!(matches!(queue.state, State::Running));
    assert_eq!(
        queue.wait_reset_recovery(1),
        Err(QueueError::PortResetTimeout)
    );
}

#[test]
fn rejects_invalid_duplicate_and_mismatched_slot_completions() {
    for (allocate, returned) in [(true, 0), (true, 1), (true, 65), (false, 2)] {
        let controller = Controller::default();
        let mut queue = prepare(&controller);
        assert_eq!(queue.start(1), Ok(()));
        completion(&mut queue, 1, 1);
        assert_eq!(queue.enable_slot(0, 1), Ok(1));
        completion(&mut queue, 1, returned);
        let result = if allocate {
            queue.enable_slot(0, 1).map(|_| ())
        } else {
            queue.disable_slot(1, 1)
        };
        assert_eq!(result, Err(QueueError::BadCompletion));
        assert_eq!(queue.no_op(1), Err(QueueError::State));
        assert_eq!(controller.doorbells.get(), 2);
    }
}

fn port_change(queue: &mut CommandQueue<'_, Controller, Memory>, port: u8) {
    let event = EVENT_RING + queue.event_index * TRB_BYTES;
    assert_eq!(queue.memory.write64(event, u64::from(port) << 24), Some(()));
    assert_eq!(queue.memory.write32(event + 8, 1 << 24), Some(()));
    assert_eq!(
        queue
            .memory
            .write32(event + 12, (34 << 10) | queue.event_cycle),
        Some(())
    );
}

#[test]
fn preserves_port_changes_that_arrive_before_command_completion() {
    let controller = Controller::default();
    let mut queue = prepare(&controller);
    assert_eq!(queue.start(1), Ok(()));
    port_change(&mut queue, 5);
    queue.event_index = 1;
    completion(&mut queue, 1, 0);
    queue.event_index = 0;
    assert_eq!(queue.no_op(2), Ok(()));
    assert!(queue.take_port_change(5));
    assert!(!queue.take_port_change(5));
    assert_eq!(queue.event_index, 2);
}

#[test]
fn validates_reset_targets_and_port_change_events() {
    let controller = Controller::default();
    let mut queue = prepare(&controller);
    assert_eq!(queue.start(1), Ok(()));
    assert_eq!(
        queue.reset_usb2_port(0, 1),
        Err(PortError::InvalidNumber.into())
    );
    assert_eq!(
        queue.reset_usb2_port(2, 1),
        Err(PortError::UnsupportedProtocol.into())
    );
    assert_eq!(controller.doorbells.get(), 0);
    port_change(&mut queue, 6);
    assert_eq!(queue.no_op(1), Err(QueueError::BadCompletion));
    assert!(!queue.take_port_change(6));
    assert_eq!(queue.event_index, 0);
}

fn configure_interrupt<'a>(
    controller: &'a Controller,
    address: u8,
    packet: u16,
) -> CommandQueue<'a, Controller, Memory> {
    let memory = Memory::with_len(BASE, DMA_BYTES + ADDRESS_DMA_BYTES);
    let mut queue = match CommandQueue::prepare(controller, WINDOW, memory) {
        Ok(queue) => queue,
        Err((_, error)) => panic!("queue setup failed: {error:?}"),
    };
    queue.start(1).unwrap();
    queue.active_slots[1] = true;
    queue.devices[0] = Some(DeviceState::new(1, DMA_BYTES, crate::Usb2Speed::Full, 1));
    queue.device_mut(1).unwrap().speed = crate::Usb2Speed::Full;
    let stride = if controller.context64 { 64 } else { 32 };
    let dci = u64::from((address & 15) * 2 + 1);
    queue
        .memory
        .write32(DMA_BYTES + 4096, (1 << 27) | (1 << 20));
    queue.memory.write32(DMA_BYTES + 4096 + 4, 1 << 16);
    queue.memory.write32(DMA_BYTES + 4096 + dci * stride, 1);
    completion(&mut queue, 1, 1);
    assert_eq!(
        queue.configure_interrupt_in(
            1,
            InterruptEndpoint {
                address,
                max_packet_bytes: packet,
                interval: 10
            },
            1
        ),
        Ok(())
    );
    queue
}

#[test]
fn configures_interrupt_contexts_for_both_strides_and_last_endpoint() {
    for context64 in [false, true] {
        for address in [0x81, 0x8f] {
            let controller = Controller {
                context64,
                ..Controller::default()
            };
            let mut queue = configure_interrupt(&controller, address, 8);
            let stride = if context64 { 64 } else { 32 };
            let dci = u64::from((address & 15) * 2 + 1);
            let context = DMA_BYTES + (dci + 1) * stride;
            assert_eq!(queue.memory.read32(DMA_BYTES + 4), Some(1 | (1 << dci)));
            assert_eq!(
                queue.memory.read32(DMA_BYTES + stride),
                Some(((dci as u32) << 27) | (1 << 20))
            );
            assert_eq!(queue.memory.read32(DMA_BYTES + stride + 4), Some(1 << 16));
            assert_eq!(queue.memory.read32(context), Some(6 << 16));
            assert_eq!(
                queue.memory.read32(context + 4),
                Some((8 << 16) | (7 << 3) | 6)
            );
            assert_eq!(
                queue.memory.read64(context + 8),
                Some((BASE + DMA_BYTES + 7424) | 1)
            );
            assert_eq!(queue.memory.read32(context + 16), Some((8 << 16) | 8));
            assert_eq!(queue.memory.read32(12), Some((1 << 24) | (12 << 10) | 1));
            assert_eq!(queue.memory.read64(0), Some(BASE + DMA_BYTES));
            completion(&mut queue, 1, 1);
            queue.disable_slot(1, 1).unwrap();
            assert!(
                queue
                    .devices
                    .iter()
                    .flatten()
                    .all(|device| device.interrupt.is_none())
            );
            assert!(queue.device(1).is_err());
        }
    }
}

#[test]
fn interrupt_descriptors_are_rejected_before_hardware_writes() {
    use crate::Usb2Speed::{Full, High, Low};
    for (speed, address, packet, interval, expected) in [
        (Low, 0x81, 8, 1, Some(3)),
        (Full, 0x81, 64, 255, Some(10)),
        (High, 0x81, 64, 16, Some(15)),
        (High, 0x81, 64, 1, Some(0)),
        (Low, 0x81, 9, 10, None),
        (Full, 0x80, 8, 10, None),
        (Full, 0x01, 8, 10, None),
        (Full, 0x91, 8, 10, None),
        (Full, 0x81, 0, 10, None),
        (Full, 0x81, 65, 10, None),
        (Full, 0x81, 0x808, 10, None),
        (Full, 0x81, 8, 0, None),
        (High, 0x81, 8, 17, None),
    ] {
        let descriptor = InterruptEndpoint {
            address,
            max_packet_bytes: packet,
            interval,
        };
        assert_eq!(
            descriptor.context(speed).ok().map(|(_, interval)| interval),
            expected
        );
        if expected.is_none() {
            let controller = Controller::default();
            let mut queue = configure_interrupt(&controller, 0x81, 8);
            queue.device_mut(1).unwrap().interrupt = None;
            queue.device_mut(1).unwrap().speed = speed;
            let writes = controller.writes.get();
            assert_eq!(
                queue.configure_interrupt_in(1, descriptor, 1),
                Err(QueueError::Unsupported)
            );
            assert_eq!(writes, controller.writes.get());
            assert!(matches!(queue.state, State::Running));
        }
    }
}

fn interrupt_completion(
    queue: &mut CommandQueue<'_, Controller, Memory>,
    code: u32,
    residual: u32,
) {
    interrupt_completion_for(queue, 1, code, residual);
}

fn interrupt_completion_for(
    queue: &mut CommandQueue<'_, Controller, Memory>,
    slot: u8,
    code: u32,
    residual: u32,
) {
    let device = *queue.device(slot).unwrap();
    let state = device.interrupt.unwrap();
    let event = EVENT_RING + queue.event_index * TRB_BYTES;
    queue
        .memory
        .write64(event, BASE + device.input + 7424 + state.index * TRB_BYTES);
    queue.memory.write32(event + 8, (code << 24) | residual);
    queue.memory.write32(
        event + 12,
        (u32::from(slot) << 24)
            | (u32::from(state.endpoint) << 16)
            | (32 << 10)
            | queue.event_cycle,
    );
}

#[test]
fn interrupt_reports_survive_naks_short_buffers_and_ring_reuse() {
    let controller = Controller::default();
    let mut queue = configure_interrupt(&controller, 0x81, 8);
    for index in 0..48u64 {
        queue.submit_interrupt_read(1).unwrap();
        let trb = DMA_BYTES + 7424 + (index % 15) * TRB_BYTES;
        let cycle = 1 ^ ((index / 15) as u32 & 1);
        assert_eq!(queue.memory.read64(trb), Some(BASE + DMA_BYTES + 7680));
        assert_eq!(queue.memory.read32(trb + 8), Some(8));
        assert_eq!(
            queue.memory.read32(trb + 12),
            Some((1 << 10) | (1 << 5) | (1 << 2) | cycle)
        );
        assert_eq!(queue.poll_interrupt_read(1, &mut [0; 8]), Ok(None));
        assert_eq!(queue.submit_interrupt_read(1), Err(QueueError::State));
        assert_eq!(queue.select_boot_protocol(1, 0, 1), Err(QueueError::State));
        assert_eq!(queue.no_op(1), Err(QueueError::State));
        assert_eq!(queue.disable_slot(1, 1), Err(QueueError::State));
        assert_eq!(
            queue.poll_interrupt_read(2, &mut [0; 8]),
            Err(QueueError::InvalidSlot)
        );
        port_change(&mut queue, 2);
        assert_eq!(queue.poll_interrupt_read(1, &mut [0; 8]), Ok(None));
        assert!(queue.take_port_change(2));
        interrupt_completion(&mut queue, 13, 5);
        queue
            .memory
            .write64(DMA_BYTES + 7680, 0x0000_0000_0004_0701);
        assert_eq!(
            queue.poll_interrupt_read(1, &mut [0xff; 7]),
            Err(QueueError::DmaMemory)
        );
        let mut output = [0xff; 8];
        assert_eq!(queue.poll_interrupt_read(1, &mut output), Ok(Some(3)));
        assert_eq!(output, [1, 7, 4, 0xff, 0xff, 0xff, 0xff, 0xff]);
        assert_eq!(
            queue.poll_interrupt_read(1, &mut output),
            Err(QueueError::State)
        );
    }
}

#[test]
fn interrupt_completions_must_match_the_transfer_and_bound_the_residual() {
    for (slot, endpoint, delta, code, residual, ed, valid) in [
        (1, 3, 0, 1, 0, 0, true),
        (1, 3, 0, 13, 8, 0, true),
        (2, 3, 0, 1, 0, 0, false),
        (1, 5, 0, 1, 0, 0, false),
        (1, 3, 16, 1, 0, 0, false),
        (1, 3, 0, 6, 0, 0, false),
        (1, 3, 0, 13, 9, 0, false),
        (1, 3, 0, 1, 1, 0, false),
        (1, 3, 0, 1, 0, 4, false),
    ] {
        let controller = Controller::default();
        let mut queue = configure_interrupt(&controller, 0x81, 8);
        queue.submit_interrupt_read(1).unwrap();
        interrupt_completion(&mut queue, code, residual);
        let event = EVENT_RING + queue.event_index * TRB_BYTES;
        queue.memory.write64(event, BASE + DMA_BYTES + 7424 + delta);
        queue.memory.write32(
            event + 12,
            (slot << 24) | (endpoint << 16) | (32 << 10) | 1 | ed,
        );
        let mut output = [0xff; 8];
        let result = queue.poll_interrupt_read(1, &mut output);
        if valid {
            assert!(result.is_ok());
        } else {
            assert_eq!(result, Err(QueueError::BadCompletion));
            assert_eq!(output, [0xff; 8]);
            assert_eq!(queue.submit_interrupt_read(1), Err(QueueError::State));
        }
        queue.stop(1).unwrap();
    }
}

#[test]
fn configure_endpoint_failure_requires_teardown() {
    for (code, slot, endpoint_state) in [(1, 1, 0), (1, 1, 2), (1, 1, 7), (6, 1, 1), (1, 2, 1)] {
        let controller = Controller::default();
        let memory = Memory::with_len(BASE, DMA_BYTES + ADDRESS_DMA_BYTES);
        let mut queue = match CommandQueue::prepare(&controller, WINDOW, memory) {
            Ok(queue) => queue,
            Err((_, error)) => panic!("queue setup failed: {error:?}"),
        };
        queue.start(1).unwrap();
        queue.active_slots[1] = true;
        queue.devices[0] = Some(DeviceState::new(1, DMA_BYTES, crate::Usb2Speed::Full, 1));
        queue.device_mut(1).unwrap().speed = crate::Usb2Speed::Full;
        queue
            .memory
            .write32(DMA_BYTES + 4096 + 3 * 32, endpoint_state);
        completion(&mut queue, code, slot);
        assert_eq!(
            queue.configure_interrupt_in(
                1,
                InterruptEndpoint {
                    address: 0x81,
                    max_packet_bytes: 8,
                    interval: 10
                },
                1
            ),
            Err(QueueError::BadCompletion)
        );
        assert_eq!(queue.no_op(1), Err(QueueError::State));
        assert!(
            queue
                .devices
                .iter()
                .flatten()
                .all(|device| device.interrupt.is_none())
        );
        queue.stop(1).unwrap();
    }
}

#[test]
fn maximum_packet_fits_the_grant_and_a_pending_read_can_be_stopped() {
    let controller = Controller::default();
    let mut queue = configure_interrupt(&controller, 0x8f, 64);
    queue.submit_interrupt_read(1).unwrap();
    for offset in (0..64).step_by(8) {
        queue
            .memory
            .write64(DMA_BYTES + 7680 + offset, u64::MAX - offset);
    }
    interrupt_completion(&mut queue, 1, 0);
    let mut output = [0; 65];
    output[64] = 0xff;
    assert_eq!(queue.poll_interrupt_read(1, &mut output), Ok(Some(64)));
    for (index, word) in output[..64].as_chunks::<8>().0.iter().enumerate() {
        assert_eq!(u64::from_le_bytes(*word), u64::MAX - index as u64 * 8);
    }
    assert_eq!(output[64], 0xff);
    queue.submit_interrupt_read(1).unwrap();
    assert_eq!(queue.poll_interrupt_read(1, &mut output), Ok(None));
    queue.stop(1).unwrap();
    assert_eq!(controller.command.get() & RUN, 0);
    assert_eq!(
        queue.poll_interrupt_read(1, &mut output),
        Err(QueueError::State)
    );
}

fn two_devices(controller: &Controller) -> CommandQueue<'_, Controller, Memory> {
    let memory = Memory::with_len(BASE, DMA_BYTES + 2 * ADDRESS_DMA_BYTES);
    let mut queue = match CommandQueue::prepare(controller, WINDOW, memory) {
        Ok(queue) => queue,
        Err((_, error)) => panic!("queue setup failed: {error:?}"),
    };
    queue.start(1).unwrap();
    for slot in 1..=2 {
        let input = DMA_BYTES + u64::from(slot - 1) * ADDRESS_DMA_BYTES;
        queue.active_slots[usize::from(slot)] = true;
        queue.devices[usize::from(slot - 1)] =
            Some(DeviceState::new(slot, input, crate::Usb2Speed::Full, slot));
        queue.memory.write32(input + 4096, (1 << 27) | (1 << 20));
        queue
            .memory
            .write32(input + 4096 + 4, u32::from(slot) << 16);
        queue.memory.write32(input + 4096 + 3 * 32, 1);
        completion(&mut queue, 1, slot);
        queue
            .configure_interrupt_in(
                slot,
                InterruptEndpoint {
                    address: 0x81,
                    max_packet_bytes: 8,
                    interval: 10,
                },
                1,
            )
            .unwrap();
    }
    queue
}

#[test]
fn concurrent_devices_keep_data_and_cycles_independent() {
    let controller = Controller::default();
    let mut queue = two_devices(&controller);
    for round in 0..50 {
        queue.submit_interrupt_read(1).unwrap();
        queue.submit_interrupt_read(2).unwrap();
        assert_eq!(queue.no_op(1), Err(QueueError::State));
        // Alternate completion order and poll the other device first.
        for (position, slot) in (if round % 2 == 0 { [2, 1] } else { [1, 2] })
            .into_iter()
            .enumerate()
        {
            let input = queue.device(slot).unwrap().input;
            queue
                .memory
                .write64(input + 7680, u64::from(slot) * 0x0101_0101_0101_0101);
            interrupt_completion_for(&mut queue, slot, 1, 0);
            let other = 3 - slot;
            if position == 0 {
                let before = queue.event_index;
                let mut untouched = [0xff; 8];
                assert_eq!(queue.poll_interrupt_read(other, &mut untouched), Ok(None));
                assert_eq!(untouched, [0xff; 8]);
                assert_eq!(before, queue.event_index);
            }
            let mut output = [0xff; 8];
            assert_eq!(queue.poll_interrupt_read(slot, &mut output), Ok(Some(8)));
            assert_eq!(output, [slot; 8]);
        }
    }
    completion(&mut queue, 1, 1);
    queue.disable_slot(1, 1).unwrap();
    assert!(queue.device(1).is_err());
    assert!(queue.device(2).is_ok());
    completion(&mut queue, 1, 2);
    queue.disable_slot(2, 1).unwrap();
    assert!(queue.devices.iter().all(Option::is_none));
}

#[test]
fn a_foreign_completion_is_validated_before_returning_none() {
    let controller = Controller::default();
    let mut queue = two_devices(&controller);
    queue.submit_interrupt_read(1).unwrap();
    queue.submit_interrupt_read(2).unwrap();
    interrupt_completion_for(&mut queue, 2, 1, 0);
    let event = EVENT_RING + queue.event_index * TRB_BYTES;
    queue.memory.write64(event, BASE + DMA_BYTES + 7424); // Points into slot 1's ring.
    assert_eq!(
        queue.poll_interrupt_read(1, &mut [0; 8]),
        Err(QueueError::BadCompletion)
    );
    assert_eq!(
        queue.poll_interrupt_read(2, &mut [0; 8]),
        Err(QueueError::State)
    );
}

#[test]
fn a_second_device_requires_its_own_complete_dma_region() {
    let controller = Controller {
        usb2: true,
        ..Controller::default()
    };
    let memory = Memory::with_len(BASE, DMA_BYTES + ADDRESS_DMA_BYTES);
    let mut queue = match CommandQueue::prepare(&controller, WINDOW, memory) {
        Ok(queue) => queue,
        Err((_, error)) => panic!("queue setup failed: {error:?}"),
    };
    queue.start(1).unwrap();
    queue.active_slots[1] = true;
    queue.active_slots[2] = true;
    queue.devices[0] = Some(DeviceState::new(1, DMA_BYTES, crate::Usb2Speed::Full, 1));
    queue.device_mut(1).unwrap().port = 2;
    queue.device_mut(1).unwrap().descriptor_read = true;
    queue.memory.write64(DMA_BYTES + 7680, 0x1234);
    let writes = controller.writes.get();
    assert_eq!(
        queue.address_usb2_device(2, 1, 1),
        Err(QueueError::DmaMemory)
    );
    assert_eq!(queue.memory.read64(DMA_BYTES + 7680), Some(0x1234));
    assert!(queue.device(1).unwrap().descriptor_read);
    assert_eq!(writes, controller.writes.get());
    assert!(queue.device(2).is_err());
    assert!(matches!(queue.state, State::Running));
}

#[test]
fn a_retained_root_port_cannot_be_addressed_or_reset_twice() {
    let controller = Controller {
        usb2: true,
        ..Controller::default()
    };
    let memory = Memory::with_len(BASE, DMA_BYTES + 2 * ADDRESS_DMA_BYTES);
    let mut queue = match CommandQueue::prepare(&controller, WINDOW, memory) {
        Ok(queue) => queue,
        Err((_, error)) => panic!("queue setup failed: {error:?}"),
    };
    queue.start(1).unwrap();
    queue.active_slots[1] = true;
    queue.active_slots[2] = true;
    queue.devices[0] = Some(DeviceState::new(1, DMA_BYTES, crate::Usb2Speed::Full, 1));
    let writes = controller.writes.get();
    assert_eq!(
        queue.address_usb2_device(2, 1, 1),
        Err(QueueError::PortInUse)
    );
    assert_eq!(queue.reset_usb2_port(1, 1), Err(QueueError::PortInUse));
    assert_eq!(controller.writes.get(), writes);
    assert!(matches!(queue.state, State::Running));
}

struct OwnedController {
    inner: Controller,
    drops: std::rc::Rc<Cell<u32>>,
}

impl Drop for OwnedController {
    fn drop(&mut self) {
        self.drops.set(self.drops.get() + 1);
    }
}

impl RegisterBlock for OwnedController {
    fn read32(&self, offset: u64) -> Option<u32> {
        self.inner.read32(offset)
    }
    fn write32(&self, offset: u64, value: u32) -> Option<()> {
        self.inner.write32(offset, value)
    }
    fn read64(&self, offset: u64) -> Option<u64> {
        self.inner.read64(offset)
    }
    fn write64(&self, offset: u64, value: u64) -> Option<()> {
        self.inner.write64(offset, value)
    }
}

#[test]
fn owned_registers_survive_queue_moves_and_are_recovered_with_dma() {
    let drops = std::rc::Rc::new(Cell::new(0));
    let registers = OwnedController {
        inner: Controller::default(),
        drops: drops.clone(),
    };
    let mut queue = match OwnedCommandQueue::prepare_owned(registers, WINDOW, Memory::new(BASE)) {
        Ok(queue) => queue,
        Err((_, _, error)) => panic!("queue setup failed: {error:?}"),
    };
    queue.start(1).unwrap();
    completion(&mut queue, 1, 0);
    queue.no_op(1).unwrap();
    queue.stop(1).unwrap();
    assert_eq!(drops.get(), 0);
    assert_eq!(queue.registers().inner.command.get() & RUN, 0);
    let (registers, memory) = queue.into_parts();
    assert_eq!(drops.get(), 0);
    assert_eq!(memory.device_address(0), Some(BASE));
    assert_eq!(registers.inner.doorbells.get(), 1);
    drop(registers);
    assert_eq!(drops.get(), 1);
}

#[test]
fn owned_prepare_failure_returns_both_capabilities_without_dropping_them() {
    let drops = std::rc::Rc::new(Cell::new(0));
    let registers = OwnedController {
        inner: Controller::default(),
        drops: drops.clone(),
    };
    let (registers, memory, error) =
        match OwnedCommandQueue::prepare_owned(registers, WINDOW, Memory::new(BASE + 1)) {
            Ok(_) => panic!("invalid DMA accepted"),
            Err(parts) => parts,
        };
    assert_eq!(error, QueueError::DmaMemory);
    assert_eq!(drops.get(), 0);
    assert_eq!(registers.inner.writes.get(), 0);
    assert_eq!(memory.device_address(0), Some(BASE + 1));
    assert_eq!(memory.read64(0), Some(u64::MAX));
    drop(registers);
    assert_eq!(drops.get(), 1);
}
