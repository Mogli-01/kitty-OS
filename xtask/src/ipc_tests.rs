//! Boots a signed fixture that exercises the Phase 12 syscalls in Ring 3.

use std::fs::{self, File};
use std::process::{Command, Stdio};

use crate::{
    Opts, Result, build_dir, build_kernel, build_user_fixture, qemu_media_command, run_cmd,
};

pub(super) fn run(opts: &Opts) -> Result<()> {
    if opts.initrd.is_some()
        || opts.expect_panic
        || !opts.expect.is_empty()
        || !opts.features.is_empty()
    {
        return Err("test-ipc selects its own initrd and guest expectations".into());
    }
    let firmware = if opts.bios { "bios" } else { "uefi" };
    let profile = if opts.release { "release" } else { "debug" };
    let output = build_dir()
        .join("ipc-tests")
        .join(format!("{firmware}-{profile}"));
    let files = output.join("files");
    let sbin = files.join("sbin");
    fs::create_dir_all(&sbin).map_err(|error| format!("creating fixture directory: {error}"))?;
    let init = sbin.join("init");
    fs::copy(build_user_fixture("ipc_test")?, &init)
        .map_err(|error| format!("copying /sbin/init: {error}"))?;
    crate::signing::sign_file(&init)?;
    let archive = output.join("ipc.tar");
    run_cmd(
        Command::new("tar")
            .args(["--format=ustar", "-cf"])
            .arg(&archive)
            .arg("-C")
            .arg(&files)
            .arg("sbin/init"),
    )?;
    let archive = crate::initrd::load(&archive)?;

    let kernel = build_kernel(opts, false)?;
    let serial = output.join("serial.log");
    File::create(&serial).map_err(|error| format!("creating serial log: {error}"))?;
    let mut guest = qemu_media_command(opts, &kernel, Some(&archive), &output)?
        .args(["-display", "none", "-monitor", "none", "-serial"])
        .arg(format!("file:{}", serial.display()))
        .stdout(Stdio::null())
        .spawn()
        .map_err(|error| format!("starting QEMU: {error}"))?;

    let passed = "[ipc-fuzz] passed 256 cases";
    let failed = "[ipc-fuzz] failed:";
    let result = crate::input_tests::wait_for(&mut guest, &serial, passed, |log| {
        log.rsplit_once('\n')
            .is_some_and(|(complete, _)| complete.contains(passed) || complete.contains(failed))
    });
    let _ = guest.kill();
    let reaped = guest
        .wait()
        .map_err(|error| format!("reaping QEMU: {error}"));
    let log = result.map_err(|error| format!("{error} (log: {})", serial.display()))?;
    reaped?;
    if let Some(line) = log.lines().find(|line| line.contains(failed)) {
        return Err(format!("{line} (log: {})", serial.display()));
    }
    println!("xtask: shared memory and 256 channel cases passed in Ring 3 ({firmware}, {profile})");
    Ok(())
}
