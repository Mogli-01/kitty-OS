//! Boot self-test of user mode (Phase 6b): real ring-3 programs that must
//! be stopped by the CPU protections and killed, never crash the kernel;
//! register and FPU hygiene; preemption of user code; memory reclaimed.

use alloc::sync::Arc;

use super::{DATA_BASE, ProcError, Process, Status};
use crate::arch::x86_64::cpu;
use crate::arch::x86_64::usermode::{TestProgram, test_program};
use crate::mm::pmm;
use crate::sched;

const VEC_UD: u8 = 6;
const VEC_GP: u8 = 13;
const VEC_PF: u8 = 14;

/// What the self-test saw (for the boot log; no addresses).
#[derive(Debug)]
pub struct Report {
    /// Fault programs run and killed with the expected exception.
    pub faults_ok: u32,
    /// Whether the spinning programs ran (needs a timer to preempt them).
    pub preemption_tested: bool,
    /// Whether `sgdt` was stopped by UMIP (else UMIP is unavailable).
    pub umip: bool,
    /// Average TSC cycles of a null system call, measured in ring 3.
    pub syscall_cycles: u64,
    /// Average TSC cycles of a channel send + non-blocking receive in one
    /// process, and of a round trip between two processes (Phase 12c).
    /// `None` while the boot screen runs.
    pub ipc_cycles: Option<(u64, u64)>,
}

/// Runs the self-test. `Err` names the first check that failed.
pub fn run() -> Result<Report, &'static str> {
    let umip = cpu::umip_enabled();
    // Warm-up: the first process allocates scheduler and heap structures
    // that stay allocated; measure leaks only after it.
    run_to_fault(TestProgram::NullRead).map_err(|_| "could not start a user process")?;
    // Also part of the warm-up: its 16 MiB object and 64 channels grow
    // the kernel heap, which keeps the pages for later allocations.
    quotas()?;
    super::handles::selftest_retirement()?;
    settle();
    let free_before = pmm::stats().free_frames;
    let (gs_ok_before, gs_bad_before) = crate::arch::x86_64::swapgs_checks();

    let cases: [(TestProgram, u8, &str); 6] = [
        (TestProgram::NullRead, VEC_PF, "null read was not a #PF"),
        (
            TestProgram::KernelRead,
            VEC_PF,
            "kernel-half read was not a #PF",
        ),
        (
            TestProgram::Sgdt,
            if umip { VEC_GP } else { VEC_UD },
            "sgdt was not stopped as expected",
        ),
        (TestProgram::Cli, VEC_GP, "cli in ring 3 was not a #GP"),
        (
            TestProgram::PortIo,
            VEC_GP,
            "port I/O in ring 3 was not a #GP",
        ),
        (
            TestProgram::Int3,
            VEC_GP,
            "int3 through a DPL-0 gate was not a #GP",
        ),
    ];
    let mut faults_ok = 0;
    for (program, vector, why) in cases {
        let status = run_to_fault(program).map_err(|_| "could not start a user process")?;
        if status != Status::Fault(vector) {
            return Err(why);
        }
        faults_ok += 1;
    }

    let (gs_ok, gs_bad) = crate::arch::x86_64::swapgs_checks();
    if gs_bad != gs_bad_before || gs_ok < gs_ok_before + u64::from(faults_ok) {
        return Err("GS base was not the kernel's after a trap from ring 3");
    }

    // `spawn_user` must refuse entry points outside the user half (an
    // `iretq` to them would fault in ring 0).
    let probe = Process::from_test_image(test_program(TestProgram::NullRead))
        .map_err(|_| "could not create a user process")?;
    let refused = sched::spawn_user(
        "selftest-bad",
        Arc::clone(&probe),
        0xFFFF_8000_0000_0000,
        super::STACK_TOP,
    ) == Err(sched::SpawnError::BadUserAddress)
        && sched::spawn_user("selftest-bad", Arc::clone(&probe), super::CODE_BASE, 0x1000)
            == Err(sched::SpawnError::BadUserAddress);
    drop(probe);
    if !refused {
        return Err("spawn_user accepted a non-user entry point or stack");
    }

    let syscall_cycles = syscalls()?;
    blocked_then_killed()?;
    elf()?;
    spawn_rules()?;
    input()?;
    random()?;
    aslr()?;
    let shared_before = shared_memory()?;
    let channels_before = channels()?;
    object_waits()?;
    super::signed::selftest()?;
    exec_signatures()?;
    audit_log()?;
    // With the boot screen drawing, every round trip can wait a whole
    // frame: the numbers would mean nothing and `test-shell --pantufa`
    // would time out (security review of 12c).
    let ipc_cycles = if crate::bootstage::splash_running() {
        None
    } else {
        Some(ipc_latency()?)
    };
    if !super::fs::selftest_paths() {
        return Err("open_at accepted a path that leaves its directory");
    }

    let preemption_tested = timer_running();
    if preemption_tested {
        hygiene_and_preemption()?;
    }

    settle();
    // The shared memory test's processes are released once their CPUs have
    // reaped them (with several CPUs, not necessarily by now).
    if !wait_until(
        || crate::mm::shared::total_pages() == shared_before,
        1_000_000,
    ) {
        return Err("shared memory pages outlived every handle and mapping");
    }
    if !wait_until(|| super::channel::live() == channels_before, 1_000_000) {
        return Err("channels outlived every endpoint");
    }
    if pmm::stats().free_frames != free_before {
        return Err("frames leaked by dead processes");
    }
    Ok(Report {
        faults_ok,
        preemption_tested,
        umip,
        syscall_cycles,
        ipc_cycles,
    })
}

/// Expected results of the `Syscalls` program, slot by slot.
fn expected_syscall_results() -> [(i64, &'static str); 13] {
    use crate::syscall::errno::*;
    const MSG_LEN: i64 = "[user] hello from ring 3 via syscall\n".len() as i64;
    [
        (MSG_LEN, "console_write did not accept the whole message"),
        (
            E_FAULT,
            "console_write with a kernel pointer was not E_FAULT",
        ),
        (E_TOOBIG, "console_write of 5000 bytes was not E_TOOBIG"),
        (E_BADHANDLE, "console_write on handle 7 was not E_BADHANDLE"),
        (1, "handle_dup(0, READ) did not return handle 1"),
        (E_PERM, "writing through a READ-only handle was not E_PERM"),
        ((1 << 32) | 1, "handle_info did not report CONSOLE + READ"),
        (0, "handle_close failed"),
        (E_BADHANDLE, "a closed handle still worked"),
        (E_INVAL, "an undefined right bit was not E_INVAL"),
        (E_PERM, "handle_dup could add a right"),
        (E_NOSYS, "an unknown system call was not E_NOSYS"),
        (6, "console_read did not return the 6 pushed bytes"),
    ]
}

/// Runs the `Syscalls` program: every call and error path, input read,
/// registers preserved, `exit(42)`. Returns the cost of a null call.
fn syscalls() -> Result<u64, &'static str> {
    crate::console::input_push(b"kitty\n");
    let process = Process::from_test_image(test_program(TestProgram::Syscalls))
        .map_err(|_| "could not create the syscall process")?;
    super::start(&process, "selftest-syscalls")
        .map_err(|_| "could not start the syscall process")?;
    wait_until(|| process.status() != Status::Running, 1_000_000);
    if process.status() != Status::Exited(42) {
        return Err("the syscall process did not exit(42)");
    }
    let slot = |i: u64| {
        process
            .peek_u64(DATA_BASE + 8 * i)
            .map_or(i64::MIN, |v| v as i64)
    };
    for (i, (want, why)) in expected_syscall_results().into_iter().enumerate() {
        if slot(i as u64) != want {
            return Err(why);
        }
    }
    if slot(14) != 0x1234 {
        return Err("a register changed across a system call");
    }
    let echoed = process.peek_u64(DATA_BASE + 0x800);
    if echoed != Some(u64::from_le_bytes(*b"kitty\n\0\0")) {
        return Err("console_read did not deliver the pushed bytes");
    }
    Ok((slot(13).max(0) as u64) / 1000)
}

