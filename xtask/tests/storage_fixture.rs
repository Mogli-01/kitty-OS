//! Verify generated disk formats with the actual GPT/FAT32 parsers, without QEMU.
use kitty_storage::{
    ReadAt, ReadError,
    gpt::{Gpt, HeaderCopy},
};
use kitty_vfs::{EntryInfo, FileSystem, Kind, ReadOnlyFile};
use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    process::Command,
    sync::{
        Mutex,
        atomic::{AtomicU64, Ordering},
    },
};

struct Temp(PathBuf);
impl Temp {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "kitty-native-fixture-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
#[derive(Debug)]
struct Disk {
    file: Mutex<File>,
    length: u64,
}
impl Disk {
    fn open(path: &Path) -> Self {
        let file = File::open(path).unwrap();
        let length = file.metadata().unwrap().len();
        Self {
            file: Mutex::new(file),
            length,
        }
    }
}
impl ReadAt for Disk {
    fn byte_len(&self) -> u64 {
        self.length
    }
    fn read_exact_at(&self, offset: u64, out: &mut [u8]) -> Result<(), ReadError> {
        if offset
            .checked_add(out.len() as u64)
            .is_none_or(|end| end > self.length)
        {
            return Err(ReadError);
        }
        let mut file = self.file.lock().map_err(|_| ReadError)?;
        file.seek(SeekFrom::Start(offset))
            .and_then(|_| file.read_exact(out))
            .map_err(|_| ReadError)
    }
}
impl Disk {
    fn open_writable(path: &Path) -> Self {
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .open(path)
            .unwrap();
        let length = file.metadata().unwrap().len();
        Self {
            file: Mutex::new(file),
            length,
        }
    }
}
impl kitty_storage::WriteAt for Disk {
    fn write_all_at(&mut self, offset: u64, input: &[u8]) -> Result<(), kitty_storage::WriteError> {
        if offset
            .checked_add(input.len() as u64)
            .is_none_or(|end| end > self.length)
        {
            return Err(kitty_storage::WriteError::Bounds);
        }
        let file = self
            .file
            .get_mut()
            .map_err(|_| kitty_storage::WriteError::Io)?;
        file.seek(SeekFrom::Start(offset))
            .and_then(|_| file.write_all(input))
            .map_err(|_| kitty_storage::WriteError::Io)
    }
    fn flush(&mut self) -> Result<(), kitty_storage::WriteError> {
        self.file
            .get_mut()
            .map_err(|_| kitty_storage::WriteError::Io)?
            .sync_data()
            .map_err(|_| kitty_storage::WriteError::Io)
    }
}
fn command(path: &Path, sector: u32) -> Command {
    let mut command = Command::new("python3");
    command
        .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("../tests/storage/make_fixture.py"))
        .arg("--raw")
        .arg("--sector-bytes")
        .arg(sector.to_string())
        .arg(path);
    command
}
fn fixture(temp: &Temp, sector: u32, backup: bool) -> PathBuf {
    let path = temp.0.join("disk.img");
    let mut command = command(&path, sector);
    if backup {
        command.arg("--backup-only");
    }
    let output = command.output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    path
}

