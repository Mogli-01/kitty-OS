//! The address space of one process (Phase 6b, docs/FASE6.md §1, D-060).
//!
//! A [`UserSpace`] owns a PML4 whose kernel half (entries 256-511) is the
//! kernel's own, shared by every process, and whose user half (0-255) holds
//! only this process's pages. It is the only way to build user mappings,
//! and it enforces the user-half rules on every mapping:
//! - only `[USER_MIN, USER_END)`: the first 1 MiB is never mapped;
//! - every entry has the user bit (the invariant of D-054: no supervisor
//!   page in the lower half, or `copy_*_user` could reach it);
//! - W^X, never global;
//! - regular user pages are fresh zeroed frames. DISPLAY pages are a
//!   borrowed, scrubbed framebuffer range and carry no frame reference.
//!   Shared memory pages (Phase 12a) belong to their object: the mapping
//!   keeps the object alive and carries no frame reference either.
//!
//! Dropping a `UserSpace` frees every page and table of the user half, and
//! only then lets go of the shared memory objects it mapped.

use alloc::sync::Arc;
use alloc::vec::Vec;

use super::addr::{PAGE_SIZE, PhysAddr, VirtAddr};
use super::hhdm;
use super::paging::{AddressSpace, CacheType, MapError, MapFlags, USER_END, UserAudit};
use super::pmm;
use super::shared::SharedMemory;
use super::vmm;
use crate::arch::x86_64::boot::FramebufferRegion;
use crate::arch::x86_64::cpu;
use crate::console::FramebufferLease;

/// Permissions of a user page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UserPerm {
    /// Read-only data.
    Read,
    /// Read/write data (never executable).
    ReadWrite,
    /// Code (read + execute, never writable).
    ReadExec,
}

impl UserPerm {
    fn flags(self) -> MapFlags {
        MapFlags {
            writable: self == UserPerm::ReadWrite,
            executable: self == UserPerm::ReadExec,
            user: true,
            global: false,
            cache: CacheType::WriteBack,
        }
    }
}

/// A process address space.
pub struct UserSpace {
    /// `None` only during `drop`.
    space: Option<AddressSpace>,
    display: Option<DisplayMapping>,
    /// Shared memory mappings (Phase 12a).
    shared: Vec<SharedMapping>,
    /// Where this space starts looking for room for shared memory (random,
    /// so mapping addresses are not the same in every process).
    shared_base: u64,
}

struct SharedMapping {
    base: u64,
    memory: Arc<SharedMemory>,
}

struct DisplayMapping {
    base: u64,
    region: FramebufferRegion,
    lease: FramebufferLease,
}

// Well below the stack ASLR window. Old ELF images can also use this
// interval: choose free pages instead of overriding existing mappings.
const DISPLAY_WINDOW_START: u64 = 0x0000_6000_0000_0000;
const DISPLAY_WINDOW_END: u64 = DISPLAY_WINDOW_START + (1 << 32);

// Shared memory: a 64 GiB window below DISPLAY; each space starts at a
// random page within its first 4 GiB.
const SHARED_WINDOW_START: u64 = 0x0000_5000_0000_0000;
const SHARED_WINDOW_END: u64 = SHARED_WINDOW_START + (1 << 36);
const SHARED_RANDOM_PAGES: u64 = 1 << 20;
/// Most shared memory mappings one address space may hold (128: the
/// compositor maps every client buffer, D-077).
pub const MAX_SHARED_MAPPINGS: usize = 128;

impl UserSpace {
    /// A new address space with an empty user half.
    pub fn new() -> Result<Self, MapError> {
        let space = vmm::with_kernel_space(|kernel| AddressSpace::new_user(kernel))
            .ok_or(MapError::OutOfMemory)??;
        Ok(Self {
            space: Some(space),
            display: None,
            shared: Vec::new(),
            shared_base: SHARED_WINDOW_START + crate::rng::below(SHARED_RANDOM_PAGES) * PAGE_SIZE,
        })
    }

    /// Maps every page of `memory`, user-readable and, if `writable`,
    /// user-writable; never executable. Returns the base address. Each
    /// mapping is followed by an unmapped guard page.
    pub(crate) fn map_shared(
        &mut self,
        memory: Arc<SharedMemory>,
        writable: bool,
    ) -> Result<u64, MapError> {
        if self.shared.len() >= MAX_SHARED_MAPPINGS {
            return Err(MapError::TooLarge);
        }
        // One mapping per object and space: what a space maps (and its
        // page tables) stays bounded by the system's MEMORY limit
        // (security review of D-078).
        if self.shared.iter().any(|m| Arc::ptr_eq(&m.memory, &memory)) {
            return Err(MapError::AlreadyMapped);
        }
        self.shared
            .try_reserve(1)
            .map_err(|_| MapError::OutOfMemory)?;
        let pages = memory.pages();
        let base = self.find_shared_space(pages).ok_or(MapError::TooLarge)?;
        let space = self.space.as_mut().ok_or(MapError::OutOfMemory)?;
        let flags = MapFlags {
            writable,
            executable: false,
            user: true,
            global: false,
            cache: CacheType::WriteBack,
        };
        for i in 0..pages {
            let result = VirtAddr::new(base + i * PAGE_SIZE)
                .filter(|v| v.is_user())
                .zip(memory.frame(i))
                .ok_or(MapError::UserInKernelHalf)
                .and_then(|(virt, phys)| space.map_4k(virt, phys, flags));
            if let Err(error) = result {
                space.unmap_shared_pages(base, i, |p| memory.frame(p));
                return Err(error);
            }
        }
        self.shared.push(SharedMapping { base, memory });
        Ok(base)
    }

