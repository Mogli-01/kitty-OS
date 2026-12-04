extern crate std;

use super::*;
use kitty_fat32::{Fat32, ReadAt, ReadError};
use std::{collections::BTreeMap, string::ToString};

const SECTOR: usize = 512;
const DATA: u64 = 32 + 2 * 512;
const LENGTH: u64 = (DATA + 65_525) * SECTOR as u64;

struct Disk {
    sectors: BTreeMap<u64, [u8; SECTOR]>,
    fail_at: Option<u64>,
}

impl Disk {
    fn new() -> Self {
        let mut boot = [0; SECTOR];
        boot[11..13].copy_from_slice(&512u16.to_le_bytes());
        boot[13] = 1;
        boot[14..16].copy_from_slice(&32u16.to_le_bytes());
        boot[16] = 2;
        boot[32..36].copy_from_slice(&((DATA + 65_525) as u32).to_le_bytes());
        boot[36..40].copy_from_slice(&512u32.to_le_bytes());
        boot[44..48].copy_from_slice(&2u32.to_le_bytes());
        boot[510..].copy_from_slice(&[0x55, 0xaa]);
        let mut fat = [0; SECTOR];
        for cluster in 0..5 {
            fat[cluster * 4..cluster * 4 + 4].copy_from_slice(&0x0fff_ffffu32.to_le_bytes());
        }
        let mut root = [0; SECTOR];
        root[..32].copy_from_slice(&entry(b"BIN        ", 0x10, 3, 0));
        let mut bin = [0; SECTOR];
        bin[..32].copy_from_slice(&entry(b"CAT        ", 0x20, 4, 6));
        let mut data = [0; SECTOR];
        data[..6].copy_from_slice(b"012345");
        Self {
            sectors: BTreeMap::from([
                (0, boot),
                (32, fat),
                (DATA, root),
                (DATA + 1, bin),
                (DATA + 2, data),
            ]),
            fail_at: None,
        }
    }
}

fn entry(alias: &[u8; 11], kind: u8, cluster: u16, size: u32) -> [u8; 32] {
    let mut entry = [0; 32];
    entry[..11].copy_from_slice(alias);
    entry[11] = kind;
    entry[26..28].copy_from_slice(&cluster.to_le_bytes());
    entry[28..32].copy_from_slice(&size.to_le_bytes());
    entry
}

impl ReadAt for Disk {
    fn byte_len(&self) -> u64 {
        LENGTH
    }

    fn read_exact_at(&self, offset: u64, mut out: &mut [u8]) -> Result<(), ReadError> {
        let end = offset.checked_add(out.len() as u64).ok_or(ReadError)?;
        if end > LENGTH
            || self
                .fail_at
                .is_some_and(|byte| (offset..end).contains(&byte))
        {
            return Err(ReadError);
        }
        let mut position = offset;
        while !out.is_empty() {
            let sector = position / SECTOR as u64;
            let within = (position % SECTOR as u64) as usize;
            let count = out.len().min(SECTOR - within);
            let (head, tail) = out.split_at_mut(count);
            if let Some(bytes) = self.sectors.get(&sector) {
                head.copy_from_slice(&bytes[within..within + count]);
            } else {
                head.fill(0);
            }
            position += count as u64;
            out = tail;
        }
        Ok(())
    }
}

fn check_filesystem(fs: &impl FileSystem) {
    let mut file = fs.open("/bin/cat").unwrap();
    assert_eq!(file.len(), 6);
    assert!(!file.is_empty());
    let mut out = [b'X'; 4];
    assert_eq!(file.read_at(4, &mut out), Ok(2));
    assert_eq!(&out, b"45XX");
    assert_eq!(file.read_at(6, &mut out), Ok(0));
    assert_eq!(file.read_at(u64::MAX, &mut out), Ok(0));
    assert_eq!(file.read_at(0, &mut []), Ok(0));
    assert_eq!(file.read_at(0, &mut out), Ok(4));
    assert_eq!(&out, b"0123");
    let mut found = false;
    for entry in fs.read_dir("/bin").unwrap() {
        let entry = entry.unwrap();
        if entry.name().eq_ignore_ascii_case("cat") {
            assert_eq!(entry.kind(), Kind::File);
            // Names can safely be copied while the entry is alive.
            assert_eq!(entry.name().to_string().len(), 3);
            found = true;
        }
    }
    assert!(found);
    assert!(matches!(fs.open("/bin"), Err(Error::NotFile)));
    assert!(matches!(fs.open("/missing"), Err(Error::NotFound)));
    assert!(matches!(fs.read_dir("/bin/cat"), Err(Error::NotDirectory)));
    for path in [
        "",
        "bin/cat",
        "/bin//cat",
        "/bin/../cat",
        "/bin/./cat",
        "/bin/cat/",
    ] {
        assert!(matches!(fs.open(path), Err(Error::InvalidPath)), "{path}");
        assert!(
            matches!(fs.read_dir(path), Err(Error::InvalidPath)),
            "{path}"
        );
    }
}

#[test]
fn reads_archive_and_fat32_through_the_same_filesystem_interface() {
    let bytes = crate::tests::fixture();
    check_filesystem(&InitrdFs::mount(&bytes).unwrap());
    check_filesystem(&Fat32::mount(Disk::new()).unwrap());
}

#[test]
fn propagates_device_read_errors_and_terminates_failed_directory_iteration() {
    let mut disk = Disk::new();
    disk.fail_at = Some((DATA + 2) * SECTOR as u64);
    let fs = Fat32::mount(disk).unwrap();
    let mut file = FileSystem::open(&fs, "/bin/cat").unwrap();
    assert_eq!(
        ReadOnlyFile::read_at(&mut file, 0, &mut [0; 6]),
        Err(Error::Read)
    );

    let mut disk = Disk::new();
    disk.fail_at = Some(DATA * SECTOR as u64);
    let fs = Fat32::mount(disk).unwrap();
    let mut entries = FileSystem::read_dir(&fs, "/").unwrap();
    assert!(matches!(entries.next(), Some(Err(Error::Read))));
    assert!(entries.next().is_none());
    assert!(entries.next().is_none());
}

#[test]
fn preserves_corruption_errors_before_exposing_a_file_or_entry() {
    let mut disk = Disk::new();
    disk.sectors.get_mut(&32).unwrap()[16..20].copy_from_slice(&4u32.to_le_bytes());
    let fs = Fat32::mount(disk).unwrap();
    assert!(matches!(
        FileSystem::open(&fs, "/bin/cat"),
        Err(Error::Fat32(kitty_fat32::Error::InvalidChain))
    ));

    let mut disk = Disk::new();
    disk.sectors.get_mut(&DATA).unwrap()[11] = 0x40;
    let fs = Fat32::mount(disk).unwrap();
    let mut entries = FileSystem::read_dir(&fs, "/").unwrap();
    assert!(matches!(
        entries.next(),
        Some(Err(Error::Fat32(kitty_fat32::Error::InvalidEntry)))
    ));
    assert!(entries.next().is_none());
}

mod writable;
