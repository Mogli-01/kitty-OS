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
        assert_eq!(command & 0xffff, 6); // No fused operation or alternate data pointer format.
        assert_eq!(self.memory.read64(slot + 24), Some(self.memory.base + DATA));
        assert_eq!(self.memory.read64(slot + 32), Some(0)); // No PRP2 for a single page.
        assert_eq!(self.memory.read64(slot + 16), Some(0)); // No metadata pointer.
        assert_eq!(self.memory.read32(slot + 8), Some(0));
        assert_eq!(self.memory.read32(slot + 12), Some(0));
        for offset in (slot + 44..slot + 64).step_by(4) {
            assert_eq!(self.memory.read32(offset), Some(0));
        }
        let namespace = self.memory.read32(slot + 4).unwrap();
        let cns = self.memory.read32(slot + 40).unwrap();
        assert!(cns <= 1);
        assert_eq!(namespace == 0, cns == 1);
        let mut mem = self.memory.bytes.borrow_mut();
        for (at, byte) in mem[DATA as usize..].iter_mut().enumerate() {
            *byte = ((at as u64 + u64::from(namespace) + u64::from(index)) % 251) as u8;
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
            | if self.mode.get() == Mode::Status {
                0x8002
            } else {
                0
            };
        mem[entry + 8..entry + 12].copy_from_slice(&queue.to_le_bytes());
        mem[entry + 12..entry + 16].copy_from_slice(&(u32::from(id) | status << 16).to_le_bytes());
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
