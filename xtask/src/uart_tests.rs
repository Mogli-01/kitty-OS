//! Verify the COM2 receive path using bytes injected by the QEMU host.

use std::fs::{self, File};
use std::io::Write;
use std::net::{Ipv4Addr, TcpListener};
use std::process::Stdio;

use super::{
    BOOT_COMPLETE, Opts, Result, TEST_TIMEOUT, build_dir, build_kernel, qemu_media_command,
};

pub(super) fn run(opts: &Opts) -> Result<()> {
    if opts.expect_panic || opts.initrd.is_some() {
        return Err("test-uart expects a normal boot without an initrd".into());
    }
    let mut features = opts.features.clone();
    features.push("selftest-uart-rx".into());
    let guest_opts = Opts {
        release: opts.release,
        bios: opts.bios,
        cpus: opts.cpus,
        features,
        ..Opts::default()
    };

    // QEMU connects as a client to an already-bound local listener. Keeping
    // the listener open avoids racing another process for the chosen port.
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
        .map_err(|error| format!("creating COM2 test listener: {error}"))?;
    listener
        .set_nonblocking(true)
        .map_err(|error| format!("configuring COM2 test listener: {error}"))?;
    let address = listener
        .local_addr()
        .map_err(|error| format!("reading COM2 test address: {error}"))?;
    let chardev = format!(
        "socket,id=com2,host=127.0.0.1,port={},server=off",
        address.port()
    );

    let firmware = if opts.bios { "bios" } else { "uefi" };
    let profile = if opts.release { "release" } else { "debug" };
    let output = build_dir()
        .join("uart-tests")
        .join(format!("{firmware}-{profile}"));
    fs::create_dir_all(&output)
        .map_err(|error| format!("creating UART test directory: {error}"))?;
    let serial = output.join("serial.log");
    File::create(&serial).map_err(|error| format!("creating UART test log: {error}"))?;
    let kernel = build_kernel(&guest_opts, false)?;
    let mut guest = qemu_media_command(&guest_opts, &kernel, None, &output)?
        .args(["-display", "none", "-monitor", "none", "-nic", "none"])
        .arg("-serial")
        .arg(format!("file:{}", serial.display()))
        .args(["-chardev", &chardev, "-serial", "chardev:com2"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .spawn()
        .map_err(|error| format!("starting QEMU: {error}"))?;

    let result = (|| {
        let mut after =
            super::input_tests::wait_for(&mut guest, &serial, "boot completion", |log| {
                log.contains(BOOT_COMPLETE)
            })?;
        if !after.contains("[uart] COM2 receive ready on IRQ3") {
            return Err("COM2 did not initialize".into());
        }
        for marker in &opts.expect {
            if !after.contains(marker) {
                return Err(format!("boot serial output does not contain {marker:?}"));
            }
        }
        let (mut port, _) = listener
            .accept()
            .map_err(|error| format!("accepting the QEMU COM2 connection: {error}"))?;
        port.set_write_timeout(Some(TEST_TIMEOUT))
            .map_err(|error| format!("setting COM2 write timeout: {error}"))?;
        for (bytes, marker) in [
            (
                b"kitty".as_slice(),
                "[uart-test] first receive interrupt passed",
            ),
            (
                b"-os!".as_slice(),
                "[uart-test] second receive interrupt passed",
            ),
        ] {
            port.write_all(bytes)
                .map_err(|error| format!("sending COM2 bytes: {error}"))?;
            after = super::input_tests::wait_for(&mut guest, &serial, marker, |log| {
                log.strip_prefix(&after)
                    .is_some_and(|new| new.contains(marker))
            })?;
        }
        Ok::<(), String>(())
    })();

    let _ = guest.kill();
    let reaped = guest
        .wait()
        .map_err(|error| format!("reaping QEMU: {error}"));
    result.map_err(|error| format!("{error} (log: {})", serial.display()))?;
    reaped?;
    println!("xtask: COM2 received both bursts over IRQ3 ({firmware}, {profile})");
    Ok(())
}
