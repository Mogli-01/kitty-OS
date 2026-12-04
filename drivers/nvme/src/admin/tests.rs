extern crate std;

use super::*;
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    vec,
    vec::Vec,
};

#[derive(Clone)]
struct Memory {
    bytes: Rc<RefCell<Vec<u8>>>,
    base: u64,
    length: u64,
    gap: Option<u64>,
    fail_read: Rc<Cell<Option<u64>>>,
    fail_write: Rc<Cell<Option<u64>>>,
}
impl Memory {
    fn new() -> Self {
        Self {
            bytes: Rc::new(RefCell::new(vec![0xa5; ADMIN_DMA_BYTES as usize])),
            base: 0x1_0000_0000,
            length: ADMIN_DMA_BYTES,
            gap: None,
            fail_read: Rc::new(Cell::new(None)),
            fail_write: Rc::new(Cell::new(None)),
        }
    }
}
macro_rules! memory_read {
    ($name:ident, $ty:ty) => {
        fn $name(&self, offset: u64) -> Option<$ty> {
            let size = core::mem::size_of::<$ty>();
            if offset % size as u64 != 0 || self.fail_read.get() == Some(offset) {
                return None;
            }
            let at = usize::try_from(offset).ok()?;
            Some(<$ty>::from_le_bytes(
                self.bytes
                    .borrow()
                    .get(at..at.checked_add(size)?)?
                    .try_into()
                    .ok()?,
            ))
        }
    };
}
macro_rules! memory_write {
    ($name:ident, $ty:ty) => {
        fn $name(&mut self, offset: u64, value: $ty) -> Option<()> {
            let size = core::mem::size_of::<$ty>();
            if offset % size as u64 != 0 || self.fail_write.get() == Some(offset) {
                return None;
            }
            let at = usize::try_from(offset).ok()?;
            self.bytes
                .borrow_mut()
                .get_mut(at..at.checked_add(size)?)?
                .copy_from_slice(&value.to_le_bytes());
            Some(())
        }
    };
}
impl DmaMemory for Memory {
    fn len(&self) -> u64 {
        self.length
    }
    fn device_address(&self, offset: u64) -> Option<u64> {
        if offset >= self.length {
            return None;
        }
        self.base
            .checked_add(offset)?
            .checked_add(u64::from(self.gap == Some(offset)))
    }
    memory_read!(read8, u8);
    memory_read!(read16, u16);
    memory_read!(read32, u32);
    memory_read!(read64, u64);
    memory_write!(write8, u8);
    memory_write!(write16, u16);
    memory_write!(write32, u32);
    memory_write!(write64, u64);
}

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Good,
    Timeout,
    WrongId,
    WrongQueue,
    WrongHead,
    OldPhase,
    Status,
    Fatal,
    Disabled,
}
struct Hardware {
    memory: Memory,
    cap: Cell<u64>,
    cc: Cell<u32>,
    status: Cell<u32>,
    writes: RefCell<Vec<(u64, u64)>>,
    mode: Cell<Mode>,
    commands: Cell<u32>,
    stuck: Cell<bool>,
    fail: Cell<Option<u64>>,
    io_memory: RefCell<Option<Memory>>,
    io_commands: Cell<u32>,
    io_depth: Cell<u16>,
    setup: Cell<u8>,
    fail_opcode: Cell<Option<u8>>,
    sector_bytes: Cell<u32>,
    written: RefCell<Vec<(u64, Vec<u8>)>>,
    flushed: Cell<u32>,
}
impl Hardware {
    fn new(memory: Memory) -> Self {
        Self {
            memory,
            cap: Cell::new((1 << 37) | 63),
            cc: Cell::new(0),
            status: Cell::new(0),
            writes: RefCell::new(Vec::new()),
            mode: Cell::new(Mode::Good),
            commands: Cell::new(0),
            stuck: Cell::new(false),
            fail: Cell::new(None),
            io_memory: RefCell::new(None),
            io_commands: Cell::new(0),
            io_depth: Cell::new(8),
            setup: Cell::new(0),
            fail_opcode: Cell::new(None),
            sector_bytes: Cell::new(512),
            written: RefCell::new(Vec::new()),
            flushed: Cell::new(0),
        }
    }
    fn complete(&self, next_tail: u16) {
        let index = self.commands.get();
        self.commands.set(index + 1);
        if self.mode.get() == Mode::Timeout {
            return;
        }
        if self.mode.get() == Mode::Fatal {
            self.status.set(3);
            return;
        }
        if self.mode.get() == Mode::Disabled {
            self.status.set(0);
            return;
        }
        let slot = u64::from((next_tail + ADMIN_QUEUE_ENTRIES - 1) % ADMIN_QUEUE_ENTRIES) * 64;
        let command = self.memory.read32(slot).unwrap();
        let opcode = command as u8;
        assert_eq!(command & 0xff00, 0);
        let namespace = self.memory.read32(slot + 4).unwrap();
        let cdw10 = self.memory.read32(slot + 40).unwrap();
        let cdw11 = self.memory.read32(slot + 44).unwrap();
        if opcode == 6 {
            assert_eq!(self.memory.read64(slot + 24), Some(self.memory.base + DATA));
            assert!(cdw10 <= 1);
            assert_eq!(namespace == 0, cdw10 == 1);
            assert_eq!(cdw11, 0);
        } else {
            assert_eq!(namespace, 0);
            let io = self.io_memory.borrow();
            let io = io.as_ref().unwrap();
            match opcode {
                9 => {
                    assert_eq!(self.setup.replace(1), 0);
                    assert_eq!((cdw10, cdw11), (7, 0));
                    assert_eq!(self.memory.read64(slot + 24), Some(0));
                }
                5 => {
                    assert_eq!(self.setup.replace(2), 1);
                    assert_eq!(cdw11, 1);
                    assert_eq!(self.memory.read64(slot + 24), Some(io.base + CQ));
                    self.io_depth.set((cdw10 >> 16) as u16 + 1);
                    assert_eq!(cdw10 as u16, 1);
                }
                1 => {
                    assert_eq!(self.setup.replace(3), 2);
                    assert_eq!(cdw11, 0x10001);
                    assert_eq!(self.memory.read64(slot + 24), Some(io.base));
                    assert_eq!(cdw10, (u32::from(self.io_depth.get() - 1) << 16) | 1);
                }
                _ => panic!("unexpected admin opcode"),
            }
        }
        assert_eq!(self.memory.read64(slot + 32), Some(0));
        assert_eq!(self.memory.read64(slot + 16), Some(0));
        assert_eq!(self.memory.read64(slot + 8), Some(0));
        for offset in (slot + 48..slot + 64).step_by(4) {
            assert_eq!(self.memory.read32(offset), Some(0));
        }
        let mut mem = self.memory.bytes.borrow_mut();
        if opcode == 6 {
            for (at, byte) in mem[DATA as usize..].iter_mut().enumerate() {
                *byte = ((at as u64 + u64::from(namespace) + u64::from(index)) % 251) as u8;
            }
        }
        let entry = CQ as usize + (index as usize % ADMIN_QUEUE_ENTRIES as usize) * 16;
        let queue = u32::from(next_tail)
            + match self.mode.get() {
                Mode::WrongQueue => 1 << 16,
                Mode::WrongHead => 1,
                _ => 0,
            };
        let mut phase = index / u32::from(ADMIN_QUEUE_ENTRIES) % 2 == 0;
        if self.mode.get() == Mode::OldPhase {
            phase = !phase;
        }
        let id = ((command >> 16) as u16).wrapping_add(u16::from(self.mode.get() == Mode::WrongId));
        let status = u32::from(phase)
            | if self.mode.get() == Mode::Status || self.fail_opcode.get() == Some(opcode) {
                0x8002
            } else {
                0
            };
        mem[entry + 8..entry + 12].copy_from_slice(&queue.to_le_bytes());
        mem[entry + 12..entry + 16].copy_from_slice(&(u32::from(id) | status << 16).to_le_bytes());
    }
    fn read_complete(&self, next_tail: u16) {
        assert_eq!(self.setup.get(), 3);
        let index = self.io_commands.get();
        self.io_commands.set(index + 1);
        if self.mode.get() == Mode::Timeout {
            return;
        }
        if self.mode.get() == Mode::Fatal {
            self.status.set(3);
            return;
        }
        if self.mode.get() == Mode::Disabled {
            self.status.set(0);
            return;
        }
        let loan = self.io_memory.borrow();
        let memory = loan.as_ref().unwrap();
        let depth = self.io_depth.get();
        let slot = u64::from((next_tail + depth - 1) % depth) * 64;
        let command = memory.read32(slot).unwrap();
        let opcode = command as u8;
        assert_eq!(command & 0xff00, 0);
        assert!(matches!(opcode, 0..=2));
        assert_eq!(memory.read32(slot + 4), Some(1));
        assert_eq!(memory.read64(slot + 8), Some(0));
        assert_eq!(memory.read64(slot + 16), Some(0));
        assert_eq!(
            memory.read64(slot + 24),
            Some(if opcode == 0 { 0 } else { memory.base + DATA })
        );
        assert_eq!(memory.read64(slot + 32), Some(0));
        for at in (slot + 48..slot + 64).step_by(4) {
            assert_eq!(memory.read32(at), Some(0));
        }
        let lba = memory.read64(slot + 40).unwrap();
        let mut mem = memory.bytes.borrow_mut();
        let payload = &mut mem[DATA as usize..DATA as usize + self.sector_bytes.get() as usize];
        match opcode {
            0 => {
                assert_eq!(lba, 0);
                self.flushed.set(self.flushed.get() + 1);
            }
            1 => self.written.borrow_mut().push((lba, payload.to_vec())),
            2 => {
                if let Some((_, stored)) = self
                    .written
                    .borrow()
                    .iter()
                    .rev()
                    .find(|(at, _)| *at == lba)
                {
                    payload.copy_from_slice(stored);
                } else {
                    for (at, byte) in payload.iter_mut().enumerate() {
                        *byte = ((lba * 17 + at as u64) % 251) as u8;
                    }
                }
            }
            _ => unreachable!(),
        }
        let entry = CQ as usize + index as usize % depth as usize * 16;
        let sqid = if self.mode.get() == Mode::WrongQueue {
            0
        } else {
            1
        };
        let head = if self.mode.get() == Mode::WrongHead {
            next_tail ^ 1
        } else {
            next_tail
        };
        let queue = u32::from(head) | (sqid << 16);
        let mut phase = index / u32::from(depth) % 2 == 0;
        if self.mode.get() == Mode::OldPhase {
            phase = !phase;
        }
        let id = ((command >> 16) as u16).wrapping_add(u16::from(self.mode.get() == Mode::WrongId));
        let status = u32::from(phase)
            | if self.mode.get() == Mode::Status || self.fail_opcode.get() == Some(opcode) {
                0x8002
            } else {
                0
            };
        mem[entry + 8..entry + 12].copy_from_slice(&queue.to_le_bytes());
        mem[entry + 12..entry + 16]
            .copy_from_slice(&(u32::from(id) | (status << 16)).to_le_bytes());
    }
}
impl RegisterBlock for Hardware {
    fn read32(&self, offset: u64) -> Option<u32> {
        if self.fail.get() == Some(offset) {
            return None;
        }
        match offset {
            CC => Some(self.cc.get()),
            CSTS => Some(self.status.get()),
            _ => None,
        }
    }
    fn write32(&self, offset: u64, value: u32) -> Option<()> {
        if self.fail.get() == Some(offset) {
            return None;
        }
        self.writes.borrow_mut().push((offset, u64::from(value)));
        match offset {
            CC => {
                self.cc.set(value);
                if !self.stuck.get() {
                    self.status.set(value & 1);
                }
            }
            0x1000 => self.complete(value as u16),
            0x1004 => assert!(value < u32::from(ADMIN_QUEUE_ENTRIES)),
            0x1008 => self.read_complete(value as u16),
            0x100c => assert!(value < u32::from(self.io_depth.get())),
            _ => {}
        }
        Some(())
    }
    fn read64(&self, offset: u64) -> Option<u64> {
        (offset == 0 && self.fail.get() != Some(offset)).then(|| self.cap.get())
    }
    fn write64(&self, offset: u64, value: u64) -> Option<()> {
        if self.fail.get() == Some(offset) {
            return None;
        }
        self.writes.borrow_mut().push((offset, value));
        Some(())
    }
}
fn running() -> (AdminQueue<Memory>, Hardware) {
    let memory = Memory::new();
    let hw = Hardware::new(memory.clone());
    let mut queue = AdminQueue::new(memory).unwrap_or_else(|_| panic!("DMA setup"));
    queue.configure(&hw, 0x1008).unwrap();
    queue.start(&hw, 4).unwrap();
    (queue, hw)
}

