//! GPT/FAT32 over NVMe, including backup GPT and cleanup on invalid metadata.
use crate::{Opts, Result, build_dir, build_kernel, debug_exit_command, finish_boot_test};
use std::{
    fs::OpenOptions,
    io::{Seek, SeekFrom, Write},
    process::Command,
};

pub(super) fn run(opts: &Opts) -> Result<()> {
    if opts.disk.is_some() || opts.initrd.is_some() || opts.expect_panic {
        return Err("test-nvme-storage uses its own disk and expected outcomes".into());
    }
    std::fs::create_dir_all(build_dir())
        .map_err(|e| format!("creating NVMe build directory: {e}"))?;
    let mut guest = opts.clone();
    guest.features.push("selftest-nvme-storage".into());
    let kernel = build_kernel(&guest, true)?;
    let help = Command::new(crate::qemu_binary())
        .args(["-device", "nvme,help"])
        .output()
        .map_err(|e| format!("querying NVMe: {e}"))?;
    if !help.status.success() {
        return Err("QEMU could not describe NVMe".into());
    }
    let configurable = String::from_utf8_lossy(&help.stdout).contains("msix-exclusive-bar=");
    let disk = build_dir().join("nvme-filesystem.img");
    for (name, outcome, exclusive) in [
        ("primary", "Primary", true),
        ("backup", "Backup", true),
        ("invalid", "invalid GPT", true),
        ("crosslinked", "cross-linked FAT32", true),
        ("protected", "", false),
    ] {
        if exclusive && !configurable {
            println!(
                "xtask: NVMe filesystem DMA case {name} skipped (requires exclusive BAR or #194)"
            );
            continue;
        }
        for sector_bytes in [512u64, 4096] {
            if !exclusive && sector_bytes != 512 {
                continue;
            }
            let mut fixture = Command::new("python3");
            fixture
                .arg(crate::root().join("tests/storage/make_fixture.py"))
                .arg("--raw")
                .arg("--sector-bytes")
                .arg(sector_bytes.to_string())
                .arg(&disk);
            if name == "backup" {
                fixture.arg("--backup-only");
            }
            if name == "crosslinked" {
                fixture.arg("--cross-linked");
            }
            crate::run_cmd(&mut fixture)?;
            if name == "invalid" {
                let mut image = OpenOptions::new()
                    .write(true)
                    .open(&disk)
                    .map_err(|e| format!("opening GPT fixture: {e}"))?;
                let length = image
                    .metadata()
                    .map_err(|e| format!("sizing GPT fixture: {e}"))?
                    .len();
                let backup = length
                    .checked_sub(sector_bytes)
                    .ok_or("short GPT fixture")?;
                for at in [sector_bytes, backup] {
                    image
                        .seek(SeekFrom::Start(at))
                        .and_then(|_| image.write_all(&[0; 8]))
                        .map_err(|e| format!("corrupting GPT signature: {e}"))?;
                }
            }
            let mut case = guest.clone();
            if exclusive {
                case.expect.push(format!(
                    "[nvme] native filesystem sectors: {sector_bytes} bytes"
                ));
                case.expect
                    .push("[nvme] teardown verified: admin and I/O DMA freed".into());
                if matches!(name, "invalid" | "crosslinked") {
                    case.expect_panic = true;
                    case.expect
                        .push(format!("NVMe admin self-test failed: {outcome}"));
                } else {
                    case.expect.push("[fat32] allocation audit verified: one file, one directory, four unique clusters".into());
                    case.expect
                        .push(format!("[nvme] GPT/FAT32 read verified ({outcome} GPT)"));
                    case.expect.push(
                        "[vfs] shared FAT32 file retained its mount: contents and EOF verified"
                            .into(),
                    );
                }
            } else {
                case.expect
                    .push("[nvme] shared MSI-X BAR refused; bus mastering disabled".into());
            }
            let mut command = debug_exit_command(&case, &kernel)?;
            command.args(["-nic", "none", "-drive"]).arg(format!(
                "if=none,id=kitty-nvme,format=raw,readonly=on,file={}",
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
            if sector_bytes != 512 {
                device.push_str(&format!(
                    ",logical_block_size={sector_bytes},physical_block_size={sector_bytes}"
                ));
            }
            command.arg("-device").arg(device);
            if case.bios {
                command.args(["-boot", "order=d"]);
            }
            finish_boot_test(
                &case,
                &mut command,
                &build_dir().join(format!("serial-nvme-storage-{sector_bytes}-{name}.log")),
            )?;
        }
    }
    println!("xtask: NVMe GPT/FAT32 fixture passed");
    Ok(())
}
