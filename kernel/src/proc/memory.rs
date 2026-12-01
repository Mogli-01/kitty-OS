//! MEMORY objects: shared memory between processes (Phase 12a, D-074).
//!
//! A process creates an object with `mem_create`, maps it with `mem_map`
//! and passes it on like any handle (`process_spawn` now, channels in
//! 12b). What another process may do with it is what its handle allows:
//! - `MAP` + `READ` to map it at all, plus `WRITE` for a writable mapping;
//!   a read-only handle (`handle_dup` without `WRITE`) only ever gives
//!   read-only pages;
//! - never executable (W^X: shared pages are data).
//!
//! The kernel never reads or trusts what is inside: two processes may
//! write the same page at the same time, and anything built on top
//! (channels, the compositor) copies before checking.
//!
//! A mapping keeps the object alive after its handle is closed, like the
//! pages of a file mapping; `mem_unmap` or the end of the process removes
//! it.

use alloc::sync::Arc;

use super::Process;
use super::handles::{Object, Rights};
use crate::mm::addr::PAGE_SIZE;
use crate::mm::shared::{self, SharedError, SharedMemory};
use crate::security::quota::Resource;
use crate::syscall::errno::{E_BADHANDLE, E_BUSY, E_INVAL, E_NOMEM, E_PERM, E_TOOBIG};

/// Rights of a new MEMORY handle (the creator holds every one).
pub const RIGHTS: Rights = Rights::READ
    .union(Rights::WRITE)
    .union(Rights::MAP)
    .union(Rights::TRANSFER)
    .union(Rights::DUP);
/// `mem_map` flag: a writable mapping (needs `WRITE`).
pub const MAP_WRITE: u64 = 1;

impl Process {
    /// `mem_create(len)`: a new object of `len` bytes rounded up to pages,
    /// zeroed. Returns its handle.
    pub(crate) fn mem_create(&self, len: u64) -> Result<i64, i64> {
        if len == 0 {
            return Err(E_INVAL);
        }
        let pages = len.div_ceil(PAGE_SIZE);
        if pages > shared::MAX_OBJECT_PAGES {
            return Err(E_TOOBIG);
        }
        if !self.handles.lock().has_room() || !super::can_commit(pages) {
            return Err(E_NOMEM);
        }
        // The creator's group pays while the object lives (D-079).
        let charge = self
            .quota
            .charge(Resource::MemoryPages, pages)
            .ok_or_else(|| {
                self.audit(crate::audit::Kind::QuotaExceeded, 0, E_NOMEM);
                E_NOMEM
            })?;
        let memory = SharedMemory::new(pages, super::RESERVE_FRAMES)
            .map_err(|e| match e {
                SharedError::Empty => E_INVAL,
                SharedError::TooBig => E_TOOBIG,
                SharedError::NoMemory => E_NOMEM,
            })?
            .charged_to(charge);
        // On failure the object (and its frames) is dropped here.
        self.handles
            .lock()
            .insert(Object::Memory(Arc::new(memory)), RIGHTS)
            .map(i64::from)
            .map_err(|_| E_NOMEM)
    }

    /// `mem_map(h, flags)`: maps the whole object; returns its address.
    pub(crate) fn mem_map(&self, handle: u32, flags: u64) -> Result<i64, i64> {
        if flags & !MAP_WRITE != 0 {
            return Err(E_INVAL);
        }
        let writable = flags & MAP_WRITE != 0;
        let mut needed = Rights::READ.union(Rights::MAP);
        if writable {
            needed = needed.union(Rights::WRITE);
        }
        // Address space first, then the handle table (as `display_map`
        // and `close_handle`).
        let mut address_space = self.space.lock();
        let (object, rights) = self.handles.lock().get(handle).map_err(|_| E_BADHANDLE)?;
        let Object::Memory(memory) = object else {
            return Err(E_INVAL);
        };
        if !rights.contains(needed) {
            return Err(E_PERM);
        }
        // Page tables for the new range (a partial first table and its
        // parents per 2 MiB).
        if !super::can_commit(memory.pages().div_ceil(512) + 4) {
            return Err(E_NOMEM);
        }
        let space = address_space.as_mut().ok_or(E_BADHANDLE)?;
        let base = space.map_shared(memory, writable).map_err(|e| match e {
            // Already mapped in this space (one mapping per object).
            crate::mm::paging::MapError::AlreadyMapped => E_BUSY,
            _ => E_NOMEM,
        })?;
        i64::try_from(base).map_err(|_| E_INVAL)
    }

    /// `mem_unmap(addr)`: removes the mapping that starts at `addr`.
    pub(crate) fn mem_unmap(&self, address: u64) -> Result<i64, i64> {
        let memory = self
            .space
            .lock()
            .as_mut()
            .and_then(|space| space.unmap_shared(address))
            .ok_or(E_INVAL)?;
        // Possibly the last reference: frames freed outside the lock.
        drop(memory);
        Ok(0)
    }

    /// `mem_size(h)`: the object's size in bytes (any rights).
    pub(crate) fn mem_size(&self, handle: u32) -> Result<i64, i64> {
        let (object, _) = self.handles.lock().get(handle).map_err(|_| E_BADHANDLE)?;
        let Object::Memory(memory) = object else {
            return Err(E_INVAL);
        };
        i64::try_from(memory.pages() * PAGE_SIZE).map_err(|_| E_INVAL)
    }
}
