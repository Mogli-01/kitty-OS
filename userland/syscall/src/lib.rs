//! Types and wrappers for the kitty-OS user ABI (docs/FASE6.md §3).
//! Live calls are available in freestanding x86-64 kitty-OS programs.

#![no_std]
#![deny(unsafe_op_in_unsafe_fn, clippy::undocumented_unsafe_blocks)]

#[cfg(all(target_arch = "x86_64", target_os = "none"))]
mod guest;
#[cfg(all(target_arch = "x86_64", target_os = "none"))]
pub use guest::*;

mod wait;
pub use wait::{MAX_WAIT_OBJECTS, ReadyObjects, WaitTimeout};

/// A capability handle in the current process's table.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(transparent)]
pub struct Handle(u32);

impl Handle {
    /// Refers to an existing handle number, such as a grant passed by init.
    pub const fn from_raw(number: u32) -> Self {
        Self(number)
    }
}

/// Rights carried by a handle. The kernel validates and enforces them.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(transparent)]
pub struct Rights(u32);

impl Rights {
    pub const READ: Self = Self(1 << 0);
    pub const WRITE: Self = Self(1 << 1);
    pub const MAP: Self = Self(1 << 2);
    pub const TRANSFER: Self = Self(1 << 3);
    pub const DUP: Self = Self(1 << 4);
    pub const EXEC: Self = Self(1 << 5);

    pub const fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    pub const fn contains(self, other: Self) -> bool {
        self.0 & other.0 == other.0
    }
}

/// Signed error code returned in RAX. Unknown codes are preserved.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Error(i64);

impl Error {
    pub const INVALID: Self = Self(-1);
    pub const FAULT: Self = Self(-2);
    pub const BAD_HANDLE: Self = Self(-3);
    pub const PERMISSION_DENIED: Self = Self(-4);
    pub const NO_MEMORY: Self = Self(-5);
    pub const AGAIN: Self = Self(-6);
    pub const BUSY: Self = Self(-7);
    pub const NOT_FOUND: Self = Self(-8);
    pub const NOT_IMPLEMENTED: Self = Self(-9);
    pub const TOO_BIG: Self = Self(-10);
    pub const BAD_SIGNATURE: Self = Self(-11);
    pub const BAD_IMAGE: Self = Self(-12);
    pub const IO: Self = Self(-13);
    pub const CLOSED: Self = Self(-14);

    pub const fn code(self) -> i64 {
        self.0
    }
}

/// Object type code and rights returned by `handle_info`.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct HandleInfo {
    pub kind: u32,
    pub rights: Rights,
}

/// An explicit capability grant to a child started by `process_spawn`.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(C)]
pub struct Grant {
    handle: Handle,
    rights: Rights,
    flags: u32,
    reserved: u32,
}

impl Grant {
    pub const fn copy(handle: Handle, rights: Rights) -> Self {
        Self {
            handle,
            rights,
            flags: 1,
            reserved: 0,
        }
    }

    pub const fn move_to_child(handle: Handle, rights: Rights) -> Self {
        Self {
            handle,
            rights,
            flags: 2,
            reserved: 0,
        }
    }
}

/// Process state returned by `process_status`.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ProcessStatus {
    Running,
    Exited(i32),
    Fault(u8),
    Killed,
}

/// Record written by `input_read`. All fields can hold any bit pattern.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
#[repr(C)]
pub struct InputEvent {
    pub time_ns: u64,
    pub kind: u16,
    pub code: u16,
    pub value: u32,
    pub dx: i32,
    pub dy: i32,
}

/// The framebuffer description returned by `display_map`. The visible
/// bytes start at `base` and cover exactly `len = pitch * height`. Closing
/// the DISPLAY handle invalidates the address. Values are little-endian.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
#[repr(C)]
pub struct DisplayInfo {
    pub base: u64,
    pub len: u64,
    pub width: u32,
    pub height: u32,
    pub pitch: u32,
    /// 1 = BGRA8888, 0 = use the channel masks.
    pub format: u32,
    /// Channel values pack the bit shift in the high byte and size in the low byte.
    pub red: u16,
    pub green: u16,
    pub blue: u16,
    pub reserved: u16,
}

/// `handle_info` kind for the exclusive framebuffer capability.
pub const DISPLAY_KIND: u32 = 6;
/// `handle_info` kind for a shared memory capability.
pub const MEMORY_KIND: u32 = 7;
/// The optional DISPLAY handle supplied to `/sbin/init`.
pub const INIT_DISPLAY: Handle = Handle::from_raw(3);

/// Access requested when mapping a shared memory object.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u64)]
pub enum MemoryAccess {
    ReadOnly = 0,
    ReadWrite = 1,
}

/// `handle_info` kind for a channel endpoint.
pub const CHANNEL_KIND: u32 = 8;
pub const MAX_CHANNEL_BYTES: usize = 512;
pub const MAX_CHANNEL_HANDLES: usize = 8;

/// One handle to move in a channel message and the rights it will retain.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(C)]
pub struct ChannelGrant {
    pub handle: Handle,
    pub rights: Rights,
}

/// Whether `channel_recv` waits for a new message.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u64)]
pub enum ReceiveMode {
    Blocking = 0,
    Nonblocking = 1,
}

/// The written prefixes of the caller's receive buffers.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ChannelMessage<'a> {
    pub bytes: &'a [u8],
    pub handles: &'a [Handle],
}

const _: () = {
    assert!(core::mem::size_of::<Grant>() == 16);
    assert!(core::mem::size_of::<ChannelGrant>() == 8);
    assert!(core::mem::offset_of!(ChannelGrant, rights) == 4);
    assert!(core::mem::offset_of!(Grant, reserved) == 12);
    assert!(core::mem::size_of::<InputEvent>() == 24);
    assert!(core::mem::offset_of!(InputEvent, dx) == 16);
    assert!(core::mem::size_of::<DisplayInfo>() == 40);
    assert!(core::mem::offset_of!(DisplayInfo, red) == 32);
    assert!(core::mem::offset_of!(DisplayInfo, reserved) == 38);
};