#[test]
#[cfg_attr(miri, ignore = "requires Python subprocesses and the host filesystem")]
fn native_sizes_preserve_gpt_recovery_and_fragmented_file_reads() {
    for sector in [512, 1024, 2048, 4096] {
        for backup in [false, true] {
            let temp = Temp::new();
            let path = fixture(&temp, sector, backup);
            let gpt = Gpt::read(Disk::open(&path), sector).unwrap();
            assert_eq!(
                gpt.header_copy(),
                if backup {
                    HeaderCopy::Backup
                } else {
                    HeaderCopy::Primary
                }
            );
            let fs = kitty_fat32::Fat32::mount(gpt.into_partition(1).unwrap()).unwrap();
            assert_eq!(
                fs.audit_allocations(audit_limits()).unwrap(),
                kitty_fat32::AllocationAudit {
                    files: 1,
                    directories: 1,
                    clusters: 4,
                    directory_entries: 2,
                }
            );
            assert!(FileSystem::read_dir(&fs, "/").unwrap().any(|entry| {
                let entry = entry.unwrap();
                entry.name().eq_ignore_ascii_case("KITTY.TXT") && entry.kind() == Kind::File
            }));
            let mut file = FileSystem::open(&fs, "/KITTY.TXT").unwrap();
            assert_eq!(ReadOnlyFile::len(&file), u64::from(2 * sector + 4));
            let mut data = vec![0; sector as usize + 8];
            assert_eq!(
                file.read_at(u64::from(sector - 4), &mut data),
                Ok(data.len())
            );
            assert_eq!(&data[..4], b"AAAA");
            assert!(
                data[4..4 + sector as usize]
                    .iter()
                    .all(|byte| *byte == b'B')
            );
            assert_eq!(&data[4 + sector as usize..], b"CCCC");
            let eof = ReadOnlyFile::len(&file);
            assert_eq!(file.read_at(eof, &mut data), Ok(0));
        }
    }
}
#[test]
#[cfg_attr(miri, ignore = "requires Python subprocesses and the host filesystem")]
fn a_512_byte_gpt_unit_cannot_read_a_larger_native_disk() {
    for sector in [1024, 2048, 4096] {
        let temp = Temp::new();
        let path = fixture(&temp, sector, false);
        assert!(Gpt::read(Disk::open(&path), 512).is_err());
    }
}
#[test]
#[cfg_attr(miri, ignore = "requires Python subprocesses and the host filesystem")]
fn both_invalid_gpt_signatures_are_rejected_at_native_offsets() {
    for sector in [512, 4096] {
        let temp = Temp::new();
        let path = fixture(&temp, sector, false);
        let mut file = OpenOptions::new().write(true).open(&path).unwrap();
        let length = file.metadata().unwrap().len();
        for at in [u64::from(sector), length - u64::from(sector)] {
            file.seek(SeekFrom::Start(at)).unwrap();
            file.write_all(&[0; 8]).unwrap();
        }
        assert!(Gpt::read(Disk::open(&path), sector).is_err());
    }
}
#[test]
#[cfg_attr(miri, ignore = "requires Python subprocesses and the host filesystem")]
fn invalid_native_sizes_do_not_overwrite_an_existing_output() {
    let temp = Temp::new();
    let path = temp.0.join("preserve.img");
    fs::write(&path, b"preserve this file").unwrap();
    for sector in [0, 256, 8192] {
        assert!(!command(&path, sector).output().unwrap().status.success());
        assert_eq!(fs::read(&path).unwrap(), b"preserve this file");
    }
}
#[cfg(unix)]
#[test]
#[cfg_attr(miri, ignore = "requires Python subprocesses and the host filesystem")]
fn native_4k_raw_fixture_keeps_zero_regions_sparse() {
    use std::os::unix::fs::MetadataExt;
    let temp = Temp::new();
    let path = fixture(&temp, 4096, false);
    let metadata = fs::metadata(path).unwrap();
    assert!(metadata.len() > 256 * 1024 * 1024);
    assert!(metadata.blocks() * 512 < 1024 * 1024);
}

fn audit_limits() -> kitty_fat32::AllocationLimits {
    kitty_fat32::AllocationLimits {
        max_volume_clusters: 65_525,
        max_directory_entries: 128,
        max_pending_directories: 8,
    }
}

#[test]
#[cfg_attr(miri, ignore = "requires Python subprocesses and the host filesystem")]
fn cross_linked_files_are_rejected_at_all_native_sizes_before_any_write() {
    for sector in [512, 1024, 2048, 4096] {
        let temp = Temp::new();
        let path = temp.0.join("crosslinked.img");
        assert!(
            command(&path, sector)
                .arg("--cross-linked")
                .output()
                .unwrap()
                .status
                .success()
        );
        let gpt = Gpt::read(Disk::open(&path), sector).unwrap();
        let fs = kitty_fat32::Fat32::mount(gpt.into_partition(1).unwrap()).unwrap();
        // Both files remain valid for individual read-only access. The global
        // ownership check must detect their shared chain before enabling writes.
        assert!(FileSystem::open(&fs, "/KITTY.TXT").is_ok());
        assert!(FileSystem::open(&fs, "/ALIAS.TXT").is_ok());
        assert_eq!(
            fs.audit_allocations(audit_limits()),
            Err(kitty_fat32::Error::CrossLinkedCluster)
        );
    }
}

