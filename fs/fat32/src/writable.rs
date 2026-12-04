//! Exclusive in-place file overwrites with durable FAT clean-state ordering.
use super::{AllocationAudit, AllocationLimits, Error, Fat32, Node};
use core::sync::atomic::{AtomicU64, Ordering};
use kitty_storage::WriteAt;
mod key;
pub use key::FileKey;
static NEXT_MOUNT_ID: AtomicU64 = AtomicU64::new(1);

fn next_mount_id(counter: &AtomicU64) -> Result<u64, Error> {
    counter
        .try_update(Ordering::Relaxed, Ordering::Relaxed, |id| {
            id.checked_add(1).filter(|_| id != 0)
        })
        .map_err(|_| Error::LimitExceeded)
}
const CLEAN: u32 = 1 << 27;
const NO_ERROR: u32 = 1 << 26;

pub struct WritableFat32<R> {
    fs: Fat32<R>,
    mount_id: u64,
    report: AllocationAudit,
    status: u32,
    dirty: bool,
    poisoned: bool,
}
impl<R: WriteAt> Fat32<R> {
    /// Consume an exclusive source after ownership, clean-state and mirror
    /// validation. Rejection returns the unchanged read-only mount; no writes.
    /// The caller must prevent all external aliases from changing this source.
    pub fn into_writable(
        self,
        limits: AllocationLimits,
    ) -> Result<WritableFat32<R>, (Self, Error)> {
        let prepared = (|| {
            let report = self.audit_allocations(limits)?;
            let at = self.layout.fat_start
                + u64::from(self.layout.active_fat) * self.layout.fat_bytes
                + 4;
            let mut raw = [0; 4];
            self.read(at, &mut raw)?;
            let status = u32::from_le_bytes(raw);
            if status & super::CLUSTER_MASK != super::CLUSTER_MASK {
                return Err(Error::UncleanVolume);
            }
            self.verify_mirrors()?;
            let mount_id = next_mount_id(&NEXT_MOUNT_ID)?;
            Ok((report, status, mount_id))
        })();
        match prepared {
            Ok((report, status, mount_id)) => Ok(WritableFat32 {
                fs: self,
                mount_id,
                report,
                status,
                dirty: false,
                poisoned: false,
            }),
            Err(error) => Err((self, error)),
        }
    }

    #[inline(never)]
    fn verify_mirrors(&self) -> Result<(), Error> {
        if !self.layout.mirrored || self.layout.fat_count == 1 {
            return Ok(());
        }
        let bytes = self.layout.sector_bytes as usize;
        let length = (u64::from(self.layout.cluster_count) + 2) * 4;
        let mut first = [0; 4096];
        let mut other = [0; 4096];
        for at in (0..length).step_by(bytes) {
            self.read(self.layout.fat_start + at, &mut first[..bytes])?;
            for copy in 1..self.layout.fat_count {
                self.read(
                    self.layout.fat_start + u64::from(copy) * self.layout.fat_bytes + at,
                    &mut other[..bytes],
                )?;
                if first[..bytes] != other[..bytes] {
                    return Err(Error::InconsistentFat);
                }
            }
        }
        Ok(())
    }
}
impl<R: WriteAt> WritableFat32<R> {
    fn healthy(&self) -> Result<(), Error> {
        if self.poisoned {
            Err(Error::Poisoned)
        } else {
            Ok(())
        }
    }
    pub fn audit_report(&self) -> Result<AllocationAudit, Error> {
        self.healthy()?;
        Ok(self.report)
    }

    /// Borrowed files cannot survive an exclusive write/finish borrow. There
    /// is no Arc/shared-file or raw mutable source escape from this mount.
    pub fn read_only(&self) -> Result<&Fat32<R>, Error> {
        self.healthy()?;
        Ok(&self.fs)
    }

    fn write_status(&mut self, status: u32) -> Result<(), Error> {
        let layout = self.fs.layout;
        for copy in 0..layout.fat_count {
            if !layout.mirrored && copy != layout.active_fat {
                continue;
            }
            let at = layout.fat_start + u64::from(copy) * layout.fat_bytes + 4;
            if self
                .fs
                .source
                .write_all_at(at, &status.to_le_bytes())
                .is_err()
            {
                self.poisoned = true;
                return Err(Error::Write);
            }
        }
        Ok(())
    }
    fn begin_write(&mut self) -> Result<(), Error> {
        if !self.dirty {
            // Never issue a data/ARCHIVE write before both dirty markers have
            // been acknowledged and persisted. Drop cannot mark them clean.
            self.dirty = true;
            self.write_status(self.status & !CLEAN)?;
            self.flush()?;
        }
        Ok(())
    }