#[test]
fn configuration_uses_separate_pages_and_preserves_64_bit_addresses() {
    let (queue, hw) = running();
    assert!(hw.writes.borrow().contains(&(0x24, 7 | (7 << 16))));
    assert!(hw.writes.borrow().contains(&(0x28, hw.memory.base)));
    assert!(hw.writes.borrow().contains(&(0x30, hw.memory.base + CQ)));
    assert!(hw.writes.borrow().contains(&(0x0c, u64::from(u32::MAX))));
    assert!(hw.memory.bytes.borrow().iter().all(|byte| *byte == 0));
    disable(&hw, 4).unwrap();
    assert_eq!(hw.status.get(), 0);
    assert_eq!(queue.into_dma().base, hw.memory.base);
}

#[test]
fn rejects_short_unaligned_wrapping_noncontiguous_and_unwritable_dma() {
    for variant in 0..5 {
        let mut memory = Memory::new();
        match variant {
            0 => memory.length -= 1,
            1 => memory.base += 1,
            2 => memory.base = !4095u64,
            3 => memory.gap = Some(4101),
            _ => memory.fail_write.set(Some(8192)),
        }
        let original = memory.bytes.clone();
        let (returned, error) = AdminQueue::new(memory).err().unwrap();
        assert_eq!(error, AdminError::Memory);
        assert!(Rc::ptr_eq(&original, &returned.bytes));
    }
}

