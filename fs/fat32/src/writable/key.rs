//! Durable metadata keys; every I/O operation still requires the live owner.
use super::{Error, Node, WritableFat32};
use crate::{CHECKPOINT_INTERVAL, File};
use alloc::vec::Vec;
use core::sync::atomic::{AtomicU64, Ordering};
use kitty_storage::WriteAt;

/// Private mount identity and fixed allocation metadata, not process authority.
/// Keys own no source/read view and may outlive their mount, but then cannot
/// perform I/O. Allocation, size and READ_ONLY changes are not supported.
pub struct FileKey {
    mount_id: u64,
    cluster: u32,
    size: u32,
    attributes: u8,
    entry_offset: u64,
    checkpoints: Vec<u32>,
    // One atomic pair: high 32 bits index, low 32 bits on-disk cluster.
    last_position: AtomicU64,
}
impl FileKey {
    pub fn len(&self) -> u64 {
        u64::from(self.size)
    }
    pub fn is_empty(&self) -> bool {
        self.size == 0
    }
    pub fn is_read_only(&self) -> bool {
        self.attributes & 1 != 0
    }

    /// Explicit fallible metadata copy. A stale/foreign key is not revived.
    /// A process-handle owner may instead share one key behind its own object.
    pub fn try_clone(&self) -> Result<Self, Error> {
        let mut checkpoints = Vec::new();
        checkpoints
            .try_reserve_exact(self.checkpoints.len())
            .map_err(|_| Error::NoMemory)?;
        checkpoints.extend_from_slice(&self.checkpoints);
        Ok(Self {
            mount_id: self.mount_id,
            cluster: self.cluster,
            size: self.size,
            attributes: self.attributes,
            entry_offset: self.entry_offset,
            checkpoints,
            last_position: AtomicU64::new(self.last_position.load(Ordering::Relaxed)),
        })
    }
}
impl<R: WriteAt> WritableFat32<R> {
    fn validate_key(&self, key: &FileKey) -> Result<(), Error> {
        self.healthy()?;
        if key.mount_id != self.mount_id {
            return Err(Error::ForeignFile);
        }
        Ok(())
    }

    /// Validate a path once and retain bounded FAT checkpoints, without a
    /// borrow of the mount. The caller must enforce process capabilities.
    pub fn open_file(&self, path: &str) -> Result<FileKey, Error> {
        self.healthy()?;
        let Node::File {
            cluster,
            size,
            attributes,
            entry_offset,
        } = self.fs.lookup(path)?
        else {
            return Err(Error::NotFile);
        };
        let file = File {
            fs: &self.fs,
            start: cluster,
            current: cluster,
            index: 0,
            size,
        };
        let clusters = file.cluster_count()?;
        let mut checkpoints = Vec::new();
        checkpoints
            .try_reserve_exact((clusters.saturating_sub(1) / CHECKPOINT_INTERVAL) as usize)
            .map_err(|_| Error::NoMemory)?;
        file.validate_chain(clusters, |index, cluster| {
            if index.is_multiple_of(CHECKPOINT_INTERVAL) {
                checkpoints.push(cluster);
            }
        })?;
        Ok(FileKey {
            mount_id: self.mount_id,
            cluster,
            size,
            attributes,
            entry_offset,
            checkpoints,
            last_position: AtomicU64::new(u64::from(cluster)),
        })
    }

    /// Read by offset with a local cursor. On source error out may contain a
    /// partial read. Foreign/retired keys fail before I/O, even at EOF.
    pub fn read_file(&self, key: &FileKey, offset: u64, out: &mut [u8]) -> Result<usize, Error> {
        self.validate_key(key)?;
        if offset >= key.len() || out.is_empty() {
            return Ok(0);
        }
        let wanted = offset as u32 / self.fs.layout.cluster_bytes;
        let checkpoint = wanted / CHECKPOINT_INTERVAL;
        let checkpoint_index = checkpoint * CHECKPOINT_INTERVAL;
        let position = key.last_position.load(Ordering::Relaxed);
        let cached_index = (position >> 32) as u32;
        let (index, current) = if (checkpoint_index..=wanted).contains(&cached_index) {
            (cached_index, position as u32)
        } else if checkpoint == 0 {
            (0, key.cluster)
        } else {
            (
                checkpoint_index,
                *key.checkpoints
                    .get((checkpoint - 1) as usize)
                    .ok_or(Error::InvalidChain)?,
            )
        };
        let mut file = File {
            fs: &self.fs,
            start: key.cluster,
            current,
            index,
            size: key.size,
        };
        let count = file.read_at(offset, out)?;
        key.last_position.store(
            (u64::from(file.index) << 32) | u64::from(file.current),
            Ordering::Relaxed,
        );
        Ok(count)
    }

    /// Overwrite through an owned key without rewalking its directory path.
    /// Re-read attributes to avoid redundant ARCHIVE writes. Unexpected
    /// attribute changes poison the mount. Future allocation/size/READ_ONLY
    /// mutation APIs must revoke or refresh all affected keys.
    pub fn overwrite_file(
        &mut self,
        key: &FileKey,
        offset: u64,
        input: &[u8],
    ) -> Result<(), Error> {
        self.validate_key(key)?;
        if key.is_read_only() {
            return Err(Error::ReadOnlyFile);
        }
        if offset
            .checked_add(input.len() as u64)
            .is_none_or(|end| end > key.len())
        {
            return Err(Error::Bounds);
        }
        if input.is_empty() {
            return Ok(());
        }
        let mut attributes = [0; 1];
        self.fs.read(key.entry_offset + 11, &mut attributes)?;
        if attributes[0] & !0x20 != key.attributes & !0x20 {
            self.poisoned = true;
            return Err(Error::InvalidEntry);
        }
        self.overwrite_node(
            Node::File {
                cluster: key.cluster,
                size: key.size,
                attributes: attributes[0],
                entry_offset: key.entry_offset,
            },
            offset,
            input,
        )
    }
}
