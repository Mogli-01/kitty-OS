use super::*;
use core::cell::Cell;

const PHYSICAL: u64 = 0x10_0000;

struct Memory<'a> {
    bytes: &'a [Cell<u8>; 1024],
    base: u64,
    len: usize,
}

impl Memory<'_> {
    fn get<const N: usize>(&self, offset: u64) -> Option<[u8; N]> {
        let offset = usize::try_from(offset).ok()?;
        let end = offset.checked_add(N)?;
        if end > self.len {
            return None;
        }
        let bytes = self.bytes.get(offset..end)?;
        Some(core::array::from_fn(|i| bytes[i].get()))
    }

    fn put(&self, offset: u64, values: &[u8]) -> Option<()> {
        let offset = usize::try_from(offset).ok()?;
        let end = offset.checked_add(values.len())?;
        if end > self.len {
            return None;
        }
        let bytes = self.bytes.get(offset..end)?;
        for (byte, value) in bytes.iter().zip(values) {
            byte.set(*value);
        }
        Some(())
    }
}

impl DmaMemory for Memory<'_> {
    fn len(&self) -> u64 {
        self.len as u64
    }
    fn device_address(&self, offset: u64) -> Option<u64> {
        (offset < self.len())
            .then(|| self.base.checked_add(offset))
            .flatten()
    }
    fn read8(&self, offset: u64) -> Option<u8> {
        let offset = usize::try_from(offset).ok()?;
        (offset < self.len)
            .then(|| self.bytes.get(offset).map(Cell::get))
            .flatten()
    }
    fn read16(&self, offset: u64) -> Option<u16> {
        self.get(offset).map(u16::from_le_bytes)
    }
    fn read32(&self, offset: u64) -> Option<u32> {
        self.get(offset).map(u32::from_le_bytes)
    }
    fn read64(&self, offset: u64) -> Option<u64> {
        self.get(offset).map(u64::from_le_bytes)
    }
    fn write8(&mut self, offset: u64, value: u8) -> Option<()> {
        let offset = usize::try_from(offset).ok()?;
        if offset >= self.len {
            return None;
        }
        self.bytes.get(offset)?.set(value);
        Some(())
    }
    fn write16(&mut self, offset: u64, value: u16) -> Option<()> {
        self.put(offset, &value.to_le_bytes())
    }
    fn write32(&mut self, offset: u64, value: u32) -> Option<()> {
        self.put(offset, &value.to_le_bytes())
    }
    fn write64(&mut self, offset: u64, value: u64) -> Option<()> {
        self.put(offset, &value.to_le_bytes())
    }
}

#[derive(Clone, Copy)]
enum Completion {
    Good,
    Missing,
    WrongId,
    Short,
    Jumped,
    IoError,
}

struct Device<'a> {
    memory: Memory<'a>,
    addresses: [Cell<u32>; 6],
    queue_size: Cell<u16>,
    enabled: Cell<u16>,
    completion: Completion,
    capacity: u64,
    generation: Cell<u8>,
    changing: bool,
}

impl<'a> Device<'a> {
    fn new(bytes: &'a [Cell<u8>; 1024], completion: Completion) -> Self {
        Self {
            memory: Memory {
                bytes,
                base: PHYSICAL,
                len: 1024,
            },
            addresses: core::array::from_fn(|_| Cell::new(0)),
            queue_size: Cell::new(256),
            enabled: Cell::new(0),
            completion,
            capacity: 128,
            generation: Cell::new(0),
            changing: false,
        }
    }

    fn address(&self, index: usize) -> u64 {
        u64::from(self.addresses[index].get()) | (u64::from(self.addresses[index + 1].get()) << 32)
    }

    fn complete(&self) -> Option<()> {
        if matches!(self.completion, Completion::Missing) {
            return Some(());
        }
        let descriptors = self.address(0).checked_sub(PHYSICAL)?;
        let available = self.address(2).checked_sub(PHYSICAL)?;
        let used = self.address(4).checked_sub(PHYSICAL)?;
        let next = self.memory.read16(available + 2)?;
        let previous = self.memory.read16(used + 2)?;
        assert_eq!(next, previous.wrapping_add(1));
        let slot = u64::from(previous % BLOCK_QUEUE_SIZE);
        assert_eq!(self.memory.read16(available + 4 + slot * 2), Some(0));
        let header = self.memory.read64(descriptors)?.checked_sub(PHYSICAL)?;
        let data = self
            .memory
            .read64(descriptors + 16)?
            .checked_sub(PHYSICAL)?;
        let status = self
            .memory
            .read64(descriptors + 32)?
            .checked_sub(PHYSICAL)?;
        assert_eq!(self.memory.read32(header), Some(0)); // VIRTIO_BLK_T_IN
        let sector = self.memory.read64(header + 8)?;
        let data = usize::try_from(data).ok()?;
        for (offset, byte) in self
            .memory
            .bytes
            .get(data..data.checked_add(512)?)?
            .iter()
            .enumerate()
        {
            byte.set(((sector * 17 + offset as u64) % 251) as u8);
        }
        let id = if matches!(self.completion, Completion::WrongId) {
            3u32
        } else {
            0
        };
        let len = if matches!(self.completion, Completion::Short) {
            512u32
        } else {
            513
        };
        let result = if matches!(self.completion, Completion::IoError) {
            1
        } else {
            0
        };
        self.memory.put(status, &[result])?;
        self.memory.put(used + 4 + slot * 8, &id.to_le_bytes())?;
        self.memory.put(used + 8 + slot * 8, &len.to_le_bytes())?;
        let completed = if matches!(self.completion, Completion::Jumped) {
            next.wrapping_add(1)
        } else {
            next
        };
        self.memory.put(used + 2, &completed.to_le_bytes())
    }
}

