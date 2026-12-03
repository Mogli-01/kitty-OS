//! Exercises the persistent USB worker after boot, including hot unplug/replug.

use crate::{Opts, Result, build_dir, build_kernel, input_tests::wait_for, qemu_command};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::Path;
use std::process::{Child, Stdio};

pub(super) fn run(opts: &Opts) -> Result<()> {
    if opts.expect_panic || opts.initrd.is_some() {
        return Err("test-usb-input uses its own successful boot".into());
    }
    let mut guest = opts.clone();
    guest.features.push("selftest-usb-input".into());
    let kernel = build_kernel(&guest, false)?;
    let log = build_dir().join("serial-usb-input.log");
    File::create(&log).map_err(|e| format!("creating USB input log: {e}"))?;
    let mut child = qemu_command(&guest, &kernel)?
        .args([
            "-display",
            "none",
            "-monitor",
            "stdio",
            "-serial",
            &format!("file:{}", log.display()),
            "-nic",
            "none",
            "-device",
            "nec-usb-xhci,id=kitty-usb,msix=off,p2=3,p3=2",
            "-device",
            "usb-kbd,id=kitty-kbd,bus=kitty-usb.0,port=1",
            "-device",
            "usb-mouse,id=kitty-mouse,bus=kitty-usb.0,port=2",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::from(
            File::create(build_dir().join("usb-input-monitor.log"))
                .map_err(|e| format!("creating monitor log: {e}"))?,
        ))
        .spawn()
        .map_err(|e| format!("starting QEMU: {e}"))?;
    let result = exercise(&mut child, &log, opts);
    let _ = child.kill();
    let reaped = child.wait().map_err(|e| format!("reaping QEMU: {e}"));
    result.map_err(|e| format!("{e} (log: {})", log.display()))?;
    reaped?;
    println!(
        "xtask: persistent USB input passed: PT-PT, concurrent input, hotplug and DMA reuse/teardown"
    );
    Ok(())
}

fn exercise(child: &mut Child, log: &Path, opts: &Opts) -> Result<()> {
    let boot = wait_for(child, log, "USB worker ready", |serial| {
        serial.contains("[boot] boot complete,")
            && serial.contains("[usb] ready: 1 keyboard, 1 mouse")
    })?;
    let mut cursor = boot.len();
    wait_usb_mouse_backend(child, log)?;
    for (command, markers) in [
        (
            "sendkey a",
            &["A Pressed text [61]", "A Released text []"][..],
        ),
        (
            "sendkey bracket_right",
            &[
                "RightBracket Pressed text []",
                "RightBracket Released text []",
            ],
        ),
        (
            "sendkey e",
            &["E Pressed text [c3, a9]", "E Released text []"],
        ),
        (
            "sendkey semicolon",
            &[
                "Semicolon Pressed text [c3, a7]",
                "Semicolon Released text []",
            ],
        ),
        ("mouse_move 7 4", &["mouse buttons=0 dx=7 dy=-4"]),
        ("sendkey a 2000", &["A Pressed text [61]"]),
        ("mouse_button 1", &["mouse buttons=1 dx=0 dy=0"]),
        (
            "device_del kitty-kbd",
            &[
                "A Released text []",
                "[usb] ready: 0 keyboard, 1 mouse",
                "restart verified: DMA grant reused",
            ],
        ),
        ("mouse_button 0", &["mouse buttons=0 dx=0 dy=0"]),
        (
            "device_add usb-kbd,id=kitty-kbd,bus=kitty-usb.0,port=1",
            &[
                "[usb] ready: 1 keyboard, 1 mouse",
                "restart verified: DMA grant reused",
            ],
        ),
        ("sendkey b", &["B Pressed text [62]", "B Released text []"]),
        ("mouse_button 1", &["mouse buttons=1 dx=0 dy=0"]),
        (
            "device_del kitty-mouse",
            &[
                "mouse disconnected: buttons released",
                "[usb] ready: 1 keyboard, 0 mouse",
                "restart verified: DMA grant reused",
            ],
        ),
        (
            "device_add usb-mouse,id=kitty-mouse,bus=kitty-usb.0,port=2",
            &[
                "[usb] ready: 1 keyboard, 1 mouse",
                "restart verified: DMA grant reused",
            ],
        ),
        ("mouse_move -9 -6", &["mouse buttons=0 dx=-9 dy=6"]),
        (
            "sendkey esc",
            &["[usb-service-test] stopped: DMA freed after reset"],
        ),
    ] {
        inject(child, log, &mut cursor, command, markers)?;
        if markers
            .iter()
            .any(|marker| marker.starts_with("[usb] ready:") && marker.ends_with("1 mouse"))
        {
            wait_usb_mouse_backend(child, log)?;
        }
    }
    let serial = std::fs::read_to_string(log).map_err(|e| format!("reading USB log: {e}"))?;
    if serial
        .matches("[usb-service-test] restart verified:")
        .count()
        != 4
    {
        return Err("unexpected USB controller restart count".into());
    }
    for marker in &opts.expect {
        if !serial.contains(marker.as_str()) {
            return Err(format!("missing {marker:?}"));
        }
    }
    Ok(())
}

fn inject(
    child: &mut Child,
    log: &Path,
    cursor: &mut usize,
    command: &str,
    markers: &[&str],
) -> Result<()> {
    let monitor = child.stdin.as_mut().ok_or("missing QEMU monitor input")?;
    writeln!(monitor, "{command}").map_err(|e| format!("sending {command}: {e}"))?;
    let serial = wait_for(child, log, command, |serial| {
        serial
            .get(*cursor..)
            .is_some_and(|tail| markers.iter().all(|marker| tail.contains(marker)))
    })?;
    *cursor = serial.len();
    Ok(())
}

// QEMU activates a newly added USB pointer backend on its first IN token.
// A published doorbell alone does not mean HMP already targets that backend.
fn wait_usb_mouse_backend(child: &mut Child, serial_log: &Path) -> Result<()> {
    let monitor_log = build_dir().join("usb-input-monitor.log");
    for _ in 0..200 {
        let offset = std::fs::metadata(&monitor_log)
            .map_err(|e| format!("stat monitor log: {e}"))?
            .len();
        writeln!(
            child.stdin.as_mut().ok_or("missing monitor input")?,
            "info mice"
        )
        .map_err(|e| format!("querying mouse backend: {e}"))?;
        std::thread::sleep(std::time::Duration::from_millis(10));
        let mut file = File::open(&monitor_log).map_err(|e| format!("reading monitor log: {e}"))?;
        file.seek(SeekFrom::Start(offset))
            .map_err(|e| format!("seeking monitor log: {e}"))?;
        let mut tail = String::new();
        file.take(64 * 1024)
            .read_to_string(&mut tail)
            .map_err(|e| format!("reading monitor reply: {e}"))?;
        if tail.lines().any(|line| {
            line.trim_start().starts_with('*') && (line.contains("USB") || line.contains("HID"))
        }) {
            return Ok(());
        }
        if child
            .try_wait()
            .map_err(|e| format!("waiting for QEMU: {e}"))?
            .is_some()
        {
            return Err("QEMU exited before activating the USB mouse".into());
        }
    }
    Err(format!(
        "USB mouse backend did not activate (logs: {}, {})",
        monitor_log.display(),
        serial_log.display()
    ))
}