/// A process blocked in `console_read` must still die when killed.
fn blocked_then_killed() -> Result<(), &'static str> {
    let process = Process::from_test_image(test_program(TestProgram::Reader))
        .map_err(|_| "could not create the reader process")?;
    let thread = super::start(&process, "selftest-reader")
        .map_err(|_| "could not start the reader process")?;
    if !wait_until(|| sched::is_blocked(thread), 1_000_000) {
        return Err("the reader never blocked in console_read");
    }
    process.kill();
    if !wait_until(|| process.status() == Status::Killed, 1_000_000) {
        return Err("a process blocked in a system call could not be killed");
    }
    Ok(())
}

/// Runs a program that is expected to fault; returns how it ended.
fn run_to_fault(program: TestProgram) -> Result<Status, ProcError> {
    let process = Process::from_test_image(test_program(program))?;
    super::start(&process, "selftest-user")?;
    wait_until(|| process.status() != Status::Running, 100_000);
    Ok(process.status())
}

/// A process that leaves a secret in its SSE registers runs alongside a
/// fresh one that checks all its registers are zero: no leak across a
/// context switch. Both spin, so they must be preempted by the timer, and
/// are then killed.
fn hygiene_and_preemption() -> Result<(), &'static str> {
    let secret = Process::from_test_image(test_program(TestProgram::Secret))
        .map_err(|_| "could not create the secret process")?;
    super::start(&secret, "selftest-secret").map_err(|_| "could not start the secret process")?;
    if !wait_until(|| counter(&secret) > 1000, 2_000_000) {
        return Err("a spinning user process never ran");
    }
    let clean = Process::from_test_image(test_program(TestProgram::Clean))
        .map_err(|_| "could not create the clean process")?;
    super::start(&clean, "selftest-clean").map_err(|_| "could not start the clean process")?;
    let both_ran = wait_until(|| counter(&clean) > 1000, 2_000_000);
    let before = counter(&secret);
    // Both keep running between our yields only if the timer preempts them.
    let both_progress = wait_until(|| counter(&secret) > before + 1000, 2_000_000);
    let leaked = clean.peek_u64(DATA_BASE);
    secret.kill();
    clean.kill();
    let ended = wait_until(
        || secret.status() == Status::Killed && clean.status() == Status::Killed,
        2_000_000,
    );
    if !both_ran || !both_progress {
        return Err("user processes were not preempted");
    }
    if leaked != Some(0) {
        return Err("registers or selectors leaked into a new user process");
    }
    if !ended {
        return Err("killed processes did not end");
    }
    drop((secret, clean));
    Ok(())
}

/// The spinning programs' counter (DATA + 8).
fn counter(process: &Arc<Process>) -> u64 {
    process.peek_u64(DATA_BASE + 8).unwrap_or(0)
}

/// Yields until `done()` or `rounds` yields.
fn wait_until(mut done: impl FnMut() -> bool, rounds: u32) -> bool {
    for _ in 0..rounds {
        if done() {
            return true;
        }
        sched::yield_now();
    }
    done()
}

/// Lets dead threads be reaped (each `schedule` frees the previous one).
fn settle() {
    for _ in 0..4 {
        sched::yield_now();
    }
}

/// Whether a timer drives the scheduler (some self-test builds start none;
/// then spinning user code would never give the CPU back).
fn timer_running() -> bool {
    let start = sched::ticks();
    let t0 = cpu::rdtsc();
    while cpu::rdtsc().wrapping_sub(t0) < 300_000_000 {
        if sched::ticks() > start + 1 {
            return true;
        }
        core::hint::spin_loop();
    }
    false
}

// ---------------------------------------------------------------- 6d ---

use super::elf::{ElfError, Image, build_test_elf};
use super::handles::{Object, Rights};
use super::signed::VerifiedImage;
use super::spawn::{Grant, SPAWN_COPY, SPAWN_MOVE, SpawnFailure};

const RW: u32 = 4 | 2;
const RX: u32 = 4 | 1;

/// The ELF loader refuses every malformed image below with the right
/// error, and runs a valid one (code + .bss + 64 KiB stack) to `exit(7)`.
pub fn elf() -> Result<(), &'static str> {
    let code = test_program(TestProgram::ElfMain);
    let good = build_test_elf(
        &[(0x40_0000, RX, code, 0x1000), (0x40_2000, RW, &[], 0x1000)],
        0x40_0000,
    );
    Image::parse(&good).map_err(|_| "a valid ELF image was refused")?;

    let mutate = |at: usize, bytes: &[u8]| {
        let mut img = good.clone();
        if let Some(d) = img.get_mut(at..at + bytes.len()) {
            d.copy_from_slice(bytes);
        }
        img
    };
    let ph1 = 64 + 56; // second program header
    let cases: [(alloc::vec::Vec<u8>, ElfError, &str); 12] = [
        (
            mutate(0, b"\x7fELG"),
            ElfError::BadMagic,
            "bad magic accepted",
        ),
        (
            mutate(4, &[1]),
            ElfError::Unsupported,
            "32-bit ELF accepted",
        ),
        (
            mutate(18, &3u16.to_le_bytes()),
            ElfError::Unsupported,
            "non-x86_64 ELF accepted",
        ),
        (
            mutate(16, &1u16.to_le_bytes()),
            ElfError::NotExecutable,
            "ET_REL accepted",
        ),
        (
            mutate(56, &65u16.to_le_bytes()),
            ElfError::BadProgramHeaders,
            "too many program headers accepted",
        ),
        (
            mutate(32, &u64::MAX.to_le_bytes()),
            ElfError::BadProgramHeaders,
            "headers outside the file accepted",
        ),
        (
            mutate(ph1 + 4, &7u32.to_le_bytes()),
            ElfError::WriteAndExecute,
            "a W+X segment was accepted",
        ),
        (
            mutate(ph1 + 32, &0x2000u64.to_le_bytes()),
            ElfError::BadSegment,
            "filesz > memsz accepted",
        ),
        (
            mutate(ph1 + 16, &0xFFFF_8000_0000_0000u64.to_le_bytes()),
            ElfError::OutOfRange,
            "a kernel-half segment was accepted",
        ),
        (
            mutate(ph1 + 16, &0x40_0000u64.to_le_bytes()),
            ElfError::Overlap,
            "overlapping segments accepted",
        ),
        (
            mutate(24, &0x40_2000u64.to_le_bytes()),
            ElfError::BadEntry,
            "entry outside executable code accepted",
        ),
        (
            mutate(ph1 + 16, &0x40_2008u64.to_le_bytes()),
            ElfError::BadSegment,
            "vaddr/offset misalignment accepted",
        ),
    ];
    for (img, want, why) in cases {
        if Image::parse(&img).err() != Some(want) {
            return Err(why);
        }
    }
    let low = build_test_elf(&[(0x1000, RX, code, 0x1000)], 0x1000);
    if Image::parse(&low).err() != Some(ElfError::OutOfRange) {
        return Err("a segment below 1 MiB was accepted");
    }
    let top = build_test_elf(&[(0x7FFF_FFFF_F000, RX, code, 0x1000)], 0x7FFF_FFFF_F000);
    if Image::parse(&top).err() != Some(ElfError::OutOfRange) {
        return Err("a segment in the last user page was accepted");
    }
    let guard = super::STACK_TOP - (super::spawn::STACK_PAGES + 1) * 4096;
    let on_guard = build_test_elf(&[(guard, RX, code, 0x1000)], guard);
    if Image::parse(&on_guard).err() != Some(ElfError::OutOfRange) {
        return Err("a segment on the stack guard page was accepted");
    }
    let process = super::spawn::spawn_test_from_kernel(
        &good,
        alloc::vec![(Object::Console, super::CONSOLE_RIGHTS)],
    )
    .map_err(|_| "the valid ELF image could not be started")?;
    wait_until(|| process.status() != Status::Running, 1_000_000);
    if process.status() != Status::Exited(7) {
        return Err("the ELF image did not run to exit(7)");
    }
    Ok(())
}

