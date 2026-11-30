//! Red team, round 2 (Phases 10–12): quadratic reads of a FAT32 file.
//!
//! `SharedFile::read_at` (what the kernel's `file_read` calls for files on
//! the `/disk` mount) starts a new cursor at the first cluster on **every**
//! call and walks the FAT up to the requested offset, one source read per
//! cluster. `file_read` copies at most 512 bytes per call, so reading a
//! file from start to end costs O(N²) reads of the disk, and one call near
//! the end of a large file costs O(N) reads with no way to kill the
//! process meanwhile.
//!
//! This test **checks that the attack is blocked**: reading a 2048-cluster
//! file in 512-byte calls must cost O(N) source reads. It fails while the
//! flaw exists (about 2.1 million reads instead of a few thousand).
//!
//! Run: `cargo test --release --manifest-path tests/security/redteam/2-fat32-leitura-quadratica/Cargo.toml`

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use kitty_fat32::{Fat32, ReadAt, ReadError};

const SECTOR: usize = 512;
const RESERVED: u32 = 32;
const FAT_SECTORS: u32 = 520;
const CLUSTERS: u32 = 65_525;
const TOTAL_SECTORS: u32 = RESERVED + FAT_SECTORS + CLUSTERS;
/// Clusters of the test file (one sector each).
const FILE_CLUSTERS: u32 = 2048;
const END_OF_CHAIN: u32 = 0x0fff_ffff;

/// An in-memory volume that counts every read (one "disk access" each).
/// The counter is shared, so the test can read it while the mount owns
/// the volume.
struct CountingDisk {
    bytes: Vec<u8>,
    reads: Arc<AtomicU64>,
}

impl ReadAt for CountingDisk {
    fn byte_len(&self) -> u64 {
        self.bytes.len() as u64
    }

    fn read_exact_at(&self, offset: u64, out: &mut [u8]) -> Result<(), ReadError> {
        self.reads.fetch_add(1, Ordering::Relaxed);
        let start = usize::try_from(offset).map_err(|_| ReadError)?;
        let end = start.checked_add(out.len()).ok_or(ReadError)?;
        out.copy_from_slice(self.bytes.get(start..end).ok_or(ReadError)?);
        Ok(())
    }
}

fn put16(image: &mut [u8], at: usize, value: u16) {
    image[at..at + 2].copy_from_slice(&value.to_le_bytes());
}

fn put32(image: &mut [u8], at: usize, value: u32) {
    image[at..at + 4].copy_from_slice(&value.to_le_bytes());
}

/// A minimal valid FAT32 volume: 512-byte clusters, the root directory in
/// cluster 2 with one file `BIG.BIN` in clusters 3.. (contiguous chain).
/// Byte `i` of cluster `k` of the file is `(k * 7 + i) % 251`.
fn volume(reads: Arc<AtomicU64>) -> CountingDisk {
    let mut image = vec![0u8; TOTAL_SECTORS as usize * SECTOR];
    put16(&mut image, 11, SECTOR as u16);
    image[13] = 1; // sectors per cluster
    put16(&mut image, 14, RESERVED as u16);
    image[16] = 1; // one FAT
    put32(&mut image, 32, TOTAL_SECTORS);
    put32(&mut image, 36, FAT_SECTORS);
    put32(&mut image, 44, 2); // root cluster
    image[510] = 0x55;
    image[511] = 0xaa;

    let fat = RESERVED as usize * SECTOR;
    put32(&mut image, fat, 0x0fff_fff8);
    put32(&mut image, fat + 4, END_OF_CHAIN);
    put32(&mut image, fat + 8, END_OF_CHAIN); // root directory
    for k in 0..FILE_CLUSTERS {
        let cluster = 3 + k;
        let next = if k + 1 == FILE_CLUSTERS {
            END_OF_CHAIN
        } else {
            cluster + 1
        };
        put32(&mut image, fat + cluster as usize * 4, next);
    }

    let data = (RESERVED + FAT_SECTORS) as usize * SECTOR;
    let cluster_at = |cluster: u32| data + (cluster as usize - 2) * SECTOR;
    let root = cluster_at(2);
    image[root..root + 11].copy_from_slice(b"BIG     BIN");
    image[root + 11] = 0x20; // archive
    put16(&mut image, root + 20, 0); // first cluster, high half
    put16(&mut image, root + 26, 3); // first cluster, low half
    put32(&mut image, root + 28, FILE_CLUSTERS * SECTOR as u32);
    for k in 0..FILE_CLUSTERS {
        let start = cluster_at(3 + k);
        for (i, byte) in image[start..start + SECTOR].iter_mut().enumerate() {
            *byte = ((k as usize * 7 + i) % 251) as u8;
        }
    }
    CountingDisk {
        bytes: image,
        reads,
    }
}

#[test]
fn sequential_read_of_a_shared_file_is_linear() {
    let reads = Arc::new(AtomicU64::new(0));
    let fs = Arc::new(Fat32::mount(volume(Arc::clone(&reads))).expect("the PoC volume mounts"));
    let file = fs.open_shared("/BIG.BIN").expect("the PoC file opens");
    assert_eq!(file.len(), FILE_CLUSTERS * SECTOR as u32);

    // What the kernel does for `file_read`: at most 512 bytes per call.
    let before = reads.load(Ordering::Relaxed);
    let mut chunk = [0u8; SECTOR];
    for k in 0..FILE_CLUSTERS {
        let offset = u64::from(k) * SECTOR as u64;
        assert_eq!(file.read_at(offset, &mut chunk), Ok(SECTOR));
        let expected = (0..SECTOR).map(|i| ((k as usize * 7 + i) % 251) as u8);
        assert!(
            chunk.iter().copied().eq(expected),
            "wrong data in cluster {k}"
        );
    }
    let reads = reads.load(Ordering::Relaxed) - before;

    // Linear: one data read and at most a few FAT reads per call. The flaw
    // makes it N * (N - 1) / 2 FAT reads (about 2.1 million here).
    let budget = 4 * u64::from(FILE_CLUSTERS);
    assert!(
        reads <= budget,
        "reading {FILE_CLUSTERS} clusters in 512-byte calls cost {reads} disk reads \
         (budget {budget}): every call walks the FAT from the first cluster"
    );
}
