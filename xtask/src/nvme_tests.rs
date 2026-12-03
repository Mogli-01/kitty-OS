//! Isolated NVMe admin fixture, both exclusive and protected shared MSI-X BARs.
use crate::{Opts, Result, build_dir, build_kernel, debug_exit_command, finish_boot_test};
use std::fs::File;
use std::process::Command;

pub(super) fn run(opts: &Opts) -> Result<()> {
    if opts.disk.is_some() || opts.initrd.is_some() || opts.expect_panic {
        return Err("test-nvme-admin uses its own disk and successful boot".into());
    }
    let disk = build_dir().join("nvme-admin.img");
    std::fs::create_dir_all(build_dir()).map_err(|e| format!("creating build directory: {e}"))?;
    File::create(&disk)
        .and_then(|file| file.set_len(2 * 1024 * 1024))
        .map_err(|e| format!("creating NVMe fixture: {e}"))?;
    let mut guest = opts.clone();
    guest.features.push("selftest-nvme-admin".into());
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
        let mut case = guest.clone();
        case.expect.push(marker.into());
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
        command.arg(device);
        if case.bios {
            command.args(["-boot", "order=d"]);
        }
        finish_boot_test(
            &case,
            &mut command,
            &build_dir().join(format!("serial-nvme-{name}.log")),
        )?;
    }
    println!("xtask: NVMe admin fixture passed");
    Ok(())
}