/// `process_spawn` rules (#79) through the kernel API: copy needs DUP,
/// move needs TRANSFER, a moved handle leaves the parent, rights never
/// grow, a moved handle listed twice is refused, and a failed spawn leaves
/// the parent exactly as it was.
pub fn spawn_rules() -> Result<(), &'static str> {
    let code = test_program(TestProgram::ElfMain);
    let image = build_test_elf(
        &[(0x40_0000, RX, code, 0x1000), (0x40_2000, RW, &[], 0x1000)],
        0x40_0000,
    );
    let parent = Process::from_test_image(test_program(TestProgram::NullRead))
        .map_err(|_| "could not create the parent")?;
    // Parent handles: 0 = CONSOLE (READ|WRITE|DUP|TRANSFER, from the
    // test image), 1 = CONSOLE READ only (no DUP, no TRANSFER).
    let weak = parent
        .handles()
        .lock()
        .insert(Object::Console, Rights::READ)
        .map_err(|_| "could not add a handle")?;
    let g = |handle, rights, flags| Grant {
        handle,
        rights,
        flags,
    };
    let try_spawn = |grants: &[Grant]| {
        super::spawn::spawn(&parent, VerifiedImage::kernel_built(&image), grants).map(|_| ())
    };
    if try_spawn(&[g(weak, 1, SPAWN_COPY)]) != Err(SpawnFailure::Perm) {
        return Err("SPAWN_COPY without DUP was accepted");
    }
    if try_spawn(&[g(weak, 1, SPAWN_MOVE)]) != Err(SpawnFailure::Perm) {
        return Err("SPAWN_MOVE without TRANSFER was accepted");
    }
    if try_spawn(&[g(0, 0x3F, SPAWN_COPY)]) != Err(SpawnFailure::Perm) {
        return Err("a spawn grant added rights");
    }
    if try_spawn(&[g(0, 1, SPAWN_MOVE), g(0, 1, SPAWN_COPY)]) != Err(SpawnFailure::Invalid) {
        return Err("a moved handle listed twice was accepted");
    }
    if try_spawn(&[g(0, 1, 7)]) != Err(SpawnFailure::Invalid) {
        return Err("unknown grant flags were accepted");
    }
    // A failing image after valid grants: the parent keeps everything.
    let before = parent.handles().lock().len();
    let refused = super::spawn::spawn(
        &parent,
        VerifiedImage::kernel_built(b"not an elf"),
        &[g(0, 1, SPAWN_MOVE)],
    );
    if !matches!(refused, Err(SpawnFailure::Elf(_)))
        || parent.handles().lock().len() != before
        || parent.handles().lock().get(0).is_err()
    {
        return Err("a failed spawn changed the parent's handles");
    }
    // A real move: the child gets CONSOLE as handle 0, the parent loses it
    // and gets a PROCESS handle instead.
    let (h, child) = super::spawn::spawn(
        &parent,
        VerifiedImage::kernel_built(&image),
        &[g(0, super::CONSOLE_RIGHTS.bits(), SPAWN_MOVE)],
    )
    .map_err(|_| "a valid spawn failed")?;
    let parent_lost = parent.handles().lock().get(0).is_err();
    let parent_has_child =
        matches!(parent.handles().lock().get(h), Ok((Object::Process(_), r)) if r == Rights::READ);
    wait_until(|| child.status() != Status::Running, 1_000_000);
    if !parent_lost || !parent_has_child {
        return Err("SPAWN_MOVE did not move the handle");
    }
    if child.status() != Status::Exited(7) {
        return Err("the spawned child did not run with the moved CONSOLE");
    }
    drop((parent, child));
    Ok(())
}

// ---------------------------------------------------------------- 6e ---

/// INPUT: one grant at a time, events reach the holder in order, a full
/// ring is reported as "lost" first, the handle cannot be duplicated, and
/// when the holder dies the ring is emptied and the grant comes back.
pub fn input() -> Result<(), &'static str> {
    use crate::input::{self, InputEvent, KIND_KEY, KIND_LOST};
    let code = test_program(TestProgram::InputReader);
    let image = build_test_elf(
        &[(0x40_0000, RX, code, 0x1000), (0x40_1000, RW, &[], 0x1000)],
        0x40_0000,
    );
    let grant = input::grant().ok_or("the INPUT grant was not available")?;
    if input::grant().is_some() {
        return Err("a second INPUT grant was handed out");
    }
    // Overfill the ring: 300 key events, 256 fit, the rest are lost.
    for i in 0..300u16 {
        input::push(InputEvent {
            kind: KIND_KEY,
            code: i,
            value: 1,
            ..InputEvent::default()
        });
    }
    let process = super::spawn::spawn_test_from_kernel(
        &image,
        alloc::vec![
            (Object::Console, super::CONSOLE_RIGHTS),
            (Object::Input(grant), super::INPUT_RIGHTS)
        ],
    )
    .map_err(|_| "could not start the INPUT reader")?;
    wait_until(|| process.status() != Status::Running, 1_000_000);
    if process.status() != Status::Exited(5) {
        return Err("the INPUT reader did not exit(5)");
    }
    let word = |at: u64| process.peek_u64(DATA_BASE + at).unwrap_or(u64::MAX);
    // Event i of a read at `base`: kind is the u16 at offset 8, code at 10.
    let kind_code = |base: u64, i: u64| {
        let w = word(base + i * 24 + 8);
        ((w & 0xFFFF) as u16, ((w >> 16) & 0xFFFF) as u16)
    };
    if word(0) != 8 || word(8) != 8 {
        return Err("input_read did not return 8 events twice");
    }
    if kind_code(0x100, 0) != (KIND_KEY, 0)
        || kind_code(0x100, 7) != (KIND_KEY, 7)
        || kind_code(0x400, 0) != (KIND_KEY, 8)
    {
        return Err("INPUT events were not delivered in order");
    }
    if word(16) as i64 != crate::syscall::errno::E_PERM {
        return Err("the INPUT handle could be duplicated");
    }
    // The holder is dead: its handles were released, so the grant is free
    // again and the 240 unread events are gone. (Its handles are released
    // just after its status changes: wait for that, with a bound.)
    let mut again = None;
    wait_until(
        || {
            again = input::grant();
            again.is_some()
        },
        1_000_000,
    );
    let again = again.ok_or("the INPUT grant did not come back")?;
    input::push(InputEvent {
        kind: KIND_KEY,
        code: 999,
        ..InputEvent::default()
    });
    let mut probe = [InputEvent::default(); 4];
    let n = input::read(&mut probe, || false);
    if n != 1 || probe[0].code != 999 {
        return Err("events of the previous INPUT owner leaked to the next");
    }
    // Overflow: the 256 queued events come first, then the lost marker.
    for i in 0..300u16 {
        input::push(InputEvent {
            kind: KIND_KEY,
            code: i,
            ..InputEvent::default()
        });
    }
    let mut seen = 0usize;
    let mut chunk = [InputEvent::default(); 32];
    loop {
        let n = input::read(&mut chunk, || false);
        let lost_at = chunk[..n].iter().position(|e| e.kind == KIND_LOST);
        match lost_at {
            Some(i) => {
                seen += i;
                break;
            }
            None => seen += n,
        }
        if seen > input::CAPACITY {
            return Err("no lost marker after a full INPUT ring");
        }
    }
    if seen != input::CAPACITY {
        return Err("the lost marker did not come after the queued events");
    }
    // Keyboard routing: text reaches the console only while nobody reads
    // INPUT (anti-keylogger).
    let before = crate::console::input_pending();
    input::push_key(
        InputEvent {
            kind: KIND_KEY,
            code: 1,
            value: 1,
            ..InputEvent::default()
        },
        b"k",
    );
    let to_console = crate::console::input_pending() == before + 1;
    input::mark_active();
    input::push_key(
        InputEvent {
            kind: KIND_KEY,
            code: 2,
            value: 1,
            ..InputEvent::default()
        },
        b"x",
    );
    let kept_from_console = crate::console::input_pending() == before + 1;
    let mut drain = [0u8; 8];
    let _ = crate::console::input_read(&mut drain, || false);
    drop(again);
    input::flush();
    if !to_console || !kept_from_console || input::active() {
        return Err("keyboard text reached the console while INPUT was being read");
    }
    drop(process);
    Ok(())
}

