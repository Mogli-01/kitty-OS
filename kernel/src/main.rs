//! kitty-OS kernel.
//!
//! Boot flow (Phase 1):
//!
//! 1. Limine loads this ELF into the higher half, maps every segment with the
//!    permissions from `linker-x86_64.ld`, fills in our boot requests and jumps
//!    to [`arch::x86_64::boot`]'s `kernel_entry`.
//! 2. The arch layer checks the protocol revision, turns the raw bootloader
//!    structures into the safe [`boot_info::BootInfo`] and calls [`kmain`].
//! 3. [`kmain`] brings up the consoles and prints the greeting.
//!
//! Unsafe code policy: `unsafe` is denied for the whole crate and only allowed
//! in the modules listed in `docs/UNSAFE.md` (`arch`, `mm`, `sync`, `sched`). Every
//! other module must be written in safe Rust on top of their APIs.

#![no_std]
#![no_main]
#![deny(unsafe_code)]
#![deny(unsafe_op_in_unsafe_fn)]
#![deny(clippy::undocumented_unsafe_blocks)]
#![deny(clippy::missing_safety_doc)]
#![deny(clippy::multiple_unsafe_ops_per_block)]
#![deny(clippy::unwrap_used, clippy::expect_used)]
// A lock guard in a `match`/`while let` scrutinee lives through the body
// (the 12b graveyard deadlock): make that visible.
#![deny(clippy::significant_drop_in_scrutinee)]

extern crate alloc;

#[allow(unsafe_code)]
pub mod arch;
pub mod audit;
pub mod boot_info;
pub mod bootstage;
pub mod console;
pub mod devices;
pub mod firmware;
pub mod input;
#[allow(unsafe_code)]
pub mod mm;
mod panic;
pub mod proc;
pub mod rng;
#[allow(unsafe_code)]
pub mod sched;
pub mod security;
#[allow(unsafe_code)]
pub mod sync;
pub mod syscall;
pub mod time;

use core::sync::atomic::{AtomicU64, Ordering};

use boot_info::BootInfo;

/// Architecture-independent kernel entry point, called by the arch layer once
/// the bootloader hand-off has been validated.
pub fn kmain(mut boot: BootInfo) -> ! {
    console::init(boot.framebuffer.take());

    kprintln!("Hello from kitty-OS");
    if cfg!(feature = "selftest-boot-banner") {
        console::debug_print(format_args!("[boot] banner capture ready\n"));
        arch::halt_forever();
    }
    if let Some(loader) = boot.bootloader {
        kprintln!("[boot] loaded by {} {}", loader.name, loader.version);
    }
    // KASLR (Phase 8c, D-068): the kernel is a relocatable PIE linked at
    // LINK_BASE; the bootloader picks a random base. Only whether it moved
    // is shown, never where (the address would defeat the point).
    const LINK_BASE: u64 = 0xFFFF_FFFF_8000_0000;
    // Where the 4-level HHDM sits when the bootloader does not move it.
    const HHDM_FIXED: u64 = 0xFFFF_8000_0000_0000;
    // The VMM maps the image from linker symbols; they must agree with the
    // base the bootloader relocated us to (the address is not printed).
    assert!(
        mm::vmm::kernel_image_start() == boot.kernel_image.virt_base,
        "kernel image base disagrees with the bootloader"
    );
    if boot.kernel_image.virt_base == LINK_BASE {
        kprintln!("[kaslr] WARNING: kernel at its link address (KASLR is off)");
    } else {
        kprintln!("[kaslr] kernel base randomized by the bootloader");
    }
    if boot.hhdm_offset == HHDM_FIXED {
        kprintln!("[kaslr] WARNING: direct map (HHDM) at its fixed address");
    } else {
        kprintln!("[kaslr] direct map (HHDM) base randomized");
    }

    arch::init();
    kprintln!("[cpu] GDT, TSS (IST stacks) and IDT loaded");

    // Self-test: #BP must reach our handler and come back.
    arch::breakpoint();
    kprintln!("[cpu] breakpoint exception handled, execution resumed");

    let vmm = mm::init(&boot);
    bootstage::reached(bootstage::Stage::Memory);
    let stats = mm::pmm::stats();
    kprintln!(
        "[mm] physical memory: {} MiB managed, {} MiB free; frame allocator self-test passed",
        stats.total_frames * 4 / 1024,
        stats.free_frames * 4 / 1024
    );
    kprintln!(
        "[mm] own page tables active: {} kernel pages, {} MiB direct map, NX + WP on",
        vmm.image_pages,
        vmm.hhdm_bytes / (1024 * 1024)
    );
    kprintln!(
        "[mm] W^X audit: {} mappings, {} writable+executable, {} user pages in kernel half",
        vmm.audit.mappings,
        vmm.audit.write_and_exec,
        vmm.audit.user_in_kernel
    );

    // The second half of boot runs on another stack and cannot see `boot`:
    // keep what it needs. (Only a physical address; never printed.)
    RSDP_PHYS.store(boot.rsdp_phys.unwrap_or(0), Ordering::Release);
    *INITRD.lock() = Some(boot.initrd);

    // Leave the bootloader's stack for our own, which has a guard page.
    arch::x86_64::stacks::run_on_main_stack(kmain_on_kernel_stack)
}

