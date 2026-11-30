//! Phase 9a: bringing up the other CPUs (application processors, APs).
//!
//! Limine starts every CPU in 64-bit mode and parks each AP in a loop that
//! waits for its `goto_address`. We never send INIT/SIPI ourselves. For each
//! AP the boot CPU (BSP):
//! 1. gives it a CPU index (1..), a guarded kernel stack and three guarded
//!    IST stacks (double fault, NMI, machine check), written into its TSS;
//! 2. writes `goto_address` = [`ap_entry`] (with the index as the argument).
//!
//! The AP then, **still on Limine's page tables** (where its GDT page is
//! writable, which `ltr` needs for the TSS busy bit):
//! 3. loads its own GDT/TSS and GS base;
//! 4. turns on NX (refusing a CPU without it), programs the PAT like the
//!    BSP and turns global pages off, so the CR3 load below flushes every
//!    TLB entry Limine's tables left;
//! 5. switches to the kernel's page tables and its own stack in one asm
//!    block, and continues in [`ap_main`]:
//! 6. loads the shared IDT **only now**: its IST stacks exist only in the
//!    kernel's tables, so an NMI delivered earlier through our IDT would
//!    fault on an unmapped stack and triple-fault. Until here the AP still
//!    has Limine's IDT (a short window with interrupts off);
//! 7. CR0.WP, global pages, **exactly** the BSP's SMEP/SMAP/UMIP (bits
//!    the firmware left on are cleared, and CR4 is read back), user SSE
//!    settings; checks that its APIC ID is the one Limine reported;
//! 8. counts itself online and parks (`cli; hlt`).
//!
//! APs the kernel does not start (past `MAX_CPUS`, IDs xAPIC cannot
//! address, no memory for stacks) are sent to [`ap_park`], so none is
//! left reading its `goto_address` forever: a stray kernel write there
//! would otherwise start a CPU on Limine's tables, with none of our
//! protections. An AP that reports after the boot CPU stopped waiting
//! parks instead of going online (`CLOSED`).
//!
//! An AP that lacks a protection the BSP uses, or whose APIC ID does not
//! match, is **refused**: it parks without going online.
//!
//! Phase 9b: when the boot CPU can send IPIs (`ipi::init_bsp`) and every
//! CPU has `rdtscp` (which tells a CPU its kernel index, `this_cpu`), an
//! online AP enables its local APIC for kernel vectors only (TPR 0xE0) and
//! idles with interrupts on, serving IPIs: [`call_on`] (run a function
//! there), TLB shootdown (`tlb`) and the NMI that stops it on a panic
//! ([`stop_others`]). Otherwise APs park with interrupts off, as in 9a.
//! APs still run no threads (Phase 9c).

use core::arch::asm;
use core::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};

use limine::mp::MpInfo;

use super::cpu::{self, UserProtections};
use super::{boot, gdt, idt, ipi, stacks, tlb};
use crate::mm::stack::KernelStack;
use crate::sync::IrqSpinLock;

/// What the boot CPU found and started (no addresses: printable).
#[derive(Clone, Copy, Debug, Default)]
pub struct SmpReport {
    /// CPUs the bootloader reported (including the boot CPU).
    pub reported: usize,
    /// CPUs running the kernel (including the boot CPU).
    pub online: usize,
    /// APs that started but refused to go online (missing protection or
    /// wrong APIC ID).
    pub refused: usize,
    /// APs not started: past `MAX_CPUS`, an x2APIC-only ID, or no memory
    /// for their stacks.
    pub skipped: usize,
    /// APs started that did not report back in time.
    pub silent: usize,
    /// The boot CPU's APIC ID did not match the bootloader's: no AP started.
    pub bsp_mismatch: bool,
    /// Whether online APs serve IPIs (call, TLB shootdown, stop). If not
    /// (no usable local APIC, or no `rdtscp`), they park with IF = 0.
    pub ipis: bool,
}

/// Per-AP data the boot CPU writes before starting it.
struct ApSlot {
    stack_top: AtomicU64,
    /// Lowest byte of its kernel stack (right above the guard page).
    stack_bottom: AtomicU64,
    lapic_id: AtomicU32,
}

impl ApSlot {
    const fn empty() -> Self {
        Self {
            stack_top: AtomicU64::new(0),
            stack_bottom: AtomicU64::new(0),
            lapic_id: AtomicU32::new(0),
        }
    }
}

