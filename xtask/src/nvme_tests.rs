//! Isolated NVMe admin fixture, both exclusive and protected shared MSI-X BARs.
use crate::{Opts, Result, build_dir, build_kernel, debug_exit_command, finish_boot_test};
use std::fs::File;
use std::io::Write;
use std::process::Command;

pub(super) fn run(opts: &Opts) -> Result<()> {
    run_guest(opts, false)
}
pub(super) fn run_read(opts: &Opts) -> Result<()> {
    run_guest(opts, true)
}
fn run_guest(opts: &Opts, reader: bool) -> Result<()> {
    if opts.disk.is_some() || opts.initrd.is_some() || opts.expect_panic {
        return Err("test-nvme-admin uses its own disk and successful boot".into());
    }
    let disk = build_dir().join("nvme-admin.img");
    std::fs::create_dir_all(build_dir()).map_err(|e| format!("creating build directory: {e}"))?;
    File::create(&disk)
        .and_then(|file| file.set_len(2 * 1024 * 1024))
        .map_err(|e| format!("creating NVMe fixture: {e}"))?;
    let mut guest = opts.clone();
    guest.features.push(
        if reader {
            "selftest-nvme-read"
        } else {
            "selftest-nvme-admin"
        }
        .into(),
    );
    let kernel = build_kernel(&guest, true)?;
    // QEMU 8.2 always shares the MSI-X BAR. Newer versions expose this
    // switch to exercise admin DMA without bypassing the protected mapping.
    let help = Command::new(crate::qemu_binary())
        .args(["-device", "nvme,help"])
        .output()
        .map_err(|e| format!("querying NVMe fixture options: {e}"))?;
    if !help.status.success() {
        return Err("QEMU could not describe its NVMe device".into());
    }
    let configurable = String::from_utf8_lossy(&help.stdout).contains("msix-exclusive-bar=");
    for (setting, marker, name) in [
        (
            "on",
            "[nvme] admin verified: 40 Identify commands, SQ/CQ reused, namespace geometry, DMA freed after disable",
            "admin",
        ),
        (
            "off",
            "[nvme] shared MSI-X BAR refused; bus mastering disabled",
            "protected",
        ),
    ] {
        if !configurable && setting == "on" {
            println!(
                "xtask: exclusive NVMe BAR unavailable; admin DMA case skipped (requires newer QEMU or #194)"
            );
            continue;
        }
        for bytes in [512u32, 4096] {
            if bytes == 4096 && (!reader || setting == "off") {
                continue;
            }
            let mut image =
                File::create(&disk).map_err(|e| format!("opening NVMe fixture: {e}"))?;
            image
                .set_len(2 * 1024 * 1024)
                .map_err(|e| format!("sizing NVMe fixture: {e}"))?;
            for lba in 0..12u64 {
                let sector: Vec<u8> = (0..bytes)
                    .map(|index| ((lba * 17 + u64::from(index)) % 251) as u8)
                    .collect();
                image
                    .write_all(&sector)
                    .map_err(|e| format!("writing NVMe fixture: {e}"))?;
            }
            drop(image);
            let mut case = guest.clone();
            case.expect.push(marker.into());
            if reader && setting == "on" {
                case.expect.push(format!("[nvme] reads verified: 25 sectors, {bytes}-byte native LBA, rings reused, DMA freed after disable"));
            }
            let mut command = debug_exit_command(&case, &kernel)?;
            command
                .args(["-nic", "none", "-drive"])
                .arg(format!(
                    "if=none,id=kitty-nvme,format=raw,readonly=on,file={}",
                    disk.display()
                ))
                .arg("-device");
            let mut device = "nvme,drive=kitty-nvme,serial=kitty-admin".to_string();
            if configurable {
                device.push_str(&format!(",msix-exclusive-bar={setting}"));
            }
            if bytes == 4096 {
                device.push_str(",logical_block_size=4096,physical_block_size=4096");
            }
            command.arg(device);
            if case.bios {
                command.args(["-boot", "order=d"]);
            }
            finish_boot_test(
                &case,
                &mut command,
                &build_dir().join(format!(
                    "serial-nvme-{}{bytes}-{name}.log",
                    if reader { "read-" } else { "" }
                )),
            )?;
        }
    }
    println!("xtask: NVMe fixture passed");
    Ok(())
}
