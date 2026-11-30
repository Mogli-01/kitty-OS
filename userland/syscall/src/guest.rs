use core::arch::asm;

use super::{
    DisplayInfo, Error, Grant, Handle, HandleInfo, InputEvent, MemoryAccess, ProcessStatus, Rights,
};

const EXIT: u64 = 0;
const YIELD: u64 = 1;
const HANDLE_CLOSE: u64 = 2;
const HANDLE_DUP: u64 = 3;
const HANDLE_INFO: u64 = 4;
const CONSOLE_WRITE: u64 = 5;
const CONSOLE_READ: u64 = 6;
const CLOCK_NOW: u64 = 7;
const RANDOM_FILL: u64 = 8;
const OPEN_AT: u64 = 9;
const FILE_READ: u64 = 10;
const PROCESS_SPAWN: u64 = 11;
const PROCESS_STATUS: u64 = 12;
const INPUT_READ: u64 = 13;
const DISPLAY_MAP: u64 = 14;
const MEM_CREATE: u64 = 15;
const MEM_MAP: u64 = 16;
const MEM_UNMAP: u64 = 17;
const MEM_SIZE: u64 = 18;

fn syscall(number: u64, [a, b, c, d]: [u64; 4]) -> Result<u64, Error> {
    let result: i64;
    // SAFETY: the kitty-OS ABI returns RAX and clobbers RCX and R11. The
    // safe wrappers pass valid slices for memory arguments, and the call
    // completes synchronously. The asm has no nomem/readonly promise.
    unsafe {
        asm!(
            "syscall",
            inlateout("rax") number => result,
            in("rdi") a,
            in("rsi") b,
            in("rdx") c,
            in("r10") d,
            in("r8") 0_u64,
            in("r9") 0_u64,
            lateout("rcx") _,
            lateout("r11") _,
            options(nostack),
        );
    }
    u64::try_from(result).map_err(|_| Error(result))
}

fn count(returned: u64, capacity: usize) -> Result<usize, Error> {
    let returned = usize::try_from(returned).map_err(|_| Error::INVALID)?;
    (returned <= capacity)
        .then_some(returned)
        .ok_or(Error::INVALID)
}

fn returned_handle(number: u64) -> Result<Handle, Error> {
    u32::try_from(number)
        .map(Handle)
        .map_err(|_| Error::INVALID)
}

pub fn exit(code: i32) -> ! {
    let _ = syscall(EXIT, [u64::from(code as u32), 0, 0, 0]);
    loop {
        core::hint::spin_loop();
    }
}

pub fn yield_now() -> Result<(), Error> {
    syscall(YIELD, [0; 4]).map(|_| ())
}

pub fn handle_close(handle: Handle) -> Result<(), Error> {
    syscall(HANDLE_CLOSE, [u64::from(handle.0), 0, 0, 0]).map(|_| ())
}

pub fn handle_dup(handle: Handle, rights: Rights) -> Result<Handle, Error> {
    returned_handle(syscall(
        HANDLE_DUP,
        [u64::from(handle.0), u64::from(rights.0), 0, 0],
    )?)
}

pub fn handle_info(handle: Handle) -> Result<HandleInfo, Error> {
    let value = syscall(HANDLE_INFO, [u64::from(handle.0), 0, 0, 0])?;
    Ok(HandleInfo {
        kind: (value >> 32) as u32,
        rights: Rights(value as u32),
    })
}

/// Writes up to 4096 bytes per call. The count may be shorter than the slice.
pub fn console_write(handle: Handle, bytes: &[u8]) -> Result<usize, Error> {
    count(
        syscall(
            CONSOLE_WRITE,
            [
                u64::from(handle.0),
                bytes.as_ptr() as u64,
                bytes.len() as u64,
                0,
            ],
        )?,
        bytes.len(),
    )
}

/// Reads at most 512 bytes. A non-empty read can block.
pub fn console_read(handle: Handle, buffer: &mut [u8]) -> Result<usize, Error> {
    count(
        syscall(
            CONSOLE_READ,
            [
                u64::from(handle.0),
                buffer.as_mut_ptr() as u64,
                buffer.len() as u64,
                0,
            ],
        )?,
        buffer.len(),
    )
}