static SLOTS: [ApSlot; gdt::MAX_CPUS] = [const { ApSlot::empty() }; gdt::MAX_CPUS];
/// Physical address of the kernel PML4 every AP switches to.
static KERNEL_ROOT: AtomicU64 = AtomicU64::new(0);
static WANT_SMEP: AtomicBool = AtomicBool::new(false);
static WANT_SMAP: AtomicBool = AtomicBool::new(false);
static WANT_UMIP: AtomicBool = AtomicBool::new(false);
static ONLINE: AtomicUsize = AtomicUsize::new(0);
static REFUSED: AtomicUsize = AtomicUsize::new(0);
static STARTED: AtomicBool = AtomicBool::new(false);
/// Every CPU knows its index through `rdtscp` (TSC_AUX): set before any AP
/// starts, only if the boot CPU has `rdtscp` (APs without it are refused).
static IDENT: AtomicBool = AtomicBool::new(false);
/// APs serve IPIs (set before any AP starts).
static IPIS: AtomicBool = AtomicBool::new(false);
/// Bit `i`: CPU `i` is online and serves IPIs (bit 0: the boot CPU).
static IPI_MASK: AtomicU32 = AtomicU32::new(0);
/// The CPU that is panicking ([`NO_OWNER`]: none). An NMI halts every
/// other CPU it hits; a second CPU that panics just halts.
static PANIC_OWNER: AtomicUsize = AtomicUsize::new(NO_OWNER);
const NO_OWNER: usize = usize::MAX;
/// Set when the boot CPU stops waiting: a late AP parks instead.
static CLOSED: AtomicBool = AtomicBool::new(false);

/// How long the boot CPU waits for the APs, in TSC cycles (a few seconds
/// at any realistic clock; QEMU answers in milliseconds).
const WAIT_CYCLES: u64 = 10_000_000_000;

/// Starts every AP the bootloader reported (at most `MAX_CPUS - 1`) and
/// waits until each one is online or refused. Runs once, on the boot CPU,
/// after the VMM, the heap and the boot CPU's protections are set up;
/// `prot` are the protections the boot CPU runs with. Later calls return
/// an empty report.
pub fn start_aps(prot: UserProtections) -> SmpReport {
    let mut report = SmpReport {
        reported: 1,
        online: 1,
        ..SmpReport::default()
    };
    if STARTED.swap(true, Ordering::AcqRel) {
        return report;
    }
    let Some(mp) = boot::mp_response() else {
        return report; // no MP information: run on the boot CPU only
    };
    let cpus = mp.cpus();
    report.reported = cpus.len().max(1);
    if cpu::initial_apic_id() != mp.bsp_lapic_id {
        // The bootloader's view of who we are is wrong: starting the
        // others could start this CPU twice. Stay single-CPU.
        report.bsp_mismatch = true;
        return report;
    }

    KERNEL_ROOT.store(cpu::read_cr3(), Ordering::Relaxed);
    SLOTS[0].lapic_id.store(mp.bsp_lapic_id, Ordering::Relaxed);
    if cpu::has_rdtscp() {
        // SAFETY: the CPU has rdtscp; 0 is the boot CPU's index.
        unsafe { cpu::set_cpu_index(0) };
        IDENT.store(true, Ordering::Release);
        if ipi::init_bsp().is_ok() && ipi::current_apic_id() == mp.bsp_lapic_id {
            IPIS.store(true, Ordering::Release);
            IPI_MASK.store(1, Ordering::Release);
        }
    }
    report.ipis = IPIS.load(Ordering::Acquire);
    WANT_SMEP.store(prot.smep, Ordering::Relaxed);
    WANT_SMAP.store(prot.smap, Ordering::Relaxed);
    WANT_UMIP.store(prot.umip, Ordering::Relaxed);

    let mut next = 1;
    let mut started = 0;
    for info in cpus.iter().filter(|c| c.lapic_id != mp.bsp_lapic_id) {
        // Flags 0 asked for xAPIC mode: an ID that does not fit 8 bits
        // (or the broadcast ID 0xFF) cannot be addressed by it.
        if next >= gdt::MAX_CPUS || info.lapic_id >= 0xFF {
            info.bootstrap(ap_park, 0);
            report.skipped += 1;
            continue;
        }
        let Some(tops) = alloc_stacks() else {
            info.bootstrap(ap_park, 0);
            report.skipped += 1;
            continue;
        };
        // SAFETY: CPU `next` has not been started (each index is used
        // once), and the IST tops are guarded stacks leaked for good.
        if !unsafe { gdt::set_ist(next, tops.ist) } {
            info.bootstrap(ap_park, 0);
            report.skipped += 1;
            continue;
        }
        SLOTS[next].stack_top.store(tops.main, Ordering::Relaxed);
        SLOTS[next]
            .stack_bottom
            .store(tops.main_bottom, Ordering::Relaxed);
        // Test only: give the first AP a wrong expected APIC ID, so it must
        // refuse to go online (checks the refusal path).
        let expected = if cfg!(feature = "selftest-smp-refuse") && next == 1 {
            info.lapic_id ^ 0x40
        } else {
            info.lapic_id
        };
        SLOTS[next].lapic_id.store(expected, Ordering::Relaxed);
        // `bootstrap` publishes with Release ordering: everything written
        // above (slots, TSS, globals) is visible to the AP when it starts.
        info.bootstrap(ap_entry, next as u64);
        next += 1;
        started += 1;
    }

    let start = cpu::rdtsc();
    let done = || ONLINE.load(Ordering::Acquire) + REFUSED.load(Ordering::Acquire);
    while done() < started && cpu::rdtsc().wrapping_sub(start) < WAIT_CYCLES {
        core::hint::spin_loop();
    }
    // From here the count is final: an AP that has not counted itself yet
    // parks. (An AP between its CLOSED check and its increment can still
    // land; `online_cpus` reads the counter, so it stays consistent.)
    CLOSED.store(true, Ordering::Release);
    let online = ONLINE.load(Ordering::Acquire);
    let refused = REFUSED.load(Ordering::Acquire);
    report.online = 1 + online;
    report.refused = refused;
    report.silent = started.saturating_sub(online + refused);
    report
}

