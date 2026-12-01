//! Entering ring 3 and per-thread user FPU/SSE state (Phase 6b, D-060).
//!
//! **First entry.** A user thread starts as a kernel thread whose entry
//! function calls [`enter_user`]. It builds the frame `iretq` expects
//! (SS, RSP, RFLAGS, CS, RIP), **zeroes every general-purpose register**
//! (so no kernel value leaks into user space), switches GS to the user
//! base with `swapgs`, and executes `iretq`. Interrupts are disabled from
//! the moment the frame is built until `iretq` atomically sets IF again:
//! no interrupt can arrive with the GS bases half swapped.
//!
//! RFLAGS for user code: only IF (interrupts on, so the timer can preempt
//! it) and the always-one bit 1. IOPL = 0 (no `in`/`out`/`cli`), no TF, no
//! NT, no AC.
//!
//! **Later entries** happen through `iretq` at the end of `trap_common`:
//! user code is interrupted (timer, fault) and resumed from its saved
//! trap frame.
//!
//! **FPU/SSE.** The kernel never uses them (soft-float target), so the
//! registers always hold *some user thread's* state. The scheduler saves it
//! with `fxsave64` when a user thread stops running and restores the next
//! user thread's with `fxrstor64`; a new thread starts from the
//! architectural initial state. Without this, one process could read
//! another's XMM registers (passwords, keys) after a context switch.

use core::arch::{asm, global_asm};

use super::gdt::{USER_CS, USER_DS};

/// RFLAGS for user code: IF (bit 9) and the reserved bit 1.
const USER_RFLAGS: u64 = 0x202;

global_asm!(
    r#"
.section .text
.global kitty_enter_user
// rdi = user RIP, rsi = user RSP. Never returns.
kitty_enter_user:
    cli
    push {user_ds}
    push rsi
    push {rflags}
    push {user_cs}
    push rdi
    xor eax, eax
    xor ebx, ebx
    xor ecx, ecx
    xor edx, edx
    xor esi, esi
    xor edi, edi
    xor ebp, ebp
    xor r8d, r8d
    xor r9d, r9d
    xor r10d, r10d
    xor r11d, r11d
    xor r12d, r12d
    xor r13d, r13d
    xor r14d, r14d
    xor r15d, r15d
    swapgs
    iretq
"#,
    user_ds = const USER_DS as u64,
    user_cs = const USER_CS as u64,
    rflags = const USER_RFLAGS,
);

unsafe extern "C" {
    fn kitty_enter_user(rip: u64, rsp: u64) -> !;
}

/// Leaves the kernel and starts running user code at `rip` with stack
/// `rsp`, in the address space currently loaded in CR3.
///
/// # Safety
/// - CR3 must be the address space of the current thread's process, and
///   `TSS.RSP0` the top of the current thread's kernel stack (the scheduler
///   sets both before running a user thread).
/// - `rip` and `rsp` must be user-half addresses (the CPU would happily
///   `iretq` to kernel addresses with CPL 3; they would just fault, but the
///   caller must not rely on that).
/// - Nothing on the current kernel stack may be needed again: the next
///   trap from ring 3 starts again at the top of the stack.
pub unsafe fn enter_user(rip: u64, rsp: u64) -> ! {
    // SAFETY: forwarded from the caller's contract.
    unsafe { kitty_enter_user(rip, rsp) }
}

/// Makes DS/ES/FS/GS null before a user thread runs, so a selector that
/// another process loaded (say `mov fs, 0x1b`) cannot be seen by this one.
/// The 64-bit user ABI does not use them; FS/GS bases stay 0 for user
/// space. Cheap in the common case (all already null). If GS has to be
/// reloaded, the kernel GS base is restored right after (loading a GS
/// selector may clear the base the kernel is using).
pub fn reset_user_selectors() {
    let (ds, es, fs, gs): (u16, u16, u16, u16);
    // SAFETY: reading segment selectors has no side effects.
    unsafe {
        asm!(
            "mov {0:x}, ds",
            "mov {1:x}, es",
            "mov {2:x}, fs",
            "mov {3:x}, gs",
            out(reg) ds, out(reg) es, out(reg) fs, out(reg) gs,
            options(nomem, nostack, preserves_flags),
        );
    }
    if ds | es | fs != 0 {
        // SAFETY: loading the null selector into DS/ES/FS is always valid in
        // 64-bit mode (data segments are not used for addressing), and the
        // kernel never relies on their values or on the FS base.
        unsafe {
            asm!(
                "mov ds, {0:x}",
                "mov es, {0:x}",
                "mov fs, {0:x}",
                in(reg) 0u16,
                options(nomem, nostack, preserves_flags),
            );
        }
    }
    if gs != 0 {
        // SAFETY: as above for GS; no GS-relative access happens between
        // this and the base being restored on the next line.
        unsafe { asm!("mov gs, {0:x}", in(reg) 0u16, options(nomem, nostack, preserves_flags)) };
        // SAFETY: the per-CPU block is a 'static; this restores exactly the
        // bases `gdt::init` installed (kernel block, user base 0).
        unsafe { super::cpu::set_gs_bases(super::gdt::percpu_address()) };
    }
}

/// Saved x87/MMX/SSE state of one user thread (`fxsave64` format).
#[repr(C, align(16))]
pub struct FpuState([u8; 512]);

impl FpuState {
    /// The architectural initial state (what `fninit` + default MXCSR
    /// give): FCW = 0x037F (all x87 exceptions masked, 64-bit precision),
    /// MXCSR = 0x1F80 (all SSE exceptions masked, round to nearest), every
    /// register zero and every x87 slot empty.
    pub fn initial() -> Self {
        let mut bytes = [0u8; 512];
        bytes[0..2].copy_from_slice(&0x037Fu16.to_le_bytes());
        bytes[24..28].copy_from_slice(&0x1F80u32.to_le_bytes());
        Self(bytes)
    }
}

