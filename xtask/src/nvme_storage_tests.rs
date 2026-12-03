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
        ("protected", "", false),
    ] {
        if exclusive && !configurable {
            println!(
                "xtask: NVMe filesystem DMA case {name} skipped (requires exclusive BAR or #194)"
            );
            continue;
        }
        let mut fixture = Command::new("python3");
        fixture
            .arg(crate::root().join("tests/storage/make_fixture.py"))
            .arg("--raw")
            .arg(&disk);
        if name == "backup" {
            fixture.arg("--backup-only");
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
            let backup = length.checked_sub(512).ok_or("short GPT fixture")?;
            for at in [512, backup] {
                image
                    .seek(SeekFrom::Start(at))
                    .and_then(|_| image.write_all(&[0; 8]))
                    .map_err(|e| format!("corrupting GPT signature: {e}"))?;
            }
        }
        let mut case = guest.clone();
        if exclusive {
            case.expect
                .push("[nvme] teardown verified: admin and I/O DMA freed".into());
            if name == "invalid" {
                case.expect_panic = true;
                case.expect
                    .push(format!("NVMe admin self-test failed: {outcome}"));
            } else {
                case.expect
                    .push(format!("[nvme] GPT/FAT32 read verified ({outcome} GPT)"));
                case.expect.push(
                    "[vfs] shared FAT32 file retained its mount: contents and EOF verified".into(),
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
        command.arg("-device").arg(device);
        if case.bios {
            command.args(["-boot", "order=d"]);
        }
        finish_boot_test(
            &case,
            &mut command,
            &build_dir().join(format!("serial-nvme-storage-{name}.log")),
        )?;
    }
    println!("xtask: NVMe GPT/FAT32 fixture passed");
    Ok(())
}
