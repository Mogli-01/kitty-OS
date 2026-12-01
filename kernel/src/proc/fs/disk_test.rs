//! Real ring-3 reads through the process DIR/FILE path, including failures.

use alloc::sync::Arc;
use alloc::vec::Vec;

use crate::proc::handles::{Object, Rights};
use crate::proc::{self, CODE_BASE, DATA_BASE, Process, Status};
use crate::syscall::{errno, nr};

const BUFFER: u64 = DATA_BASE + 0x100;
const PATHS: usize = 0xA00;

struct Program(Vec<u8>);

impl Program {
    fn new() -> Self {
        Self(Vec::new())
    }
    fn mov(&mut self, register: u8, value: u64) {
        self.0
            .extend_from_slice(&[if register < 8 { 0x48 } else { 0x49 }, 0xB8 + register % 8]);
        self.0.extend_from_slice(&value.to_le_bytes());
    }
    fn save(&mut self, slot: u64) {
        self.0.extend_from_slice(&[0x48, 0xA3]);
        self.0
            .extend_from_slice(&(DATA_BASE + slot * 8).to_le_bytes());
    }
    fn call(&mut self, number: u64, args: [u64; 4], slot: u64) {
        for (register, value) in [0, 7, 6, 2, 10]
            .into_iter()
            .zip([number, args[0], args[1], args[2], args[3]])
        {
            self.mov(register, value);
        }
        self.0.extend_from_slice(&[0x0F, 0x05]);
        self.save(slot);
    }
    fn file_call(&mut self, number: u64, register: u8, args: [u64; 3], slot: u64) {
        self.mov(0, number);
        // mov rdi, r12/r13/r14; preserved by the syscall ABI.
        self.0
            .extend_from_slice(&[0x4C, 0x89, 0xC7 + (register - 8) * 8]);
        for (register, value) in [6, 2, 10].into_iter().zip(args) {
            self.mov(register, value);
        }
        self.0.extend_from_slice(&[0x0F, 0x05]);
        self.save(slot);
    }
    fn keep(&mut self, register: u8) {
        // mov r12/r13/r14, rax.
        self.0.extend_from_slice(&[0x49, 0x89, 0xC0 + register % 8]);
    }
    fn finish(mut self, paths: &[&str]) -> Vec<u8> {
        self.call(nr::EXIT, [42, 0, 0, 0], 31);
        assert!(self.0.len() <= PATHS);
        self.0.resize(PATHS, 0);
        for path in paths {
            self.0.extend_from_slice(path.as_bytes());
        }
        self.0
    }
}

fn process(code: &[u8], object: Object, rights: Rights) -> Result<Arc<Process>, &'static str> {
    let process = Process::from_test_image(code).map_err(|_| "cannot create disk process")?;
    process
        .handles()
        .lock()
        .insert(object, rights)
        .map_err(|_| "cannot grant disk handle")?;
    Ok(process)
}

fn wait(process: &Arc<Process>) -> Result<(), &'static str> {
    for _ in 0..1_000_000 {
        if process.status() != Status::Running {
            return if process.status() == Status::Exited(42) {
                Ok(())
            } else {
                Err("disk process faulted")
            };
        }
        crate::sched::yield_now();
    }
    process.kill();
    Err("disk process timed out")
}

