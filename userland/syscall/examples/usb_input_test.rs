#![cfg_attr(target_os = "none", no_std)]
#![cfg_attr(target_os = "none", no_main)]

#[cfg(not(target_os = "none"))]
fn main() {}

#[cfg(target_os = "none")]
mod guest {
    use core::{arch::global_asm, panic::PanicInfo};
    use kitty_ps2::KeyCode;
    use kitty_syscall::{self as abi, Handle, InputEvent};
    const CONSOLE: Handle = Handle::from_raw(0);
    const INPUT: Handle = Handle::from_raw(2);
    global_asm!(".global _start", "_start:", "call {main}", "ud2", main = sym start);

    extern "C" fn start() -> ! {
        if abi::input_read(CONSOLE, &mut [InputEvent::default(); 1]).is_ok() {
            fail(b"foreign handle accepted");
        }
        say(b"[usb-input-user] ready: reading INPUT handle 2\n");
        let mut held = [false; 128];
        let (
            mut a_presses,
            mut a_releases,
            mut repeated,
            mut b_released,
            mut first_move,
            mut last_move,
        ) = (0, 0, false, false, false, false);
        let mut last_time = 0;
        loop {
            let mut events = [InputEvent::default(); 32];
            let count = match abi::input_read(INPUT, &mut events) {
                Ok(count) if count != 0 => count,
                _ => fail(b"INPUT read failed"),
            };
            for event in &events[..count] {
                if event.time_ns == 0 || event.time_ns < last_time {
                    fail(b"invalid timestamp");
                }
                last_time = event.time_ns;
                match event.kind {
                    1 => {
                        let Some(down) = held.get_mut(usize::from(event.code)) else {
                            fail(b"invalid key code");
                        };
                        match event.value {
                            0 => {
                                if !*down {
                                    fail(b"release without press");
                                }
                                *down = false;
                            }
                            1 => {
                                if *down {
                                    fail(b"duplicate press");
                                }
                                *down = true;
                            }
                            2 => {
                                if !*down {
                                    fail(b"repeat without press");
                                }
                            }
                            _ => fail(b"invalid key value"),
                        }
                        if event.code == KeyCode::A as u16 {
                            if event.value == 1 {
                                a_presses += 1;
                            }
                            if event.value == 0 {
                                a_releases += 1;
                            }
                        }
                        if event.code == KeyCode::B as u16 {
                            repeated |= event.value == 2;
                            b_released |= event.value == 0;
                        }
                    }
                    2 => {
                        if event.code != 0 || event.value > 7 {
                            fail(b"invalid mouse event");
                        }
                        first_move |= (event.dx, event.dy) == (7, -4);
                        last_move |= (event.dx, event.dy) == (-9, 6);
                    }
                    _ => fail(b"unexpected input kind or loss"),
                }
            }
            if a_presses == 2
                && a_releases == 2
                && repeated
                && b_released
                && first_move
                && last_move
            {
                if held.iter().any(|held| *held) {
                    fail(b"keys left down");
                }
                say(b"[usb-input-user] verified: keys, repeats, mouse, hotplug and timestamps\n");
                abi::exit(0);
            }
        }
    }

    fn say(text: &[u8]) {
        if abi::console_write(CONSOLE, text).is_err() {
            abi::exit(2);
        }
    }
    fn fail(why: &[u8]) -> ! {
        say(b"[usb-input-user] failed: ");
        say(why);
        say(b"\n");
        abi::exit(1)
    }
    #[panic_handler]
    fn panic(_: &PanicInfo<'_>) -> ! {
        fail(b"panic")
    }
}
