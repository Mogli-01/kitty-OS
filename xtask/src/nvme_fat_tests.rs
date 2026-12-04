//! FAT32 writes only to disposable GPT images created by the runner.
use crate::{Opts, Result, build_dir, build_kernel, debug_exit_command, finish_boot_test};
use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Seek, SeekFrom, Write},
    path::Path,
    process::Command,
};

pub(super) fn run(opts: &Opts) -> Result<()> {
    if opts.disk.is_some() || opts.initrd.is_some() || opts.expect_panic {
        return Err("test-nvme-fat-write uses its own disposable disk and successful boot".into());
    }
    // Emulated-variable firmware may otherwise create NvVars on the FAT disk
    // before the kernel starts, invalidating the whole-image oracle.
    if !opts.bios && crate::find_ovmf(&crate::qemu_binary())?.1.is_none() {
        return Err("test-nvme-fat-write requires OVMF variable storage; set KITTY_OVMF_VARS to the matching template when using KITTY_OVMF".into());
    }
    fs::create_dir_all(build_dir()).map_err(|e| format!("creating FAT write directory: {e}"))?;
    let mut guest = opts.clone();
    guest.features.push("selftest-nvme-fat-write".into());
    let kernel = build_kernel(&guest, true)?;
    let help = Command::new(crate::qemu_binary())
        .args(["-device", "nvme,help"])
        .output()
        .map_err(|e| format!("querying NVMe: {e}"))?;
    if !help.status.success() {
        return Err("QEMU could not describe NVMe".into());
    }
    let configurable = String::from_utf8_lossy(&help.stdout).contains("msix-exclusive-bar=");
    let disk = build_dir().join("nvme-fat-disposable.img");
    let expected = build_dir().join("nvme-fat-expected.img");
    // Unfinished is last: its build replaces the normal kernel artifact.
    for (name, flags, marker) in [
        (
            "primary",
            &[][..],
            "[fat32] NVMe overwrite verified: Primary GPT, clean finish/remount",
        ),
        (
            "backup",
            &["--backup-only"][..],
            "[fat32] NVMe overwrite verified: Backup GPT, clean finish/remount",
        ),
        ("dirty", &["--dirty"][..], "[fat32] refused: unclean volume"),
        (
            "mirror",
            &["--mirror-mismatch"][..],
            "[fat32] refused: FAT mirror mismatch",
        ),
        (
            "crosslinked",
            &["--cross-linked"][..],
            "[fat32] refused: cross-linked clusters",
        ),
        (
            "file-ro",
            &["--read-only-file"][..],
            "[fat32] refused: read-only file",
        ),
        (
            "partition-ro",
            &["--read-only-partition"][..],
            "[fat32] refused: read-only partition",
        ),
        (
            "backend-ro",
            &[][..],
            "[fat32] refused: backend write; mount poisoned",
        ),
        (
            "protected",
            &[][..],
            "[nvme] shared MSI-X BAR refused; bus mastering disabled",
        ),
        (
            "unfinished",
            &[][..],
            "[fat32] NVMe unfinished write verified: data flushed, dirty remount refused",
        ),
    ] {
        let exclusive = name != "protected";
        if exclusive && !configurable {
            println!("xtask: NVMe FAT {name} case skipped (requires exclusive BAR or #194)");
            continue;
        }
        let mut case = guest.clone();
        let kernel = if name == "unfinished" {
            case.features.push("selftest-nvme-fat-unfinished".into());
            build_kernel(&case, true)?
        } else {
            kernel.clone()
        };
        for bytes in [512u64, 4096] {
            if !exclusive && bytes != 512 {
                continue;
            }
            for path in [&disk, &expected] {
                crate::run_cmd(
                    Command::new("python3")
                        .arg(crate::root().join("tests/storage/make_fixture.py"))
                        .args(["--raw", "--unarchived", "--sector-bytes"])
                        .arg(bytes.to_string())
                        .arg(path)
                        .args(flags),
                )?;
            }
            let mut case = case.clone();
            if name == "backup" && !case.bios {
                // OVMF may repair the primary GPT on writable media before
                // entering the kernel. Both valid copies are accepted here;
                // BIOS and read-only fixtures still require backup recovery.
                case.expect.push("[fat32] NVMe overwrite verified:".into());
                case.expect.push("GPT, clean finish/remount".into());
            } else {
                case.expect.push(marker.into());
            }
            if matches!(name, "primary" | "backup") {
                case.expect
                    .push("[vfs] NVMe writable file keys verified".into());
                case.expect.push(
                    "[fat32] NVMe file keys verified: clone, current contents, stale mount refused"
                        .into(),
                );
            }
            if exclusive {
                case.expect
                    .push(format!("[fat32] NVMe native sectors: {bytes} bytes"));
                case.expect
                    .push("[nvme] teardown verified: admin and I/O DMA freed".into());
            }
            let mut command = debug_exit_command(&case, &kernel)?;
            command.args(["-nic", "none", "-drive"]).arg(format!(
                "if=none,id=kitty-nvme,format=raw,readonly={},file={}",
                if name == "backend-ro" { "on" } else { "off" },
                disk.display()
            ));
            let mut device = "nvme,drive=kitty-nvme,serial=kitty-admin".to_string();
            if configurable {
                device.push_str(if exclusive {
                    ",msix-exclusive-bar=on"
                } else {
                    ",msix-exclusive-bar=off"
                });
            }
            if bytes != 512 {
                device.push_str(&format!(
                    ",logical_block_size={bytes},physical_block_size={bytes}"
                ));
            }
            command.arg("-device").arg(device);
            if case.bios {
                command.args(["-boot", "order=d"]);
            }
            let serial = build_dir().join(format!("serial-nvme-fat-{bytes}-{name}.log"));
            finish_boot_test(&case, &mut command, &serial)?;
            let repaired = name == "backup"
                && !case.bios
                && fs::read_to_string(&serial)
                    .map_err(|e| format!("reading FAT fixture serial: {e}"))?
                    .contains("[fat32] NVMe overwrite verified: Primary GPT, clean finish/remount");
            if repaired {
                // Compare against a complete canonical GPT, not a header mask:
                // any other unexpected firmware or kernel writes still fail.
                crate::run_cmd(
                    Command::new("python3")
                        .arg(crate::root().join("tests/storage/make_fixture.py"))
                        .args(["--raw", "--unarchived", "--sector-bytes"])
                        .arg(bytes.to_string())
                        .arg(&expected),
                )?;
                println!(
                    "xtask: OVMF repaired the primary GPT before the {bytes}-byte FAT write case"
                );
            }
            if matches!(name, "primary" | "backup" | "unfinished") {
                expected_writes(
                    &expected,
                    bytes,
                    name == "backup" && !repaired,
                    name == "unfinished",
                )?;
            }
            compare(&disk, &expected)?;
        }
    }
    println!(
        "xtask: NVMe FAT overwrite fixture passed; complete images and refusal cases verified on host"
    );
    Ok(())
}