impl RegisterBlock for Device<'_> {
    fn read8(&self, offset: u64) -> Option<u8> {
        match offset {
            0x1014 => Some(11),
            0x1015 => {
                let generation = self.generation.get();
                if self.changing {
                    self.generation.set(generation.wrapping_add(1));
                }
                Some(generation)
            }
            _ => None,
        }
    }
    fn read16(&self, offset: u64) -> Option<u16> {
        match offset {
            0x1018 => Some(self.queue_size.get()),
            0x101C => Some(self.enabled.get()),
            0x101E => Some(0),
            _ => None,
        }
    }
    fn write16(&self, offset: u64, value: u16) -> Option<()> {
        match offset {
            0x1016 if value == 0 => {}
            0x1018 => self.queue_size.set(value),
            0x101A if value == u16::MAX => {}
            0x101C => self.enabled.set(value),
            0x2000 if value == 0 => return self.complete(),
            _ => return None,
        }
        Some(())
    }
    fn read32(&self, offset: u64) -> Option<u32> {
        match offset {
            0x4000 => Some(self.capacity as u32),
            0x4004 => Some((self.capacity >> 32) as u32),
            _ => None,
        }
    }
    fn write32(&self, offset: u64, value: u32) -> Option<()> {
        let index = usize::try_from(offset.checked_sub(0x1020)? / 4).ok()?;
        self.addresses.get(index)?.set(value);
        Some(())
    }
    fn read64(&self, _: u64) -> Option<u64> {
        None
    }
    fn write64(&self, _: u64, _: u64) -> Option<()> {
        None
    }
}

fn layout() -> VirtioBlockLayout {
    use super::super::VirtioRegion;
    VirtioBlockLayout {
        common: VirtioRegion {
            bar: 4,
            offset: 0x1000,
            length: 56,
        },
        notify: VirtioRegion {
            bar: 4,
            offset: 0x2000,
            length: 4,
        },
        notify_multiplier: 4,
        isr: VirtioRegion {
            bar: 4,
            offset: 0x3000,
            length: 1,
        },
        device: VirtioRegion {
            bar: 4,
            offset: 0x4000,
            length: 8,
        },
    }
}

#[test]
fn reads_sectors_across_ring_and_index_wraps() {
    let bytes = core::array::from_fn(|_| Cell::new(0xA5));
    let mut memory = Memory {
        bytes: &bytes,
        base: PHYSICAL,
        len: 1024,
    };
    let device = Device::new(&bytes, Completion::Good);
    let mut queue = VirtioBlockQueue::new(&mut memory, 128).unwrap();
    assert_eq!(queue.configure(&device, &layout()), Ok(0));
    assert_eq!(
        queue.configure(&device, &layout()),
        Err(VirtioQueueError::AlreadyConfigured)
    );
    let mut out = [0; 512];
    queue.next = BLOCK_QUEUE_SIZE - 1;
    device
        .memory
        .put(queue.used + 2, &queue.next.to_le_bytes())
        .unwrap();
    for sector in 0..2 {
        queue
            .read_sector(sector, &mut out, &device, 0x2000, 2)
            .unwrap();
        assert!(
            out.iter()
                .enumerate()
                .all(|(i, b)| *b == ((sector * 17 + i as u64) % 251) as u8)
        );
    }
    queue.next = u16::MAX;
    device
        .memory
        .put(queue.used + 2, &u16::MAX.to_le_bytes())
        .unwrap();
    queue.read_sector(12, &mut out, &device, 0x2000, 2).unwrap();
    assert_eq!(queue.next, 0);
    queue.read_sector(13, &mut out, &device, 0x2000, 2).unwrap();
    assert_eq!(queue.next, 1);
}

#[test]
fn preserves_output_and_stops_reusing_dma_after_failed_completion() {
    for (completion, expected) in [
        (Completion::Missing, VirtioQueueError::Timeout),
        (Completion::WrongId, VirtioQueueError::InvalidCompletion),
        (Completion::Short, VirtioQueueError::InvalidCompletion),
        (Completion::Jumped, VirtioQueueError::InvalidCompletion),
        (Completion::IoError, VirtioQueueError::Device(1)),
    ] {
        let bytes = core::array::from_fn(|_| Cell::new(0));
        let mut memory = Memory {
            bytes: &bytes,
            base: PHYSICAL,
            len: 1024,
        };
        let device = Device::new(&bytes, completion);
        let mut queue = VirtioBlockQueue::new(&mut memory, 128).unwrap();
        let mut out = [0xA5; 512];
        assert_eq!(
            queue.read_sector(0, &mut out, &device, 0x2000, 2),
            Err(VirtioQueueError::NotConfigured)
        );
        queue.configure(&device, &layout()).unwrap();
        assert_eq!(
            queue.read_sector(128, &mut out, &device, 0x2000, 2),
            Err(VirtioQueueError::OutOfRange)
        );
        assert_eq!(device.memory.read16(queue.available + 2), Some(0));
        assert_eq!(
            queue.read_sector(0, &mut out, &device, 0x2000, 2),
            Err(expected)
        );
        assert_eq!(out, [0xA5; 512]);
        assert_eq!(
            queue.read_sector(1, &mut out, &device, 0x2000, 2),
            Err(VirtioQueueError::Failed)
        );
    }
}

