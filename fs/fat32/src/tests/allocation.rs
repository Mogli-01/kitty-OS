use super::*;

fn limits() -> AllocationLimits {
    AllocationLimits {
        max_volume_clusters: CLUSTERS,
        max_directory_entries: 128,
        max_pending_directories: 8,
    }
}
fn nested() -> Disk {
    let mut disk = Disk::new();
    disk.entry(2, 0, entry(b"CONFIG     ", 0x10, 3, 0));
    disk.entry(2, 1, entry(b"ROOT    TXT", 0x20, 7, 518));
    disk.entry(2, 2, entry(b"EMPTY   TXT", 0x20, 0, 0));
    disk.link(3, EOC);
    disk.entry(3, 0, entry(b".          ", 0x10, 3, 0));
    disk.entry(3, 1, entry(b"..         ", 0x10, 2, 0));
    disk.entry(3, 2, entry(b"CHILD   TXT", 0x20, 8, 1));
    disk.link(7, 4);
    disk.link(4, EOC);
    disk.link(8, EOC);
    disk
}

#[test]
fn audits_nested_fragmented_files_and_counts_raw_directory_records() {
    let fs = Fat32::mount(nested()).unwrap();
    assert_eq!(
        fs.audit_allocations(limits()),
        Ok(AllocationAudit {
            files: 3,
            directories: 2,
            clusters: 5,
            directory_entries: 8,
        })
    );
    assert_eq!(fs.source.fat_reads.load(Ordering::Relaxed), 1);
    // The audit never changes the source and does not invalidate readers.
    assert_eq!(fs.open("/root.txt").unwrap().len(), 518);
    let fs = Fat32::mount(Disk::new()).unwrap();
    let mut exact = limits();
    exact.max_directory_entries = 1;
    assert_eq!(fs.audit_allocations(exact).unwrap().directory_entries, 1);
}

#[test]
fn rejects_file_file_file_directory_and_directory_directory_crosslinks() {
    for variant in 0..4 {
        let mut disk = nested();
        match variant {
            0 => disk.entry(3, 2, entry(b"CHILD   TXT", 0x20, 4, 1)),
            1 => disk.entry(3, 2, entry(b"CHILD   TXT", 0x20, 2, 1)),
            2 => disk.entry(2, 2, entry(b"ALIAS      ", 0x10, 3, 0)),
            _ => disk.entry(3, 2, entry(b"PARENT     ", 0x10, 2, 0)),
        }
        assert_eq!(
            Fat32::mount(disk).unwrap().audit_allocations(limits()),
            Err(Error::CrossLinkedCluster)
        );
    }
}

#[test]
fn claims_directory_tail_after_end_marker_and_rejects_cycles() {
    for variant in 0..3 {
        let mut disk = nested();
        match variant {
            0 => disk.link(2, 7), // Root ends early, but its allocated tail aliases ROOT.TXT.
            1 => disk.link(3, 3),
            _ => {
                disk.link(3, 9);
                disk.link(9, 3);
            }
        }
        assert_eq!(
            Fat32::mount(disk).unwrap().audit_allocations(limits()),
            Err(Error::CrossLinkedCluster)
        );
    }
    let mut disk = Disk::new();
    disk.link(2, 0); // Invalid even though the directory starts with an end marker.
    assert_eq!(
        Fat32::mount(disk).unwrap().audit_allocations(limits()),
        Err(Error::InvalidChain)
    );
}

#[test]
fn rejects_truncated_overlong_and_invalid_file_chains_and_read_failures() {
    for variant in 0..5 {
        let mut disk = nested();
        let expected = match variant {
            0 => {
                disk.link(7, EOC);
                Error::InvalidChain
            }
            1 => {
                disk.link(4, 9);
                disk.link(9, EOC);
                Error::InvalidChain
            }
            2 => {
                disk.link(4, 0x0fff_fff7);
                Error::InvalidChain
            }
            3 => {
                disk.fail_at = Some(u64::from(RESERVED) * 512 + 7 * 4);
                Error::Read
            }
            _ => {
                disk.fail_at = Some(u64::from(DATA_SECTOR + 1) * 512);
                Error::Read
            }
        };
        assert_eq!(
            Fat32::mount(disk).unwrap().audit_allocations(limits()),
            Err(expected)
        );
    }
}

#[test]
fn limits_volume_memory_pending_directories_and_skipped_raw_records() {
    let fs = Fat32::mount(nested()).unwrap();
    for variant in 0..4 {
        let mut cap = limits();
        match variant {
            0 => cap.max_volume_clusters -= 1,
            1 => cap.max_directory_entries = 0,
            2 => cap.max_pending_directories = 0,
            _ => cap.max_directory_entries = 7,
        }
        assert_eq!(fs.audit_allocations(cap), Err(Error::LimitExceeded));
    }
    let mut disk = nested();
    disk.entry(2, 2, entry(b"SECOND     ", 0x10, 10, 0));
    disk.link(10, EOC);
    let mut cap = limits();
    cap.max_pending_directories = 1;
    assert_eq!(
        Fat32::mount(disk).unwrap().audit_allocations(cap),
        Err(Error::LimitExceeded)
    );
    let mut disk = Disk::new();
    for i in 0..16 {
        disk.cluster(2)[i * 32] = 0xe5;
    }
    let mut cap = limits();
    cap.max_directory_entries = 15;
    assert_eq!(
        Fat32::mount(disk).unwrap().audit_allocations(cap),
        Err(Error::LimitExceeded)
    );
}

#[test]
fn complete_directory_without_end_record_uses_exact_record_budget_and_does_not_claim_orphans() {
    let mut disk = Disk::new();
    for i in 0..16 {
        disk.cluster(2)[i * 32] = 0xe5;
    }
    disk.link(13, EOC); // Unreachable allocation is outside this audit's report.
    let mut cap = limits();
    cap.max_directory_entries = 16;
    assert_eq!(
        Fat32::mount(disk).unwrap().audit_allocations(cap),
        Ok(AllocationAudit {
            files: 0,
            directories: 1,
            clusters: 1,
            directory_entries: 16,
        })
    );
}

#[test]
fn allocation_cache_crosses_fat_blocks_and_masks_reserved_cluster_bits() {
    let mut disk = Disk::new();
    disk.entry(2, 0, entry(b"LARGE   TXT", 0x20, 127, 1024));
    disk.link(127, 0xa000_0080);
    disk.link(128, EOC);
    let fs = Fat32::mount(disk).unwrap();
    assert_eq!(
        fs.audit_allocations(limits()),
        Ok(AllocationAudit {
            files: 1,
            directories: 1,
            clusters: 3,
            directory_entries: 2,
        })
    );
    assert_eq!(fs.source.fat_reads.load(Ordering::Relaxed), 2);
}