/// Number of CPUs running the kernel, the boot CPU included.
pub fn online_cpus() -> usize {
    1 + ONLINE.load(Ordering::Acquire)
}

struct ApStacks {
    main: u64,
    main_bottom: u64,
    ist: [u64; stacks::IST_COUNT],
}

/// One kernel stack and the IST stacks for an AP, each with an unmapped
/// guard page below it. APs never stop, so the stacks are leaked.
fn alloc_stacks() -> Option<ApStacks> {
    let main = KernelStack::new(&[]).ok()?;
    let mut ist_stacks = [const { None }; stacks::IST_COUNT];
    for slot in ist_stacks.iter_mut() {
        *slot = Some(KernelStack::new(&[]).ok()?);
    }
    let mut ist = [0u64; stacks::IST_COUNT];
    for (top, stack) in ist.iter_mut().zip(ist_stacks.iter()) {
        *top = stack.as_ref().map_or(0, KernelStack::top);
    }
    let tops = ApStacks {
        main: main.top(),
        main_bottom: main.bottom(),
        ist,
    };
    core::mem::forget(main);
    core::mem::forget(ist_stacks);
    Some(tops)
}

/// Where APs the kernel does not use go: interrupts off, `hlt` forever,
/// no memory touched (Limine's stack is fine for that).
///
/// # Safety
/// Only Limine calls it, on an AP the kernel decided not to start.
unsafe extern "C" fn ap_park(_info: &MpInfo) -> ! {
    cpu::halt_forever();
}