    /// Removes the shared memory mapping that starts at `base`; every CPU
    /// has forgotten it on return. Returns the object (the caller drops it,
    /// outside its locks).
    pub(crate) fn unmap_shared(&mut self, base: u64) -> Option<Arc<SharedMemory>> {
        let index = self.shared.iter().position(|m| m.base == base)?;
        let mapping = self.shared.swap_remove(index);
        let Some(space) = self.space.as_mut() else {
            panic!("a shared mapping lost its address space")
        };
        let memory = &mapping.memory;
        space.unmap_shared_pages(base, memory.pages(), |p| memory.frame(p));
        Some(mapping.memory)
    }

    /// First free run of `pages` pages plus a guard page in the shared
    /// window, from this space's random start.
    fn find_shared_space(&self, pages: u64) -> Option<u64> {
        let space = self.space.as_ref()?;
        let span = pages.checked_add(1)?.checked_mul(PAGE_SIZE)?;
        let mut candidate = self.shared_base;
        'search: loop {
            let end = candidate.checked_add(span)?;
            if end > SHARED_WINDOW_END {
                return None;
            }
            for mapping in &self.shared {
                let other_end = mapping.base + (mapping.memory.pages() + 1) * PAGE_SIZE;
                if candidate < other_end && mapping.base < end {
                    candidate = other_end;
                    continue 'search;
                }
            }
            // Anything else mapped here (an image placed at this height):
            // restart past it, leaving a guard page before us too.
            for page in (candidate..end).step_by(PAGE_SIZE as usize) {
                if space.translate(VirtAddr::new(page)?).is_some() {
                    candidate = page + 2 * PAGE_SIZE;
                    continue 'search;
                }
            }
            return Some(candidate);
        }
    }

    /// Physical address of the PML4 (what CR3 gets).
    pub fn root(&self) -> u64 {
        self.space.as_ref().map_or(0, |s| s.root().as_u64())
    }

    /// Maps a fresh, zeroed page at `virt` with `perm`, and copies
    /// `contents` (at most one page) to its start.
    pub fn map_page(&mut self, virt: u64, perm: UserPerm, contents: &[u8]) -> Result<(), MapError> {
        if contents.len() > PAGE_SIZE as usize {
            return Err(MapError::TooLarge);
        }
        let space = self.space.as_mut().ok_or(MapError::OutOfMemory)?;
        let virt = VirtAddr::new(virt).ok_or(MapError::UserInKernelHalf)?;
        let mut frame = pmm::alloc_frame().ok_or(MapError::OutOfMemory)?;
        let n = contents.len().min(PAGE_SIZE as usize);
        if let (Some(src), Some(dst)) =
            (contents.get(..n), frame_bytes_mut(&mut frame).get_mut(..n))
        {
            dst.copy_from_slice(src);
        }
        space.map_user_frame(virt, frame, perm.flags())
    }

    pub(crate) fn display_is_mapped(&self) -> bool {
        self.display.is_some()
    }

    pub(crate) fn find_display_space(&self, len: u64) -> Option<u64> {
        let space = self.space.as_ref()?;
        let mut base = DISPLAY_WINDOW_START;
        for page in (DISPLAY_WINDOW_START..DISPLAY_WINDOW_END).step_by(PAGE_SIZE as usize) {
            if space.translate(VirtAddr::new(page)?).is_some() {
                base = page + PAGE_SIZE;
            } else if page + PAGE_SIZE - base >= len {
                return Some(base);
            }
        }
        None
    }

    /// The caller validated and scrubbed the entire region under the
    /// lease, which is moved out of kernel drawing for the mapping's life.
    /// On failure all installed leaves are revoked and the lease is returned.
    pub(crate) fn install_display(
        &mut self,
        base: u64,
        region: FramebufferRegion,
        lease: FramebufferLease,
    ) -> Result<(), FramebufferLease> {
        if self.display_is_mapped() {
            return Err(lease);
        }
        let Some(space) = self.space.as_mut() else {
            return Err(lease);
        };
        let (start, len, _) = region.layout();
        let flags = MapFlags {
            writable: true,
            executable: false,
            user: true,
            global: false,
            cache: CacheType::WriteCombining,
        };
        for offset in (0..len).step_by(PAGE_SIZE as usize) {
            let result = VirtAddr::new(base + offset)
                .filter(|v| v.is_user())
                .zip(PhysAddr::new(start + offset))
                .ok_or(MapError::UserInKernelHalf)
                .and_then(|(virt, phys)| space.map_4k(virt, phys, flags));
            if result.is_err() {
                revoke_display_pages(space, base, start, offset);
                return Err(lease);
            }
        }
        self.display = Some(DisplayMapping {
            base,
            region,
            lease,
        });
        Ok(())
    }

    /// Revokes the user alias before returning the drawing lease.
    pub(crate) fn revoke_display(&mut self) -> Option<FramebufferLease> {
        let mapping = self.display.take()?;
        let (start, len, _) = mapping.region.layout();
        let Some(space) = self.space.as_mut() else {
            panic!("DISPLAY lost its address space")
        };
        revoke_display_pages(space, mapping.base, start, len);
        Some(mapping.lease)
    }

    /// Checks the user half against the rules (see the module docs).
    pub fn audit(&self) -> UserAudit {
        self.space
            .as_ref()
            .map_or_else(UserAudit::default, AddressSpace::audit_user_half)
    }

    /// Reads a `u64` of this process's memory through the kernel's own view
    /// of the frame (no CR3 switch). For self-tests and diagnostics; normal
    /// kernel access to the *current* process uses `copy_from_user`.
    pub fn peek_u64(&self, virt: u64) -> Option<u64> {
        if !virt.is_multiple_of(8) {
            return None;
        }
        let space = self.space.as_ref()?;
        let phys = space.translate(VirtAddr::new(virt)?)?;
        // Not a user-half address: refuse (translate also walks the shared
        // kernel half).
        if virt >= USER_END {
            return None;
        }
        let ptr = hhdm::phys_to_virt(phys).as_u64() as *const u64;
        // SAFETY: `phys` is the frame of a present user page of this space
        // (owned by its tables, which `&self` keeps alive), mapped in the
        // HHDM; `virt` is 8-aligned, so the u64 stays inside that page.
        // Volatile: user code may be writing it concurrently.
        Some(unsafe { ptr.read_volatile() })
    }

    /// Writes a `u64` into a **user-writable** page of this address space
    /// through the kernel's view of the frame (the loader applies PIE
    /// relocations this way, before the process runs). `None` if `virt` is
    /// not mapped, not writable for the process, not 8-aligned or not user:
    /// this can never bypass W^X.
    pub(crate) fn poke_u64(&mut self, virt: u64, value: u64) -> Option<()> {
        if !virt.is_multiple_of(8) || virt >= USER_END {
            return None;
        }
        let space = self.space.as_ref()?;
        let (phys, writable) = super::paging::translate_in(space.root(), VirtAddr::new(virt)?)?;
        if !writable {
            return None;
        }
        let ptr = hhdm::phys_to_virt(phys).as_u64() as *mut u64;
        // SAFETY: `phys` is the frame of a present, user-writable page of
        // this space (owned by its tables, kept alive by `&mut self`),
        // mapped writable in the HHDM; `virt` is 8-aligned, so the u64 stays
        // inside the page. It is ordinary user memory: a concurrent user
        // access (if any) is the same situation as `copy_to_user`, and the
        // write is volatile.
        unsafe { ptr.write_volatile(value) };
        Some(())
    }
}