#[test]
fn unsupported_or_active_hardware_is_rejected_before_mmio_writes() {
    for variant in 0..5 {
        let memory = Memory::new();
        let hw = Hardware::new(memory.clone());
        let mut queue = AdminQueue::new(memory).unwrap_or_else(|_| panic!("setup"));
        let window = match variant {
            0 => 0x1007,
            1 => {
                hw.cap.set(u64::MAX);
                0x1008
            }
            2 => {
                hw.cc.set(1);
                0x1008
            }
            3 => {
                hw.status.set(1);
                0x1008
            }
            _ => {
                hw.status.set(2);
                0x1008
            }
        };
        assert!(queue.configure(&hw, window).is_err());
        assert!(hw.writes.borrow().is_empty());
        hw.cc.set(0);
        hw.status.set(0);
        hw.cap.set((1 << 37) | 63);
        queue.configure(&hw, 0x1008).unwrap();
    }
}

#[test]
fn identifies_controller_and_namespaces_across_many_ring_wraps() {
    let (mut queue, hw) = running();
    let mut out = [0xa5; 4096];
    for index in 0u32..40 {
        let namespace = if index % 2 == 0 { 0 } else { 0xffff_fffe };
        if namespace == 0 {
            queue.identify_controller(&hw, &mut out, 4).unwrap();
        } else {
            queue
                .identify_namespace(&hw, namespace, &mut out, 4)
                .unwrap();
        }
        for (at, byte) in out.iter().enumerate() {
            assert_eq!(
                *byte,
                ((at as u64 + u64::from(namespace) + u64::from(index)) % 251) as u8
            );
        }
    }
    assert_eq!(hw.commands.get(), 40);
    assert_eq!(
        hw.writes
            .borrow()
            .iter()
            .filter(|(at, _)| *at == 0x1004)
            .count(),
        40
    );
}