#[test]
fn refuses_invalid_dma_geometry_before_queue_setup() {
    let bytes = core::array::from_fn(|_| Cell::new(0xA5));
    for (base, len) in [(PHYSICAL, 128), (PHYSICAL + 1, 1024), (u64::MAX - 15, 1024)] {
        let mut memory = Memory {
            bytes: &bytes,
            base,
            len,
        };
        assert!(matches!(
            VirtioBlockQueue::new(&mut memory, 1),
            Err(VirtioQueueError::Memory)
        ));
    }
    let mut memory = Memory {
        bytes: &bytes,
        base: PHYSICAL,
        len: 1024,
    };
    assert!(matches!(
        VirtioBlockQueue::new(&mut memory, 0),
        Err(VirtioQueueError::Capacity)
    ));
}

#[test]
fn refuses_queues_too_small_for_the_selected_layout() {
    let bytes = core::array::from_fn(|_| Cell::new(0));
    let mut memory = Memory {
        bytes: &bytes,
        base: PHYSICAL,
        len: 1024,
    };
    let device = Device::new(&bytes, Completion::Good);
    device.queue_size.set(4);
    let mut queue = VirtioBlockQueue::new(&mut memory, 128).unwrap();
    assert_eq!(
        queue.configure(&device, &layout()),
        Err(VirtioQueueError::Registers)
    );
    assert_eq!(device.enabled.get(), 0);
    assert_eq!(
        queue.read_sector(0, &mut [0; 512], &device, 0x2000, 2),
        Err(VirtioQueueError::Failed)
    );
}

#[test]
fn reads_both_capacity_words_only_when_the_generation_is_stable() {
    let bytes = core::array::from_fn(|_| Cell::new(0));
    let mut device = Device::new(&bytes, Completion::Good);
    device.capacity = 0x1234_ABCD_0123_4567;
    assert_eq!(
        layout().read_capacity(&device, &device, 1),
        Some(device.capacity)
    );
    assert_eq!(layout().read_capacity(&device, &device, 0), None);
    let mut misaligned = layout();
    misaligned.common.offset += 1;
    assert_eq!(misaligned.read_capacity(&device, &device, 1), None);
    misaligned = layout();
    misaligned.device.offset += 1;
    assert_eq!(misaligned.read_capacity(&device, &device, 1), None);
    device.changing = true;
    device.generation.set(254);
    assert_eq!(layout().read_capacity(&device, &device, 3), None);
    assert_eq!(device.generation.get(), 4);
}

#[test]
fn owned_queue_moves_between_calls_and_returns_its_dma_grant() {
    let bytes = core::array::from_fn(|_| Cell::new(0));
    let memory = Memory {
        bytes: &bytes,
        base: PHYSICAL,
        len: 1024,
    };
    let device = Device::new(&bytes, Completion::Good);
    let mut queue = OwnedVirtioBlockQueue::from_dma(memory, 128)
        .unwrap_or_else(|(_, error)| panic!("{error:?}"));
    queue.configure(&device, &layout()).unwrap();
    let mut out = [0; BLOCK_SECTOR_BYTES];
    queue.read_sector(2, &mut out, &device, 0x2000, 2).unwrap();
    // Moving the queue does not invalidate its internally owned grant.
    let mut moved = queue;
    moved.read_sector(3, &mut out, &device, 0x2000, 2).unwrap();
    assert!(
        out.iter()
            .enumerate()
            .all(|(i, byte)| *byte == ((3 * 17 + i) % 251) as u8)
    );
    let memory = moved.into_dma();
    assert_eq!(memory.device_address(0), Some(PHYSICAL));
    assert_eq!(memory.read16(130), Some(2));
}

#[test]
fn owned_initialization_returns_the_grant_on_failure() {
    let bytes = core::array::from_fn(|_| Cell::new(0xA5));
    let memory = Memory {
        bytes: &bytes,
        base: PHYSICAL,
        len: 1024,
    };
    let (mut memory, error) = match OwnedVirtioBlockQueue::from_dma(memory, 0) {
        Err(failure) => failure,
        Ok(_) => panic!("zero capacity was accepted"),
    };
    assert_eq!(error, VirtioQueueError::Capacity);
    assert_eq!(memory.read8(0), Some(0xA5));
    memory.write8(0, 7).unwrap();
    assert_eq!(bytes[0].get(), 7);
}