/// Monotonic milliseconds. The current kernel reserves this syscall.
pub fn clock_now() -> Result<u64, Error> {
    syscall(CLOCK_NOW, [0; 4])
}

/// Fills at most 512 bytes with randomness from the kernel per call.
pub fn random_fill(buffer: &mut [u8]) -> Result<usize, Error> {
    count(
        syscall(
            RANDOM_FILL,
            [buffer.as_mut_ptr() as u64, buffer.len() as u64, 0, 0],
        )?,
        buffer.len(),
    )
}

pub fn open_at(directory: Handle, path: &str, rights: Rights) -> Result<Handle, Error> {
    returned_handle(syscall(
        OPEN_AT,
        [
            u64::from(directory.0),
            path.as_ptr() as u64,
            path.len() as u64,
            u64::from(rights.0),
        ],
    )?)
}

/// Reads at most 512 bytes, starting at the given file offset.
pub fn file_read(handle: Handle, buffer: &mut [u8], offset: u64) -> Result<usize, Error> {
    count(
        syscall(
            FILE_READ,
            [
                u64::from(handle.0),
                buffer.as_mut_ptr() as u64,
                buffer.len() as u64,
                offset,
            ],
        )?,
        buffer.len(),
    )
}

pub fn process_spawn(image: Handle, grants: &[Grant]) -> Result<Handle, Error> {
    returned_handle(syscall(
        PROCESS_SPAWN,
        [
            u64::from(image.0),
            grants.as_ptr() as u64,
            grants.len() as u64,
            0,
        ],
    )?)
}

pub fn process_status(handle: Handle) -> Result<ProcessStatus, Error> {
    let value = syscall(PROCESS_STATUS, [u64::from(handle.0), 0, 0, 0])?;
    match (value >> 32, value as u32) {
        (0, 0) => Ok(ProcessStatus::Running),
        (1, code) => Ok(ProcessStatus::Exited(code as i32)),
        (2, vector) => u8::try_from(vector)
            .map(ProcessStatus::Fault)
            .map_err(|_| Error::INVALID),
        (3, 0) => Ok(ProcessStatus::Killed),
        _ => Err(Error::INVALID),
    }
}

/// Reads up to 32 events per call. A non-empty read can block.
pub fn input_read(handle: Handle, events: &mut [InputEvent]) -> Result<usize, Error> {
    count(
        syscall(
            INPUT_READ,
            [
                u64::from(handle.0),
                events.as_mut_ptr() as u64,
                events.len() as u64,
                0,
            ],
        )?,
        events.len(),
    )
}

/// Maps the framebuffer described by a DISPLAY handle with MAP rights.
/// The mapping is exclusive until `handle_close` or process exit.
pub fn display_map(handle: Handle) -> Result<DisplayInfo, Error> {
    let mut info = DisplayInfo::default();
    syscall(
        DISPLAY_MAP,
        [u64::from(handle.0), (&raw mut info).addr() as u64, 0, 0],
    )?;
    Ok(info)
}

/// Allocates zero-filled shared memory. The kernel rounds up to a page.
pub fn mem_create(length: usize) -> Result<Handle, Error> {
    returned_handle(syscall(MEM_CREATE, [length as u64, 0, 0, 0])?)
}

/// Maps the whole object and returns its virtual base address.
///
/// The mapping keeps the object alive independently of its handle. Other
/// processes may modify these bytes, so the address carries no Rust reference
/// or guarantee of exclusive access.
pub fn mem_map(handle: Handle, access: MemoryAccess) -> Result<u64, Error> {
    syscall(MEM_MAP, [u64::from(handle.0), access as u64, 0, 0])
}

/// Unmaps the object at the exact base address returned by `mem_map`.
pub fn mem_unmap(base: u64) -> Result<(), Error> {
    syscall(MEM_UNMAP, [base, 0, 0, 0]).map(|_| ())
}

/// Returns the page-rounded size in bytes of a shared memory object.
pub fn mem_size(handle: Handle) -> Result<usize, Error> {
    let size = syscall(MEM_SIZE, [u64::from(handle.0), 0, 0, 0])?;
    usize::try_from(size).map_err(|_| Error::INVALID)
}
