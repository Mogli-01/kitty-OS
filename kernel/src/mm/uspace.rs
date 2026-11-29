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
//!
//! Dropping a `UserSpace` frees every page and table of the user half.

use super::addr::{PAGE_SIZE, PhysAddr, VirtAddr};
use super::hhdm;
use super::paging::{AddressSpace, CacheType, MapError, MapFlags, USER_END, UserAudit};
use super::pmm;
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

impl UserSpace {
    /// A new address space with an empty user half.
    pub fn new() -> Result<Self, MapError> {
        let space = vmm::with_kernel_space(|kernel| AddressSpace::new_user(kernel))
            .ok_or(MapError::OutOfMemory)??;
        Ok(Self {
            space: Some(space),
            display: None,
        })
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
    cpu::finish_wc_writes();
    for offset in (0..len).step_by(PAGE_SIZE as usize) {
        let unmapped = VirtAddr::new(base + offset).and_then(|virt| space.unmap_4k(virt).ok());
        assert!(
            unmapped.is_some_and(|phys| phys.as_u64() == start + offset),
            "DISPLAY mapping changed before revocation"
        );
    }
}

impl Drop for UserSpace {
    fn drop(&mut self) {
        let lease = self.revoke_display();
        if let Some(space) = self.space.take() {
            space.destroy_user();
        }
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
