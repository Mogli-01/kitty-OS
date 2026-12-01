//! Boot an initrd whose Ring 3 processes exercise DISPLAY and draw two frames.

use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};

use crate::visual_test::{capture_frame, check_frame, monitor_write, quit};
use crate::{
    BOOT_COMPLETE, Opts, Result, build_dir, build_kernel, qemu_media_command, root, run_cmd,
};

pub(super) fn run(opts: &Opts) -> Result<()> {
    if opts.expect_panic
        || !opts.expect.is_empty()
        || opts.initrd.is_some()
        || opts.splash
        || opts.pantufa
    {
        return Err("test-display uses its own initrd and framebuffer expectations".into());
    }
    let program = build_fixture()?;
    let kernel = build_kernel(opts, false)?;
    let firmware = if opts.bios { "bios" } else { "uefi" };
    let profile = if opts.release { "release" } else { "debug" };
    for mode in ["close", "exit"] {
        let output = build_dir()
            .join("display-tests")
            .join(format!("{firmware}-{profile}"))
            .join(mode);
        let archive = package(&program, &output, mode == "exit")?;
        let serial = output.join("serial.log");
        File::create(&serial).map_err(|e| format!("creating {}: {e}", serial.display()))?;
        let serial_arg = format!("file:{}", serial.display());
        let monitor = File::create(output.join("monitor.log"))
            .map_err(|e| format!("creating monitor log: {e}"))?;
        let mut guest = qemu_media_command(opts, &kernel, Some(&archive), &output)?
            .args([
                "-display",
                "none",
                "-monitor",
                "stdio",
                "-serial",
                &serial_arg,
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::from(monitor))
            .stderr(Stdio::inherit())
            .spawn()
            .map_err(|e| format!("starting QEMU: {e}"))?;
        let tested = exercise(&mut guest, &serial, &output, mode);
        if tested.is_err() {
            let _ = guest.kill();
            let _ = guest.wait();
        }
        tested?;
        println!("xtask: DISPLAY frames and {mode} revocation verified ({firmware}, {profile})");
    }
    Ok(())
}

fn build_fixture() -> Result<PathBuf> {
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let rustflags = ["-Crelocation-model=static", "-Ccode-model=kernel"].join("\x1f");
    run_cmd(
        Command::new(cargo)
            .current_dir(root())
            .env("CARGO_ENCODED_RUSTFLAGS", rustflags)
            .args([
                "rustc",
                "-p",
                "kitty-syscall",
                "--example",
                "display_test",
                "--target",
                "x86_64-unknown-none",
                "--release",
                "--locked",
                "--",
                "-Ccode-model=small",
                "-Clink-arg=-Tuserland/shell/init.ld",
            ]),
    )?;
    Ok(root().join("target/x86_64-unknown-none/release/examples/display_test"))
}

fn package(program: &Path, output: &Path, exit_mode: bool) -> Result<Vec<u8>> {
    let files = output.join("files");
    fs::create_dir_all(files.join("sbin")).map_err(|e| format!("creating sbin: {e}"))?;
    fs::copy(program, files.join("sbin/init")).map_err(|e| format!("copying /sbin/init: {e}"))?;
    crate::signing::sign_file(&files.join("sbin/init"))?;
    let archive = output.join("display.tar");
    let mut tar = Command::new("tar");
    tar.args(["--format=ustar", "-cf"])
        .arg(&archive)
        .arg("-C")
        .arg(&files)
        .arg("sbin/init");
    if exit_mode {
        fs::create_dir_all(files.join("etc")).map_err(|e| format!("creating etc: {e}"))?;
        fs::write(files.join("etc/display-exit"), [])
            .map_err(|e| format!("writing test mode: {e}"))?;
        tar.arg("etc/display-exit");
    }
    run_cmd(&mut tar)?;
    crate::initrd::load(&archive)
}

fn exercise(guest: &mut Child, serial: &Path, output: &Path, mode: &str) -> Result<()> {
    for (stage, name, color) in [
        ("[display-test] first frame", "first", [0x22, 0xAA, 0x55]),
        ("[display-test] second frame", "second", [0x91, 0x39, 0xBC]),
    ] {
        stage_log(guest, serial, stage)?;
        let frame = capture_frame(guest, &output.join(format!("{name}.ppm")))?;
        check_frame(&frame, color, true).map_err(|e| format!("{name} frame: {e}"))?;
        if name == "second" {
            // Confirm the boot scheduler is up before revoking DISPLAY.
            stage_log(guest, serial, BOOT_COMPLETE)?;
        }
        monitor_write(guest, b"sendkey spc\n")?;
    }
    let log = stage_log(guest, serial, "[display-test] console restored")?;
    let mode_marker = if mode == "close" {
        "[display-test] close revoked DISPLAY"
    } else {
        "[display-test] exiting with DISPLAY mapped"
    };
    if !log.contains(mode_marker) || !log.contains("[display-test] unprivileged call refused") {
        return Err("missing DISPLAY revocation or capability check".into());
    }
    let restored = capture_frame(guest, &output.join("restored.ppm"))?;
    check_frame(&restored, [0x1E, 0x1A, 0x2E], false)
        .map_err(|e| format!("restored console: {e}"))?;
    quit(guest)
}

fn stage_log(guest: &mut Child, serial: &Path, stage: &str) -> Result<String> {
    let log = crate::input_tests::wait_for(guest, serial, stage, |log| {
        log.contains(stage) || log.contains("[display-test] failed:")
    })?;
    if let Some(failure) = log
        .lines()
        .find(|line| line.contains("[display-test] failed:"))
    {
        return Err(format!("{failure} ({})", serial.display()));
    }
    Ok(log)
}