// ---------------------------------------------------------------- 8a ---

/// `random_fill` from ring 3: two requests give different, non-zero
/// bytes; a kernel pointer is `E_FAULT`; length 0 is 0.
pub fn random() -> Result<(), &'static str> {
    let code = test_program(TestProgram::Random);
    let image = build_test_elf(
        &[(0x40_0000, RX, code, 0x1000), (0x40_1000, RW, &[], 0x1000)],
        0x40_0000,
    );
    let process = super::spawn::spawn_test_from_kernel(
        &image,
        alloc::vec![(Object::Console, super::CONSOLE_RIGHTS)],
    )
    .map_err(|_| "could not start the random_fill process")?;
    wait_until(|| process.status() != Status::Running, 1_000_000);
    if process.status() != Status::Exited(8) {
        return Err("the random_fill process did not exit(8)");
    }
    let word = |at: u64| process.peek_u64(DATA_BASE + at).unwrap_or(u64::MAX);
    if word(0) != 32 || word(8) != 32 {
        return Err("random_fill did not fill 32 bytes");
    }
    if word(16) as i64 != crate::syscall::errno::E_FAULT || word(24) != 0 {
        return Err("random_fill accepted a kernel pointer or mishandled length 0");
    }
    let a: [u64; 4] = [word(0x100), word(0x108), word(0x110), word(0x118)];
    let b: [u64; 4] = [word(0x200), word(0x208), word(0x210), word(0x218)];
    if a == b || a == [0; 4] || b == [0; 4] {
        return Err("random_fill returned repeated or zero bytes");
    }
    drop(process);
    Ok(())
}

// --------------------------------------------------------------- 12a ---

/// MEMORY from ring 3: a writer with every right maps the object and
/// writes it; a reader with READ + MAP only cannot map it writable, sees
/// the writer's data through a read-only mapping and faults when it
/// stores; every `mem_*` error path; and when both processes are gone,
/// every shared page is freed (the writer's own object too). Returns the
/// count of shared pages from before, for `run` to check once the dead
/// processes are reaped.
pub fn shared_memory() -> Result<u64, &'static str> {
    use crate::mm::shared::{SharedMemory, total_pages};
    use crate::syscall::errno::{E_INVAL, E_PERM, E_TOOBIG};
    const MAGIC: [u64; 2] = [0x5348_4152_4544_0001, 0x5348_4152_4544_0002];
    let rx = |program| {
        build_test_elf(
            &[
                (0x40_0000, RX, test_program(program), 0x1000),
                (0x40_1000, RW, &[], 0x1000),
            ],
            0x40_0000,
        )
    };
    let before = total_pages();
    let memory = Arc::new(
        SharedMemory::new(2, super::RESERVE_FRAMES).map_err(|_| "no shared memory object")?,
    );
    let writer = super::spawn::spawn_test_from_kernel(
        &rx(TestProgram::SharedWriter),
        alloc::vec![
            (Object::Console, super::CONSOLE_RIGHTS),
            (Object::Memory(Arc::clone(&memory)), super::memory::RIGHTS)
        ],
    )
    .map_err(|_| "could not start the shared memory writer")?;
    wait_until(|| writer.status() != Status::Running, 1_000_000);
    if writer.status() != Status::Exited(9) {
        return Err("the shared memory writer did not exit(9)");
    }
    let w = |i: u64| writer.peek_u64(DATA_BASE + 8 * i).unwrap_or(u64::MAX) as i64;
    let rights = i64::from(super::memory::RIGHTS.bits());
    let checks: [(u64, i64, &str); 11] = [
        (0, 8192, "mem_size did not report 8192 bytes"),
        (1, E_INVAL, "mem_map with an unknown flag was not E_INVAL"),
        (3, (7 << 32) | rights, "handle_info did not report MEMORY"),
        (4, E_INVAL, "mem_create(0) was not E_INVAL"),
        (5, E_TOOBIG, "mem_create(32 MiB) was not E_TOOBIG"),
        (6, 2, "mem_create(100) did not return handle 2"),
        (8, 0, "mem_unmap failed"),
        (9, E_INVAL, "mem_unmap of a removed mapping was not E_INVAL"),
        (10, E_INVAL, "mem_map of a CONSOLE handle was not E_INVAL"),
        (11, E_INVAL, "mem_size of a CONSOLE handle was not E_INVAL"),
        (
            13,
            E_PERM,
            "a writable map through a read-only dup was not E_PERM",
        ),
    ];
    for (slot, want, why) in checks {
        if w(slot) != want {
            return Err(why);
        }
    }
    if w(2) <= 0 || w(7) <= 0 || w(12) <= 0 {
        return Err("mem_map or handle_dup failed");
    }
    // Through the writer's own (retained) mapping: the data is there, and
    // the mapping is a guard-separated user range, never executable.
    let base = w(14) as u64;
    if writer.peek_u64(base) != Some(MAGIC[0]) || writer.peek_u64(base + 4096) != Some(MAGIC[1]) {
        return Err("the writer's data did not reach the shared pages");
    }
    if writer.peek_u64(base + 8192).is_some() {
        return Err("no guard page after a shared mapping");
    }

    let reader = super::spawn::spawn_test_from_kernel(
        &rx(TestProgram::SharedReader),
        alloc::vec![
            (Object::Console, super::CONSOLE_RIGHTS),
            (
                Object::Memory(Arc::clone(&memory)),
                Rights::READ.union(Rights::MAP)
            )
        ],
    )
    .map_err(|_| "could not start the shared memory reader")?;
    wait_until(|| reader.status() != Status::Running, 1_000_000);
    let r = |i: u64| reader.peek_u64(DATA_BASE + 8 * i).unwrap_or(u64::MAX);
    if r(0) as i64 != E_PERM {
        return Err("a READ + MAP handle mapped the object writable");
    }
    if r(1) as i64 <= 0 || [r(2), r(3)] != MAGIC {
        return Err("the reader did not see the writer's data");
    }
    if reader.status() != Status::Fault(VEC_PF) {
        return Err("a store into a read-only shared mapping did not fault");
    }

    // Both processes (with their retained spaces) and the kernel's handle
    // gone: no shared page may stay alive.
    drop(writer);
    drop(reader);
    drop(memory);
    Ok(before)
}

// --------------------------------------------------------------- 12b ---