/// Saves the live FPU/SSE registers into `state`.
pub fn fpu_save(state: &mut FpuState) {
    // SAFETY: `state` is a valid, 16-byte aligned, exclusively borrowed
    // 512-byte buffer, exactly what `fxsave64` writes. CR4.OSFXSR is set
    // (`cpu::enable_user_sse`) before any user thread exists.
    unsafe {
        asm!("fxsave64 [{}]", in(reg) state.0.as_mut_ptr(), options(nostack, preserves_flags))
    };
}

/// Loads the FPU/SSE registers from `state`.
pub fn fpu_restore(state: &FpuState) {
    // SAFETY: `state` is a valid, aligned 512-byte image produced by
    // `fxsave64` or `FpuState::initial` (whose reserved MXCSR bits are 0,
    // so `fxrstor64` cannot #GP); it only changes FPU/SSE registers, which
    // the kernel never uses.
    unsafe {
        asm!("fxrstor64 [{}]", in(reg) state.0.as_ptr(), options(nostack, preserves_flags, readonly))
    };
}

// ---------------------------------------------------------------------------
// Tiny user programs for the Phase 6b self-tests (`proc::selftest`). They
// are only *data* for the kernel: copied into a fresh user page and run in
// ring 3. Each is position-independent; the data page sits right after the
// code page (`DATA` below), the stack is wherever the loader put it.

/// User address of the test programs' data page (code page + 4 KiB).
pub const TEST_DATA: u64 = 0x0040_1000;