#[test]
fn invalid_namespace_or_output_is_retryable_without_submitting_dma() {
    let (mut queue, hw) = running();
    let mut out = [0xa5; 4096];
    for id in [0, u32::MAX] {
        assert_eq!(
            queue.identify_namespace(&hw, id, &mut out, 4),
            Err(AdminError::Bounds)
        );
    }
    for len in [0, 4095] {
        assert_eq!(
            queue.identify_controller(&hw, &mut out[..len], 4),
            Err(AdminError::Bounds)
        );
    }
    assert_eq!(hw.commands.get(), 0);
    assert_eq!(out, [0xa5; 4096]);
    queue.identify_controller(&hw, &mut out, 4).unwrap();
}

#[test]
fn rejects_invalid_completions_timeouts_and_controller_failures_without_publishing() {
    for (mode, error) in [
        (Mode::Timeout, AdminError::Timeout),
        (Mode::OldPhase, AdminError::Timeout),
        (Mode::WrongId, AdminError::Completion),
        (Mode::WrongQueue, AdminError::Completion),
        (Mode::WrongHead, AdminError::Completion),
        (Mode::Status, AdminError::DeviceStatus(0x8002)),
        (Mode::Fatal, AdminError::Fatal),
        (Mode::Disabled, AdminError::State),
    ] {
        let (mut queue, hw) = running();
        hw.mode.set(mode);
        let mut out = [0xa5; 4096];
        assert_eq!(queue.identify_namespace(&hw, 1, &mut out, 3), Err(error));
        assert_eq!(out, [0xa5; 4096]);
        hw.mode.set(Mode::Good);
        assert_eq!(
            queue.identify_controller(&hw, &mut out, 4),
            Err(AdminError::Poisoned)
        );
        assert_eq!(hw.commands.get(), 1);
        assert!(!hw.writes.borrow().iter().any(|(at, _)| *at == 0x1004));
    }
}