fn revoke_display_pages(space: &mut AddressSpace, base: u64, start: u64, len: u64) {
    // INVARIANT: the only thread of the process revokes its mapping with
    // the space locked, or Drop runs after reaping it. Finish that CPU's
    // WC stores and wait for the range shootdown before returning the lease.
    cpu::finish_wc_writes();
    space.unmap_framebuffer_pages(base, start, len);
}

impl Drop for UserSpace {
    fn drop(&mut self) {
        let lease = self.revoke_display();
        if let Some(space) = self.space.take() {
            // Shared pages are not OWNED: the teardown only drops them from
            // the tables. No CPU has this space loaded (asserted there), so
            // the objects may let go of their frames afterwards.
            space.destroy_user();
        }
        self.shared.clear();
        drop(lease);
    }
}

/// The kernel's (HHDM) view of a frame we own exclusively.
fn frame_bytes_mut(frame: &mut pmm::PhysFrame) -> &mut [u8] {
    let ptr = hhdm::phys_to_virt(frame.addr()).as_u64() as *mut u8;
    // SAFETY: the frame was just allocated and is not mapped anywhere else
    // yet (the `&mut` borrow of its only reference proves exclusivity); the
    // HHDM maps all of it writable, and the slice covers exactly one page.
    unsafe { core::slice::from_raw_parts_mut(ptr, PAGE_SIZE as usize) }
}