fn u64_at(file: &mut File, offset: u64) -> Result<u64> {
    let mut raw = [0; 8];
    file.seek(SeekFrom::Start(offset))
        .and_then(|_| file.read_exact(&mut raw))
        .map_err(|e| format!("reading GPT oracle: {e}"))?;
    Ok(u64::from_le_bytes(raw))
}
fn write_at(file: &mut File, offset: u64, input: &[u8]) -> Result<()> {
    file.seek(SeekFrom::Start(offset))
        .and_then(|_| file.write_all(input))
        .map_err(|e| format!("writing expected FAT image: {e}"))
}
fn expected_writes(path: &Path, bytes: u64, backup: bool, unfinished: bool) -> Result<()> {
    let mut file = OpenOptions::new()
        .read(true)
        .write(true)
        .open(path)
        .map_err(|e| format!("opening FAT oracle: {e}"))?;
    let length = file
        .metadata()
        .map_err(|e| format!("sizing FAT oracle: {e}"))?
        .len();
    let header = if backup { length / bytes - 1 } else { 1 };
    let table = u64_at(&mut file, header * bytes + 72)?;
    let first = u64_at(&mut file, table * bytes + 32)?;
    let mut boot = [0; 512];
    file.seek(SeekFrom::Start(first * bytes))
        .and_then(|_| file.read_exact(&mut boot))
        .map_err(|e| format!("reading FAT oracle: {e}"))?;
    let reserved = u64::from(u16::from_le_bytes([boot[14], boot[15]]));
    let fat_sectors = u64::from(u32::from_le_bytes([boot[36], boot[37], boot[38], boot[39]]));
    let data = first + reserved + u64::from(boot[16]) * fat_sectors;
    // The generator's known fragmented chain is 3 -> 7 -> 4, with root 2.
    write_at(&mut file, data * bytes + 11, &[0x20])?;
    write_at(&mut file, (data + 2) * bytes - 2, b"ki")?;
    write_at(&mut file, (data + 5) * bytes, b"tty-fat32")?;
    if unfinished {
        for copy in 0..u64::from(boot[16]) {
            write_at(
                &mut file,
                (first + reserved + copy * fat_sectors) * bytes + 4,
                &(0x0fff_ffffu32 & !(1 << 27)).to_le_bytes(),
            )?;
        }
    }
    Ok(())
}
fn compare(actual: &Path, expected: &Path) -> Result<()> {
    let mut actual = File::open(actual).map_err(|e| format!("opening written FAT image: {e}"))?;
    let mut expected =
        File::open(expected).map_err(|e| format!("opening expected FAT image: {e}"))?;
    let mut offset = 0;
    loop {
        let mut left = [0; 16384];
        let mut right = [0; 16384];
        let count = actual
            .read(&mut left)
            .map_err(|e| format!("reading written FAT image: {e}"))?;
        expected
            .read_exact(&mut right[..count])
            .map_err(|e| format!("reading expected FAT image: {e}"))?;
        if count == 0 {
            if expected
                .read(&mut right)
                .map_err(|e| format!("checking FAT image length: {e}"))?
                != 0
            {
                return Err("FAT image length changed".into());
            }
            return Ok(());
        }
        if let Some(at) = left[..count]
            .iter()
            .zip(&right[..count])
            .position(|(a, b)| a != b)
        {
            return Err(format!("NVMe FAT image mismatch at byte {}", offset + at));
        }
        offset += count;
    }
}
