#![cfg_attr(target_os = "none", no_std)]
#![cfg_attr(target_os = "none", no_main)]

#[cfg(not(target_os = "none"))]
fn main() {}

#[cfg(target_os = "none")]
mod guest {
    use core::arch::global_asm;
    use core::panic::PanicInfo;
    use kitty_shell::{Console, run_console};

    use kitty_syscall::{self as abi, Error, Handle, Rights};

    const CONSOLE: Handle = Handle::from_raw(0);
    const DIR: Handle = Handle::from_raw(1);

    global_asm!(
        ".global _start",
        "_start:",
        "call {main}",
        "ud2",
        main = sym start,
    );

    extern "C" fn start() -> ! {
        abi::exit(if run_console(&mut GuestConsole).is_ok() {
            0
        } else {
            1
        })
    }

    struct GuestConsole;

    impl Console for GuestConsole {
        type Error = Error;

        fn read(&mut self, buffer: &mut [u8]) -> Result<usize, Self::Error> {
            abi::console_read(CONSOLE, buffer)
        }

        fn write(&mut self, bytes: &[u8]) -> Result<usize, Self::Error> {
            abi::console_write(CONSOLE, bytes)
        }

        fn echo_input(&self) -> bool {
            true
        }

        fn cat(&mut self, path: &str) -> Option<Result<(), Self::Error>> {
            Some(self.cat_file(path))
        }
    }

    impl GuestConsole {
        fn cat_file(&mut self, path: &str) -> Result<(), Error> {
            let handle = match abi::open_at(DIR, path, Rights::READ) {
                Ok(handle) => handle,
                Err(Error::NOT_FOUND) => return self.write_full(b"file not found\n"),
                Err(Error::PERMISSION_DENIED) => return self.write_full(b"permission denied\n"),
                Err(Error::INVALID) => return self.write_full(b"invalid relative path\n"),
                Err(_) => return self.write_full(b"could not open file\n"),
            };
            let result = self.stream_file(handle);
            result.and(abi::handle_close(handle))
        }

        fn stream_file(&mut self, handle: Handle) -> Result<(), Error> {
            let mut buffer = [0u8; 512];
            let mut offset = 0u64;
            loop {
                let count = match abi::file_read(handle, &mut buffer, offset) {
                    Ok(count) => count,
                    Err(_) => return self.write_full(b"could not read file\n"),
                };
                if count == 0 {
                    return Ok(());
                }
                let bytes = &buffer[..count];
                self.write_full(bytes)?;
                offset = offset.checked_add(count as u64).ok_or(Error::INVALID)?;
            }
        }

        fn write_full(&mut self, mut bytes: &[u8]) -> Result<(), Error> {
            while !bytes.is_empty() {
                let count = self.write(bytes)?;
                if count == 0 {
                    return Err(Error::INVALID);
                }
                bytes = &bytes[count..];
            }
            Ok(())
        }
    }

    #[panic_handler]
    fn panic(_: &PanicInfo<'_>) -> ! {
        abi::exit(1)
    }
}
