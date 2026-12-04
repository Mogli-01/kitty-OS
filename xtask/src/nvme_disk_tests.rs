//! Persistent NVMe /disk, Ring 3 handles, revocation and failed-setup cleanup.
use crate::{Opts, Result, build_dir, build_kernel, finish_boot_test, qemu_media_command};
use std::{
    fs::{self, File},
    process::Command,
};

fn root_archive() -> Result<Vec<u8>> {
    let directory = build_dir().join("nvme-disk/files");
    fs::create_dir_all(directory.join("etc")).map_err(|e| format!("creating root fixture: {e}"))?;
    fs::write(directory.join("etc/kitty.txt"), b"NVMe disk test root\n")
        .map_err(|e| format!("writing root fixture: {e}"))?;
    let archive = build_dir().join("nvme-disk/root.tar");
    crate::run_cmd(
        Command::new("tar")
            .args(["--format=ustar", "-cf"])
            .arg(&archive)
            .arg("-C")
            .arg(&directory)
            .arg("etc/kitty.txt"),
    )?;
    crate::initrd::load(&archive)
}
pub(super) fn run(opts: &Opts) -> Result<()> {
    if opts.disk.is_some() || opts.initrd.is_some() || opts.expect_panic {
        return Err("test-nvme-disk uses its own root, disk and successful boots".into());
    }
    let archive = root_archive()?;
    let help = Command::new(crate::qemu_binary())
        .args(["-device", "nvme,help"])
        .output()
        .map_err(|e| format!("querying NVMe options: {e}"))?;
    if !help.status.success() {
        return Err("QEMU could not describe NVMe".into());
    }
    let configurable = String::from_utf8_lossy(&help.stdout).contains("msix-exclusive-bar=");
    let disk = build_dir().join("nvme-disk/disk.img");
    for name in ["primary", "backup", "native-4k", "protected"] {
        if !configurable && name != "protected" {
            println!(
                "xtask: persistent NVMe DMA case {name} skipped (requires exclusive BAR or #194)"
            );
            continue;
        }
        let positive = matches!(name, "primary" | "backup");
        if positive {
            let mut fixture = Command::new("python3");
            fixture
                .arg(crate::root().join("tests/storage/make_fixture.py"))
                .arg("--raw")
                .arg(&disk);
            if name == "backup" {
                fixture.arg("--backup-only");
            }
            crate::run_cmd(&mut fixture)?;
        } else {
            File::create(&disk)
                .and_then(|file| file.set_len(2 * 1024 * 1024))
                .map_err(|e| format!("creating rejected disk fixture: {e}"))?;
        }
        let mut case = opts.clone();
        case.features.push(
            if positive {
                "selftest-nvme-disk-fs"
            } else {
                "selftest-nvme-failure"
            }
            .into(),
        );
        if positive {
            let copy = if name == "primary" {
                "Primary"
            } else {
                "Backup"
            };
            case.expect.extend([
                "[storage] NVMe read-only controller ready".into(),
                format!("[vfs] disk mounted read-only at /disk ({copy} GPT)"),
                "[vfs] disk handles verified in ring 3: two processes, bounds, EOF, rights and paths".into(),
                "[nvme] persistent readers completed: 2".into(),
                "[nvme] persistent controller stopped: both DMA grants freed".into(),
                "[vfs] revoked disk handle returned E_IO without copying data, DMA freed after reset".into(),
            ]);
        } else {
            let reason = if name == "native-4k" {
                "unsupported native sector size"
            } else {
                "NVMe registers unavailable"
            };
            case.expect.extend([
                "[nvme] failed setup verified: DMA grants returned".into(),
                format!("[storage] NVMe controller unavailable ({reason})"),
            ]);
        }
        let kernel = build_kernel(&case, true)?;
        let output = build_dir().join("nvme-disk").join(name);
        let mut command = qemu_media_command(&case, &kernel, Some(&archive), &output)?;
        crate::add_debug_exit_args(&mut command);
        command.args(["-nic", "none", "-drive"]).arg(format!(
            "if=none,id=kitty-nvme,format=raw,readonly=on,file={}",
            disk.display()
        ));
        let mut device = "nvme,drive=kitty-nvme,serial=kitty-disk".to_string();
        if configurable {
            device.push_str(if name == "protected" {
                ",msix-exclusive-bar=off"
            } else {
                ",msix-exclusive-bar=on"
            });
        }
        if name == "native-4k" {
            device.push_str(",logical_block_size=4096,physical_block_size=4096");
        }
        command.arg("-device").arg(device);
        if case.bios {
            command.args(["-boot", "order=d"]);
        }
        let serial = finish_boot_test(&case, &mut command, &output.join("serial.log"))?;
        if !positive && serial.contains("[vfs] disk mounted read-only at /disk") {
            return Err("rejected NVMe fixture was mounted".into());
        }
    }
    println!("xtask: persistent NVMe disk fixture passed");
    Ok(())
}