#[test]
fn inaccessible_dma_or_registers_poison_the_queue_and_preserve_the_output() {
    for variant in 0..7 {
        let (mut queue, hw) = running();
        match variant {
            0 => hw.memory.fail_write.set(Some(DATA)),
            1 => hw.memory.fail_read.set(Some(CQ + 14)),
            2 => hw.memory.fail_read.set(Some(CQ + 8)),
            3 => hw.memory.fail_read.set(Some(DATA + 4095)),
            4 => hw.fail.set(Some(0x1000)),
            5 => hw.fail.set(Some(0x1004)),
            _ => hw.fail.set(Some(CSTS)),
        }
        let mut out = [0xa5; 4096];
        assert!(queue.identify_namespace(&hw, 1, &mut out, 4).is_err());
        assert_eq!(out, [0xa5; 4096]);
        hw.memory.fail_read.set(None);
        hw.memory.fail_write.set(None);
        hw.fail.set(None);
        assert_eq!(
            queue.identify_controller(&hw, &mut out, 4),
            Err(AdminError::Poisoned)
        );
    }
}

#[test]
fn enforces_start_configuration_and_stop_state_transitions() {
    let memory = Memory::new();
    let hw = Hardware::new(memory.clone());
    let mut queue = AdminQueue::new(memory).unwrap_or_else(|_| panic!("setup"));
    let mut out = [0; 4096];
    assert_eq!(queue.start(&hw, 4), Err(AdminError::State));
    assert_eq!(
        queue.identify_controller(&hw, &mut out, 4),
        Err(AdminError::State)
    );
    queue.configure(&hw, 0x1008).unwrap();
    assert_eq!(queue.configure(&hw, 0x1008), Err(AdminError::State));
    hw.stuck.set(true);
    assert_eq!(queue.start(&hw, 4), Err(AdminError::Timeout));
    assert_eq!(queue.start(&hw, 4), Err(AdminError::Poisoned));
    hw.status.set(1);
    assert_eq!(disable(&hw, 4), Err(AdminError::Timeout));
    hw.stuck.set(false);
    disable(&hw, 4).unwrap();
}

