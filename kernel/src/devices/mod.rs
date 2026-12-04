//! Device bring-up: the point in boot where drivers are connected.
//!
//! `devices::init` runs once, on the boot CPU, after memory management,
//! the heap and the interrupt core are ready and **before** interrupts are
//! enabled. A driver started here can therefore allocate, claim its
//! hardware (`arch::legacy::claim`, `mm::vmm::map_mmio`) and register its
//! IRQ (`arch::irq::register_isa`) without racing its own first interrupt.
//!
//! Driver *logic* lives in `drivers/` (Codex): `no_std`,
//! `#![forbid(unsafe_code)]` crates that only see `kitty_hal` traits. The
//! glue that wires a driver to the kernel goes in this module (one file per
//! device) and is written in safe Rust — `unsafe` is denied here by the
//! crate-level lint. See docs/INTERFACES.md ("Interrupções (Fase 4)").

#![forbid(unsafe_code)]
#[cfg(feature = "ahci-disk-fs")]
mod ahci_block;
#[cfg(any(feature = "selftest-ahci-read", feature = "ahci-disk-fs"))]
mod ahci_probe;
#[cfg(feature = "selftest-ahci-read")]
mod ahci_test;
#[cfg(feature = "xapic")]
mod apic;
mod initrd;
#[cfg(feature = "nvme-disk-fs")]
mod nvme_block;
#[cfg(all(feature = "qemu-exit", feature = "selftest-nvme-admin"))]
mod nvme_test;
#[cfg(feature = "pantufa")]
mod pantufa;
mod pit;
mod ps2;
#[cfg(feature = "boot-splash")]
mod splash;
#[cfg(feature = "disk-fs")]
pub mod storage;
#[cfg(any(
    feature = "selftest-ahci-storage",
    feature = "selftest-nvme-storage",
    feature = "selftest-sector-storage",
    feature = "selftest-virtio-storage",
    feature = "selftest-virtio-persistent"
))]
mod storage_test;
#[cfg(all(
    feature = "qemu-exit",
    any(feature = "selftest-pit-driver", feature = "selftest-lapic-scheduler")
))]
mod timer_probe;
pub mod uart;
#[cfg(feature = "usb-hid-input")]
pub mod usb_hid;
#[cfg(feature = "virtio-block")]
pub mod virtio_block;
#[cfg(all(
    not(feature = "virtio-block"),
    any(
        feature = "selftest-virtio-blk-read",
        feature = "selftest-virtio-storage"
    )
))]
mod virtio_block_test;
#[cfg(all(feature = "qemu-exit", feature = "selftest-xhci-pci"))]
mod xhci_test;

/// Platform description handed to the drivers.
pub struct Platform<'a> {
    /// The ACPI MADT, already validated by the kernel (signature, length,
    /// checksum; at most 64 KiB) and **copied** into kernel memory: an
    /// immutable buffer that cannot change while the driver parses it.
    /// `None` when there is no usable MADT: keep the 8259 PIC then.
    /// Valid for the duration of `init` only.
    pub madt: Option<&'a [u8]>,
    /// The initrd module (`module_string: kitty-initrd`), validated by the
    /// kernel (single module, size 1 B–128 MiB, entirely inside "kernel and
    /// modules" memory) and mapped read-only + NX for the kernel's whole
    /// life. `None` when there is no module or it was refused (the reason
    /// is logged). The VFS must still validate the archive format.
    pub initrd: Option<&'static [u8]>,
}

/// Starts every driver. Order matters (docs/INTERFACES.md, "Transição PIC
/// para APIC"): the interrupt controller first, then the devices that
/// register IRQ lines.
pub fn init(_platform: &Platform<'_>) {
    #[cfg(feature = "smp-discovery")]
    match _platform
        .madt
        .and_then(|table| kitty_acpi::madt::Madt::parse(table).ok())
    {
        Some(madt) => crate::kprintln!(
            "[smp] MADT reports {} enabled xAPIC processor(s)",
            madt.local_processors().count()
        ),
        None => crate::kprintln!("[smp] xAPIC processor topology unavailable"),
    }

    // The first registration wins when both Cargo features are enabled.
    #[cfg(feature = "pantufa")]
    crate::bootstage::register_splash(pantufa::show);
    #[cfg(feature = "boot-splash")]
    crate::bootstage::register_splash(splash::show);
    initrd::init(_platform.initrd);
    #[cfg(feature = "xapic")]
    {
        let madt = if cfg!(all(
            feature = "qemu-exit",
            feature = "selftest-xapic-no-madt"
        )) {
            // Simulate an unavailable MADT at the driver boundary.
            crate::kprintln!("[apic-test] simulating an unavailable MADT");
            None
        } else {
            _platform.madt
        };
        apic::init(madt);
    }
    #[cfg(all(feature = "qemu-exit", feature = "selftest-nvme-admin"))]
    if !cfg!(feature = "nvme-disk-fs") {
        nvme_test::check();
    }
    init_scheduler_timer();
    ps2::init();
    uart::init();
    #[cfg(feature = "ahci-disk-fs")]
    if virtio_block::disk().is_none() {
        match ahci_block::install() {
            Ok(()) => crate::kprintln!("[storage] AHCI read-only controller ready"),
            Err(error) => crate::kprintln!("[storage] AHCI controller unavailable ({error})"),
        }
    }
    #[cfg(feature = "nvme-disk-fs")]
    if storage::disk().is_none() {
        match nvme_block::install() {
            Ok(()) => crate::kprintln!("[storage] NVMe read-only controller ready"),
            Err(error) => crate::kprintln!("[storage] NVMe controller unavailable ({error})"),
        }
    }
    #[cfg(feature = "selftest-ahci-read")]
    if !cfg!(feature = "ahci-disk-fs") {
        ahci_test::check();
    }
    #[cfg(all(feature = "qemu-exit", feature = "selftest-xhci-pci"))]
    xhci_test::check();
}

fn init_scheduler_timer() {
    // These core self-tests each program the timer and own IRQ0 themselves.
    if !cfg!(any(
        feature = "selftest-irq-pit",
        feature = "selftest-preempt"
    )) {
        #[cfg(feature = "lapic-scheduler-timer")]
        if apic::scheduler_timer::init() {
            return;
        }
        pit::init();
    }
}

pub mod pci;