global_asm!(
    r#"
.section .rodata.kitty_user_tests, "a"
.balign 16

// Reads address 0: #PF (the first 1 MiB is never mapped).
.global kitty_ut_null_start
kitty_ut_null_start:
    xor eax, eax
    mov rax, qword ptr [rax]
    ud2
.global kitty_ut_null_end
kitty_ut_null_end:

// Reads the first byte of the kernel half: #PF (present but supervisor).
.global kitty_ut_kread_start
kitty_ut_kread_start:
    movabs rax, 0xFFFF800000000000
    mov rax, qword ptr [rax]
    ud2
.global kitty_ut_kread_end
kitty_ut_kread_end:

// `sgdt` would leak the GDT address: with UMIP it is #GP. (Without UMIP
// it succeeds and `ud2` gives #UD instead.)
.global kitty_ut_sgdt_start
kitty_ut_sgdt_start:
    sub rsp, 16
    sgdt [rsp]
    ud2
.global kitty_ut_sgdt_end
kitty_ut_sgdt_end:

// `cli` in ring 3 with IOPL 0: #GP.
.global kitty_ut_cli_start
kitty_ut_cli_start:
    cli
    ud2
.global kitty_ut_cli_end
kitty_ut_cli_end:

// Port I/O in ring 3 (keyboard port): #GP (IOPL 0, no I/O bitmap).
.global kitty_ut_io_start
kitty_ut_io_start:
    in al, 0x60
    ud2
.global kitty_ut_io_end
kitty_ut_io_end:

// `int3` goes through an IDT gate with DPL 0: #GP, not #BP (D-026).
.global kitty_ut_int3_start
kitty_ut_int3_start:
    int3
    ud2
.global kitty_ut_int3_end
kitty_ut_int3_end:

// ORs every general-purpose register, xmm0-xmm2 and the DS/ES/FS/GS
// selectors together and stores the
// result at DATA (must be 0: nothing leaked from the kernel or from
// another process), then counts forever at DATA + 8.
.global kitty_ut_clean_start
kitty_ut_clean_start:
    or rax, rbx
    or rax, rcx
    or rax, rdx
    or rax, rsi
    or rax, rdi
    or rax, rbp
    or rax, r8
    or rax, r9
    or rax, r10
    or rax, r11
    or rax, r12
    or rax, r13
    or rax, r14
    or rax, r15
    movq rcx, xmm0
    or rax, rcx
    movq rcx, xmm1
    or rax, rcx
    movq rcx, xmm2
    or rax, rcx
    mov ecx, ds
    or rax, rcx
    mov ecx, es
    or rax, rcx
    mov ecx, fs
    or rax, rcx
    mov ecx, gs
    or rax, rcx
    mov rdx, 0x401000
    mov qword ptr [rdx], rax
3:
    inc qword ptr [rdx + 8]
    jmp 3b
.global kitty_ut_clean_end
kitty_ut_clean_end:

// Fills xmm0-xmm2 with a secret pattern, loads the user data selector into
// DS/ES/FS/GS, and counts forever at DATA + 8.
// Used to check that the pattern never reaches another process.
.global kitty_ut_secret_start
kitty_ut_secret_start:
    movabs rax, 0x5EC12E7C0FFEE000
    movq xmm0, rax
    movq xmm1, rax
    movq xmm2, rax
    mov eax, 0x1b
    mov ds, eax
    mov es, eax
    mov fs, eax
    mov gs, eax
    mov rdx, 0x401000
4:
    inc qword ptr [rdx + 8]
    jmp 4b
.global kitty_ut_secret_end
kitty_ut_secret_end:

// Phase 6c: exercises every system call and its error paths. Results go
// to DATA + 8*i (see `proc::selftest`); then exit(42).
.global kitty_ut_syscalls_start
kitty_ut_syscalls_start:
    mov r12, 0x401000
    // [0] console_write(0, msg, len) = len
    mov eax, 5
    xor edi, edi
    lea rsi, [rip + 90f]
    mov edx, 37 // length of the message at 90:
    syscall
    mov [r12 + 0], rax
    // [1] console_write(0, kernel address, 8) = E_FAULT
    mov eax, 5
    xor edi, edi
    movabs rsi, 0xFFFF800000000000
    mov edx, 8
    syscall
    mov [r12 + 8], rax
    // [2] console_write(0, msg, 5000) = E_TOOBIG
    mov eax, 5
    xor edi, edi
    lea rsi, [rip + 90f]
    mov edx, 5000
    syscall
    mov [r12 + 16], rax
    // [3] console_write(7, msg, 1) = E_BADHANDLE
    mov eax, 5
    mov edi, 7
    lea rsi, [rip + 90f]
    mov edx, 1
    syscall
    mov [r12 + 24], rax
    // [4] handle_dup(0, READ) = h2
    mov eax, 3
    xor edi, edi
    mov esi, 1
    syscall
    mov [r12 + 32], rax
    mov r13, rax
    // [5] console_write(h2, msg, 1) = E_PERM (no WRITE)
    mov eax, 5
    mov rdi, r13
    lea rsi, [rip + 90f]
    mov edx, 1
    syscall
    mov [r12 + 40], rax
    // [6] handle_info(h2) = (1 << 32) | READ
    mov eax, 4
    mov rdi, r13
    syscall
    mov [r12 + 48], rax
    // [7] handle_close(h2) = 0
    mov eax, 2
    mov rdi, r13
    syscall
    mov [r12 + 56], rax
    // [8] handle_close(h2) again = E_BADHANDLE
    mov eax, 2
    mov rdi, r13
    syscall
    mov [r12 + 64], rax
    // [9] handle_dup(0, undefined right bit 6) = E_INVAL
    mov eax, 3
    xor edi, edi
    mov esi, 0x40
    syscall
    mov [r12 + 72], rax
    // [10] handle_dup(0, MAP) = E_PERM (rights would grow)
    mov eax, 3
    xor edi, edi
    mov esi, 4
    syscall
    mov [r12 + 80], rax
    // [11] unknown call 999 = E_NOSYS
    mov eax, 999
    syscall
    mov [r12 + 88], rax
    // [12] console_read(0, DATA + 0x800, 64) = bytes
    mov eax, 6
    xor edi, edi
    lea rsi, [r12 + 0x800]
    mov edx, 64
    syscall
    mov [r12 + 96], rax
    // [13] TSC cycles for 1000 null system calls
    rdtsc
    shl rdx, 32
    or rax, rdx
    mov r14, rax
    mov r15d, 1000
5:
    mov eax, 999
    syscall
    dec r15d
    jnz 5b
    rdtsc
    shl rdx, 32
    or rax, rdx
    sub rax, r14
    mov [r12 + 104], rax
    // [14] registers survive a system call (r12-r14 callee data, rbx)
    mov rbx, 0x1234
    mov eax, 1
    syscall
    mov [r12 + 112], rbx
    // exit(42)
    mov eax, 0
    mov edi, 42
    syscall
    ud2
90:
    .ascii "[user] hello from ring 3 via syscall\n"
91:
.global kitty_ut_syscalls_end
kitty_ut_syscalls_end:

// Phase 6d: a whole ELF image's code. Writes a line, checks that its stack
// (64 KiB, mapped by the loader) and its .bss are usable, then exit(7).
.global kitty_ut_elf_start
kitty_ut_elf_start:
    mov eax, 5
    xor edi, edi
    lea rsi, [rip + 92f]
    mov edx, 24 // length of the message at 92:
    syscall
    // touch near the bottom of the 64 KiB stack (the initial RSP may sit
    // up to 4 KiB below the top: ASLR, Phase 8b)
    mov qword ptr [rsp - 0xF000], 1
    // .bss (second segment, zero-filled)
    mov rdx, 0x402000
    mov rcx, qword ptr [rdx]
    mov edi, 7
    add rdi, rcx
    mov eax, 0
    syscall
    ud2
92:
    .ascii "[user] ELF image loaded\n"
.global kitty_ut_elf_end
kitty_ut_elf_end:

// Phase 6e: reads input events through handle 1 (INPUT), twice, tries to
// duplicate it, then exit(5). Results at DATA (+0 n1, +8 n2, +16 dup);
// events at DATA + 0x100 and DATA + 0x400.
.global kitty_ut_input_start
kitty_ut_input_start:
    mov r12, 0x401000
    mov eax, 13
    mov edi, 1
    lea rsi, [r12 + 0x100]
    mov edx, 8
    syscall
    mov [r12 + 0], rax
    mov eax, 13
    mov edi, 1
    lea rsi, [r12 + 0x400]
    mov edx, 8
    syscall
    mov [r12 + 8], rax
    mov eax, 3
    mov edi, 1
    mov esi, 1
    syscall
    mov [r12 + 16], rax
    mov eax, 0
    mov edi, 5
    syscall
    ud2
.global kitty_ut_input_end
kitty_ut_input_end:

// Phase 8a: random_fill twice (32 bytes each), once with a kernel pointer,
// once with length 0. Results at DATA (+0, +8, +16, +24); bytes at
// DATA + 0x100 and DATA + 0x200. Then exit(8).
// Phase 12a, writer: handle 1 is a 2-page MEMORY with every right.
// Results at DATA + 8*i (see `proc::selftest::shared_memory`); writes
// 0x5348415245440001 / ...02 to its two pages. Then exit(9).
.global kitty_ut_shmw_start
kitty_ut_shmw_start:
    mov r12, 0x401000
    mov eax, 18
    mov edi, 1
    syscall
    mov [r12 + 0], rax
    mov eax, 16
    mov edi, 1
    mov esi, 2
    syscall
    mov [r12 + 8], rax
    mov eax, 16
    mov edi, 1
    mov esi, 1
    syscall
    mov [r12 + 16], rax
    mov r13, rax
    test rax, rax
    js 2f
    movabs rax, 0x5348415245440001
    mov [r13], rax
    movabs rax, 0x5348415245440002
    mov [r13 + 4096], rax
2:
    mov eax, 4
    mov edi, 1
    syscall
    mov [r12 + 24], rax
    mov eax, 15
    xor edi, edi
    syscall
    mov [r12 + 32], rax
    mov eax, 15
    mov edi, 0x2000000
    syscall
    mov [r12 + 40], rax
    mov eax, 15
    mov edi, 100
    syscall
    mov [r12 + 48], rax
    mov r14, rax
    mov eax, 16
    mov rdi, r14
    mov esi, 1
    syscall
    mov [r12 + 56], rax
    mov r15, rax
    test rax, rax
    js 3f
    mov qword ptr [r15], 1
3:
    mov eax, 17
    mov rdi, r15
    syscall
    mov [r12 + 64], rax
    mov eax, 17
    mov rdi, r15
    syscall
    mov [r12 + 72], rax
    mov eax, 16
    xor edi, edi
    xor esi, esi
    syscall
    mov [r12 + 80], rax
    mov eax, 18
    xor edi, edi
    syscall
    mov [r12 + 88], rax
    mov eax, 3
    mov edi, 1
    mov esi, 5
    syscall
    mov [r12 + 96], rax
    mov rdi, rax
    mov eax, 16
    mov esi, 1
    syscall
    mov [r12 + 104], rax
    mov [r12 + 112], r13
    mov eax, 0
    mov edi, 9
    syscall
    ud2
.global kitty_ut_shmw_end
kitty_ut_shmw_end:

// Phase 12a, reader: handle 1 is the same MEMORY with READ + MAP only.
// A writable map must fail, a read-only one works and shows the writer's
// data, and a store into it must fault (#PF).
.global kitty_ut_shmr_start
kitty_ut_shmr_start:
    mov r12, 0x401000
    mov eax, 16
    mov edi, 1
    mov esi, 1
    syscall
    mov [r12 + 0], rax
    mov eax, 16
    mov edi, 1
    xor esi, esi
    syscall
    mov [r12 + 8], rax
    mov r13, rax
    test rax, rax
    js 2f
    mov rax, [r13]
    mov [r12 + 16], rax
    mov rax, [r13 + 4096]
    mov [r12 + 24], rax
    mov qword ptr [r13], 0
2:
    mov eax, 0
    mov edi, 10
    syscall
    ud2
.global kitty_ut_shmr_end
kitty_ut_shmr_end:

// Phase 12b, one process: every channel rule (see
// `proc::selftest::channels`). Results at DATA + 8*i, then exit(11).
.global kitty_ut_chan_start
kitty_ut_chan_start:
    mov r12, 0x401000
    mov eax, 19
    syscall
    mov [r12 + 0], rax
    mov r13d, eax
    mov r14, rax
    shr r14, 32
    mov eax, 15
    mov edi, 4096
    syscall
    mov [r12 + 8], rax
    mov rbx, rax
    mov dword ptr [r12 + 0x200], 0x6c6c6568
    mov byte ptr [r12 + 0x204], 0x6f
    mov [r12 + 0x300], ebx
    mov dword ptr [r12 + 0x304], 5
    mov eax, 20
    mov rdi, r13
    lea rsi, [r12 + 0x200]
    mov edx, 5
    lea r10, [r12 + 0x300]
    mov r8d, 1
    syscall
    mov [r12 + 16], rax
    mov eax, 18
    mov rdi, rbx
    syscall
    mov [r12 + 24], rax
    mov eax, 21
    mov rdi, r14
    lea rsi, [r12 + 0x400]
    mov edx, 64
    lea r10, [r12 + 0x500]
    mov r8d, 8
    mov r9d, 1
    syscall
    mov [r12 + 32], rax
    mov eax, 4
    mov edi, [r12 + 0x500]
    syscall
    mov [r12 + 40], rax
    mov eax, 21
    mov rdi, r14
    lea rsi, [r12 + 0x400]
    mov edx, 64
    lea r10, [r12 + 0x500]
    mov r8d, 8
    mov r9d, 1
    syscall
    mov [r12 + 48], rax
    mov dword ptr [r12 + 0x310], 0
    mov dword ptr [r12 + 0x314], 5
    mov eax, 20
    mov rdi, r13
    lea rsi, [r12 + 0x200]
    mov edx, 1
    lea r10, [r12 + 0x310]
    mov r8d, 1
    syscall
    mov [r12 + 56], rax
    mov eax, 4
    xor edi, edi
    syscall
    mov [r12 + 64], rax
    mov [r12 + 0x320], r14d
    mov dword ptr [r12 + 0x324], 1
    mov eax, 20
    mov rdi, r13
    lea rsi, [r12 + 0x200]
    mov edx, 1
    lea r10, [r12 + 0x320]
    mov r8d, 1
    syscall
    mov [r12 + 72], rax
    mov eax, 20
    mov rdi, r13
    lea rsi, [r12 + 0x200]
    mov edx, 513
    xor r10d, r10d
    xor r8d, r8d
    syscall
    mov [r12 + 80], rax
    xor r15d, r15d
2:
    mov eax, 20
    mov rdi, r13
    lea rsi, [r12 + 0x200]
    mov edx, 1
    xor r10d, r10d
    xor r8d, r8d
    syscall
    test rax, rax
    jnz 3f
    inc r15
    cmp r15, 64
    jb 2b
3:
    mov [r12 + 88], rax
    mov [r12 + 96], r15
    mov eax, 21
    mov rdi, r14
    lea rsi, [r12 + 0x400]
    xor edx, edx
    lea r10, [r12 + 0x500]
    mov r8d, 8
    mov r9d, 1
    syscall
    mov [r12 + 104], rax
    mov eax, 2
    mov rdi, r13
    syscall
    mov [r12 + 112], rax
    mov eax, 21
    mov rdi, r14
    lea rsi, [r12 + 0x400]
    mov edx, 64
    lea r10, [r12 + 0x500]
    mov r8d, 8
    mov r9d, 1
    syscall
    mov [r12 + 120], rax
    mov eax, 2
    mov rdi, r14
    syscall
    mov [r12 + 128], rax
    mov eax, 19
    syscall
    mov r13d, eax
    mov r14, rax
    shr r14, 32
    mov eax, 2
    mov rdi, r13
    syscall
    mov eax, 21
    mov rdi, r14
    lea rsi, [r12 + 0x400]
    mov edx, 64
    lea r10, [r12 + 0x500]
    mov r8d, 8
    mov r9d, 1
    syscall
    mov [r12 + 136], rax
    mov eax, 20
    mov rdi, r14
    lea rsi, [r12 + 0x200]
    mov edx, 1
    xor r10d, r10d
    xor r8d, r8d
    syscall
    mov [r12 + 144], rax
    // Cycles and chains (security review of 12b).
    mov eax, 19
    syscall
    mov [r12 + 1536], eax
    shr rax, 32
    mov [r12 + 1544], eax
    mov eax, 19
    syscall
    mov [r12 + 1552], eax
    shr rax, 32
    mov [r12 + 1560], eax
    mov eax, 20
    mov edi, [r12 + 1552]
    lea rsi, [r12 + 0x200]
    mov edx, 1
    xor r10d, r10d
    mov r8d, 0
    syscall
    mov [r12 + 152], rax
    mov eax, [r12 + 1560]
    mov [r12 + 1792], eax
    mov dword ptr [r12 + 1796], 11
    mov eax, 20
    mov edi, [r12 + 1536]
    lea rsi, [r12 + 0x200]
    mov edx, 1
    lea r10, [r12 + 1792]
    mov r8d, 1
    syscall
    mov [r12 + 160], rax
    mov eax, 19
    syscall
    mov [r12 + 1568], eax
    shr rax, 32
    mov [r12 + 1576], eax
    mov eax, [r12 + 1568]
    mov [r12 + 1808], eax
    mov dword ptr [r12 + 1812], 11
    mov eax, 20
    mov edi, [r12 + 1552]
    lea rsi, [r12 + 0x200]
    mov edx, 1
    lea r10, [r12 + 1808]
    mov r8d, 1
    syscall
    mov [r12 + 168], rax
    mov eax, 19
    syscall
    mov [r12 + 1584], eax
    shr rax, 32
    mov [r12 + 1592], eax
    mov eax, 20
    mov edi, [r12 + 1584]
    lea rsi, [r12 + 0x200]
    mov edx, 1
    lea r10, [r12 + 1808]
    mov r8d, 1
    syscall
    mov [r12 + 176], rax
    mov eax, [r12 + 1592]
    mov [r12 + 1824], eax
    mov dword ptr [r12 + 1828], 11
    mov eax, 20
    mov edi, [r12 + 1536]
    lea rsi, [r12 + 0x200]
    mov edx, 1
    lea r10, [r12 + 1824]
    mov r8d, 1
    syscall
    mov [r12 + 184], rax
    mov eax, 2
    mov edi, [r12 + 0x608]
    syscall
    mov [r12 + 192], rax
    mov eax, 0
    mov edi, 11
    syscall
    ud2
.global kitty_ut_chan_end
kitty_ut_chan_end:

// Phase 12b, sender: handle 1 is an endpoint, handle 2 a MEMORY. Writes
// a value into the memory, sends "hi" with handle 2 (READ + MAP), exit(13).
.global kitty_ut_chans_start
kitty_ut_chans_start:
    mov r12, 0x401000
    mov eax, 16
    mov edi, 2
    mov esi, 1
    syscall
    mov [r12 + 0], rax
    test rax, rax
    js 2f
    movabs rcx, 0x4348414E4E454C21
    mov [rax], rcx
2:
    mov word ptr [r12 + 0x200], 0x6968
    mov dword ptr [r12 + 0x300], 2
    mov dword ptr [r12 + 0x304], 5
    mov eax, 20
    mov edi, 1
    lea rsi, [r12 + 0x200]
    mov edx, 2
    lea r10, [r12 + 0x300]
    mov r8d, 1
    syscall
    mov [r12 + 8], rax
    mov eax, 0
    mov edi, 13
    syscall
    ud2
.global kitty_ut_chans_end
kitty_ut_chans_end:

// Phase 12b, receiver: blocks in channel_recv on handle 1, maps the
// MEMORY it gets (read-only) and reads its first u64, exit(12).
.global kitty_ut_chanr_start
kitty_ut_chanr_start:
    mov r12, 0x401000
    mov eax, 21
    mov edi, 1
    lea rsi, [r12 + 0x400]
    mov edx, 64
    lea r10, [r12 + 0x500]
    mov r8d, 8
    xor r9d, r9d
    syscall
    mov [r12 + 0], rax
    mov eax, 16
    mov edi, [r12 + 0x500]
    xor esi, esi
    syscall
    mov [r12 + 8], rax
    test rax, rax
    js 2f
    mov rcx, [rax]
    mov [r12 + 16], rcx
2:
    mov eax, 0
    mov edi, 12
    syscall
    ud2
.global kitty_ut_chanr_end
kitty_ut_chanr_end:

// Phase 12c, ping: handle 1 is an endpoint whose peer runs the pong
// program. [0] TSC cycles of 1000 send + non-blocking recv on a channel of
// its own; [1] TSC cycles of 1000 round trips with the pong (blocking
// recv); [2] the first error, if any. exit(20), or exit(21) on an error.
.global kitty_ut_ping_start
kitty_ut_ping_start:
    mov r12, 0x401000
    mov eax, 19
    syscall
    test rax, rax
    js 9f
    mov r13d, eax
    shr rax, 32
    mov rbx, rax
    rdtsc
    shl rdx, 32
    or rax, rdx
    mov r14, rax
    mov r15d, 1000
2:
    mov eax, 20
    mov rdi, r13
    lea rsi, [r12 + 0x200]
    mov edx, 8
    xor r10d, r10d
    xor r8d, r8d
    syscall
    test rax, rax
    js 9f
    mov eax, 21
    mov rdi, rbx
    lea rsi, [r12 + 0x400]
    mov edx, 64
    lea r10, [r12 + 0x500]
    xor r8d, r8d
    mov r9d, 1
    syscall
    test rax, rax
    js 9f
    dec r15d
    jnz 2b
    rdtsc
    shl rdx, 32
    or rax, rdx
    sub rax, r14
    mov [r12 + 0], rax
    rdtsc
    shl rdx, 32
    or rax, rdx
    mov r14, rax
    mov r15d, 1000
3:
    mov eax, 20
    mov edi, 1
    lea rsi, [r12 + 0x200]
    mov edx, 8
    xor r10d, r10d
    xor r8d, r8d
    syscall
    test rax, rax
    js 9f
    mov eax, 21
    mov edi, 1
    lea rsi, [r12 + 0x400]
    mov edx, 64
    lea r10, [r12 + 0x500]
    xor r8d, r8d
    xor r9d, r9d
    syscall
    test rax, rax
    js 9f
    dec r15d
    jnz 3b
    rdtsc
    shl rdx, 32
    or rax, rdx
    sub rax, r14
    mov [r12 + 8], rax
    mov eax, 0
    mov edi, 20
    syscall
    ud2
9:
    mov [r12 + 16], rax
    mov eax, 0
    mov edi, 21
    syscall
    ud2
.global kitty_ut_ping_end
kitty_ut_ping_end:

// Phase 12c, pong: answers every message on handle 1 until the ping
// closes its end (E_CLOSED), then exit(22); any other error is exit(23).
.global kitty_ut_pong_start
kitty_ut_pong_start:
    mov r12, 0x401000
2:
    mov eax, 21
    mov edi, 1
    lea rsi, [r12 + 0x400]
    mov edx, 64
    lea r10, [r12 + 0x500]
    xor r8d, r8d
    xor r9d, r9d
    syscall
    cmp rax, -14
    je 3f
    test rax, rax
    js 4f
    mov eax, 20
    mov edi, 1
    lea rsi, [r12 + 0x400]
    mov edx, 8
    xor r10d, r10d
    xor r8d, r8d
    syscall
    test rax, rax
    jns 2b
    cmp rax, -14
    je 3f
4:
    mov [r12 + 0], rax
    mov eax, 0
    mov edi, 23
    syscall
    ud2
3:
    mov eax, 0
    mov edi, 22
    syscall
    ud2
.global kitty_ut_pong_end
kitty_ut_pong_end:

// Phase 13 kernel: clock_now and object_wait in one process (see
// `proc::selftest::object_waits`). Results at DATA + 8*i, then exit(14).
.global kitty_ut_wait_start
kitty_ut_wait_start:
    mov r12, 0x401000
    mov eax, 7
    syscall
    mov [r12 + 0], rax
    mov eax, 19
    syscall
    mov [r12 + 1536], eax
    shr rax, 32
    mov [r12 + 1544], eax
    mov eax, [r12 + 1544]
    mov [r12 + 1792], eax
    mov eax, 22
    lea rdi, [r12 + 1792]
    mov esi, 1
    xor edx, edx
    syscall
    mov [r12 + 8], rax
    mov eax, 20
    mov edi, [r12 + 0x600]
    lea rsi, [r12 + 0x200]
    mov edx, 1
    xor r10d, r10d
    xor r8d, r8d
    syscall
    mov eax, 22
    lea rdi, [r12 + 1792]
    mov esi, 1
    xor edx, edx
    syscall
    mov [r12 + 16], rax
    mov eax, [r12 + 1536]
    mov [r12 + 1808], eax
    mov eax, [r12 + 1544]
    mov [r12 + 1812], eax
    mov eax, 22
    lea rdi, [r12 + 1808]
    mov esi, 2
    xor edx, edx
    syscall
    mov [r12 + 24], rax
    mov eax, 19
    syscall
    mov [r12 + 1552], eax
    shr rax, 32
    mov [r12 + 1560], eax
    mov eax, [r12 + 1560]
    mov [r12 + 1824], eax
    mov eax, 7
    syscall
    mov r14, rax
    mov eax, 22
    lea rdi, [r12 + 1824]
    mov esi, 1
    mov rdx, 50
    syscall
    mov [r12 + 32], rax
    mov eax, 7
    syscall
    sub rax, r14
    mov [r12 + 40], rax
    mov dword ptr [r12 + 0x730], 0
    mov eax, 22
    lea rdi, [r12 + 1840]
    mov esi, 1
    xor edx, edx
    syscall
    mov [r12 + 48], rax
    mov eax, 22
    lea rdi, [r12 + 1792]
    mov esi, 33
    xor edx, edx
    syscall
    mov [r12 + 56], rax
    mov dword ptr [r12 + 0x740], 0x7fff
    mov eax, 22
    lea rdi, [r12 + 1856]
    mov esi, 1
    xor edx, edx
    syscall
    mov [r12 + 64], rax
    mov eax, 2
    mov edi, [r12 + 0x610]
    syscall
    mov eax, 22
    lea rdi, [r12 + 1824]
    mov esi, 1
    xor edx, edx
    syscall
    mov [r12 + 72], rax
    // The highest supported bit must survive the syscall return. Fill
    // the first 31 entries with the unready endpoint, then the ready one.
    cld
    lea rdi, [r12 + 0x800]
    mov eax, [r12 + 1536]
    mov ecx, 31
    rep stosd
    mov eax, [r12 + 1544]
    stosd
    mov eax, 22
    lea rdi, [r12 + 0x800]
    mov esi, 32
    xor edx, edx
    syscall
    mov [r12 + 80], rax
    mov eax, 0
    mov edi, 14
    syscall
    ud2
.global kitty_ut_wait_end
kitty_ut_wait_end:

// Phase 13 kernel: blocks in object_wait on handles 1 and 2 forever, then
// exit(30 + mask), or exit(29) on an error.
.global kitty_ut_waiter_start
kitty_ut_waiter_start:
    mov r12, 0x401000
    mov dword ptr [r12 + 0x700], 1
    mov dword ptr [r12 + 0x704], 2
    mov eax, 22
    lea rdi, [r12 + 0x700]
    mov esi, 2
    mov rdx, -1
    syscall
    mov [r12 + 0], rax
    test rax, rax
    js 2f
    lea edi, [eax + 30]
    mov eax, 0
    syscall
    ud2
2:
    mov eax, 0
    mov edi, 29
    syscall
    ud2
.global kitty_ut_waiter_end
kitty_ut_waiter_end:

// Phase 15: audit_read (see `proc::selftest::audit_log`). Handle 0 is
// CONSOLE, 1 an AUDIT reader. Results at DATA + 8*i, records at DATA +
// 0x200, then exit(15).
.global kitty_ut_audit_start
kitty_ut_audit_start:
    mov r12, 0x401000
    // A read-only copy of CONSOLE, then a write through it: E_PERM.
    mov eax, 3
    xor edi, edi
    mov esi, 1
    syscall
    mov [r12 + 16], rax
    mov eax, 5
    mov rdi, [r12 + 16]
    lea rsi, [r12 + 0x100]
    mov edx, 1
    syscall
    mov [r12 + 8], rax
    // A buffer in the user half but not mapped: the copy faults after
    // the records were taken (E_FAULT), so nothing may be consumed.
    mov eax, 23
    mov edi, 1
    mov rsi, 0x70000000
    mov edx, 16
    syscall
    mov [r12 + 32], rax
    // The log through AUDIT: our refused write must still be there.
    mov eax, 23
    mov edi, 1
    lea rsi, [r12 + 0x200]
    mov edx, 16
    syscall
    mov [r12 + 0], rax
    // audit_read on CONSOLE: E_INVAL.
    mov eax, 23
    xor edi, edi
    lea rsi, [r12 + 0x600]
    mov edx, 1
    syscall
    mov [r12 + 24], rax
    mov eax, 0
    mov edi, 15
    syscall
    ud2
.global kitty_ut_audit_end
kitty_ut_audit_end:

.global kitty_ut_random_start
kitty_ut_random_start:
    mov r12, 0x401000
    mov eax, 8
    lea rdi, [r12 + 0x100]
    mov esi, 32
    syscall
    mov [r12 + 0], rax
    mov eax, 8
    lea rdi, [r12 + 0x200]
    mov esi, 32
    syscall
    mov [r12 + 8], rax
    mov eax, 8
    movabs rdi, 0xFFFF800000000000
    mov esi, 32
    syscall
    mov [r12 + 16], rax
    mov eax, 8
    lea rdi, [r12 + 0x300]
    xor esi, esi
    syscall
    mov [r12 + 24], rax
    mov eax, 0
    mov edi, 8
    syscall
    ud2
.global kitty_ut_random_end
kitty_ut_random_end:

// Phase 8b: a static-PIE image. Its data page (image base + 0x1000) holds
// a pointer the loader relocated to `kitty_ut_pie_target`; exit(1) if it
// matches the address computed rip-relatively, else exit(2).
.global kitty_ut_pie_start
kitty_ut_pie_start:
    lea rdx, [rip + kitty_ut_pie_start]
    lea rax, [rip + kitty_ut_pie_target]
    mov rcx, qword ptr [rdx + 0x1000]
    cmp rax, rcx
    jne 7f
    mov eax, 0
    mov edi, 1
    syscall
7:
    mov eax, 0
    mov edi, 2
    syscall
.global kitty_ut_pie_target
kitty_ut_pie_target:
    ud2
.global kitty_ut_pie_end
kitty_ut_pie_end:

// Blocks forever in console_read (to test killing a blocked process).
.global kitty_ut_reader_start
kitty_ut_reader_start:
6:
    mov eax, 6
    xor edi, edi
    mov rsi, 0x401000
    mov edx, 16
    syscall
    jmp 6b
.global kitty_ut_reader_end
kitty_ut_reader_end:
.section .text
"#
);