#[test]
fn partial_configuration_failure_is_not_retryable() {
    let memory = Memory::new();
    let hw = Hardware::new(memory.clone());
    let mut queue = AdminQueue::new(memory).unwrap_or_else(|_| panic!("setup"));
    hw.fail.set(Some(0x30));
    assert_eq!(queue.configure(&hw, 0x1008), Err(AdminError::Registers));
    hw.fail.set(None);
    assert_eq!(queue.configure(&hw, 0x1008), Err(AdminError::Poisoned));
}

fn geometry(bytes: u32) -> crate::Namespace {
    let mut raw = [0; 4096];
    raw[..8].copy_from_slice(&(1u64 << 40).to_le_bytes());
    raw[8..16].copy_from_slice(&(1u64 << 40).to_le_bytes());
    raw[130] = bytes.trailing_zeros() as u8;
    crate::Namespace::from_identify(&raw).unwrap()
}
fn with_io(
    bytes: u32,
    max_entries: u16,
) -> (AdminQueue<Memory>, crate::ReadQueue<Memory>, Hardware) {
    let memory = Memory::new();
    let hw = Hardware::new(memory.clone());
    hw.cap.set((1 << 37) | u64::from(max_entries - 1));
    hw.sector_bytes.set(bytes);
    let mut admin = AdminQueue::new(memory).unwrap_or_else(|_| panic!("admin"));
    admin.configure(&hw, 0x1010).unwrap();
    admin.start(&hw, 4).unwrap();
    let mut data = Memory::new();
    data.base += ADMIN_DMA_BYTES;
    *hw.io_memory.borrow_mut() = Some(data.clone());
    let queue = crate::ReadQueue::new(data, 1, geometry(bytes)).unwrap_or_else(|_| panic!("I/O"));
    (admin, queue, hw)
}
#[test]
fn reads_native_sectors_and_high_lbas_with_bounded_queue_sizes_and_phase_wraps() {
    for (bytes, capacity, commands) in [(512, 2, 17), (512, 8, 17), (4096, 8, 1)] {
        let (mut admin, mut queue, hw) = with_io(bytes, capacity);
        admin.create_io_queues(&hw, &mut queue, 4).unwrap();
        assert_eq!(hw.io_depth.get(), capacity);
        let mut out = [0; 4096];
        for index in 0..commands {
            let lba = (1u64 << 32) + index;
            queue
                .read_sector(&hw, lba, &mut out[..bytes as usize], 4)
                .unwrap();
            for (at, byte) in out[..bytes as usize].iter().enumerate() {
                assert_eq!(*byte, ((lba * 17 + at as u64) % 251) as u8);
            }
        }
        assert_eq!(hw.io_commands.get(), commands as u32);
    }
}
#[test]
fn io_creation_and_read_bounds_are_checked_before_command_publication() {
    let (mut admin, mut queue, hw) = with_io(512, 8);
    let mut out = [0xa5; 512];
    assert_eq!(
        queue.read_sector(&hw, 0, &mut out, 4),
        Err(AdminError::State)
    );
    admin.create_io_queues(&hw, &mut queue, 4).unwrap();
    assert_eq!(
        admin.create_io_queues(&hw, &mut queue, 4),
        Err(AdminError::State)
    );
    for lba in [1 << 40, u64::MAX] {
        assert_eq!(
            queue.read_sector(&hw, lba, &mut out, 4),
            Err(AdminError::Bounds)
        );
    }
    assert_eq!(
        queue.read_sector(&hw, 0, &mut out[..511], 4),
        Err(AdminError::Bounds)
    );
    assert_eq!(out, [0xa5; 512]);
    assert_eq!(hw.io_commands.get(), 0);
    queue.read_sector(&hw, (1 << 40) - 1, &mut out, 4).unwrap();
}
#[test]
fn failed_io_creation_requires_controller_teardown() {
    for opcode in [9, 5, 1] {
        let (mut admin, mut queue, hw) = with_io(512, 8);
        hw.fail_opcode.set(Some(opcode));
        assert_eq!(
            admin.create_io_queues(&hw, &mut queue, 4),
            Err(AdminError::DeviceStatus(0x8002))
        );
        assert_eq!(
            queue.read_sector(&hw, 0, &mut [0; 512], 4),
            Err(AdminError::Poisoned)
        );
        assert_eq!(
            admin.create_io_queues(&hw, &mut queue, 4),
            Err(AdminError::Poisoned)
        );
    }
}
#[test]
fn io_rejects_admin_completions_and_preserves_output_on_timeout_and_dma_errors() {
    for variant in 0..3 {
        let (mut admin, mut queue, hw) = with_io(512, 8);
        admin.create_io_queues(&hw, &mut queue, 4).unwrap();
        match variant {
            0 => hw.mode.set(Mode::WrongQueue),
            1 => hw.mode.set(Mode::Timeout),
            _ => hw
                .io_memory
                .borrow()
                .as_ref()
                .unwrap()
                .fail_read
                .set(Some(DATA + 511)),
        }
        let mut out = [0xa5; 512];
        assert!(queue.read_sector(&hw, 7, &mut out, 4).is_err());
        assert_eq!(out, [0xa5; 512]);
        assert_eq!(
            queue.read_sector(&hw, 7, &mut out, 4),
            Err(AdminError::Poisoned)
        );
        assert_eq!(hw.io_commands.get(), 1);
    }
}
#[test]
fn io_memory_is_returned_on_invalid_namespace_and_short_windows_never_create_queues() {
    let memory = Memory::new();
    let original = memory.bytes.clone();
    let (returned, error) = crate::ReadQueue::new(memory, 0, geometry(512))
        .err()
        .unwrap();
    assert_eq!(error, AdminError::Bounds);
    assert!(Rc::ptr_eq(&original, &returned.bytes));
    let (mut admin, mut queue, hw) = with_io(512, 8);
    admin.window_bytes = 0x1008;
    assert!(matches!(
        admin.create_io_queues(&hw, &mut queue, 4),
        Err(AdminError::Controller(_))
    ));
    assert_eq!(hw.commands.get(), 0);
    admin.window_bytes = 0x1010;
    admin.create_io_queues(&hw, &mut queue, 4).unwrap();
    assert_eq!(hw.commands.get(), 3);
}

