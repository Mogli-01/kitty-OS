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
}
impl Memory {
    fn new() -> Self {
        Self {
            bytes: Rc::new(RefCell::new(vec![0; DMA_BYTES as usize])),
            base: 0x100000,
            length: DMA_BYTES,
            gap: None,
            fail_read: Rc::new(Cell::new(None)),
        }
    }
}
macro_rules! read {
    ($name:ident, $ty:ty) => {
        fn $name(&self, offset: u64) -> Option<$ty> {
            let size = core::mem::size_of::<$ty>();
            if self.fail_read.get() == Some(offset) || offset % size as u64 != 0 {
                return None;
            }
            let at = usize::try_from(offset).ok()?;
            Some(<$ty>::from_le_bytes(
                self.bytes.borrow().get(at..at + size)?.try_into().ok()?,
            ))
        }
    };
}
macro_rules! write {
    ($name:ident, $ty:ty) => {
        fn $name(&mut self, offset: u64, value: $ty) -> Option<()> {
            let size = core::mem::size_of::<$ty>();
            if offset % size as u64 != 0 {
                return None;
            }
            let at = usize::try_from(offset).ok()?;
            self.bytes
                .borrow_mut()
                .get_mut(at..at + size)?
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
        (offset < self.length)
            .then(|| {
                self.base
                    .checked_add(offset + u64::from(self.gap == Some(offset)))
            })
            .flatten()
    }
    read!(read8, u8);
    read!(read16, u16);
    read!(read32, u32);
    read!(read64, u64);
    write!(write8, u8);
    write!(write16, u16);
    write!(write32, u32);
    write!(write64, u64);
}
#[derive(Clone, Copy, Eq, PartialEq)]
enum Mode {
    Good,
    Timeout,
    DeviceError,
    BadTransfer,
    BadIdentify,
}
struct Hardware {
    memory: Memory,
    regs: RefCell<Vec<u32>>,
    mode: Cell<Mode>,
    commands: Cell<u32>,
    delay: Cell<u32>,
    sector_bytes: u32,
    stuck: Cell<bool>,
    denied: Cell<bool>,
}
const BASE: u64 = 0x200;
impl Hardware {
    fn new(memory: Memory, sector_bytes: u32) -> Self {
        let hw = Self {
            memory,
            regs: RefCell::new(vec![0; 0x1100 / 4]),
            mode: Cell::new(Mode::Good),
            commands: Cell::new(0),
            delay: Cell::new(0),
            sector_bytes,
            stuck: Cell::new(false),
            denied: Cell::new(false),
        };
        hw.put(GHC, AE | IE);
        hw.put(PI, 5);
        for base in [0x100, BASE] {
            hw.put(base + 0x18, ST | FRE | CR | FR);
        }
        hw.put(BASE + 0x28, 0x123);
        hw.put(BASE + 0x24, 0x101);
        hw
    }
    fn put(&self, at: u64, value: u32) {
        self.regs.borrow_mut()[at as usize / 4] = value;
    }
    fn get(&self, at: u64) -> u32 {
        self.regs.borrow()[at as usize / 4]
    }
    fn complete(&self) {
        let mut mem = self.memory.bytes.borrow_mut();
        let word = |at: usize| u32::from_le_bytes(mem[at..at + 4].try_into().unwrap());
        assert_eq!(word(0), 5 | (1 << 16)); // no write/ATAPI flag
        assert_eq!(word(8), self.memory.base as u32 + TABLE as u32);
        assert_eq!(word(12), 0);
        assert_eq!(
            word(TABLE as usize + 0x80),
            self.memory.base as u32 + DATA as u32
        );
        assert_eq!(word(TABLE as usize + 0x84), 0);
        let command = mem[TABLE as usize + 2];
        let bytes = if command == 0xEC {
            512
        } else {
            self.sector_bytes as usize
        };
        assert_eq!(word(TABLE as usize + 0x8C), bytes as u32 - 1);
        if command == 0xEC {
            let at = DATA as usize;
            if self.mode.get() != Mode::BadIdentify {
                mem[at + 98..at + 100].copy_from_slice(&0x0300u16.to_le_bytes());
                mem[at + 166..at + 168].copy_from_slice(&0x4400u16.to_le_bytes());
                mem[at + 200..at + 208].copy_from_slice(&4096u64.to_le_bytes());
                mem[at + 212..at + 214].copy_from_slice(
                    &(if bytes == self.sector_bytes as usize {
                        0x4000u16
                    } else {
                        0x5000u16
                    })
                    .to_le_bytes(),
                );
                mem[at + 234..at + 238].copy_from_slice(&(self.sector_bytes / 2).to_le_bytes());
            }
        } else {
            assert_eq!(command, 0x25);
            let t = TABLE as usize;
            assert_eq!(&mem[t + 12..t + 14], &[1, 0]);
            let lba = u64::from_le_bytes([
                mem[t + 4],
                mem[t + 5],
                mem[t + 6],
                mem[t + 8],
                mem[t + 9],
                mem[t + 10],
                0,
                0,
            ]);
            for (index, byte) in mem[DATA as usize..DATA as usize + bytes]
                .iter_mut()
                .enumerate()
            {
                *byte = ((lba * 17 + index as u64) % 251) as u8;
            }
        }
        let transferred = if self.mode.get() == Mode::BadTransfer {
            bytes - 1
        } else {
            bytes
        };
        mem[4..8].copy_from_slice(&(transferred as u32).to_le_bytes());
        drop(mem);
        if self.mode.get() == Mode::DeviceError {
            self.put(BASE + 0x10, TFES);
            self.put(BASE + 0x20, 1);
        }
        self.put(BASE + 0x38, 0);
    }
}
impl RegisterBlock for Hardware {
    fn read32(&self, at: u64) -> Option<u32> {
        if self.denied.get() {
            return None;
        }
        if at == BASE + 0x38 && self.get(at) == 1 && self.mode.get() != Mode::Timeout {
            if self.delay.get() == 0 {
                self.complete();
            } else {
                self.delay.set(self.delay.get() - 1);
            }
        }
        self.regs.borrow().get(at as usize / 4).copied()
    }
    fn write32(&self, at: u64, mut value: u32) -> Option<()> {
        if self.denied.get() {
            return None;
        }
        if at == 8 || (at >= 0x100 && matches!((at - 0x100) % 0x80, 0x10 | 0x30)) {
            value = self.get(at) & !value;
        }
        if at >= 0x100 && (at - 0x100) % 0x80 == 0x18 {
            value &= !(CR | FR);
            if self.stuck.get() || value & ST != 0 {
                value |= CR;
            }
            if self.stuck.get() || value & FRE != 0 {
                value |= FR;
            }
        }
        self.put(at, value);
        if at == BASE + 0x38 && value == 1 {
            self.commands.set(self.commands.get() + 1);
            self.delay.set(1);
        }
        Some(())
    }
    fn read64(&self, _: u64) -> Option<u64> {
        None
    }
    fn write64(&self, _: u64, _: u64) -> Option<()> {
        None
    }
}
fn ready(size: u32) -> (ReadQueue<Memory>, Hardware) {
    let memory = Memory::new();
    let hw = Hardware::new(memory.clone(), size);
    stop_all(&hw, 10).unwrap();
    let mut queue = ReadQueue::new(memory, 2).unwrap_or_else(|_| panic!("memory refused"));
    queue.configure(&hw).unwrap();
    (queue, hw)
}
#[test]
fn stops_all_old_engines_and_checks_dma_capability_before_configuration() {
    for variant in 0..5 {
        let mut memory = Memory::new();
        match variant {
            0 => memory.length -= 1,
            1 => memory.base += 1,
            2 => memory.base = 1 << 32,
            3 => memory.base = (1 << 32) - 4096,
            _ => memory.gap = Some(DATA),
        }
        let original = Rc::clone(&memory.bytes);
        let (returned, error) = match ReadQueue::new(memory, 2) {
            Err(error) => error,
            Ok(_) => panic!("invalid DMA accepted"),
        };
        assert_eq!(error, QueueError::Memory);
        assert!(Rc::ptr_eq(&original, &returned.bytes));
    }
    let (queue, hw) = ready(512);
    for base in [0x100, BASE] {
        assert_eq!(hw.get(base + 0x18) & (ST | FRE | CR | FR), 0);
        assert_eq!(hw.get(base + 0x14), 0);
    }
    assert_eq!(hw.commands.get(), 0);
    assert_eq!(queue.geometry(), None);
    hw.stuck.set(true);
    hw.put(BASE + 0x18, ST | FRE | CR | FR);
    assert_eq!(stop_all(&hw, 2), Err(QueueError::Timeout));
}
#[test]
fn validates_port_type_state_and_register_access_before_issuing_commands() {
    for variant in 0..5 {
        let (mut queue, hw) = ready(512);
        queue.configured = false;
        match variant {
            0 => hw.put(BASE + 0x24, 0xEB14_0101),
            1 => hw.put(BASE + 0x28, 0),
            2 => hw.put(BASE + 0x38, 2),
            3 => hw.put(0x100 + 0x18, ST | FRE | CR | FR),
            _ => hw.denied.set(true),
        }
        assert!(queue.configure(&hw).is_err());
        assert_eq!(hw.commands.get(), 0);
    }
}
#[test]
fn identifies_and_reuses_one_read_slot_for_512_and_4096_byte_sectors() {
    for size in [512, 4096] {
        let (mut queue, hw) = ready(size);
        assert_eq!(
            queue.read_sector(&hw, 0, &mut [0; 512], 10),
            Err(QueueError::State)
        );
        let geometry = queue.identify(&hw, 10).unwrap();
        assert_eq!(geometry.sector_count(), 4096);
        assert_eq!(geometry.sector_bytes(), size);
        let mut out = vec![0xA5; size as usize];
        assert_eq!(
            queue.read_sector(&hw, 4096, &mut out, 10),
            Err(QueueError::Bounds)
        );
        assert_eq!(
            queue.read_sector(&hw, u64::MAX, &mut out, 10),
            Err(QueueError::Bounds)
        );
        assert_eq!(
            queue.read_sector(&hw, 0, &mut out[..511], 10),
            Err(QueueError::Bounds)
        );
        assert!(out.iter().all(|byte| *byte == 0xA5));
        assert_eq!(hw.commands.get(), 1);
        for lba in [0, 1, 4095, 0] {
            queue.read_sector(&hw, lba, &mut out, 10).unwrap();
            for (index, byte) in out.iter().enumerate() {
                assert_eq!(*byte, ((lba * 17 + index as u64) % 251) as u8);
            }
        }
        assert_eq!(hw.commands.get(), 5);
        stop_all(&hw, 10).unwrap();
        let _grant = queue.into_dma();
    }
}
#[test]
fn failures_poison_the_queue_and_never_publish_partial_or_stale_data() {
    for mode in [Mode::Timeout, Mode::DeviceError, Mode::BadTransfer] {
        let (mut queue, hw) = ready(512);
        queue.identify(&hw, 10).unwrap();
        hw.mode.set(mode);
        let mut out = [0xA5; 512];
        let expected = match mode {
            Mode::Timeout => QueueError::Timeout,
            Mode::DeviceError => QueueError::Device,
            _ => QueueError::Transfer,
        };
        assert_eq!(queue.read_sector(&hw, 0, &mut out, 3), Err(expected));
        assert_eq!(out, [0xA5; 512]);
        let submitted = hw.commands.get();
        hw.mode.set(Mode::Good);
        assert_eq!(
            queue.read_sector(&hw, 1, &mut out, 10),
            Err(QueueError::Poisoned)
        );
        assert_eq!(hw.commands.get(), submitted);
    }
    let (mut queue, hw) = ready(512);
    queue.identify(&hw, 10).unwrap();
    hw.memory.fail_read.set(Some(DATA + 10));
    let mut out = [0xA5; 512];
    assert_eq!(
        queue.read_sector(&hw, 0, &mut out, 10),
        Err(QueueError::Memory)
    );
    assert_eq!(out, [0xA5; 512]);
    assert_eq!(
        queue.read_sector(&hw, 0, &mut out, 10),
        Err(QueueError::Poisoned)
    );
}
#[test]
fn refuses_untrusted_identification_and_preserves_the_poison_afterward() {
    let (mut queue, hw) = ready(512);
    hw.mode.set(Mode::BadIdentify);
    assert_eq!(
        queue.identify(&hw, 10),
        Err(QueueError::Geometry(Error::UnsupportedCommands))
    );
    assert_eq!(queue.identify(&hw, 10), Err(QueueError::Poisoned));
    assert_eq!(hw.commands.get(), 1);
}

#[test]
fn discovery_skips_unimplemented_packet_and_inactive_ports() {
    let hardware = Hardware::new(Memory::new(), 512);
    hardware.put(PI, 0b1101);
    let at = |port: u8| port_base(port);
    for port in [0, 1, 2, 3] {
        hardware.put(at(port) + 0x28, 0x123);
        hardware.put(at(port) + 0x24, 0x101);
    }
    hardware.put(at(0) + 0x24, 0xeb14_0101);
    hardware.put(at(2) + 0x28, 0x603);

    assert_eq!(first_ata_port(&hardware), Ok(Some(3)));
    hardware.put(PI, 0b0101);
    assert_eq!(first_ata_port(&hardware), Ok(None));
    hardware.denied.set(true);
    assert_eq!(first_ata_port(&hardware), Err(QueueError::Registers));
}