unsafe extern "C" {
    static kitty_ut_null_start: u8;
    static kitty_ut_null_end: u8;
    static kitty_ut_kread_start: u8;
    static kitty_ut_kread_end: u8;
    static kitty_ut_sgdt_start: u8;
    static kitty_ut_sgdt_end: u8;
    static kitty_ut_cli_start: u8;
    static kitty_ut_cli_end: u8;
    static kitty_ut_io_start: u8;
    static kitty_ut_io_end: u8;
    static kitty_ut_int3_start: u8;
    static kitty_ut_int3_end: u8;
    static kitty_ut_clean_start: u8;
    static kitty_ut_clean_end: u8;
    static kitty_ut_secret_start: u8;
    static kitty_ut_secret_end: u8;
    static kitty_ut_syscalls_start: u8;
    static kitty_ut_syscalls_end: u8;
    static kitty_ut_reader_start: u8;
    static kitty_ut_reader_end: u8;
    static kitty_ut_elf_start: u8;
    static kitty_ut_elf_end: u8;
    static kitty_ut_input_start: u8;
    static kitty_ut_input_end: u8;
    static kitty_ut_random_start: u8;
    static kitty_ut_random_end: u8;
    static kitty_ut_shmw_start: u8;
    static kitty_ut_shmw_end: u8;
    static kitty_ut_shmr_start: u8;
    static kitty_ut_shmr_end: u8;
    static kitty_ut_chan_start: u8;
    static kitty_ut_chan_end: u8;
    static kitty_ut_chans_start: u8;
    static kitty_ut_chans_end: u8;
    static kitty_ut_chanr_start: u8;
    static kitty_ut_chanr_end: u8;
    static kitty_ut_ping_start: u8;
    static kitty_ut_ping_end: u8;
    static kitty_ut_pong_start: u8;
    static kitty_ut_pong_end: u8;
    static kitty_ut_audit_start: u8;
    static kitty_ut_audit_end: u8;
    static kitty_ut_wait_start: u8;
    static kitty_ut_wait_end: u8;
    static kitty_ut_waiter_start: u8;
    static kitty_ut_waiter_end: u8;
    static kitty_ut_pie_start: u8;
    static kitty_ut_pie_target: u8;
    static kitty_ut_pie_end: u8;
}