/// CHANNEL from ring 3. One process checks every rule (a MEMORY handle
/// moves with fewer rights and leaves the sender; no rights escalation;
/// no endpoint of the channel inside itself; size and queue limits;
/// messages survive the sender's close; `E_CLOSED`). Then a receiver
/// blocked in `channel_recv` gets a MEMORY handle from another process,
/// and a process blocked there can be killed. Returns the count of live
/// channels from before, for `run` to check once the processes are gone.
pub fn channels() -> Result<usize, &'static str> {
    use crate::syscall::errno::{
        E_AGAIN, E_BADHANDLE, E_BUSY, E_CLOSED, E_INVAL, E_PERM, E_TOOBIG,
    };
    let before = super::channel::live();
    let image = |program| {
        build_test_elf(
            &[
                (0x40_0000, RX, test_program(program), 0x1000),
                (0x40_1000, RW, &[], 0x1000),
            ],
            0x40_0000,
        )
    };
    let solo = super::spawn::spawn_test_from_kernel(
        &image(TestProgram::Channels),
        alloc::vec![(Object::Console, super::CONSOLE_RIGHTS)],
    )
    .map_err(|_| "could not start the channel process")?;
    wait_until(|| solo.status() != Status::Running, 1_000_000);
    if solo.status() != Status::Exited(11) {
        return Err("the channel process did not exit(11)");
    }
    let w = |i: u64| solo.peek_u64(DATA_BASE + 8 * i).unwrap_or(u64::MAX) as i64;
    let checks: [(u64, i64, &str); 17] = [
        (
            0,
            1 | (2 << 32),
            "channel_create did not return handles 1 and 2",
        ),
        (1, 3, "mem_create did not return handle 3"),
        (2, 0, "channel_send with a MEMORY handle failed"),
        (3, E_BADHANDLE, "a sent handle stayed with the sender"),
        (
            4,
            5 | (1 << 32),
            "channel_recv did not return 5 bytes and 1 handle",
        ),
        (
            5,
            (7 << 32) | 5,
            "the received handle was not MEMORY with READ + MAP",
        ),
        (
            6,
            E_AGAIN,
            "a non-blocking recv on an empty channel was not E_AGAIN",
        ),
        (7, E_PERM, "a handle was sent with more rights than it had"),
        (
            8,
            (1 << 32) | i64::from(super::CONSOLE_RIGHTS.bits()),
            "a refused send took the handle",
        ),
        (9, E_INVAL, "an endpoint was sent through its own channel"),
        (10, E_TOOBIG, "a 513-byte message was not E_TOOBIG"),
        (11, E_AGAIN, "a full queue was not E_AGAIN"),
        (
            12,
            super::channel::QUEUE as i64,
            "the queue did not hold exactly QUEUE messages",
        ),
        (
            13,
            E_TOOBIG,
            "a message larger than the buffer was not E_TOOBIG",
        ),
        (15, 1, "a queued message was lost when the sender closed"),
        (
            17,
            E_CLOSED,
            "recv with the peer closed and nothing queued was not E_CLOSED",
        ),
        (18, E_CLOSED, "send to a closed peer was not E_CLOSED"),
    ];
    for (slot, want, why) in checks {
        if w(slot) != want {
            return Err(why);
        }
    }
    if w(14) != 0 || w(16) != 0 {
        return Err("closing an endpoint failed");
    }
    // Cycles cannot form, and closing a chain does not hang.
    if w(19) != 0 || w(20) != 0 || w(22) != 0 {
        return Err("a legal send in the chain test failed");
    }
    if w(21) != E_BUSY {
        return Err("a channel was sent to an endpoint in flight");
    }
    if w(23) != E_BUSY {
        return Err("an endpoint holding queued channels was sent");
    }
    if w(24) != 0 {
        return Err("closing the head of a chain failed");
    }
    if solo.peek_u64(DATA_BASE + 0x400) != Some(0x6f_6c6c_6568) {
        return Err("the message body did not arrive");
    }

    // Two processes: the receiver blocks first, then gets a MEMORY handle.
    let (a, b) = super::channel::selftest_pair().ok_or("no channel")?;
    let memory = Arc::new(
        crate::mm::shared::SharedMemory::new(1, super::RESERVE_FRAMES)
            .map_err(|_| "no shared memory object")?,
    );
    let receiver = super::spawn::spawn_test_from_kernel(
        &image(TestProgram::ChannelReceiver),
        alloc::vec![
            (Object::Console, super::CONSOLE_RIGHTS),
            (Object::Channel(b), super::channel::RIGHTS)
        ],
    )
    .map_err(|_| "could not start the channel receiver")?;
    // Wait for the real condition (never a fixed number of yields: with
    // the boot splash running, each yield can cost a whole frame).
    let waiting = |p: &Process| p.channel_wait.lock().is_some();
    if !wait_until(|| waiting(&receiver), 1_000_000) || receiver.status() != Status::Running {
        return Err("the channel receiver did not block");
    }
    let sender = super::spawn::spawn_test_from_kernel(
        &image(TestProgram::ChannelSender),
        alloc::vec![
            (Object::Console, super::CONSOLE_RIGHTS),
            (Object::Channel(a), super::channel::RIGHTS),
            (Object::Memory(memory), super::memory::RIGHTS)
        ],
    )
    .map_err(|_| "could not start the channel sender")?;
    wait_until(
        || sender.status() != Status::Running && receiver.status() != Status::Running,
        1_000_000,
    );
    let r = |i: u64| receiver.peek_u64(DATA_BASE + 8 * i).unwrap_or(u64::MAX);
    if sender.status() != Status::Exited(13) || receiver.status() != Status::Exited(12) {
        return Err("the channel sender or receiver did not finish");
    }
    if r(0) != 2 | (1 << 32) || r(2) != 0x4348_414E_4E45_4C21 {
        return Err("the blocked receiver did not get the message and the MEMORY");
    }

    // Killed while blocked in channel_recv.
    let (c, d) = super::channel::selftest_pair().ok_or("no channel")?;
    let stuck = super::spawn::spawn_test_from_kernel(
        &image(TestProgram::ChannelReceiver),
        alloc::vec![
            (Object::Console, super::CONSOLE_RIGHTS),
            (Object::Channel(d), super::channel::RIGHTS)
        ],
    )
    .map_err(|_| "could not start the stuck receiver")?;
    if !wait_until(|| waiting(&stuck), 1_000_000) {
        return Err("the stuck receiver did not block");
    }
    stuck.kill();
    if !wait_until(|| stuck.status() == Status::Killed, 1_000_000) {
        return Err("a process blocked in channel_recv could not be killed");
    }
    drop(c);
    drop((solo, sender, receiver, stuck));
    Ok(before)
}

// ------------------------------------------------- 13 (kernel side) ---

/// `clock_now` and `object_wait` from ring 3 (D-078): polling, masks over
/// two channels, a closed peer counts as readable, a 50 ms timeout that
/// really waits (with a timer), the error paths; then a process blocked on
/// two channels is woken by a send from another process with the right
/// mask, and a process blocked forever can be killed.
/// The executable path of `/sbin/init` and `process_spawn` (D-084): an
/// unsigned ELF, a file shorter than a trailer and an image signed with
/// another key (the `[sign]` test key, which no kernel trusts) are all
/// refused, and map to `E_BADSIG`. An unsigned file is refused after
/// reading **only** its last 80 bytes, before the whole file is read.
pub fn exec_signatures() -> Result<(), &'static str> {
    use super::signed::{SignatureError, TRAILER_LEN};
    use super::{ExecError, read_executable_from};
    use core::cell::Cell;

    let elf = build_test_elf(
        &[(0x40_0000, RX, test_program(TestProgram::ElfMain), 0x1000)],
        0x40_0000,
    );
    fn slice_reader<'a>(
        data: &'a [u8],
        reads: &'a Cell<usize>,
    ) -> impl Fn(u64, &mut [u8]) -> Option<usize> + 'a {
        move |offset, out| {
            reads.set(reads.get() + 1);
            let start = usize::try_from(offset).ok()?;
            let src = data.get(start..start.checked_add(out.len())?)?;
            out.copy_from_slice(src);
            Some(out.len())
        }
    }
    let reads = Cell::new(0usize);
    let reader = |data| slice_reader(data, &reads);
    let badsig = |r: Result<super::signed::Verified, ExecError>| match r {
        Err(e) => crate::syscall::exec_errno(e) == crate::syscall::errno::E_BADSIG,
        Ok(_) => false,
    };

    let unsigned = read_executable_from(elf.len(), reader(&elf));
    if !matches!(
        unsigned,
        Err(ExecError::Signature(SignatureError::Unsigned))
    ) {
        return Err("an unsigned ELF was not refused as unsigned");
    }
    if reads.get() != 1 {
        return Err("an unsigned ELF was read in full before being refused");
    }
    if !badsig(read_executable_from(elf.len(), reader(&elf))) {
        return Err("an unsigned ELF did not give E_BADSIG");
    }
    let tiny = &elf[..TRAILER_LEN - 1];
    if !badsig(read_executable_from(tiny.len(), reader(tiny))) {
        return Err("a file shorter than a trailer did not give E_BADSIG");
    }
    // Correctly formed and signed, but with a key this kernel does not
    // trust: refused after the full verification.
    let foreign = super::signed::test_image();
    let refused = read_executable_from(foreign.len(), reader(foreign));
    if !matches!(
        refused,
        Err(ExecError::Signature(
            SignatureError::Invalid | SignatureError::NoTrustedKey
        ))
    ) || !badsig(read_executable_from(foreign.len(), reader(foreign)))
    {
        return Err("an image signed with another key was not refused with E_BADSIG");
    }
    // A short read of the body is an I/O error, never a partial image.
    let short = |offset: u64, out: &mut [u8]| {
        if offset == 0 {
            Some(out.len() / 2)
        } else {
            let start = usize::try_from(offset).ok()?;
            let src = foreign.get(start..start.checked_add(out.len())?)?;
            out.copy_from_slice(src);
            Some(out.len())
        }
    };
    if read_executable_from(foreign.len(), short).err() != Some(ExecError::Io) {
        return Err("a short read reached the signature check");
    }
    Ok(())
}