/// First code an AP runs, on Limine's page tables and stack, with
/// interrupts disabled.
///
/// # Safety
/// Only Limine calls it, once per AP, after [`start_aps`] filled in the
/// AP's slot and TSS and published them with `bootstrap`.
unsafe extern "C" fn ap_entry(info: &MpInfo) -> ! {
    let index = usize::try_from(info.extra_argument()).unwrap_or(0);
    let Some(slot) = SLOTS.get(index).filter(|_| index != 0) else {
        cpu::halt_forever();
    };
    // First of all: this CPU's index, which every spinlock (TLB `poll`)
    // reads. A stale TSC_AUX could make it answer for another CPU.
    if IDENT.load(Ordering::Acquire) {
        if !cpu::has_rdtscp() {
            REFUSED.fetch_add(1, Ordering::Release);
            cpu::halt_forever();
        }
        // SAFETY: rdtscp exists (checked); `index` is this CPU's.
        unsafe { cpu::set_cpu_index(index as u32) };
    }
    let top = slot.stack_top.load(Ordering::Acquire);
    let root = KERNEL_ROOT.load(Ordering::Acquire);
    if top == 0 || root == 0 {
        cpu::halt_forever();
    }
    if CLOSED.load(Ordering::Acquire) || !cpu::has_nx() {
        // Too late (the boot CPU already reported), or this CPU cannot
        // honour the NX bits of the kernel's tables.
        REFUSED.fetch_add(1, Ordering::Release);
        cpu::halt_forever();
    }
    // SAFETY: this CPU was assigned `index` (only it got that argument),
    // interrupts are off, and the boot CPU set up GDT/TSS `index` before
    // starting it. We are on Limine's tables, where the GDT page is
    // writable for the busy bit `ltr` sets.
    unsafe { gdt::load_on_ap(index) };
    cpu::enable_nx();
    // SAFETY: the kernel tables (loaded right below) are built for this
    // PAT layout; nothing runs in between that relies on a memory type.
    unsafe { cpu::program_pat() };
    // With PGE off, the CR3 load below flushes every TLB entry, global
    // ones included: nothing from Limine's tables (where .text and the GDT
    // are writable through its HHDM) survives into ours.
    cpu::disable_global_pages();
    // SAFETY: `root` is the kernel PML4 the boot CPU runs on: it maps this
    // code (kernel text), the HHDM (where Limine's stack and `info` live)
    // and `top`, the top of a mapped, guarded kernel stack that only this
    // CPU uses. NXE is on, so NX bits are honoured. Switching CR3 and RSP
    // in one block means no Rust code runs between the two; the call
    // pushes the return address onto the new 16-byte-aligned stack, as
    // the System V ABI expects, and `ap_main` never returns.
    unsafe {
        asm!(
            "mov cr3, {root}",
            "mov rsp, {top}",
            "xor ebp, ebp",
            "call {main}",
            "ud2",
            root = in(reg) root,
            top = in(reg) top,
            main = sym ap_main,
            in("rdi") index,
            options(noreturn),
        );
    }
}

/// The AP's code on the kernel's tables and its own stack.
extern "C" fn ap_main(index: usize) -> ! {
    // The IST stacks of this CPU are mapped only in the kernel's tables.
    idt::load();
    cpu::enable_write_protect();
    cpu::enable_global_pages();
    let want = UserProtections {
        smep: WANT_SMEP.load(Ordering::Relaxed),
        smap: WANT_SMAP.load(Ordering::Relaxed),
        umip: WANT_UMIP.load(Ordering::Relaxed),
    };
    let expected = SLOTS
        .get(index)
        .map_or(u32::MAX, |s| s.lapic_id.load(Ordering::Relaxed));
    if cpu::initial_apic_id() != expected || !cpu::apply_user_protections(want) {
        REFUSED.fetch_add(1, Ordering::Release);
        cpu::halt_forever();
    }
    cpu::enable_user_sse();
    // `syscall` MSRs are per CPU: a user thread may run here (Phase 9c).
    super::syscall_entry::init();
    let ipis = IPIS.load(Ordering::Acquire);
    if ipis && !ipi::init_ap() {
        REFUSED.fetch_add(1, Ordering::Release);
        cpu::halt_forever();
    }
    ONLINE.fetch_add(1, Ordering::Release);
    if !ipis {
        cpu::halt_forever();
    }
    IPI_MASK.fetch_or(1 << index, Ordering::AcqRel);
    // A mapping removed before our bit was visible was not shot down
    // here: drop everything this CPU may have cached since its CR3 switch
    // (security review of 9b), then serve whatever is already pending.
    cpu::flush_tlb_all();
    tlb::poll();
    // Idle serving IPIs until the scheduler takes this CPU in. The TPR
    // holds back every device vector, so only kernel IPIs (and NMIs)
    // arrive here, and they also end the `hlt` when the release comes.
    let bottom = SLOTS
        .get(index)
        .map_or(0, |s| s.stack_bottom.load(Ordering::Relaxed));
    let mut tried = false;
    loop {
        cpu::disable_interrupts();
        if RELEASED.load(Ordering::Acquire) && bottom != 0 && !tried {
            tried = true;
            // Returns only if it could not join the scheduler: keep serving
            // IPIs (shootdowns wait for this CPU's ack).
            crate::sched::run_ap(index, bottom);
        }
        cpu::enable_interrupts_and_halt();
    }
}

