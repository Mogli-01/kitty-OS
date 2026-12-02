use core::arch::asm;

use super::{
    ChannelGrant, ChannelMessage, DisplayInfo, Error, Grant, Handle, HandleInfo, InputEvent,
    MAX_CHANNEL_BYTES, MAX_CHANNEL_HANDLES, MAX_WAIT_OBJECTS, MemoryAccess, ProcessStatus,
    ReadyObjects, ReceiveMode, Rights, WaitTimeout,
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
const CHANNEL_CREATE: u64 = 19;
const CHANNEL_SEND: u64 = 20;
const CHANNEL_RECV: u64 = 21;
const OBJECT_WAIT: u64 = 22;

fn syscall(number: u64, [a, b, c, d]: [u64; 4]) -> Result<u64, Error> {
    syscall_six(number, [a, b, c, d, 0, 0])
}

fn syscall_six(number: u64, [a, b, c, d, e, f]: [u64; 6]) -> Result<u64, Error> {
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
            in("r8") e,
            in("r9") f,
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

/// Monotonic nanoseconds since the scheduler timer started.
/// Returns `Error::NOT_FOUND` when no timer is available.
pub fn clock_now() -> Result<u64, Error> {
    syscall(CLOCK_NOW, [0; 4])
}

/// Polls or waits for up to 32 channels and input handles to become ready.
/// Each bit corresponds to a position in `handles`. No event is consumed.
pub fn object_wait(handles: &[Handle], timeout: WaitTimeout) -> Result<ReadyObjects, Error> {
    if handles.len() > MAX_WAIT_OBJECTS {
        return Err(Error::TOO_BIG);
    }
    let bits = syscall(
        OBJECT_WAIT,
        [
            handles.as_ptr() as u64,
            handles.len() as u64,
            timeout.milliseconds()?,
            0,
        ],
    )?;
    ReadyObjects::from_kernel(bits, handles.len())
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

/// Creates two connected endpoints with `READ | WRITE | TRANSFER | DUP`.
pub fn channel_create() -> Result<(Handle, Handle), Error> {
    let endpoints = syscall(CHANNEL_CREATE, [0; 4])?;
    Ok((Handle(endpoints as u32), Handle((endpoints >> 32) as u32)))
}

/// Sends bytes and moves the granted handles on success. A full queue
/// returns `Error::AGAIN`. A send accepted before a concurrent peer close
/// still consumes its handles even if the peer discards the message.
pub fn channel_send(endpoint: Handle, bytes: &[u8], grants: &[ChannelGrant]) -> Result<(), Error> {
    syscall_six(
        CHANNEL_SEND,
        [
            u64::from(endpoint.0),
            bytes.as_ptr() as u64,
            bytes.len() as u64,
            grants.as_ptr() as u64,
            grants.len() as u64,
            0,
        ],
    )
    .map(|_| ())
}

/// Receives one message. The returned handles belong to the caller.
/// A message that exceeds either buffer stays queued with `Error::TOO_BIG`.
pub fn channel_recv<'a>(
    endpoint: Handle,
    bytes: &'a mut [u8],
    handles: &'a mut [Handle],
    mode: ReceiveMode,
) -> Result<ChannelMessage<'a>, Error> {
    let result = syscall_six(
        CHANNEL_RECV,
        [
            u64::from(endpoint.0),
            bytes.as_mut_ptr() as u64,
            bytes.len() as u64,
            handles.as_mut_ptr() as u64,
            handles.len() as u64,
            mode as u64,
        ],
    )?;
    let byte_count = count(u64::from(result as u32), bytes.len().min(MAX_CHANNEL_BYTES))?;
    let handle_count = count(result >> 32, handles.len().min(MAX_CHANNEL_HANDLES))?;
    Ok(ChannelMessage {
        bytes: &bytes[..byte_count],
        handles: &handles[..handle_count],
    })
}
