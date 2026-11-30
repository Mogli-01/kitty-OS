//! Hardware abstraction traits shared by the kernel and the drivers.
//!
//! Drivers (`drivers/`, Codex) are `#![forbid(unsafe_code)]` crates that do
//! not depend on the kernel. They talk to hardware only through these
//! traits; the kernel implements them on top of its audited `unsafe` port
//! and MMIO layers and hands drivers *capability objects* for exactly the
//! registers they are allowed to touch (docs/DECISIONS.md D-038).
//!
//! All methods return `Option`: `None` means the offset is not part of the
//! granted range (or is misaligned). Drivers must treat that as a bug in
//! their own logic, never as a reason to fall back to something unsafe.

#![no_std]
#![forbid(unsafe_code)]

/// A small set of x86 I/O ports granted to one driver, addressed by offset
/// from the device's base port.
pub trait PortBlock {
    /// Reads one byte from `base + offset`.
    fn read8(&self, offset: u16) -> Option<u8>;
    /// Writes one byte to `base + offset`.
    fn write8(&self, offset: u16, value: u8) -> Option<()>;
}

/// A memory-mapped register window granted to one driver, addressed by byte
/// offset. Accesses are volatile and naturally aligned.
pub trait RegisterBlock {
    /// Reads an 8-bit register, if this capability permits that width.
    fn read8(&self, _offset: u64) -> Option<u8> {
        None
    }
    /// Writes an 8-bit register, if this capability permits that width.
    fn write8(&self, _offset: u64, _value: u8) -> Option<()> {
        None
    }
    /// Reads a naturally aligned 16-bit register.
    fn read16(&self, _offset: u64) -> Option<u16> {
        None
    }
    /// Writes a naturally aligned 16-bit register.
    fn write16(&self, _offset: u64, _value: u16) -> Option<()> {
        None
    }
    /// Reads a 32-bit register.
    fn read32(&self, offset: u64) -> Option<u32>;
    /// Writes a 32-bit register.
    fn write32(&self, offset: u64, value: u32) -> Option<()>;
    /// Reads a 64-bit register.
    fn read64(&self, offset: u64) -> Option<u64>;
    /// Writes a 64-bit register.
    fn write64(&self, offset: u64, value: u64) -> Option<()>;
}

/// Memory shared with a device that does DMA (bus mastering), granted to
/// one driver by the kernel (D-072). Addressed by byte offset; accesses
/// are volatile and naturally aligned, and `None` means out of range or
/// misaligned.
///
/// The driver puts [`DmaMemory::device_address`] values in descriptors
/// for its device. Those are **physical addresses**: never show them
/// anywhere user space can see (serial debug output only).
pub trait DmaMemory {
    /// Size of the buffer in bytes.
    fn len(&self) -> u64;
    /// Whether the buffer is empty.
    fn is_empty(&self) -> bool {
        self.len() == 0
    }
    /// The address the device must use for byte `offset` of the buffer.
    fn device_address(&self, offset: u64) -> Option<u64>;
    /// Reads one byte.
    fn read8(&self, offset: u64) -> Option<u8>;
    /// Reads a 16-bit value.
    fn read16(&self, offset: u64) -> Option<u16>;
    /// Reads a 32-bit value.
    fn read32(&self, offset: u64) -> Option<u32>;
    /// Reads a 64-bit value.
    fn read64(&self, offset: u64) -> Option<u64>;
    /// Writes one byte.
    fn write8(&mut self, offset: u64, value: u8) -> Option<()>;
    /// Writes a 16-bit value.
    fn write16(&mut self, offset: u64, value: u16) -> Option<()>;
    /// Writes a 32-bit value.
    fn write32(&mut self, offset: u64, value: u32) -> Option<()>;
    /// Writes a 64-bit value.
    fn write64(&mut self, offset: u64, value: u64) -> Option<()>;
}

/// A mutable loan preserves the same bounds, alignment and access rules as
/// the DMA capability it borrows. This allows drivers to use the same queue
/// implementation with an owned grant or a temporary mutable loan.
impl<M: DmaMemory + ?Sized> DmaMemory for &mut M {
    fn len(&self) -> u64 {
        (**self).len()
    }
    fn device_address(&self, offset: u64) -> Option<u64> {
        (**self).device_address(offset)
    }
    fn read8(&self, offset: u64) -> Option<u8> {
        (**self).read8(offset)
    }
    fn read16(&self, offset: u64) -> Option<u16> {
        (**self).read16(offset)
    }
    fn read32(&self, offset: u64) -> Option<u32> {
        (**self).read32(offset)
    }
    fn read64(&self, offset: u64) -> Option<u64> {
        (**self).read64(offset)
    }
    fn write8(&mut self, offset: u64, value: u8) -> Option<()> {
        (**self).write8(offset, value)
    }
    fn write16(&mut self, offset: u64, value: u16) -> Option<()> {
        (**self).write16(offset, value)
    }
    fn write32(&mut self, offset: u64, value: u32) -> Option<()> {
        (**self).write32(offset, value)
    }
    fn write64(&mut self, offset: u64, value: u64) -> Option<()> {
        (**self).write64(offset, value)
    }
}
