//! Shared memory objects (Phase 12a, D-074).
//!
//! A [`SharedMemory`] is a set of zeroed physical pages that several
//! address spaces may map at once. The object owns its frames: a mapping
//! never does (its page table entries carry no `OWNED` bit, so tearing an
//! address space down never frees them). Every mapping holds an `Arc` to
//! the object, so the frames go back to the allocator only after the last
//! handle is closed **and** the last mapping is gone.
//!
//! Limits (no quotas per user until Phase 15): at most
//! [`MAX_OBJECT_PAGES`] per object and [`MAX_TOTAL_PAGES`] alive in the
//! whole system, so one process cannot take every free frame.

use alloc::vec::Vec;
use core::sync::atomic::{AtomicU64, Ordering};

use super::pmm::{self, PhysFrame};

/// Largest object: 16 MiB.
pub const MAX_OBJECT_PAGES: u64 = 4096;
/// Most pages of shared memory alive at once, system-wide: 64 MiB.
pub const MAX_TOTAL_PAGES: u64 = 16384;

/// Pages charged to live objects.
static TOTAL: AtomicU64 = AtomicU64::new(0);

/// Why an object could not be created.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SharedError {
    /// Zero pages.
    Empty,
    /// More than [`MAX_OBJECT_PAGES`].
    TooBig,
    /// The system-wide limit or physical memory ran out.
    NoMemory,
}

/// Zeroed pages that can be mapped into several address spaces.
pub struct SharedMemory {
    frames: Vec<PhysFrame>,
    /// Pages charged to [`TOTAL`] (given back on drop).
    charged: u64,
}

impl SharedMemory {
    /// A new object of `pages` zeroed pages. Gives up as soon as fewer than
    /// `reserve` frames would stay free: checked before **each** frame, so
    /// several CPUs creating objects at once cannot eat the kernel's
    /// reserve between one check and the allocation (security review of
    /// 12a).
    pub fn new(pages: u64, reserve: u64) -> Result<Self, SharedError> {
        if pages == 0 {
            return Err(SharedError::Empty);
        }
        if pages > MAX_OBJECT_PAGES {
            return Err(SharedError::TooBig);
        }
        TOTAL
            .try_update(Ordering::AcqRel, Ordering::Acquire, |total| {
                total.checked_add(pages).filter(|&t| t <= MAX_TOTAL_PAGES)
            })
            .map_err(|_| SharedError::NoMemory)?;
        // From here the charge is given back by `Drop`, whatever happens.
        let mut object = Self {
            frames: Vec::new(),
            charged: pages,
        };
        object
            .frames
            .try_reserve_exact(pages as usize)
            .map_err(|_| SharedError::NoMemory)?;
        for _ in 0..pages {
            if pmm::stats().free_frames <= reserve {
                return Err(SharedError::NoMemory);
            }
            // `alloc_frame` gives zeroed frames: no data of a previous owner
            // ever reaches a process.
            object
                .frames
                .push(pmm::alloc_frame().ok_or(SharedError::NoMemory)?);
        }
        Ok(object)
    }

    /// Number of pages.
    pub fn pages(&self) -> u64 {
        self.frames.len() as u64
    }

    /// Physical address of page `index`.
    pub(super) fn frame(&self, index: u64) -> Option<super::addr::PhysAddr> {
        self.frames
            .get(usize::try_from(index).ok()?)
            .map(PhysFrame::addr)
    }
}

impl Drop for SharedMemory {
    fn drop(&mut self) {
        // Frames back to the allocator first, then the charge: the count
        // never shows fewer pages than are really held.
        drop(core::mem::take(&mut self.frames));
        TOTAL.fetch_sub(self.charged, Ordering::AcqRel);
    }
}

/// Pages of shared memory alive now (diagnostics, self-tests).
pub fn total_pages() -> u64 {
    TOTAL.load(Ordering::Acquire)
}