#[test]
fn reads_additional_native_sector_sizes() {
    for bytes in [1024, 2048] {
        let (mut admin, mut queue, hw) = with_io(bytes, 8);
        admin.create_io_queues(&hw, &mut queue, 4).unwrap();
        let mut out = [0; 2048];
        queue
            .read_sector(&hw, 19, &mut out[..bytes as usize], 4)
            .unwrap();
        for (index, byte) in out[..bytes as usize].iter().enumerate() {
            assert_eq!(*byte, ((19 * 17 + index) % 251) as u8);
        }
    }
}

#[test]
fn explicit_writes_preserve_native_payload_high_lbas_and_ring_reuse() {
    for (bytes, commands) in [(512, 9), (1024, 1), (2048, 1), (4096, 1)] {
        let (mut admin, mut reader, hw) = with_io(bytes, 2);
        admin.create_io_queues(&hw, &mut reader, 4).unwrap();
        let mut queue = reader.into_writable();
        let input: Vec<u8> = (0..bytes).map(|i| (i % 251) as u8).collect();
        let mut out = vec![0; bytes as usize];
        for index in 0..commands {
            let lba = (1 << 32) + index;
            queue.write_sector(&hw, lba, &input, 4).unwrap();
            queue.flush(&hw, 4).unwrap();
            queue.read_sector(&hw, lba, &mut out, 4).unwrap();
            assert_eq!(out, input);
        }
        assert_eq!(hw.flushed.get(), commands as u32);
        assert_eq!(hw.io_commands.get(), commands as u32 * 3);
        assert_eq!(queue.into_dma().base, hw.memory.base + ADMIN_DMA_BYTES);
    }
}