static RSDP_PHYS: AtomicU64 = AtomicU64::new(0);
static INITRD: sync::IrqSpinLock<Option<boot_info::InitrdModule>> = sync::IrqSpinLock::new(None);

fn rsdp_phys() -> Option<u64> {
    Some(RSDP_PHYS.load(Ordering::Acquire)).filter(|&a| a != 0)
}

/// Second half of boot, running on the guarded kernel stack.
extern "C" fn kmain_on_kernel_stack() -> ! {
    kprintln!("[mm] running on the kernel stack (guard page below it)");
    // The RNG needs no heap; seeding it first gives the heap's free-list
    // secret real entropy (it used to come from the TSC).
    let seed = rng::init();
    mm::heap::init();
    mm::heap::selftest();
    sched::init();
    kprintln!(
        "[mm] kernel heap ready ({} pages mapped); heap self-test passed",
        mm::heap::stats().pages
    );

    let prot = arch::x86_64::cpu::enable_user_protections();
    arch::x86_64::cpu::enable_user_sse();
    arch::x86_64::syscall_entry::init();
    if let Err(why) = rng::selftest() {
        panic!("RNG self-test failed: {}", why);
    }
    kprintln!(
        "[rng] seeded (RDSEED {} words, RDRAND {} words, {} rejected, {} jitter samples){}; SHA-256, SHA-512, ChaCha20, Poly1305, ChaCha20-Poly1305 and Ed25519 known-answer tests passed",
        seed.rdseed,
        seed.rdrand,
        seed.rejected,
        seed.jitter,
        if seed.weak {
            " -- WARNING: no trusted hardware RNG, weak entropy"
        } else {
            ""
        }
    );
    kprintln!(
        "[cpu] user-mode protections: SMEP {}, SMAP {}, UMIP {}",
        if prot.smep { "on" } else { "UNSUPPORTED" },
        if prot.smap { "on" } else { "UNSUPPORTED" },
        if prot.umip { "on" } else { "UNSUPPORTED" }
    );
    if !prot.umip {
        // sgdt/sidt in ring 3 return the GDT/IDT addresses, which live in
        // the kernel image: on this CPU they reveal the KASLR base.
        kprintln!("[kaslr] WARNING: no UMIP, user code can learn the kernel base (sgdt/sidt)");
    }
    let smp = arch::x86_64::smp::start_aps(prot);
    kprintln!(
        "[smp] {} of {} CPUs online ({} refused, {} skipped, {} silent){}{}",
        smp.online,
        smp.reported,
        smp.refused,
        smp.skipped,
        smp.silent,
        if smp.bsp_mismatch {
            " -- WARNING: boot CPU APIC ID differs from the bootloader's, APs not started"
        } else {
            ""
        },
        if smp.online > 1 && !smp.ipis {
            " -- APs parked without IPIs"
        } else {
            ""
        }
    );
    match arch::x86_64::smp::selftest() {
        Ok(r) => match r.tlb {
            Some(mm::vmm::TlbTest::Coherent) => console::debug_print(format_args!(
                "[smp] IPI self-test passed: {} APs answered, TLB shootdown made a remap visible ({} shootdowns so far)\n",
                r.answered,
                arch::x86_64::tlb::count()
            )),
            Some(mm::vmm::TlbTest::Stale) => console::debug_print(format_args!(
                "[smp] TLB self-test: an AP kept a stale entry (shootdown disabled by selftest-tlb-stale)\n"
            )),
            None => console::debug_print(format_args!(
                "[smp] IPI self-test skipped (no AP serves IPIs)\n"
            )),
        },
        Err(why) => panic!("SMP IPI self-test failed: {}", why),
    }
    #[cfg(feature = "selftest-smp-ap-panic")]
    {
        fn boom(_: u64) -> u64 {
            panic!("AP panic self-test");
        }
        // The AP's panic stops this CPU (NMI) and ends the test; getting
        // an answer back means it did not panic.
        if arch::x86_64::smp::call_on(1, boom, 0).is_some() {
            panic!("selftest-smp-ap-panic: AP 1 did not panic");
        }
    }
    assert!(mm::user::selftest(), "user-copy self-test failed");
    kprintln!("[mm] user-copy self-test passed (round trip, fault recovery, range checks)");
    #[cfg(feature = "selftest-smap")]
    mm::user::smap_violation();
    #[cfg(feature = "selftest-smep")]
    mm::user::smep_violation();

    match mm::vmm::mmio_selftest() {
        Some(v) => kprintln!("[mm] MMIO self-test passed (local APIC version {:#x})", v),
        None => panic!("MMIO self-test failed"),
    }

    assert!(arch::irq::selftest(), "interrupt dispatch self-test failed");
    assert!(
        arch::legacy::selftest(),
        "legacy port filter self-test failed"
    );
    if let Err(why) = arch::x86_64::pci::validation_selftest() {
        panic!("PCI input validation self-test failed: {}", why);
    }
    match arch::x86_64::pci::probe_host_bridge() {
        arch::x86_64::pci::Probe::HostBridge(vendor) => kprintln!(
            "[pci] read-only configuration access ready (host bridge vendor {:#06x})",
            vendor
        ),
        arch::x86_64::pci::Probe::NoHostBridge => {
            kprintln!("[pci] configuration mechanism #1 present, no device at 00:00.0")
        }
        arch::x86_64::pci::Probe::Unavailable => {
            kprintln!("[pci] no configuration mechanism #1 on this machine")
        }
    }
    #[cfg(feature = "selftest-pci-topology")]
    match arch::x86_64::pci::topology_selftest() {
        Ok(_) => {
            kprintln!("[pci] topology self-test passed (host bridge present, empty slot absent)")
        }
        Err(why) => panic!("PCI topology self-test failed: {}", why),
    }
    #[cfg(feature = "selftest-pci-claim")]
    match arch::x86_64::pci::claim::qemu_selftest() {
        Ok((len, version, port, vector)) => {
            console::debug_print(format_args!(
                "[pci] claim self-test passed: AHCI claimed once, I/O BAR refused, ABAR {} bytes mapped once, version {:#010x}
",
                len, version
            ));
            console::debug_print(format_args!(
                "[pci] DMA self-test passed: IDENTIFY written by the device on AHCI port {}, page not freeable with bus mastering on, freed once off, then retired
",
                port
            ));
            console::debug_print(format_args!(
                "[pci] MSI self-test passed: IDENTIFY completion delivered as MSI on vector {:#04x}, MSI off and vector released
",
                vector
            ));
        }
        Err(why) => panic!("PCI claim self-test failed: {}", why),
    }
    #[cfg(feature = "selftest-pci-msix")]
    match arch::x86_64::pci::claim::msix::qemu_selftest() {
        Ok(vector) => console::debug_print(format_args!(
            "[pci] MSI-X self-test passed: table BAR kept back, virtio-blk read completed as MSI-X on vector {:#04x}, entry masked, MSI-X off and vectors released\n",
            vector
        )),
        Err(why) => panic!("PCI MSI-X self-test failed: {}", why),
    }
    // Keep inventory diagnostics on the developer's serial console.
    match devices::pci::enumerate() {
        Ok(count) => console::debug_print(format_args!("[pci] enumerated {} function(s)\n", count)),
        Err(error) => console::debug_print(format_args!(
            "[pci] enumeration unavailable ({:?})\n",
            error
        )),
    }

    // ACPI: find and validate the MADT. Without it, stay on the 8259 PIC.
    let acpi = firmware::acpi::discover(rsdp_phys());
    match &acpi {
        Ok(tables) => {
            arch::apic::set_declared_io_apics(&tables.io_apics);
            kprintln!(
                "[acpi] MADT validated ({} bytes, {} I/O APIC(s))",
                tables.madt.len(),
                tables.io_apics.len()
            );
        }
        Err(e) => kprintln!("[acpi] no usable MADT ({:?}); keeping the 8259 PIC", e),
    }
    match arch::apic::selftest() {
        Some((lapic, Some(io))) => kprintln!(
            "[apic] capability self-test passed (local APIC version {:#x}, I/O APIC version {:#x})",
            lapic,
            io
        ),
        Some((lapic, None)) => kprintln!(
            "[apic] capability self-test passed (local APIC version {:#x}, no I/O APIC)",
            lapic
        ),
        None => kprintln!("[apic] capability self-test: APIC unavailable or check failed"),
    }

    assert!(
        mm::vmm::initrd_selftest(),
        "initrd validation self-test failed"
    );
    let module = INITRD
        .lock()
        .take()
        .unwrap_or(boot_info::InitrdModule::Absent);
    let initrd = match mm::vmm::initrd_slice(module) {
        Ok(Some(bytes)) => {
            kprintln!(
                "[initrd] module validated ({} KiB, read-only)",
                bytes.len().div_ceil(1024)
            );
            Some(bytes)
        }
        Ok(None) => {
            kprintln!("[initrd] no module (booting without initrd)");
            None
        }
        Err(e) => {
            kprintln!("[initrd] module REFUSED ({:?}); booting without initrd", e);
            None
        }
    };

    let platform = devices::Platform {
        madt: acpi.as_ref().ok().map(|t| &t.madt[..]),
        initrd,
    };
    devices::init(&platform);
    // The processes' read-only root (their own view of the initrd).
    let files_mounted = platform
        .initrd
        .is_some_and(|bytes| match proc::fs::mount(bytes) {
            Ok(()) => true,
            Err(error) => {
                kprintln!("[init] initrd not usable as the process root ({error:?})");
                false
            }
        });
    #[cfg(feature = "disk-fs")]
    if let Err(error) = proc::fs::mount_disk() {
        console::debug_print(format_args!("[vfs] disk mount refused: {error}\n"));
    }
    arch::enable_interrupts();
    bootstage::reached(bootstage::Stage::Interrupts);
    bootstage::reached(bootstage::Stage::Drivers);
    if files_mounted {
        bootstage::reached(bootstage::Stage::Files);
    }
    assert!(
        sync::irq_spinlock::selftest(),
        "IrqSpinLock self-test failed"
    );
    kprintln!(
        "[irq] interrupts enabled (controller: {}); dispatch, IrqSpinLock and port-filter self-tests passed",
        arch::irq::controller_name()
    );

    match sched::selftest() {
        Some(cycles) => kprintln!(
            "[sched] cooperative self-test passed: {} switches so far, ~{} cycles per yield+switch",
            sched::switches(),
            cycles
        ),
        None => panic!("scheduler self-test failed"),
    }

    assert!(sched::wait::selftest(), "wait queue self-test failed");
    kprintln!("[sched] wait queue self-test passed: waiter blocked, woken, value seen");
    assert!(
        sched::user_entry_selftest(),
        "user entry validation self-test failed"
    );
    kprintln!("[sched] user entry validation self-test passed (RIP/RSP strictly below USER_END)");

    // The scheduler self-tests measure the lifetime of their own threads.
    // Start the optional worker afterwards, so its lifetime cannot change
    // the test's baseline thread count.
    bootstage::start_splash();

    match proc::selftest::run() {
        Ok(r) => {
            kprintln!(
                "[proc] user-mode self-test passed: {} ring-3 faults killed their process (UMIP {}), preemption + register hygiene {}",
                r.faults_ok,
                if r.umip { "on" } else { "off" },
                if r.preemption_tested {
                    "checked"
                } else {
                    "skipped (no timer)"
                }
            );
            kprintln!(
                "[syscall] self-test passed: every call and error path, handles with generations, blocked process killed (~{} cycles per null syscall)",
                r.syscall_cycles
            );
            kprintln!(
                "[proc] ELF loader and process_spawn self-test passed: valid image ran, 14 malformed images refused, COPY/MOVE rules held"
            );
            kprintln!(
                "[input] self-test passed: one reader at a time, lost marker, no dup, ring emptied for the next owner"
            );
            kprintln!("[rng] random_fill self-test passed from ring 3");
            kprintln!(
                "[aslr] self-test passed: static PIE relocated at a random base, random stacks, bad relocations refused"
            );
            kprintln!(
                "[shm] self-test passed: MEMORY shared between two processes, read-only handle cannot write, every page freed"
            );
            kprintln!(
                "[ipc] self-test passed: channel messages and handle transfer between processes, rights only shrink, blocked receiver woken and killable"
            );
            match r.ipc_cycles {
                Some((local, round_trip)) => kprintln!(
                    "[ipc] latency: ~{} cycles per send + receive in one process, ~{} cycles per round trip between two processes",
                    local,
                    round_trip
                ),
                None => kprintln!("[ipc] latency: not measured (boot screen running)"),
            }
            kprintln!(
                "[wait] self-test passed: clock_now, object_wait masks and timeout, blocked waiter woken by another process and killable"
            );
            kprintln!(
                "[sign] self-test passed: signed image verified, changed ELF, damaged R and S, another valid key, missing trailer, unknown version and reserved field refused; unsigned, short and foreign-key programs give E_BADSIG, unsigned ones after reading only the trailer"
            );
            kprintln!(
                "[audit] self-test passed: ring order, repeats folded, LOST for a reader left behind, a refused call read back from ring 3 with its pid"
            );
            kprintln!(
                "[quota] self-test passed: MEMORY, channel and process quotas per group, application pool keeps a reserve for init, given back when objects die, children of init get their own group"
            );
        }
        Err(why) => panic!("user-mode self-test failed: {}", why),
    }

    #[cfg(feature = "selftest-preempt")]
    {
        assert!(
            arch::x86_64::selftest::preempt(),
            "preemption self-test failed"
        );
        kprintln!(
            "[sched] preemption self-test passed: busy threads were preempted, idle + wake from IRQ work"
        );
    }

    #[cfg(feature = "selftest-sched-priority")]
    {
        assert!(
            sched::priority_test::run(),
            "scheduler priority self-test failed"
        );
        console::debug_print(format_args!("[sched] priority quantum self-test passed\n"));
    }

    #[cfg(feature = "selftest-thread-stack-overflow")]
    arch::x86_64::selftest::thread_stack_overflow();

    #[cfg(feature = "selftest-irq-pit")]
    {
        assert!(arch::x86_64::selftest::irq_pit(), "PIT IRQ0 never arrived");
        kprintln!("[irq] hardware IRQ0 (PIT) delivered twice through the 8259 PIC (EOI works)");
    }

    #[cfg(feature = "selftest-page-fault")]
    arch::x86_64::selftest::page_fault();
    #[cfg(feature = "selftest-double-fault")]
    arch::x86_64::selftest::double_fault();
    #[cfg(feature = "selftest-stack-overflow")]
    arch::x86_64::selftest::stack_overflow();
    #[cfg(feature = "selftest-write-text")]
    arch::x86_64::selftest::write_text();
    #[cfg(feature = "selftest-exec-data")]
    arch::x86_64::selftest::exec_data();
    #[cfg(feature = "selftest-write-idt")]
    arch::x86_64::selftest::write_idt();
    #[cfg(feature = "selftest-heap-overflow")]
    arch::x86_64::selftest::heap_overflow();

    assert!(
        bootstage::selftest_time(),
        "monotonic clock self-test failed"
    );
    #[cfg(feature = "selftest-fb-lease")]
    {
        assert!(
            bootstage::selftest_lease(),
            "framebuffer lease self-test failed"
        );
        kprintln!("[boot] framebuffer lease self-test passed");
    }

    // Interrupts have been running for a while: their timing is in the
    // pool. Mix it in before the first real process gets random bytes.
    rng::reseed_now();

    match proc::start_init() {
        Ok(init) => {
            kprintln!("[init] /sbin/init started (pid {})", init.pid());
            // Test builds exit QEMU right after the boot: give init a
            // bounded chance to run (and, if it is short, to end) first,
            // so its output is deterministic in tests. Bounded by time
            // (about 1 s of timer ticks) as well as by iterations, so an
            // init that never blocks cannot hang a test run.
            #[cfg(feature = "qemu-exit")]
            {
                let deadline = sched::ticks() + 100;
                for _ in 0..200_000 {
                    if init.status() != proc::Status::Running || sched::ticks() > deadline {
                        break;
                    }
                    sched::yield_now();
                }
            }
        }
        Err(why) => kprintln!("[init] /sbin/init missing or invalid ({})", why),
    }

    // Phase 9c: the APs join the scheduler only now, after every boot
    // self-test above ran on the boot CPU alone (they assume one CPU).
    // Not with `selftest-tlb-stale`: it turns every shootdown off, so a
    // thread stack freed on one CPU would stay mapped in another's TLB.
    let cpus = if cfg!(feature = "selftest-tlb-stale") {
        1
    } else {
        sched::start_aps_scheduling()
    };
    if cpus > 1 {
        let timer = time::tick_rate().is_some();
        let sched_report = match sched::smp_test::run(cpus as u32, timer) {
            Ok(r) => r,
            Err(why) => panic!("SMP scheduling self-test failed: {}", why),
        };
        let ap_user_runs = match proc::selftest::smp_user() {
            Ok(n) => n,
            Err(why) => panic!("SMP user-mode self-test failed: {}", why),
        };
        // Serial only, like the 9b result (#131): the boot screen is full.
        console::debug_print(format_args!(
            "[sched] SMP self-test passed: {} CPUs schedule, threads ran on {}, {} busy threads preempted, {} cross-CPU hand-offs, 8 user processes ({} user switches on APs)\n",
            cpus,
            sched_report.cpus_used,
            sched_report.busy_threads,
            sched_report.handoffs,
            ap_user_runs
        ));
    }
    // One CPU: nothing new to report (the screen has no room to spare).

    #[cfg(feature = "selftest-disk-fs")]
    if let Err(error) = proc::fs::selftest_disk() {
        panic!("disk filesystem self-test failed: {error}");
    }
    #[cfg(feature = "selftest-virtio-persistent")]
    if let Err(error) = devices::virtio_block::selftest_late() {
        panic!("persistent virtio self-test failed: {error}");
    }

    bootstage::mark_ready();
    kprintln!("[boot] boot complete, idling with interrupts enabled");

    #[cfg(feature = "qemu-exit")]
    {
        bootstage::wait_for_splash();
        arch::qemu::exit(arch::qemu::ExitCode::Success);
    }

    // The boot thread becomes the idle thread: run whatever is ready, and
    // sleep (interrupts on) when nothing is.
    #[cfg(not(feature = "qemu-exit"))]
    loop {
        sched::yield_now();
        arch::x86_64::cpu::enable_interrupts_and_halt();
    }
}