pub fn object_waits() -> Result<(), &'static str> {
    use crate::syscall::errno::{E_BADHANDLE, E_INVAL, E_TOOBIG};
    let image = |program| {
        build_test_elf(
            &[
                (0x40_0000, RX, test_program(program), 0x1000),
                (0x40_1000, RW, &[], 0x1000),
            ],
            0x40_0000,
        )
    };
    let solo = super::spawn::spawn_test_from_kernel(
        &image(TestProgram::Wait),
        alloc::vec![(Object::Console, super::CONSOLE_RIGHTS)],
    )
    .map_err(|_| "could not start the object_wait process")?;
    let timer = crate::time::tick_rate().is_some();
    if timer {
        // The user test waits for PIT/APIC ticks. A fixed number of
        // cooperative yields can run out before those ticks are delivered.
        // Let the timer interrupt an idle CPU between checks and retain a
        // separate TSC budget, as in the multi-process PIE self-test.
        let start = cpu::rdtsc();
        while solo.status() == Status::Running {
            if cpu::rdtsc().wrapping_sub(start) >= 20_000_000_000 {
                return Err("the timed object_wait process never finished");
            }
            sched::yield_now();
            if solo.status() == Status::Running {
                cpu::enable_interrupts_and_halt();
            }
        }
    } else if !wait_until(|| solo.status() != Status::Running, 1_000_000) {
        return Err("the object_wait process never finished without a timer");
    }
    if solo.status() != Status::Exited(14) {
        return Err("the object_wait process did not exit(14)");
    }
    let w = |i: u64| solo.peek_u64(DATA_BASE + 8 * i).unwrap_or(u64::MAX) as i64;
    if timer && w(0) < 0 {
        return Err("clock_now failed with a timer running");
    }
    let checks: [(u64, i64, &str); 8] = [
        (1, 0, "object_wait reported an empty channel as ready"),
        (2, 1, "object_wait missed a queued message"),
        (3, 0b10, "object_wait gave the wrong mask for two channels"),
        (6, E_INVAL, "object_wait accepted a CONSOLE handle"),
        (7, E_TOOBIG, "object_wait accepted 33 objects"),
        (8, E_BADHANDLE, "object_wait accepted a bad handle"),
        (9, 1, "a closed peer was not reported as readable"),
        (10, 1 << 31, "object_wait missed the last of 32 handles"),
    ];
    for (slot, want, why) in checks {
        if w(slot) != want {
            return Err(why);
        }
    }
    if timer {
        if w(4) != 0 || w(5) < 40_000_000 {
            return Err("a 50 ms object_wait did not wait for its timeout");
        }
    } else if w(4) != E_INVAL {
        return Err("a finite timeout was accepted without a timer");
    }

    // Blocked on two channels; a send on the second wakes it.
    let (x0, x1) = super::channel::selftest_pair().ok_or("no channel")?;
    let (a, b) = super::channel::selftest_pair().ok_or("no channel")?;
    let waiter = super::spawn::spawn_test_from_kernel(
        &image(TestProgram::Waiter),
        alloc::vec![
            (Object::Console, super::CONSOLE_RIGHTS),
            (Object::Channel(x1), super::channel::RIGHTS),
            (Object::Channel(b), super::channel::RIGHTS)
        ],
    )
    .map_err(|_| "could not start the waiter")?;
    // Registered on its process's kill queue = blocked in object_wait.
    if !wait_until(|| !waiter.kill_wait.is_empty(), 1_000_000) {
        return Err("the waiter did not block in object_wait");
    }
    let memory = Arc::new(
        crate::mm::shared::SharedMemory::new(1, super::RESERVE_FRAMES)
            .map_err(|_| "no shared memory object")?,
    );
    let sender = super::spawn::spawn_test_from_kernel(
        &image(TestProgram::ChannelSender),
        alloc::vec![
            (Object::Console, super::CONSOLE_RIGHTS),
            (Object::Channel(a), super::channel::RIGHTS),
            (Object::Memory(memory), super::memory::RIGHTS)
        ],
    )
    .map_err(|_| "could not start the sender")?;
    wait_until(
        || waiter.status() != Status::Running && sender.status() != Status::Running,
        1_000_000,
    );
    if waiter.status() != Status::Exited(32) {
        return Err("object_wait was not woken with the second channel's bit");
    }

    // Blocked forever on channels nobody writes: kill must end it.
    let (y0, y1) = super::channel::selftest_pair().ok_or("no channel")?;
    let (z0, z1) = super::channel::selftest_pair().ok_or("no channel")?;
    let stuck = super::spawn::spawn_test_from_kernel(
        &image(TestProgram::Waiter),
        alloc::vec![
            (Object::Console, super::CONSOLE_RIGHTS),
            (Object::Channel(y1), super::channel::RIGHTS),
            (Object::Channel(z1), super::channel::RIGHTS)
        ],
    )
    .map_err(|_| "could not start the stuck waiter")?;
    if !wait_until(|| !stuck.kill_wait.is_empty(), 1_000_000) {
        return Err("the stuck waiter did not block in object_wait");
    }
    stuck.kill();
    if !wait_until(|| stuck.status() == Status::Killed, 1_000_000) {
        return Err("a process blocked in object_wait could not be killed");
    }
    drop((x0, y0, z0, solo, waiter, sender, stuck));
    Ok(())
}

// ---------------------------------------------------------------- 15 ---

/// The audit log (D-080): the ring rules, then from ring 3 a refused call
/// is recorded with the caller's pid and syscall number and read back
/// through an AUDIT handle; `audit_read` refuses other objects, and a bad
/// buffer consumes nothing.
pub fn audit_log() -> Result<(), &'static str> {
    use crate::audit::{Kind, RECORD_BYTES};
    use crate::syscall::errno::{E_FAULT, E_INVAL, E_PERM};
    crate::audit::selftest()?;
    let reader = crate::audit::selftest_reader();
    let process = super::spawn::spawn_test_from_kernel(
        &build_test_elf(
            &[
                (0x40_0000, RX, test_program(TestProgram::Audit), 0x1000),
                (0x40_1000, RW, &[], 0x1000),
            ],
            0x40_0000,
        ),
        alloc::vec![
            (Object::Console, super::CONSOLE_RIGHTS),
            (Object::Audit(Arc::clone(&reader)), crate::audit::RIGHTS)
        ],
    )
    .map_err(|_| "could not start the audit process")?;
    wait_until(|| process.status() != Status::Running, 1_000_000);
    if process.status() != Status::Exited(15) {
        return Err("the audit process did not exit(15)");
    }
    let w = |at: u64| process.peek_u64(DATA_BASE + at).unwrap_or(u64::MAX);
    if w(8) as i64 != E_PERM {
        return Err("a write through a read-only CONSOLE was not refused");
    }
    if w(24) as i64 != E_INVAL || w(32) as i64 != E_FAULT {
        return Err("audit_read accepted a CONSOLE handle or a bad buffer");
    }
    let n = w(0);
    if n == 0 || n > 16 {
        return Err("audit_read returned nothing after a refused call");
    }
    let pid = process.pid();
    let mut mine = (0..n).any(|i| {
        let at = 0x200 + i * RECORD_BYTES as u64;
        let ids = w(at + 16);
        let what = w(at + 24);
        ids as u32 == pid && what as u16 == Kind::CapDenied as u16 && (what >> 32) as u32 == 5
    });
    // Other CPUs may have recorded more than 16 events meanwhile: keep
    // reading (the faulted read above must not have consumed it either).
    let mut out = [crate::audit::Record {
        seq: 0,
        time_ns: 0,
        pid: 0,
        uid: 0,
        kind: Kind::Lost,
        object: 0,
        result: 0,
        count: 0,
    }; crate::audit::MAX_READ];
    let mut next_seq = w(0x200 + (n - 1) * RECORD_BYTES as u64) + 1;
    for _ in 0..64 {
        let (got, commit) = reader.peek(&mut out);
        if got == 0 {
            break;
        }
        if out[0].seq < next_seq {
            return Err("audit_read returned records that were not consumed");
        }
        mine |= out
            .iter()
            .take(got)
            .any(|r| r.pid == pid && r.kind == Kind::CapDenied && r.object == 5);
        next_seq = out[got - 1].seq + 1;
        reader.commit(commit);
    }
    if !mine {
        return Err("the refused call was not in the audit log with its pid");
    }
    drop((process, reader));
    Ok(())
}

