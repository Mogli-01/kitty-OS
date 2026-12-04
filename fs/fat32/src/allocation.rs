//! Bounded ownership audit of all reachable file and directory chains.
use super::{Directory, Error, Fat32, Node, ReadAt};
use alloc::vec::Vec;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AllocationLimits {
    /// Reject larger volumes before allocating the ownership bitmap.
    pub max_volume_clusters: u32,
    /// Includes deleted, long-name, dot, label and end-marker records.
    pub max_directory_entries: u64,
    pub max_pending_directories: usize,
}

/// A report for this stable source, not a capability or permission to write.
/// Unreachable allocations and FAT mirrors are not examined or repaired.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AllocationAudit {
    pub files: u64,
    /// Includes the root directory.
    pub directories: u32,
    pub clusters: u32,
    pub directory_entries: u64,
}

impl<R: ReadAt> Fat32<R> {
    /// Check that every reachable allocation chain terminates, file chains
    /// match their declared size, and no cluster belongs to two reachable
    /// entries. Full directory chains are claimed even after an end marker.
    /// Limits bound bitmap memory, the pending stack and raw directory work.
    /// The report is invalidated by metadata changes or external writers.
    pub fn audit_allocations(&self, limits: AllocationLimits) -> Result<AllocationAudit, Error> {
        if self.layout.cluster_count > limits.max_volume_clusters
            || limits.max_directory_entries == 0
            || limits.max_pending_directories == 0
        {
            return Err(Error::LimitExceeded);
        }
        let length = self.layout.cluster_count.div_ceil(8) as usize;
        let mut claimed = Vec::new();
        claimed
            .try_reserve_exact(length)
            .map_err(|_| Error::NoMemory)?;
        claimed.resize(length, 0u8);
        let mut fat = FatCache {
            offset: None,
            bytes: [0; 512],
        };
        let mut pending = Vec::new();
        pending.try_reserve_exact(1).map_err(|_| Error::NoMemory)?;
        let mut report = AllocationAudit {
            files: 0,
            directories: 1,
            clusters: 0,
            directory_entries: 0,
        };
        self.claim_chain(
            self.layout.root,
            None,
            &mut claimed,
            &mut report.clusters,
            &mut fat,
        )?;
        pending.push(self.layout.root);
        let mut entries_left = limits.max_directory_entries;
        while let Some(first) = pending.pop() {
            let mut cursor = Directory::new(self, first);
            while let Some(entry) = cursor.next_entry_bounded(&mut entries_left)? {
                match entry.node {
                    Node::Directory(cluster) => {
                        if pending.len() >= limits.max_pending_directories {
                            return Err(Error::LimitExceeded);
                        }
                        // Claim before queuing: many duplicate directory entries
                        // cannot exhaust the stack before their alias is detected.
                        self.claim_chain(
                            cluster,
                            None,
                            &mut claimed,
                            &mut report.clusters,
                            &mut fat,
                        )?;
                        pending.try_reserve(1).map_err(|_| Error::NoMemory)?;
                        pending.push(cluster);
                        report.directories += 1;
                    }
                    Node::File { cluster, size, .. } => {
                        let count = size.div_ceil(self.layout.cluster_bytes);
                        if count > self.layout.cluster_count {
                            return Err(Error::InvalidChain);
                        }
                        if count != 0 {
                            self.claim_chain(
                                cluster,
                                Some(count),
                                &mut claimed,
                                &mut report.clusters,
                                &mut fat,
                            )?;
                        }
                        report.files += 1;
                    }
                }
            }
        }
        report.directory_entries = limits.max_directory_entries - entries_left;
        Ok(report)
    }

    fn claim_chain(
        &self,
        mut cluster: u32,
        expected: Option<u32>,
        claimed: &mut [u8],
        total: &mut u32,
        fat: &mut FatCache,
    ) -> Result<(), Error> {
        let mut count = 0;
        loop {
            if !self.layout.contains(cluster) {
                return Err(Error::InvalidChain);
            }
            let index = (cluster - 2) as usize;
            let byte = claimed.get_mut(index / 8).ok_or(Error::InvalidChain)?;
            let mask = 1u8 << (index % 8);
            if *byte & mask != 0 {
                return Err(Error::CrossLinkedCluster);
            }
            *byte |= mask;
            *total += 1;
            count += 1;
            let next = fat.next(self, cluster)?;
            match (next, expected) {
                (None, Some(wanted)) if count != wanted => return Err(Error::InvalidChain),
                (None, _) => return Ok(()),
                (Some(_), Some(wanted)) if count >= wanted => return Err(Error::InvalidChain),
                (Some(next), _) => cluster = next,
            }
        }
    }
}

// Four-byte entries never cross a 512-byte boundary. Cache one bounded block
// rather than issuing a native-sector read for each allocation link.
struct FatCache {
    offset: Option<u64>,
    bytes: [u8; 512],
}
impl FatCache {
    fn next<R: ReadAt>(&mut self, fs: &Fat32<R>, cluster: u32) -> Result<Option<u32>, Error> {
        let at = fs.layout.fat_entry_offset(cluster);
        let block = at & !511;
        if self.offset != Some(block) {
            fs.read(block, &mut self.bytes)?;
            self.offset = Some(block);
        }
        fs.layout
            .next_cluster(super::layout::dword(&self.bytes, (at - block) as usize))
    }
}