#[test]
fn write_preflight_rejects_bounds_without_dma_or_doorbells_and_remains_usable() {
    let (mut admin, mut reader, hw) = with_io(512, 8);
    admin.create_io_queues(&hw, &mut reader, 4).unwrap();
    let mut queue = reader.into_writable();
    let original = hw
        .io_memory
        .borrow()
        .as_ref()
        .unwrap()
        .bytes
        .borrow()
        .clone();
    for lba in [1 << 40, u64::MAX] {
        assert_eq!(
            queue.write_sector(&hw, lba, &[7; 512], 4),
            Err(AdminError::Bounds)
        );
    }
    for length in [0, 511, 513, 4096] {
        assert_eq!(
            queue.write_sector(&hw, 0, &vec![7; length], 4),
            Err(AdminError::Bounds)
        );
    }
    assert_eq!(hw.io_commands.get(), 0);
    assert_eq!(
        *hw.io_memory.borrow().as_ref().unwrap().bytes.borrow(),
        original
    );
    queue
        .write_sector(&hw, (1 << 40) - 1, &[7; 512], 4)
        .unwrap();
    queue.flush(&hw, 4).unwrap();
}

#[test]
fn write_staging_failure_never_rings_doorbell_and_requires_teardown() {
    let (mut admin, mut reader, hw) = with_io(512, 8);
    admin.create_io_queues(&hw, &mut reader, 4).unwrap();
    let mut queue = reader.into_writable();
    hw.io_memory
        .borrow()
        .as_ref()
        .unwrap()
        .fail_write
        .set(Some(DATA + 504));
    assert_eq!(
        queue.write_sector(&hw, 0, &[7; 512], 4),
        Err(AdminError::Memory)
    );
    assert_eq!(hw.io_commands.get(), 0);
    assert!(hw.written.borrow().is_empty());
    assert_eq!(queue.flush(&hw, 4), Err(AdminError::Poisoned));
    assert_eq!(
        queue.write_sector(&hw, 0, &[7; 512], 4),
        Err(AdminError::Poisoned)
    );
}

#[test]
fn write_and_flush_failures_poison_without_retrying_or_promising_rollback() {
    for flush in [false, true] {
        for mode in [
            Mode::Timeout,
            Mode::WrongId,
            Mode::WrongQueue,
            Mode::WrongHead,
            Mode::OldPhase,
            Mode::Status,
            Mode::Fatal,
            Mode::Disabled,
        ] {
            let (mut admin, mut reader, hw) = with_io(512, 8);
            admin.create_io_queues(&hw, &mut reader, 4).unwrap();
            let mut queue = reader.into_writable();
            hw.mode.set(mode);
            let result = if flush {
                queue.flush(&hw, 2)
            } else {
                queue.write_sector(&hw, 0, &[7; 512], 2)
            };
            assert!(result.is_err());
            assert_eq!(queue.flush(&hw, 2), Err(AdminError::Poisoned));
            assert_eq!(
                queue.read_sector(&hw, 0, &mut [0; 512], 2),
                Err(AdminError::Poisoned)
            );
            assert_eq!(hw.io_commands.get(), 1);
        }
    }
}