pub fn run() -> Result<(), &'static str> {
    let root = super::root_dir().ok_or("no initrd root")?;
    let super::Opened::File(retained) =
        super::open_at(&root, "disk/KITTY.TXT").map_err(|_| "disk file unavailable")?
    else {
        return Err("disk file is a directory");
    };
    let paths = [
        "disk/KITTY.TXT",
        "../x",
        "/disk/KITTY.TXT",
        "disk/MISSING.TXT",
        "disk",
        "KITTY.TXT",
    ];
    let mut at = CODE_BASE + PATHS as u64;
    let positions: Vec<_> = paths
        .iter()
        .map(|path| {
            let old = at;
            at += path.len() as u64;
            old
        })
        .collect();
    let mut code = Program::new();
    code.call(
        nr::OPEN_AT,
        [
            1,
            positions[0],
            paths[0].len() as u64,
            Rights::READ.union(Rights::DUP).union(Rights::EXEC).bits() as u64,
        ],
        0,
    );
    code.keep(12);
    code.file_call(nr::FILE_READ, 12, [BUFFER, 16, 508], 1);
    code.file_call(nr::FILE_READ, 12, [BUFFER + 32, 16, 1028], 2);
    code.call(nr::OPEN_AT, [1, positions[1], paths[1].len() as u64, 1], 3);
    code.call(nr::OPEN_AT, [1, positions[2], paths[2].len() as u64, 1], 4);
    code.call(
        nr::OPEN_AT,
        [
            1,
            positions[0],
            paths[0].len() as u64,
            Rights::WRITE.bits() as u64,
        ],
        5,
    );
    code.call(nr::OPEN_AT, [1, positions[3], paths[3].len() as u64, 1], 6);
    code.call(
        nr::OPEN_AT,
        [
            1,
            positions[4],
            paths[4].len() as u64,
            Rights::READ.bits() as u64,
        ],
        7,
    );
    code.keep(13);
    code.file_call(nr::OPEN_AT, 13, [positions[1], paths[1].len() as u64, 1], 8);
    code.file_call(nr::OPEN_AT, 13, [positions[5], paths[5].len() as u64, 1], 9);
    code.keep(14);
    code.file_call(nr::HANDLE_DUP, 12, [Rights::READ.bits() as u64, 0, 0], 10);
    code.file_call(nr::PROCESS_SPAWN, 12, [0, 0, 0], 17);
    code.call(nr::PROCESS_SPAWN, [5, 0, 0, 0], 18);
    code.file_call(nr::HANDLE_CLOSE, 12, [0, 0, 0], 11);
    code.file_call(nr::FILE_READ, 12, [BUFFER + 32, 8, 0], 12);
    code.call(nr::HANDLE_CLOSE, [1, 0, 0, 0], 13);
    code.file_call(nr::HANDLE_CLOSE, 13, [0, 0, 0], 14);
    code.file_call(nr::FILE_READ, 14, [BUFFER + 32, 8, 1024], 15);
    code.file_call(nr::FILE_READ, 14, [u64::MAX, 8, 0], 16);
    let image = code.finish(&paths);
    let first = process(&image, Object::Dir(Arc::clone(&root)), proc::ROOT_RIGHTS)?;
    let second = process(&image, Object::Dir(root), proc::ROOT_RIGHTS)?;
    proc::start(&first, "disk-user-a").map_err(|_| "cannot start first disk process")?;
    proc::start(&second, "disk-user-b").map_err(|_| "cannot start second disk process")?;
    for process in [&first, &second] {
        wait(process)?;
        let expected = [
            2,
            16,
            0,
            errno::E_INVAL,
            errno::E_INVAL,
            errno::E_PERM,
            errno::E_NOENT,
            3,
            errno::E_INVAL,
            4,
            5,
            0,
            errno::E_BADHANDLE,
            0,
            0,
            4,
            errno::E_FAULT,
            // An unsigned file is refused before the ELF loader (D-084).
            errno::E_BADSIG,
            errno::E_PERM,
        ];
        for (slot, expected) in expected.into_iter().enumerate() {
            if process
                .peek_u64(DATA_BASE + slot as u64 * 8)
                .map(|value| value as i64)
                != Some(expected)
            {
                crate::console::debug_print(format_args!(
                    "[vfs] disk syscall result mismatch at slot {slot}\n"
                ));
                return Err("disk syscall returned the wrong result");
            }
        }
        if process.peek_u64(BUFFER) != Some(u64::from_le_bytes(*b"AAAABBBB"))
            || process.peek_u64(BUFFER + 8) != Some(u64::from_le_bytes(*b"BBBBBBBB"))
            || process.peek_u64(BUFFER + 32) != Some(u64::from_le_bytes(*b"CCCC\0\0\0\0"))
        {
            return Err("disk syscall copied wrong bytes");
        }
    }
    crate::console::debug_print(format_args!(
        "[vfs] disk handles verified in ring 3: two processes, bounds, EOF, rights and paths\n"
    ));

    // A revoked device is an I/O error, not EOF, and must not copy the
    // partly filled kernel buffer into user memory.
    crate::devices::storage::disk()
        .ok_or("cannot find disk after handle tests")?
        .shutdown()
        .map_err(|_| "cannot stop disk after handle tests")?;
    let mut code = Program::new();
    code.call(nr::FILE_READ, [1, BUFFER, 16, 0], 0);
    code.call(nr::PROCESS_SPAWN, [1, 0, 0, 0], 1);
    let image = code.finish(&[]);
    let stale = process(
        &image,
        Object::File(retained),
        Rights::READ.union(Rights::EXEC),
    )?;
    proc::start(&stale, "disk-user-stale").map_err(|_| "cannot start stale disk process")?;
    wait(&stale)?;
    if stale.peek_u64(DATA_BASE).map(|value| value as i64) != Some(errno::E_IO)
        || stale.peek_u64(DATA_BASE + 8).map(|value| value as i64) != Some(errno::E_IO)
        || stale.peek_u64(BUFFER) != Some(0)
    {
        return Err("revoked disk did not return I/O error without a user copy");
    }
    crate::console::debug_print(format_args!(
        "[vfs] revoked disk handle returned E_IO without copying data, DMA freed after reset\n"
    ));
    Ok(())
}
