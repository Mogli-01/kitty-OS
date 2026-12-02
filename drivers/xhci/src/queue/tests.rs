use core::cell::Cell;

use super::*;

const BASE: u64 = 0x0010_0000;
const WINDOW: u64 = 0x4000;

#[derive(Default)]
struct Controller {
    scratchpads: u32,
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
            0x10 => 1,
            0x14 => 0x2000,
            0x18 => 0x1000,
            0x40 => self.command.get(),
            0x44 if self.command.get() & RUN == 0 => HALTED,
            0x48 => 1,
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
    words: [u64; DMA_BYTES as usize / 8],
}

impl Memory {
    fn new(address: u64) -> Self {
        Self {
            address,
            words: [u64::MAX; DMA_BYTES as usize / 8],
        }
    }
}

impl DmaMemory for Memory {
    fn len(&self) -> u64 {
        DMA_BYTES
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
            Err((_, QueueError::Unsupported))
        ));
        assert_eq!(controller.writes.get(), 0);
    }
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