/// The user test programs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TestProgram {
    /// Null pointer read.
    NullRead,
    /// Read of a kernel-half address.
    KernelRead,
    /// `sgdt` (UMIP).
    Sgdt,
    /// `cli`.
    Cli,
    /// `in al, 0x60`.
    PortIo,
    /// `int3` through a DPL-0 gate.
    Int3,
    /// Register-cleanliness check, then counts.
    Clean,
    /// Fills SSE registers with a secret, then counts.
    Secret,
    /// Every system call and its errors (6c), then `exit(42)`.
    Syscalls,
    /// Blocks in `console_read` forever.
    Reader,
    /// Code of the ELF loader test image (6d): writes, uses its stack and
    /// .bss, `exit(7)`.
    ElfMain,
    /// Reads INPUT events twice through handle 1, tries `dup`, `exit(5)`.
    InputReader,
    /// Calls `random_fill` (good, bad pointer, empty), `exit(8)`.
    Random,
    /// Static-PIE code: checks a relocated pointer, `exit(1)` if right.
    Pie,
    /// Shared memory writer (12a): every `mem_*` call and error, `exit(9)`.
    SharedWriter,
    /// Shared memory reader (12a): read-only mapping, then a store (#PF).
    SharedReader,
    /// Channels in one process (12b): every rule and error, `exit(11)`.
    Channels,
    /// Channel sender (12b): sends a MEMORY handle, `exit(13)`.
    ChannelSender,
    /// Channel receiver (12b): blocks in `channel_recv`, `exit(12)`.
    ChannelReceiver,
    /// IPC latency (12c): 1000 round trips alone and with the pong.
    Ping,
    /// IPC latency (12c): answers every message until the ping closes.
    Pong,
    /// `clock_now` and `object_wait` rules in one process, `exit(14)`.
    Wait,
    /// `audit_read` sees the process's own refused call, `exit(15)`.
    Audit,
    /// Blocks in `object_wait` on handles 1 and 2, `exit(30 + mask)`.
    Waiter,
}