/// Quotas per group (D-079), on a real process of an application group
/// (as `init`'s children get): it can fill its MEMORY and channel quotas,
/// then is refused while the system still has room; an object keeps its
/// charge after leaving the creator's table and gives it back when it
/// dies; and a child spawned by `init` gets a group of its own.
pub fn quotas() -> Result<(), &'static str> {
    use crate::security::quota::{self, Quota, Resource};
    use crate::syscall::errno::E_NOMEM;
    quota::selftest()?;
    let space = crate::mm::uspace::UserSpace::new().map_err(|_| "no address space")?;
    let app = Process::new_for_test(
        space,
        super::handles::HandleTable::new(),
        Quota::for_child(&Quota::root())
            .charge(Resource::Processes, 1)
            .ok_or("no process slot for the application")?,
    )
    .ok_or("could not create the application process")?;
    let group = Arc::clone(app.quota());

    // MEMORY: the whole quota in one object, then not one page more.
    let full = quota::MEMORY_PAGES * crate::mm::addr::PAGE_SIZE;
    let big = app
        .mem_create(full)
        .map_err(|_| "a MEMORY object of the whole quota was refused")?;
    if crate::mm::shared::total_pages() >= crate::mm::shared::MAX_TOTAL_PAGES {
        return Err("the system MEMORY limit was reached before the quota");
    }
    if app.mem_create(1) != Err(E_NOMEM) {
        return Err("a MEMORY page past the quota was accepted");
    }
    // Out of the creator's table (as a transfer does), still charged.
    let big = u32::try_from(big).map_err(|_| "bad MEMORY handle")?;
    let moved = app
        .handles()
        .lock()
        .take(big)
        .map_err(|_| "no MEMORY handle")?;
    if group.used(Resource::MemoryPages) != quota::MEMORY_PAGES {
        return Err("a MEMORY object lost its charge when it left its creator");
    }
    drop(moved);
    if group.used(Resource::MemoryPages) != 0 {
        return Err("a dropped MEMORY object kept its quota");
    }

    // Channels: the whole quota, then one more is refused.
    let mut pairs = alloc::vec::Vec::new();
    pairs
        .try_reserve_exact(quota::CHANNELS as usize)
        .map_err(|_| "no memory for the test")?;
    for _ in 0..quota::CHANNELS {
        pairs.push(
            app.channel_create()
                .map_err(|_| "a channel within the quota was refused")?,
        );
    }
    if super::channel::live() >= super::channel::MAX_CHANNELS {
        return Err("the system channel limit was reached before the quota");
    }
    if app.channel_create() != Err(E_NOMEM) {
        return Err("a channel past the quota was accepted");
    }
    // Closing one end keeps the channel (and its charge); both free it.
    let mut closed = alloc::vec::Vec::new();
    closed
        .try_reserve_exact(pairs.len() * 2)
        .map_err(|_| "no memory for the test")?;
    {
        let mut table = app.handles().lock();
        for &pair in &pairs {
            for h in [pair as u32, (pair >> 32) as u32] {
                closed.push(table.take(h).map_err(|_| "no channel handle")?);
            }
        }
    }
    drop(closed);
    if group.used(Resource::Channels) != 0 {
        return Err("closed channels kept their quota");
    }
    drop(app);

    // A child spawned by a kernel-started process (`init`) gets its own
    // group, which cannot hand out new ones.
    let parent = Process::from_test_image(test_program(TestProgram::NullRead))
        .map_err(|_| "could not create the parent")?;
    let image = build_test_elf(
        &[(0x40_0000, RX, test_program(TestProgram::NullRead), 0x1000)],
        0x40_0000,
    );
    let (_, child) = super::spawn::spawn(&parent, VerifiedImage::kernel_built(&image), &[])
        .map_err(|_| "could not spawn the child")?;
    let own = !Arc::ptr_eq(parent.quota(), child.quota()) && !child.quota().delegates();
    // Ended and reaped before the caller counts free frames (security
    // review of D-079: a late reap would look like a leak).
    let ended = wait_until(|| child.status() != Status::Running, 1_000_000);
    drop((parent, child));
    settle();
    if !ended {
        return Err("the quota test's child never ended");
    }
    if !own {
        return Err("a child of init shares init's quota group");
    }
    Ok(())
}

// --------------------------------------------------------------- 12c ---

/// IPC latency, measured in ring 3 with `rdtsc` (Phase 12c): 1000 send +
/// non-blocking receive on one process's own channel, then 1000 round
/// trips with a second process that blocks in `channel_recv` and answers.
/// Returns the average cycles of each. On several CPUs the two processes
/// may run on different CPUs (the wake-up then crosses CPUs).
pub fn ipc_latency() -> Result<(u64, u64), &'static str> {
    let image = |program| {
        build_test_elf(
            &[
                (0x40_0000, RX, test_program(program), 0x1000),
                (0x40_1000, RW, &[], 0x1000),
            ],
            0x40_0000,
        )
    };
    let (a, b) = super::channel::selftest_pair().ok_or("no channel")?;
    let pong = super::spawn::spawn_test_from_kernel(
        &image(TestProgram::Pong),
        alloc::vec![
            (Object::Console, super::CONSOLE_RIGHTS),
            (Object::Channel(b), super::channel::RIGHTS)
        ],
    )
    .map_err(|_| "could not start the pong process")?;
    let ping = super::spawn::spawn_test_from_kernel(
        &image(TestProgram::Ping),
        alloc::vec![
            (Object::Console, super::CONSOLE_RIGHTS),
            (Object::Channel(a), super::channel::RIGHTS)
        ],
    )
    .map_err(|_| "could not start the ping process")?;
    wait_until(
        || ping.status() != Status::Running && pong.status() != Status::Running,
        1_000_000,
    );
    if ping.status() != Status::Exited(20) {
        return Err("the ping process failed a channel call");
    }
    if pong.status() != Status::Exited(22) {
        return Err("the pong process did not end with E_CLOSED");
    }
    let cycles = |i: u64| ping.peek_u64(DATA_BASE + 8 * i).unwrap_or(0) / 1000;
    Ok((cycles(0), cycles(1)))
}

// ---------------------------------------------------------------- 8b ---