    /// Replace bytes of an existing regular file without changing allocation,
    /// length or timestamps. READ_ONLY is honored and ARCHIVE is set first.
    /// Bounds/path/attribute errors occur before writes. No multi-sector atomicity.
    pub fn overwrite(&mut self, path: &str, offset: u64, input: &[u8]) -> Result<(), Error> {
        self.healthy()?;
        let node = self.fs.lookup(path)?;
        self.overwrite_node(node, offset, input)
    }

    fn overwrite_node(&mut self, node: Node, offset: u64, input: &[u8]) -> Result<(), Error> {
        let Node::File {
            cluster,
            size,
            attributes,
            entry_offset,
        } = node
        else {
            return Err(Error::NotFile);
        };
        if attributes & 1 != 0 {
            return Err(Error::ReadOnlyFile);
        }
        if offset
            .checked_add(input.len() as u64)
            .is_none_or(|end| end > u64::from(size))
        {
            return Err(Error::Bounds);
        }
        if input.is_empty() {
            return Ok(());
        }
        let mut current = cluster;
        let bytes = u64::from(self.fs.layout.cluster_bytes);
        for _ in 0..offset / bytes {
            current = self.fs.next(current)?.ok_or(Error::InvalidChain)?;
        }
        self.begin_write()?;
        let result = (|| {
            if attributes & 0x20 == 0 {
                self.fs
                    .source
                    .write_all_at(entry_offset + 11, &[attributes | 0x20])
                    .map_err(|_| Error::Write)?;
            }
            let mut position = (offset % bytes) as usize;
            let mut remaining = input;
            while !remaining.is_empty() {
                let copied = remaining.len().min(bytes as usize - position);
                let at = self.fs.layout.cluster_offset(current) + position as u64;
                self.fs
                    .source
                    .write_all_at(at, &remaining[..copied])
                    .map_err(|_| Error::Write)?;
                remaining = &remaining[copied..];
                if !remaining.is_empty() {
                    current = self.fs.next(current)?.ok_or(Error::InvalidChain)?;
                    position = 0;
                }
            }
            Ok(())
        })();
        if result.is_err() {
            self.poisoned = true;
        }
        result
    }

    /// Persist prior writes while leaving the on-disk volume dirty.
    pub fn flush(&mut self) -> Result<(), Error> {
        self.healthy()?;
        if self.fs.source.flush().is_err() {
            self.poisoned = true;
            return Err(Error::Write);
        }
        Ok(())
    }

    /// Explicit clean finish: persist data, restore clean markers, then persist
    /// markers. Failure returns an unusable mount for teardown, never auto-retry.
    pub fn finish(mut self) -> Result<Fat32<R>, (Self, Error)> {
        let result = (|| {
            self.healthy()?;
            if self.dirty {
                self.flush()?;
                self.write_status(self.status | CLEAN | NO_ERROR)?;
                self.flush()?;
                self.dirty = false;
            }
            Ok(())
        })();
        match result {
            Ok(()) => Ok(self.fs),
            Err(error) => Err((self, error)),
        }
    }

    /// Recover the source only for teardown after failure. Does not flush,
    /// repair, mark clean or quiesce hardware. This wrapper adds no flush or
    /// mark-clean action on drop; the backend retains its own teardown policy.
    pub fn into_source(self) -> R {
        self.fs.source
    }
}

#[cfg(test)]
mod identity_tests {
    use super::*;
    extern crate std;
    use std::{sync::Arc, thread, vec::Vec};

    #[test]
    fn identity_exhaustion_never_wraps_or_recovers() {
        let counter = AtomicU64::new(u64::MAX - 1);
        assert_eq!(next_mount_id(&counter), Ok(u64::MAX - 1));
        for _ in 0..3 {
            assert_eq!(next_mount_id(&counter), Err(Error::LimitExceeded));
        }
        assert_eq!(counter.load(Ordering::Relaxed), u64::MAX);
        assert_eq!(next_mount_id(&AtomicU64::new(0)), Err(Error::LimitExceeded));
    }
    #[test]
    fn concurrent_identity_allocation_is_unique() {
        let counter = Arc::new(AtomicU64::new(1));
        let threads: Vec<_> = (0..4)
            .map(|_| {
                let counter = Arc::clone(&counter);
                thread::spawn(move || {
                    (0..8)
                        .map(|_| next_mount_id(&counter).unwrap())
                        .collect::<Vec<_>>()
                })
            })
            .collect();
        let mut ids: Vec<_> = threads
            .into_iter()
            .flat_map(|t| t.join().unwrap())
            .collect();
        ids.sort_unstable();
        assert_eq!(ids, (1..=32).collect::<Vec<_>>());
    }
}