/// Set by [`release_aps_to_scheduler`]: idle APs join the scheduler.
static RELEASED: AtomicBool = AtomicBool::new(false);

/// Lets every AP that serves IPIs join the scheduler (`sched::run_ap`),
/// and wakes them. Phase 9c.
pub fn release_aps_to_scheduler() {
    RELEASED.store(true, Ordering::Release);
    kick(ipi_targets() & !1);
}

/// Sends the reschedule IPI to every CPU in `mask` (bit per index) other
/// than this one.
pub fn kick(mask: u32) {
    let targets = mask & ipi_targets() & !(1u32 << this_cpu());
    for index in 0..gdt::MAX_CPUS {
        if targets & (1 << index) != 0 {
            ipi::send(index, ipi::VECTOR_RESCHED);
        }
    }
}

/// Per CPU: the user address space (PML4) it has loaded, 0 for the
/// kernel's. Set before every CR3 load by the scheduler.
static LOADED_ROOT: [AtomicU64; gdt::MAX_CPUS] = [const { AtomicU64::new(0) }; gdt::MAX_CPUS];

/// Records that this CPU is about to load `root` (Phase 9c).
pub fn note_root(root: u64) {
    if let Some(slot) = LOADED_ROOT.get(this_cpu()) {
        slot.store(root, Ordering::Release);
    }
}

/// Whether some CPU has the address space `root` loaded. A process's
/// page tables are only freed when none has: CR3 is the only way a CPU
/// caches translations of a user address space here (no PCID), and loading
/// another root drops them.
pub fn root_in_use(root: u64) -> bool {
    LOADED_ROOT
        .iter()
        .any(|r| r.load(Ordering::Acquire) == root)
}

/// This CPU's kernel index (0 = boot CPU). Lock-free and valid in any
/// context; 0 on a machine without `rdtscp` (then only CPU 0 runs code).
pub fn this_cpu() -> usize {
    if !IDENT.load(Ordering::Acquire) {
        return 0;
    }
    // SAFETY: IDENT is only set when the boot CPU has rdtscp, and APs
    // without it are refused before they run any other code.
    let index = unsafe { cpu::cpu_index() } as usize;
    if index >= gdt::MAX_CPUS {
        // TSC_AUX corrupted: answering as some other CPU (e.g. acking its
        // TLB flushes) would be worse than stopping this one.
        cpu::halt_forever();
    }
    index
}

/// CPUs online that serve IPIs, as a bitmask by index.
pub fn ipi_targets() -> u32 {
    IPI_MASK.load(Ordering::Acquire)
}

/// APIC ID of CPU `index` (0xFF if unknown: `ipi::send` ignores it).
pub fn apic_id_of(index: usize) -> u32 {
    SLOTS
        .get(index)
        .map_or(0xFF, |s| s.lapic_id.load(Ordering::Relaxed))
}

/// Whether another CPU is panicking (the NMI handler then halts).
pub fn stopping() -> bool {
    let owner = PANIC_OWNER.load(Ordering::Acquire);
    owner != NO_OWNER && owner != this_cpu()
}

/// Called first thing on a panic. The first CPU to panic becomes the
/// owner and stops every other CPU that serves IPIs with an NMI (which
/// `cli` does not block); a CPU that panics after that halts at once, so
/// the owner's report is the one printed. Lock-free.
pub fn stop_others() {
    let me = this_cpu();
    if let Err(owner) =
        PANIC_OWNER.compare_exchange(NO_OWNER, me, Ordering::AcqRel, Ordering::Acquire)
        && owner != me
    {
        cpu::halt_forever();
    }
    let targets = ipi_targets() & !(1u32 << me);
    for index in 0..gdt::MAX_CPUS {
        if targets & (1 << index) != 0 {
            ipi::send_nmi(index);
        }
    }
}

/// The function, argument and result of the current [`call_on`].
struct Call {
    /// Number of this call: an answer from an earlier, timed-out call
    /// carries an older one and is dropped.
    seq: u64,
    target: usize,
    function: fn(u64) -> u64,
    argument: u64,
    result: Option<u64>,
}