/// A static PIE: code at 0 (RX), a data page at 0x1000 (RW) whose first
/// u64 is relocated (R_X86_64_RELATIVE) to `target`, and a read-only page
/// at 0x2000 with the dynamic section and the relocation table.
/// `tweak(&mut bytes)` lets tests break one field.
fn build_test_pie(code: &[u8], target: u64, tweak: impl FnOnce(&mut [u8])) -> alloc::vec::Vec<u8> {
    let mut out = alloc::vec![0u8; 0x4000];
    let mut put = |at: usize, v: &[u8]| {
        if let Some(d) = out.get_mut(at..at + v.len()) {
            d.copy_from_slice(v);
        }
    };
    put(0, b"\x7fELF");
    put(4, &[2, 1, 1]);
    put(16, &3u16.to_le_bytes()); // ET_DYN
    put(18, &62u16.to_le_bytes());
    put(20, &1u32.to_le_bytes());
    put(24, &0u64.to_le_bytes()); // entry = image start
    put(32, &64u64.to_le_bytes());
    put(52, &64u16.to_le_bytes());
    put(54, &56u16.to_le_bytes());
    put(56, &4u16.to_le_bytes());
    // (type, flags, offset, vaddr, filesz, memsz)
    let phdrs: [(u32, u32, u64, u64, u64, u64); 4] = [
        (1, RX, 0x1000, 0x0000, code.len() as u64, 0x1000),
        (1, RW, 0x2000, 0x1000, 8, 0x1000),
        (1, R_ONLY, 0x3000, 0x2000, 0x200, 0x1000),
        (2, R_ONLY, 0x3000, 0x2000, 64, 64), // PT_DYNAMIC
    ];
    for (i, (ty, fl, off, va, fsz, msz)) in phdrs.iter().enumerate() {
        let ph = 64 + i * 56;
        put(ph, &ty.to_le_bytes());
        put(ph + 4, &fl.to_le_bytes());
        put(ph + 8, &off.to_le_bytes());
        put(ph + 16, &va.to_le_bytes());
        put(ph + 32, &fsz.to_le_bytes());
        put(ph + 40, &msz.to_le_bytes());
        put(ph + 48, &4096u64.to_le_bytes());
    }
    put(0x1000, code);
    // Dynamic section: DT_RELA = 0x2100, DT_RELASZ = 24, DT_RELAENT = 24.
    let dynamic: [(u64, u64); 4] = [(7, 0x2100), (8, 24), (9, 24), (0, 0)];
    for (i, (tag, val)) in dynamic.iter().enumerate() {
        put(0x3000 + i * 16, &tag.to_le_bytes());
        put(0x3000 + i * 16 + 8, &val.to_le_bytes());
    }
    // One RELATIVE relocation: *(base + 0x1000) = base + target.
    put(0x3100, &0x1000u64.to_le_bytes());
    put(0x3108, &8u64.to_le_bytes());
    put(0x3110, &target.to_le_bytes());
    tweak(&mut out);
    out
}

const R_ONLY: u32 = 4;

/// ASLR: a static PIE runs at a random base with its relocation applied
/// (checked by the program itself in ring 3); two runs get different
/// bases and stacks; malformed or unsupported relocations are refused.
pub fn aslr() -> Result<(), &'static str> {
    use crate::arch::x86_64::usermode::pie_target_offset;
    let code = test_program(TestProgram::Pie);
    let target = pie_target_offset();
    let good = build_test_pie(code, target, |_| {});
    let image = Image::parse(&good).map_err(|_| "a valid static PIE was refused")?;
    if !image.is_pie() {
        return Err("an ET_DYN image was not treated as a PIE");
    }
    let run = || {
        super::spawn::spawn_test_from_kernel(
            &good,
            alloc::vec![(Object::Console, super::CONSOLE_RIGHTS)],
        )
        .map_err(|_| "could not start the PIE")
    };
    let a = run()?;
    let b = run()?;
    wait_until(
        || a.status() != Status::Running && b.status() != Status::Running,
        1_000_000,
    );
    if a.status() != Status::Exited(1) || b.status() != Status::Exited(1) {
        return Err("the PIE's relocation was not applied at its load base");
    }
    let (base_a, stack_a) = a.layout();
    let (base_b, stack_b) = b.layout();
    let in_window = |base: u64| {
        (super::elf::PIE_BASE_MIN..super::elf::PIE_BASE_MIN + super::elf::PIE_BASE_PAGES * 4096)
            .contains(&base)
            && base % 4096 == 0
    };
    if !in_window(base_a) || !in_window(base_b) {
        return Err("a PIE base outside the ASLR window");
    }
    // 2^24 bases and 2^16 stack slides: both equal means ASLR is off (one
    // equal pair alone happens by chance, ~1 in 65 536 for the stack).
    if base_a == base_b && stack_a == stack_b {
        return Err("two processes got the same base or stack (no ASLR)");
    }
    drop((a, b));

    let refused = |img: &[u8], why| match Image::parse(img) {
        Err(ElfError::BadRelocation) => Ok(()),
        _ => Err(why),
    };
    refused(
        &build_test_pie(code, target, |b| b[0x3108] = 1),
        "a non-RELATIVE relocation (R_X86_64_64) was accepted",
    )?;
    refused(
        &build_test_pie(code, target, |b| {
            b[0x3100..0x3108].copy_from_slice(&0x10u64.to_le_bytes())
        }),
        "a relocation into code (text relocation) was accepted",
    )?;
    refused(
        &build_test_pie(code, target, |b| b[0x3000] = 1),
        "a PIE needing a shared library (DT_NEEDED) was accepted",
    )?;
    refused(
        &build_test_pie(code, target, |b| b[0x3028] = 16),
        "a bad DT_RELAENT was accepted",
    )?;
    for (tweak, why) in [
        (
            |b: &mut [u8]| b[0x3018] = 25,
            "a DT_RELASZ not a multiple of 24 was accepted",
        ),
        (
            |b: &mut [u8]| b[0x3100] = 1,
            "a misaligned relocation was accepted",
        ),
        (
            |b: &mut [u8]| b[0x3101] = 0x20,
            "a relocation into read-only data was accepted",
        ),
        (
            |b: &mut [u8]| b[0x3000] = 23,
            "a PLT relocation table (DT_JMPREL) was accepted",
        ),
        (
            |b: &mut [u8]| b[0x3000] = 36,
            "packed RELR relocations were accepted unapplied",
        ),
        (
            |b: &mut [u8]| b[0x3000] = 17,
            "REL relocations were accepted unapplied",
        ),
    ] as [(fn(&mut [u8]), &str); 6]
    {
        refused(&build_test_pie(code, target, tweak), why)?;
    }
    // PT_DYNAMIC in a fixed-address executable stays refused: make it the
    // first program header so nothing else is checked before it.
    let exec_dyn = build_test_pie(code, target, |b| {
        b[16] = 2;
        let (first, rest) = b.split_at_mut(64 + 56);
        first[64..].swap_with_slice(&mut rest[2 * 56..3 * 56]);
    });
    if Image::parse(&exec_dyn).err() != Some(ElfError::Dynamic) {
        return Err("PT_DYNAMIC in an ET_EXEC image was accepted");
    }
    Ok(())
}

// ---------------------------------------------------------------- 9c ---

/// Several user processes at once with APs scheduling (Phase 9c): eight
/// static PIEs (the 8b test program, which checks its own relocation in
/// ring 3) must all exit with status 1. Returns how many switches to a user
/// thread happened on APs meanwhile (to show user code ran there).
pub fn smp_user() -> Result<u64, &'static str> {
    use crate::arch::x86_64::gdt::MAX_CPUS;
    use crate::arch::x86_64::usermode::pie_target_offset;
    const PROCESSES: usize = 8;
    let ap_runs = || (1..MAX_CPUS).map(sched::user_runs).sum::<u64>();
    let before = ap_runs();
    let good = build_test_pie(test_program(TestProgram::Pie), pie_target_offset(), |_| {});
    let mut running = alloc::vec::Vec::new();
    for _ in 0..PROCESSES {
        let p = super::spawn::spawn_test_from_kernel(
            &good,
            alloc::vec![(Object::Console, super::CONSOLE_RIGHTS)],
        )
        .map_err(|_| "could not start a PIE")?;
        running.push(p);
    }
    let start = cpu::rdtsc();
    while running.iter().any(|p| p.status() == Status::Running) {
        if cpu::rdtsc().wrapping_sub(start) > 20_000_000_000 {
            return Err("a user process never finished");
        }
        sched::yield_now();
    }
    if running.iter().any(|p| p.status() != Status::Exited(1)) {
        return Err("a user process on several CPUs exited with the wrong status");
    }
    Ok(ap_runs().saturating_sub(before))
}
