#![cfg_attr(target_os = "none", no_std)]
#![cfg_attr(target_os = "none", no_main)]

#[cfg(not(target_os = "none"))]
fn main() {}

#[cfg(target_os = "none")]
mod guest {
    use core::arch::global_asm;
    use core::panic::PanicInfo;

    use kitty_syscall::{
        self as abi, ChannelGrant, Error, Handle, HandleInfo, MAX_CHANNEL_BYTES,
        MAX_CHANNEL_HANDLES, MEMORY_KIND, MemoryAccess, ReceiveMode, Rights,
    };

    const CONSOLE: Handle = Handle::from_raw(0);
    const EMPTY_HANDLE: Handle = Handle::from_raw(u32::MAX);
    const READ_MAP: Rights = Rights::READ.union(Rights::MAP);
    const POLL: ReceiveMode = ReceiveMode::Nonblocking;
    const PAGE: usize = 4096;

    global_asm!(".global _start", "_start:", "call {main}", "ud2", main = sym start);

    extern "C" fn start() -> ! {
        bounded_queue();
        for mut state in [0x303f_b955, 0x5178_2a93, 0x8e24_fdb1, 0xe50a_64f7] {
            for case in 0..64 {
                let pages = [1, PAGE - 1, PAGE, PAGE + 1];
                let length = pages
                    .get(case)
                    .copied()
                    .unwrap_or_else(|| random(&mut state) as usize % (4 * PAGE) + 1);
                round_trip(&mut state, length);
            }
        }
        let _ = abi::console_write(CONSOLE, b"[ipc-fuzz] passed 256 cases\n");
        abi::exit(0)
    }

    fn bounded_queue() {
        let (send, receive) = need(abi::channel_create(), "create the queue");
        for byte in 0..16 {
            need(abi::channel_send(send, &[byte], &[]), "fill the queue");
        }
        check(
            abi::channel_send(send, &[16], &[]) == Err(Error::AGAIN),
            "full queue",
        );
        for byte in 0..16 {
            let mut buffer = [u8::MAX; 2];
            let message = need(
                abi::channel_recv(receive, &mut buffer, &mut [], POLL),
                "drain the queue",
            );
            check(
                message.bytes == [byte] && message.handles.is_empty(),
                "queued order",
            );
            check(buffer[1] == u8::MAX, "queued message wrote past its length");
        }
        check(
            abi::channel_recv(receive, &mut [], &mut [], POLL) == Err(Error::AGAIN),
            "empty queue",
        );
        need(abi::handle_close(send), "close the sender");
        check(
            abi::channel_recv(receive, &mut [], &mut [], POLL) == Err(Error::CLOSED),
            "closed queue",
        );
        need(abi::handle_close(receive), "close the receiver");
    }

    fn round_trip(state: &mut u32, length: usize) {
        let (first, second) = need(abi::channel_create(), "create the channel");
        let (send, receive) = if random(state) & 1 == 0 {
            (first, second)
        } else {
            (second, first)
        };
        let memory = need(abi::mem_create(length), "create shared memory");
        let size = length.next_multiple_of(PAGE);
        check(abi::mem_size(memory) == Ok(size), "original memory size");

        let mut payload = [0; MAX_CHANNEL_BYTES];
        let length = match random(state) % 8 {
            0 => 0,
            1 => MAX_CHANNEL_BYTES,
            _ => random(state) as usize % MAX_CHANNEL_BYTES,
        };
        let payload = &mut payload[..length];
        for byte in payload.iter_mut() {
            *byte = random(state) as u8;
        }
        need(
            abi::channel_send(
                send,
                payload,
                &[ChannelGrant {
                    handle: memory,
                    rights: READ_MAP,
                }],
            ),
            "send bytes and the shared memory capability",
        );
        check(
            abi::mem_size(memory) == Err(Error::BAD_HANDLE),
            "moved handle still present",
        );

        let mut buffer = [0xcc; MAX_CHANNEL_BYTES];
        let mut handles = [EMPTY_HANDLE; MAX_CHANNEL_HANDLES];
        if length == 0 || random(state) & 1 == 0 {
            check(
                abi::channel_recv(receive, &mut buffer, &mut [], POLL) == Err(Error::TOO_BIG),
                "receive without room for the handle",
            );
        } else {
            check(
                abi::channel_recv(receive, &mut buffer[..length - 1], &mut handles, POLL)
                    == Err(Error::TOO_BIG),
                "receive without room for the bytes",
            );
        }
        let message = need(
            abi::channel_recv(receive, &mut buffer, &mut handles, POLL),
            "receive the retained message",
        );
        check(
            message.bytes == payload && message.handles.len() == 1,
            "message content",
        );
        let received = message.handles[0];
        check(
            buffer[length..].iter().all(|&byte| byte == 0xcc),
            "untouched byte suffix",
        );
        check(
            handles[1..].iter().all(|&handle| handle == EMPTY_HANDLE),
            "untouched handle suffix",
        );
        check(
            abi::handle_info(received)
                == Ok(HandleInfo {
                    kind: MEMORY_KIND,
                    rights: READ_MAP,
                }),
            "delivered handle rights",
        );
        check(abi::mem_size(received) == Ok(size), "delivered memory size");
        check(
            abi::mem_map(received, MemoryAccess::ReadWrite) == Err(Error::PERMISSION_DENIED),
            "write access to read-only memory",
        );
        let mapped = need(
            abi::mem_map(received, MemoryAccess::ReadOnly),
            "map received memory",
        );
        check(
            mapped != 0 && mapped.is_multiple_of(PAGE as u64),
            "mapping alignment",
        );
        check(
            abi::mem_map(received, MemoryAccess::ReadOnly) == Err(Error::BUSY),
            "duplicate mapping",
        );
        need(abi::handle_close(received), "close the mapped handle");
        need(abi::mem_unmap(mapped), "unmap after closing the handle");
        need(abi::handle_close(send), "close the sender");
        need(abi::handle_close(receive), "close the receiver");
    }

    fn random(state: &mut u32) -> u32 {
        *state ^= *state << 13;
        *state ^= *state >> 17;
        *state ^= *state << 5;
        *state
    }

    fn need<T>(result: Result<T, Error>, step: &str) -> T {
        match result {
            Ok(value) => value,
            Err(_) => fail(step),
        }
    }

    fn check(condition: bool, step: &str) {
        if !condition {
            fail(step);
        }
    }

    fn fail(step: &str) -> ! {
        let _ = abi::console_write(CONSOLE, b"[ipc-fuzz] failed: ");
        let _ = abi::console_write(CONSOLE, step.as_bytes());
        let _ = abi::console_write(CONSOLE, b"\n");
        abi::exit(1)
    }

    #[panic_handler]
    fn panic(_: &PanicInfo<'_>) -> ! {
        fail("guest panic")
    }
}