/// Offset of `kitty_ut_pie_target` inside the PIE test program.
pub fn pie_target_offset() -> u64 {
    let start = (&raw const kitty_ut_pie_start).addr();
    let target = (&raw const kitty_ut_pie_target).addr();
    target.saturating_sub(start) as u64
}

/// Machine code of `program`.
pub fn test_program(program: TestProgram) -> &'static [u8] {
    let (start, end) = match program {
        TestProgram::NullRead => (&raw const kitty_ut_null_start, &raw const kitty_ut_null_end),
        TestProgram::KernelRead => (
            &raw const kitty_ut_kread_start,
            &raw const kitty_ut_kread_end,
        ),
        TestProgram::Sgdt => (&raw const kitty_ut_sgdt_start, &raw const kitty_ut_sgdt_end),
        TestProgram::Cli => (&raw const kitty_ut_cli_start, &raw const kitty_ut_cli_end),
        TestProgram::PortIo => (&raw const kitty_ut_io_start, &raw const kitty_ut_io_end),
        TestProgram::Int3 => (&raw const kitty_ut_int3_start, &raw const kitty_ut_int3_end),
        TestProgram::Clean => (
            &raw const kitty_ut_clean_start,
            &raw const kitty_ut_clean_end,
        ),
        TestProgram::Syscalls => (
            &raw const kitty_ut_syscalls_start,
            &raw const kitty_ut_syscalls_end,
        ),
        TestProgram::Reader => (
            &raw const kitty_ut_reader_start,
            &raw const kitty_ut_reader_end,
        ),
        TestProgram::ElfMain => (&raw const kitty_ut_elf_start, &raw const kitty_ut_elf_end),
        TestProgram::InputReader => (
            &raw const kitty_ut_input_start,
            &raw const kitty_ut_input_end,
        ),
        TestProgram::Random => (
            &raw const kitty_ut_random_start,
            &raw const kitty_ut_random_end,
        ),
        TestProgram::Pie => (&raw const kitty_ut_pie_start, &raw const kitty_ut_pie_end),
        TestProgram::SharedWriter => (&raw const kitty_ut_shmw_start, &raw const kitty_ut_shmw_end),
        TestProgram::SharedReader => (&raw const kitty_ut_shmr_start, &raw const kitty_ut_shmr_end),
        TestProgram::Channels => (&raw const kitty_ut_chan_start, &raw const kitty_ut_chan_end),
        TestProgram::ChannelSender => (
            &raw const kitty_ut_chans_start,
            &raw const kitty_ut_chans_end,
        ),
        TestProgram::ChannelReceiver => (
            &raw const kitty_ut_chanr_start,
            &raw const kitty_ut_chanr_end,
        ),
        TestProgram::Ping => (&raw const kitty_ut_ping_start, &raw const kitty_ut_ping_end),
        TestProgram::Pong => (&raw const kitty_ut_pong_start, &raw const kitty_ut_pong_end),
        TestProgram::Wait => (&raw const kitty_ut_wait_start, &raw const kitty_ut_wait_end),
        TestProgram::Audit => (
            &raw const kitty_ut_audit_start,
            &raw const kitty_ut_audit_end,
        ),
        TestProgram::Waiter => (
            &raw const kitty_ut_waiter_start,
            &raw const kitty_ut_waiter_end,
        ),
        TestProgram::Secret => (
            &raw const kitty_ut_secret_start,
            &raw const kitty_ut_secret_end,
        ),
    };
    let len = end.addr().saturating_sub(start.addr());
    // SAFETY: both symbols delimit one program in the read-only section
    // above (start <= end, same section, emitted together), so the range is
    // valid, immutable, initialised bytes for the whole kernel lifetime.
    unsafe { core::slice::from_raw_parts(start, len) }
}
