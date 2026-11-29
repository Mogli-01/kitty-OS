#![cfg_attr(target_os = "none", no_std)]
#![cfg_attr(target_os = "none", no_main)]

#[cfg(not(target_os = "none"))]
fn main() {}

#[cfg(target_os = "none")]
mod guest {
    use core::arch::{asm, global_asm};
    use core::panic::PanicInfo;

    use kitty_syscall::{
        self as abi, DISPLAY_KIND, DisplayInfo, Error, Grant, Handle, HandleInfo, INIT_DISPLAY,
        ProcessStatus, Rights,
    };

    const CONSOLE: Handle = Handle::from_raw(0);
    const SLOT_ONE: Handle = Handle::from_raw(1);
    const CHILD_IMAGE: Handle = Handle::from_raw(2);
    const EXIT_MODE: Handle = Handle::from_raw(3);
    const CONSOLE_RIGHTS: Rights = Rights::READ.union(Rights::WRITE);
    const DISPLAY_RIGHTS: Rights = Rights::MAP.union(Rights::TRANSFER);
    const IMAGE_RIGHTS: Rights = Rights::EXEC.union(Rights::DUP);

    global_asm!(
        ".global _start",
        "_start:",
        "call {main}",
        "ud2",
        main = sym start,
    );

    extern "C" fn start() -> ! {
        match abi::handle_info(SLOT_ONE).map(|info| info.kind) {
            Ok(3) => init(),
            Ok(DISPLAY_KIND) => draw(),
            Err(Error::BAD_HANDLE) => {
                check(
                    abi::display_map(SLOT_ONE) == Err(Error::BAD_HANDLE),
                    "missing DISPLAY",
                );
                log("[display-test] unprivileged call refused\n");
            }
            _ => fail("unexpected handle type"),
        }
        abi::exit(0)
    }

    fn init() {
        check(
            abi::handle_info(INIT_DISPLAY)
                == Ok(HandleInfo {
                    kind: DISPLAY_KIND,
                    rights: DISPLAY_RIGHTS,
                }),
            "init's DISPLAY grant",
        );
        check(
            abi::handle_dup(INIT_DISPLAY, Rights::MAP) == Err(Error::PERMISSION_DENIED),
            "DISPLAY duplication",
        );
        let image = need(
            abi::open_at(SLOT_ONE, "sbin/init", IMAGE_RIGHTS),
            "open the test image",
        );
        let console = Grant::copy(CONSOLE, CONSOLE_RIGHTS);
        let unprivileged = need(
            abi::process_spawn(image, &[console]),
            "spawn without DISPLAY",
        );
        wait(unprivileged);
        check(
            abi::process_spawn(image, &[Grant::copy(INIT_DISPLAY, Rights::MAP)])
                == Err(Error::PERMISSION_DENIED),
            "DISPLAY copy",
        );
        let grants = [
            console,
            Grant::move_to_child(INIT_DISPLAY, DISPLAY_RIGHTS),
            Grant::copy(image, Rights::EXEC),
            console,
        ];
        let exit_mode = abi::open_at(SLOT_ONE, "etc/display-exit", Rights::READ).is_ok();
        let n = if exit_mode {
            grants.len()
        } else {
            grants.len() - 1
        };
        let compositor = need(abi::process_spawn(image, &grants[..n]), "move DISPLAY");
        check(
            abi::display_map(INIT_DISPLAY) == Err(Error::BAD_HANDLE),
            "old handle after the move",
        );
        wait(compositor);
        // Keep the kernel's restored framebuffer available to the host.
        log("[display-test] console restored\n");
    }

