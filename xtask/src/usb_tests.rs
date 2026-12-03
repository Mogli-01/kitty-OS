//! Inject real keyboard and mouse events through a QEMU xHCI fixture.

use std::fs::File;
use std::io::{Read, Write};
use std::path::Path;
use std::process::{Child, Stdio};
use std::time::{Duration, Instant};

use super::{
    Opts, PANIC_MESSAGE, QEMU_SUCCESS, Result, TEST_TIMEOUT, build_dir, build_kernel,
    input_tests::wait_for, qemu_command,
};

pub(super) fn run(opts: &Opts) -> Result<()> {
    if opts.expect_panic {
        return Err("test-usb-hid requires a successful boot".into());
    }
    let mut guest = opts.clone();
    guest.features.push("selftest-usb-hid".into());
    let kernel = build_kernel(&guest, true)?;
    let mut command = qemu_command(&guest, &kernel)?;
    command.args(["-device", "isa-debug-exit,iobase=0xf4,iosize=0x04"]);
    let log = build_dir().join("serial-usb-hid.log");
    File::create(&log).map_err(|e| format!("creating {}: {e}", log.display()))?;
    let mut child = command
        .args([
            "-display",
            "none",
            "-serial",
            &format!("file:{}", log.display()),
            "-monitor",
            "stdio",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .spawn()
        .map_err(|e| format!("starting QEMU: {e}"))?;
    let result = exercise(&mut child, &log, opts);
    // Includes every monitor, guest panic and timeout failure.
    let _ = child.kill();
    let reaped = child.wait().map_err(|e| format!("reaping QEMU: {e}"));
    result.map_err(|e| format!("{e} (log: {})", log.display()))?;
    reaped?;
    println!("xtask: USB HID passed: 32 keyboard and 18 mouse reports, rings reused, DMA freed");
    Ok(())
}

fn exercise(child: &mut Child, log: &Path, opts: &Opts) -> Result<()> {
    for round in 0..16 {
        inject(
            child,
            log,
            &format!("[usb-hid-test] keyboard ready {round}"),
            match round {
                1 => "sendkey bracket_right",
                2 => "sendkey e",
                3 => "sendkey semicolon",
                _ => "sendkey a",
            },
        )?;
    }
    for round in 0..6 {
        for (step, command) in ["mouse_move 7 4", "mouse_button 1", "mouse_button 0"]
            .into_iter()
            .enumerate()
        {
            inject(
                child,
                log,
                &format!("[usb-hid-test] mouse ready {round} {step}"),
                command,
            )?;
        }
    }
    let start = Instant::now();
    let status = loop {
        if let Some(status) = child
            .try_wait()
            .map_err(|e| format!("waiting for QEMU: {e}"))?
        {
            break status;
        }
        if start.elapsed() > TEST_TIMEOUT {
            return Err("USB HID guest did not exit".into());
        }
        std::thread::sleep(Duration::from_millis(25));
    };
    let mut serial = String::new();
    File::open(log)
        .and_then(|file| file.take(256 * 1024 + 1).read_to_string(&mut serial))
        .map_err(|e| format!("reading serial output: {e}"))?;
    if serial.len() > 256 * 1024
        || status.code() != Some(QEMU_SUCCESS)
        || serial.contains(PANIC_MESSAGE)
    {
        return Err(format!("USB HID guest failed: {status}"));
    }
    for marker in [
        "[usb-hid-test] keyboard verified: 16 presses and releases",
        "[usb-hid-test] mouse verified: 6 moves, presses and releases",
        "[xhci] concurrent interrupt requests verified: keyboard reports while mouse pending",
        "[xhci] USB interrupt endpoints verified: keyboard and mouse running",
        "DMA freed after reset",
        "[boot] boot complete,",
    ] {
        if !serial.contains(marker) {
            return Err(format!("missing {marker:?}"));
        }
    }
    for (marker, count) in [
        (
            "[usb-input-test] routing verified: events queued, console isolated, grant released",
            2,
        ),
        ("[usb-input-test] A Pressed text [61]", 13),
        ("[usb-input-test] A Released text []", 13),
        ("[usb-input-test] RightBracket Pressed text []", 1),
        ("[usb-input-test] RightBracket Released text []", 1),
        ("[usb-input-test] E Pressed text [c3, a9]", 1),
        ("[usb-input-test] E Released text []", 1),
        ("[usb-input-test] Semicolon Pressed text [c3, a7]", 1),
        ("[usb-input-test] Semicolon Released text []", 1),
        ("[usb-input-test] mouse buttons=0 dx=7 dy=-4", 6),
        ("[usb-input-test] mouse buttons=1 dx=0 dy=0", 6),
        ("[usb-input-test] mouse buttons=0 dx=0 dy=0", 6),
    ] {
        if serial.lines().filter(|line| *line == marker).count() != count {
            return Err(format!("wrong INPUT delivery count for {marker:?}"));
        }
    }
    for marker in &opts.expect {
        if !serial.contains(marker.as_str()) {
            return Err(format!("missing {marker:?}"));
        }
    }
    Ok(())
}

fn inject(child: &mut Child, log: &Path, marker: &str, command: &str) -> Result<()> {
    wait_for(child, log, marker, |serial| {
        serial.lines().any(|line| line == marker)
    })?;
    let monitor = child.stdin.as_mut().ok_or("missing QEMU monitor input")?;
    writeln!(monitor, "{command}").map_err(|e| format!("sending {command}: {e}"))
}