#[test]
#[cfg_attr(miri, ignore = "requires Python subprocesses and the host filesystem")]
fn fat32_overwrite_finishes_clean_and_preserves_every_other_byte_in_native_images() {
    for sector in [512u32, 1024, 2048, 4096] {
        for backup in [false, true] {
            let temp = Temp::new();
            let expected_temp = Temp::new();
            let path = fixture(&temp, sector, backup);
            let expected_path = fixture(&expected_temp, sector, backup);
            let gpt = Gpt::read(Disk::open_writable(&path), sector).unwrap();
            let first_lba = gpt
                .partitions()
                .iter()
                .find(|p| p.number() == 1)
                .unwrap()
                .first_lba();
            let partition = gpt
                .into_writable_partition(1)
                .unwrap_or_else(|_| panic!("writable partition"));
            let fs = kitty_fat32::Fat32::mount(partition).unwrap();
            let mut writer = fs
                .into_writable(audit_limits())
                .unwrap_or_else(|_| panic!("writable FAT32"));
            writer
                .overwrite("/KITTY.TXT", u64::from(sector - 2), b"kitty-fat32")
                .unwrap();
            writer.flush().unwrap();
            let mut read_back = [0; 11];
            writer
                .read_only()
                .unwrap()
                .open("/KITTY.TXT")
                .unwrap()
                .read_at(u64::from(sector - 2), &mut read_back)
                .unwrap();
            assert_eq!(&read_back, b"kitty-fat32");
            let finished = writer.finish().unwrap_or_else(|_| panic!("clean finish"));
            // A second writable conversion proves the clean markers persisted
            // and both FAT copies still agree after the first lifecycle.
            let writer = finished
                .into_writable(audit_limits())
                .unwrap_or_else(|_| panic!("clean remount"));
            let _finished = writer
                .finish()
                .unwrap_or_else(|_| panic!("unchanged finish"));
            let mut expected = OpenOptions::new()
                .read(true)
                .write(true)
                .open(&expected_path)
                .unwrap();
            let mut boot = [0; 512];
            expected
                .seek(SeekFrom::Start(first_lba * u64::from(sector)))
                .unwrap();
            expected.read_exact(&mut boot).unwrap();
            let reserved = u64::from(u16::from_le_bytes([boot[14], boot[15]]));
            let fat_sectors = u64::from(u32::from_le_bytes(boot[36..40].try_into().unwrap()));
            let data_lba = first_lba + reserved + u64::from(boot[16]) * fat_sectors;
            expected
                .seek(SeekFrom::Start((data_lba + 2) * u64::from(sector) - 2))
                .unwrap();
            expected.write_all(b"ki").unwrap();
            expected
                .seek(SeekFrom::Start((data_lba + 5) * u64::from(sector)))
                .unwrap();
            expected.write_all(b"tty-fat32").unwrap();
            drop(expected);
            let mut actual = File::open(&path).unwrap();
            let mut expected = File::open(expected_path).unwrap();
            let mut position = 0;
            loop {
                let mut left = [0; 8192];
                let mut right = [0; 8192];
                let count = actual.read(&mut left).unwrap();
                expected.read_exact(&mut right[..count]).unwrap();
                if count == 0 {
                    assert_eq!(expected.read(&mut right).unwrap(), 0);
                    break;
                }
                if let Some(index) = left[..count]
                    .iter()
                    .zip(&right[..count])
                    .position(|(a, b)| a != b)
                {
                    panic!(
                        "unexpected changed byte at {} for native {sector}",
                        position + index
                    );
                }
                position += count;
            }
        }
    }
}

#[test]
#[cfg_attr(miri, ignore = "requires Python subprocesses and the host filesystem")]
fn write_fixture_flags_reach_the_expected_gpt_and_fat32_guards() {
    for flag in [
        "--dirty",
        "--mirror-mismatch",
        "--read-only-partition",
        "--read-only-file",
        "--unarchived",
    ] {
        let temp = Temp::new();
        let path = temp.0.join("guard.img");
        assert!(
            command(&path, 512)
                .arg(flag)
                .output()
                .unwrap()
                .status
                .success()
        );
        let gpt = Gpt::read(Disk::open_writable(&path), 512).unwrap();
        let first = gpt
            .partitions()
            .iter()
            .find(|p| p.number() == 1)
            .unwrap()
            .first_lba();
        let partition = gpt.into_writable_partition(1);
        if flag == "--read-only-partition" {
            assert!(matches!(
                partition,
                Err((_, kitty_storage::gpt::Error::ReadOnlyPartition))
            ));
            continue;
        }
        let volume =
            kitty_fat32::Fat32::mount(partition.unwrap_or_else(|_| panic!("partition"))).unwrap();
        let writer = volume.into_writable(audit_limits());
        match flag {
            "--dirty" => assert!(matches!(
                writer,
                Err((_, kitty_fat32::Error::UncleanVolume))
            )),
            "--mirror-mismatch" => assert!(matches!(
                writer,
                Err((_, kitty_fat32::Error::InconsistentFat))
            )),
            "--read-only-file" => {
                let mut writer = writer.unwrap_or_else(|_| panic!("mount"));
                assert_eq!(
                    writer.overwrite("/KITTY.TXT", 0, b"X"),
                    Err(kitty_fat32::Error::ReadOnlyFile)
                );
                writer
                    .finish()
                    .unwrap_or_else(|_| panic!("unchanged finish"));
            }
            "--unarchived" => {
                let mut raw = File::open(&path).unwrap();
                let mut boot = [0; 512];
                raw.seek(SeekFrom::Start(first * 512)).unwrap();
                raw.read_exact(&mut boot).unwrap();
                let reserved = u64::from(u16::from_le_bytes([boot[14], boot[15]]));
                let sectors = u64::from(u32::from_le_bytes(boot[36..40].try_into().unwrap()));
                let at = (first + reserved + u64::from(boot[16]) * sectors) * 512 + 11;
                let mut attr = [0; 1];
                raw.seek(SeekFrom::Start(at)).unwrap();
                raw.read_exact(&mut attr).unwrap();
                assert_eq!(attr, [0]);
                let mut writer = writer.unwrap_or_else(|_| panic!("mount"));
                writer.overwrite("/KITTY.TXT", 0, b"X").unwrap();
                writer.finish().unwrap_or_else(|_| panic!("clean finish"));
                raw.seek(SeekFrom::Start(at)).unwrap();
                raw.read_exact(&mut attr).unwrap();
                assert_eq!(attr, [0x20]);
            }
            _ => unreachable!(),
        }
    }
}