    fn draw() {
        check(
            raw_call(14, [1, 0, 0]) == Error::FAULT.code(),
            "invalid output buffer",
        );
        let info = need(abi::display_map(SLOT_ONE), "map DISPLAY");
        check(
            info.format == 1
                && info.width >= 64
                && info.height >= 64
                && u64::from(info.pitch) >= 4 * u64::from(info.width)
                && info.len == u64::from(info.pitch) * u64::from(info.height)
                && info.base.checked_add(info.len).is_some()
                && info.reserved == 0,
            "display geometry",
        );
        check(
            abi::display_map(SLOT_ONE) == Err(Error::BUSY),
            "duplicate mapping",
        );
        check(
            abi::process_spawn(CHILD_IMAGE, &[Grant::move_to_child(SLOT_ONE, Rights::MAP)])
                == Err(Error::BUSY),
            "moving a mapped DISPLAY",
        );
        // SAFETY: a successful DISPLAY mapping owns at least info.len bytes
        // until this process closes the handle. Check an initialized pixel.
        let pixel = core::ptr::with_exposed_provenance::<[u8; 4]>(info.base as usize);
        let initial = unsafe { pixel.read_volatile() };
        check(initial == [0; 4], "screen scrub before mapping");
        paint(info, [0x22, 0xAA, 0x55]);
        log("[display-test] first frame\n");
        next_frame();
        paint(info, [0x91, 0x39, 0xBC]);
        log("[display-test] second frame\n");
        next_frame();

        if abi::handle_info(EXIT_MODE).is_err() {
            need(abi::handle_close(SLOT_ONE), "close DISPLAY");
            check(
                raw_call(5, [0, info.base, 1]) == Error::FAULT.code(),
                "user copy after revocation",
            );
            log("[display-test] close revoked DISPLAY\n");
        } else {
            log("[display-test] exiting with DISPLAY mapped\n");
        }
    }

    fn paint(info: DisplayInfo, [r, g, b]: [u8; 3]) {
        for y in 0..info.height {
            for x in 0..info.width {
                let address = info.base + u64::from(y) * u64::from(info.pitch) + 4 * u64::from(x);
                // SAFETY: the validated geometry puts this 4-byte pixel
                // inside the live DISPLAY mapping. The array has alignment 1.
                let ptr = core::ptr::with_exposed_provenance_mut::<[u8; 4]>(address as usize);
                unsafe { ptr.write_volatile([b, g, r, 0]) };
            }
        }
        // SAFETY: SFENCE is legal in Ring 3 and publishes WC stores before
        // the serial message that tells the host the frame is ready.
        unsafe { asm!("sfence", options(nostack, preserves_flags)) };
    }

    fn raw_call(mut number: i64, [a, b, c]: [u64; 3]) -> i64 {
        // SAFETY: standard kitty-OS ABI. Only used to test syscall error
        // returns for an absent output buffer or an unmapped user page.
        unsafe {
            asm!(
                "syscall",
                inlateout("rax") number,
                in("rdi") a, in("rsi") b, in("rdx") c,
                lateout("rcx") _, lateout("r11") _,
                options(nostack),
            );
        }
        number
    }

    fn next_frame() {
        let mut key = [0];
        check(
            abi::console_read(CONSOLE, &mut key) == Ok(1) && key == *b" ",
            "frame acknowledgement",
        );
    }

    fn wait(process: Handle) {
        while need(abi::process_status(process), "process status") == ProcessStatus::Running {
            let _ = abi::yield_now();
        }
        check(
            abi::process_status(process) == Ok(ProcessStatus::Exited(0)),
            "child exit status",
        );
        need(abi::handle_close(process), "close child handle");
    }

    fn log(line: &str) {
        let _ = abi::console_write(CONSOLE, line.as_bytes());
    }

    fn need<T>(result: Result<T, Error>, step: &str) -> T {
        match result {
            Ok(value) => value,
            Err(_) => fail(step),
        }
    }

    fn check(ok: bool, step: &str) {
        if !ok {
            fail(step);
        }
    }

    fn fail(step: &str) -> ! {
        log("[display-test] failed: ");
        log(step);
        log("\n");
        abi::exit(1)
    }

    #[panic_handler]
    fn panic(_: &PanicInfo<'_>) -> ! {
        fail("guest panic")
    }
}