/// One call at a time; the target takes the request and stores the result.
/// An `IrqSpinLock`: a late call IPI (after a timeout) may reach the CPU
/// that is making the next call, and must not find the lock held by the
/// code it interrupted.
static CALL: IrqSpinLock<Option<Call>> = IrqSpinLock::new(None);
static CALL_BUSY: AtomicBool = AtomicBool::new(false);
static CALL_SEQ: AtomicU64 = AtomicU64::new(0);
/// How long [`call_on`] waits for the answer, in TSC cycles.
const CALL_TIMEOUT: u64 = 5_000_000_000;

/// Runs `function(argument)` on CPU `index`, in its IPI handler
/// (interrupts off, must be short and must not block), and returns the
/// result; `None` if that CPU does not serve IPIs, is the current one, or
/// does not answer in time. Never from an interrupt handler, and never
/// while holding a lock the target may need. Its waits serve TLB
/// shootdowns, so another CPU's shootdown never waits for it.
pub fn call_on(index: usize, function: fn(u64) -> u64, argument: u64) -> Option<u64> {
    if index == this_cpu() || ipi_targets() & (1u32.checked_shl(index as u32)?) == 0 {
        return None;
    }
    let start = cpu::rdtsc();
    while CALL_BUSY
        .compare_exchange_weak(false, true, Ordering::Acquire, Ordering::Relaxed)
        .is_err()
    {
        if cpu::rdtsc().wrapping_sub(start) > CALL_TIMEOUT {
            return None;
        }
        tlb::poll();
        core::hint::spin_loop();
    }
    let seq = CALL_SEQ.fetch_add(1, Ordering::Relaxed) + 1;
    *CALL.lock() = Some(Call {
        seq,
        target: index,
        function,
        argument,
        result: None,
    });
    ipi::send(index, ipi::VECTOR_CALL);
    let start = cpu::rdtsc();
    let result = loop {
        let done = CALL.lock().as_ref().and_then(|c| c.result);
        if let Some(r) = done {
            break Some(r);
        }
        if cpu::rdtsc().wrapping_sub(start) > CALL_TIMEOUT {
            break None;
        }
        tlb::poll();
        core::hint::spin_loop();
    };
    // A late answer lands in an empty slot (the handler checks `target`).
    *CALL.lock() = None;
    CALL_BUSY.store(false, Ordering::Release);
    result
}

/// The [`ipi::VECTOR_CALL`] handler.
pub(super) fn on_call_ipi() {
    let me = this_cpu();
    let request = CALL
        .lock()
        .as_ref()
        .filter(|c| c.target == me && c.result.is_none())
        .map(|c| (c.seq, c.function, c.argument));
    if let Some((seq, function, argument)) = request {
        let value = function(argument);
        if let Some(c) = CALL.lock().as_mut().filter(|c| c.seq == seq) {
            c.result = Some(value);
        }
    }
    ipi::eoi();
}

/// What [`selftest`] checked.
#[derive(Clone, Copy, Debug)]
pub struct SmpSelftest {
    /// APs that answered a `call_on` with their own index.
    pub answered: usize,
    /// Result of the TLB shootdown test (`None`: fewer than two CPUs).
    pub tlb: Option<crate::mm::vmm::TlbTest>,
}

/// Boot self-test of the IPI paths: every AP that serves IPIs must run a
/// function and return its own index (checks delivery and `this_cpu`), and
/// one AP must see a remapped page's new frame (checks the shootdown).
pub fn selftest() -> Result<SmpSelftest, &'static str> {
    fn my_index(_: u64) -> u64 {
        this_cpu() as u64
    }
    fn read_word(virt: u64) -> u64 {
        // SAFETY: only called by the TLB self-test, with the address of
        // its test page. The test keeps the page mapped, and its frames
        // allocated, until this call has answered; if it times out the
        // test leaves both mapped and leaks them, so even a late run reads
        // a live frame. 8-aligned.
        unsafe { (virt as *const u64).read_volatile() }
    }
    let targets = ipi_targets() & !1;
    let mut answered = 0;
    let mut first = None;
    for index in 1..gdt::MAX_CPUS {
        if targets & (1 << index) == 0 {
            continue;
        }
        match call_on(index, my_index, 0) {
            Some(v) if v == index as u64 => answered += 1,
            Some(_) => return Err("an AP reported the wrong CPU index"),
            None => return Err("an AP did not answer a call"),
        }
        first.get_or_insert(index);
    }
    let tlb = match first {
        Some(ap) => Some(crate::mm::vmm::tlb_selftest(|v| call_on(ap, read_word, v))?),
        None => None,
    };
    Ok(SmpSelftest { answered, tlb })
}
