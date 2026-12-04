//! Writes are restricted to a generated, disposable 2 MiB QEMU image.
use crate::{Opts, Result, build_dir, build_kernel, debug_exit_command, finish_boot_test};
use std::{fs, process::Command};

pub(super) fn run(opts: &Opts) -> Result<()> {
    if opts.disk.is_some() || opts.initrd.is_some() || opts.expect_panic {
        return Err("test-nvme-write uses its own disposable disk and successful boot".into());
    }
    fs::create_dir_all(build_dir()).map_err(|e| format!("creating NVMe build directory: {e}"))?;
    let help = Command::new(crate::qemu_binary())
        .args(["-device", "nvme,help"])
        .output()
        .map_err(|e| format!("querying NVMe: {e}"))?;
    if !help.status.success() {
        return Err("QEMU could not describe NVMe".into());
    }
    let configurable = String::from_utf8_lossy(&help.stdout).contains("msix-exclusive-bar=");
    let disk = build_dir().join("nvme-write-disposable.img");
    for (name, readonly, exclusive) in [
        ("writable", false, true),
        ("readonly", true, true),
        ("protected", false, false),
    ] {
        if exclusive && !configurable {
            println!("xtask: NVMe {name} case skipped (requires exclusive BAR or #194)");
            continue;
        }
        let mut guest = opts.clone();
        guest.features.push(
            if readonly {
                "selftest-nvme-write-refused"
            } else {
                "selftest-nvme-write"
            }
            .into(),
        );
        let kernel = build_kernel(&guest, true)?;
        for bytes in [512usize, 4096] {
            if !exclusive && bytes != 512 {
                continue;
            }
            let mut original = vec![0; 2 * 1024 * 1024];
            for lba in 0..12usize {
                for index in 0..bytes {
                    original[lba * bytes + index] = ((lba * 17 + index) % 251) as u8;
                }
            }
            fs::write(&disk, &original)
                .map_err(|e| format!("creating disposable NVMe image: {e}"))?;
            let mut case = guest.clone();
            if exclusive {
                case.expect
                    .push("[nvme] teardown verified: admin and I/O DMA freed".into());
                case.expect.push(if readonly {
                    "[nvme] read-only write refused: device status, queue poisoned".into()
                } else {
                    format!("[nvme] writes verified: 25 sectors, {bytes}-byte native LBA, flush and read-back")
                });
            } else {
                case.expect
                    .push("[nvme] shared MSI-X BAR refused; bus mastering disabled".into());
            }
            if exclusive && !readonly {
                case.expect.push(
                    "[storage] writable byte view verified: partial sectors, batched writes, flush"
                        .into(),
                );
            }
            let mut command = debug_exit_command(&case, &kernel)?;
            command.args(["-nic", "none", "-drive"]).arg(format!(
                "if=none,id=kitty-nvme,format=raw,readonly={},file={}",
                if readonly { "on" } else { "off" },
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
            finish_boot_test(
                &case,
                &mut command,
                &build_dir().join(format!("serial-nvme-write-{bytes}-{name}.log")),
            )?;
            // Inspect the entire image after QEMU exits, including untouched
            // sectors. Guest read-back alone could only prove cache visibility.
            if exclusive && !readonly {
                let last = original.len() / bytes - 1;
                for lba in (0..12).chain(core::iter::once(last)) {
                    for index in 0..bytes {
                        original[lba * bytes + index] = ((0x91 + lba * 13 + index) % 251) as u8;
                    }
                }
            }
            if exclusive && !readonly {
                original[bytes - 3..bytes + 11].copy_from_slice(b"kitty-storage!");
                original[2 * bytes..2 * bytes + 4096].fill(0x6a);
            }
            let actual = fs::read(&disk).map_err(|e| format!("reading written NVMe image: {e}"))?;
            if actual != original {
                return Err(format!("NVMe {bytes}-{name}: unexpected on-disk contents"));
            }
        }
    }
    println!("xtask: NVMe write/flush fixture passed; host verified complete disk images");
    Ok(())
}
