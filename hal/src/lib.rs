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

/// Borrowed register windows preserve the original capability's bounds and widths.
impl<T: RegisterBlock + ?Sized> RegisterBlock for &T {
    fn read8(&self, offset: u64) -> Option<u8> {
        (**self).read8(offset)
    }
    fn write8(&self, offset: u64, value: u8) -> Option<()> {
        (**self).write8(offset, value)
    }
    fn read16(&self, offset: u64) -> Option<u16> {
        (**self).read16(offset)
    }
    fn write16(&self, offset: u64, value: u16) -> Option<()> {
        (**self).write16(offset, value)
    }
    fn read32(&self, offset: u64) -> Option<u32> {
        (**self).read32(offset)
    }
    fn write32(&self, offset: u64, value: u32) -> Option<()> {
        (**self).write32(offset, value)
    }
    fn read64(&self, offset: u64) -> Option<u64> {
        (**self).read64(offset)
    }
    fn write64(&self, offset: u64, value: u64) -> Option<()> {
        (**self).write64(offset, value)
    }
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

#[cfg(test)]
mod register_reference_tests {
    use super::RegisterBlock;
    use core::cell::Cell;

    struct Window(Cell<u64>);
    impl RegisterBlock for Window {
        fn read8(&self, offset: u64) -> Option<u8> {
            (offset == 0).then_some(self.0.get() as u8)
        }
        fn write8(&self, offset: u64, value: u8) -> Option<()> {
            (offset == 0).then(|| self.0.set(u64::from(value)))
        }
        fn read16(&self, offset: u64) -> Option<u16> {
            (offset == 0).then_some(self.0.get() as u16)
        }
        fn write16(&self, offset: u64, value: u16) -> Option<()> {
            (offset == 0).then(|| self.0.set(u64::from(value)))
        }
        fn read32(&self, offset: u64) -> Option<u32> {
            (offset == 0).then_some(self.0.get() as u32)
        }
        fn write32(&self, offset: u64, value: u32) -> Option<()> {
            (offset == 0).then(|| self.0.set(u64::from(value)))
        }
        fn read64(&self, offset: u64) -> Option<u64> {
            (offset == 0).then_some(self.0.get())
        }
        fn write64(&self, offset: u64, value: u64) -> Option<()> {
            (offset == 0).then(|| self.0.set(value))
        }
    }

    #[test]
    fn borrowed_windows_forward_all_widths_and_preserve_bounds() {
        let window = Window(Cell::new(0));
        let capability: &dyn RegisterBlock = &window;
        let nested = &capability;
        fn exercise(nested: impl RegisterBlock) {
            assert_eq!(nested.write8(0, 0x12), Some(()));
            assert_eq!(nested.read8(0), Some(0x12));
            assert_eq!(nested.write16(0, 0x1234), Some(()));
            assert_eq!(nested.read16(0), Some(0x1234));
            assert_eq!(nested.write32(0, 0x1234_5678), Some(()));
            assert_eq!(nested.read32(0), Some(0x1234_5678));
            assert_eq!(nested.write64(0, 0x1234_5678_9abc_def0), Some(()));
            assert_eq!(nested.read64(0), Some(0x1234_5678_9abc_def0));
            for offset in [1, 8, u64::MAX] {
                assert_eq!(nested.read8(offset), None);
                assert_eq!(nested.read16(offset), None);
                assert_eq!(nested.read32(offset), None);
                assert_eq!(nested.read64(offset), None);
                assert_eq!(nested.write8(offset, 0), None);
                assert_eq!(nested.write16(offset, 0), None);
                assert_eq!(nested.write32(offset, 0), None);
                assert_eq!(nested.write64(offset, 0), None);
            }
        }
        exercise(nested);
        assert_eq!(window.0.get(), 0x1234_5678_9abc_def0);
    }
}
