//! Read a known fragmented file through GPT and the logical-sector adapter.

use kitty_fat32::Fat32;
#[cfg(any(
    feature = "selftest-sector-storage",
    all(feature = "selftest-virtio-storage", not(feature = "virtio-block"))
))]
use kitty_storage::ReadError;
use kitty_storage::{
    ReadSectors, SectorReader,
    gpt::{Gpt, HeaderCopy},
};
#[cfg(feature = "selftest-sector-storage")]
use kitty_vfs::{File, InitrdFs, Inode};

const SECTOR_BYTES: usize = 512;

/// Immutable file from the validated initrd, exposed only in whole sectors.
#[cfg(feature = "selftest-sector-storage")]
struct Image<'a>(File<'a>);

#[cfg(feature = "selftest-sector-storage")]
impl ReadSectors for Image<'_> {
    fn sector_bytes(&self) -> u32 {
        SECTOR_BYTES as u32
    }

    fn sector_count(&self) -> u64 {
        (self.0.len() / SECTOR_BYTES) as u64
    }

    fn read_sectors(&self, first: u64, out: &mut [u8]) -> Result<(), ReadError> {
        if !out.len().is_multiple_of(SECTOR_BYTES) {
            return Err(ReadError);
        }
        let offset = first.checked_mul(SECTOR_BYTES as u64).ok_or(ReadError)?;
        (self.0.read_at(offset, out) == out.len())
            .then_some(())
            .ok_or(ReadError)
    }
}

#[cfg(feature = "selftest-sector-storage")]
pub(super) fn check(root: &InitrdFs<'_>) {
    use crate::console::debug_print;

    match read_fixture(root) {
        Ok(copy) => debug_print(format_args!(
            "[storage] GPT/FAT32 sector read verified ({copy:?} GPT)\n"
        )),
        Err(error) => debug_print(format_args!("[storage] sector read test failed: {error}\n")),
    }
}

#[cfg(feature = "selftest-sector-storage")]
fn read_fixture(root: &InitrdFs<'_>) -> Result<HeaderCopy, &'static str> {
    let Ok(Inode::File(image)) = root.lookup("/test/storage.img") else {
        return Err("missing test image");
    };
    if !image.len().is_multiple_of(SECTOR_BYTES) {
        return Err("partial sector in test image");
    }

    verify(Image(image))
}

pub(super) fn verify(device: impl ReadSectors) -> Result<HeaderCopy, &'static str> {
    let disk = SectorReader::new(device).map_err(|_| "invalid sector geometry")?;
    let sector_bytes = disk.sector_bytes();
    let gpt = Gpt::read(disk, sector_bytes).map_err(|_| "invalid GPT")?;
    let copy = gpt.header_copy();
    let partition = gpt
        .into_partition(1)
        .map_err(|_| "missing test partition")?;
    let volume = Fat32::mount(partition).map_err(|_| "cannot mount FAT32")?;
    let audit = volume
        .audit_allocations(kitty_fat32::AllocationLimits {
            max_volume_clusters: 65_525,
            max_directory_entries: 128,
            max_pending_directories: 8,
        })
        .map_err(|error| match error {
            kitty_fat32::Error::CrossLinkedCluster => "cross-linked FAT32",
            _ => "FAT32 allocation audit",
        })?;
    if (
        audit.files,
        audit.directories,
        audit.clusters,
        audit.directory_entries,
    ) != (1, 1, 4, 2)
    {
        return Err("allocation audit report");
    }
    crate::console::debug_print(format_args!(
        "[fat32] allocation audit verified: one file, one directory, four unique clusters\n"
    ));
    verify_file(&volume, sector_bytes as usize)?;
    let volume = alloc::sync::Arc::new(volume);
    let file = volume
        .open_shared("/KITTY.TXT")
        .map_err(|_| "cannot open shared file")?;
    drop(volume);
    verify_open_file(file, sector_bytes as usize)?;
    crate::console::debug_print(format_args!(
        "[vfs] shared FAT32 file retained its mount: contents and EOF verified\n"
    ));
    Ok(copy)
}

fn verify_file(fs: &impl kitty_vfs::FileSystem, sector_bytes: usize) -> Result<(), &'static str> {
    use kitty_vfs::{EntryInfo, Kind};

    let mut found = false;
    for entry in fs.read_dir("/").map_err(|_| "cannot list test directory")? {
        let entry = entry.map_err(|_| "cannot read test directory entry")?;
        if entry.name().eq_ignore_ascii_case("KITTY.TXT") && entry.kind() == Kind::File {
            found = true;
        }
    }
    if !found {
        return Err("test file missing from VFS directory");
    }
    let file = fs.open("/KITTY.TXT").map_err(|_| "cannot open test file")?;
    verify_open_file(file, sector_bytes)?;
    crate::console::debug_print(format_args!(
        "[vfs] filesystem interface verified: directory, file, length and EOF\n"
    ));
    Ok(())
}

fn verify_open_file(
    file: impl kitty_vfs::ReadOnlyFile,
    sector_bytes: usize,
) -> Result<(), &'static str> {
    match sector_bytes {
        SECTOR_BYTES => verify_native_file::<{ SECTOR_BYTES + 8 }>(file),
        1024 => verify_native_file::<{ 1024 + 8 }>(file),
        2048 => verify_native_file::<{ 2048 + 8 }>(file),
        4096 => verify_native_file::<{ 4096 + 8 }>(file),
        _ => Err("unsupported fixture sector size"),
    }
}

// Keep the common 512-byte path's scratch frame small, including debug kernels.
#[inline(never)]
fn verify_native_file<const BUFFER: usize>(
    mut file: impl kitty_vfs::ReadOnlyFile,
) -> Result<(), &'static str> {
    let sector_bytes = BUFFER - 8;
    let eof = (2 * sector_bytes + 4) as u64;
    if file.len() != eof || file.is_empty() {
        return Err("unexpected VFS file length");
    }
    let mut data = [0; BUFFER];
    let count = file
        .read_at((sector_bytes - 4) as u64, &mut data)
        .map_err(|_| "cannot read test file")?;
    if count != data.len()
        || data[..4] != [b'A'; 4]
        || data[4..4 + sector_bytes].iter().any(|byte| *byte != b'B')
        || data[4 + sector_bytes..] != [b'C'; 4]
    {
        return Err("unexpected test file contents");
    }
    if file.read_at(eof, &mut data) != Ok(0) {
        return Err("read past the end of the test file");
    }
    Ok(())
}

#[cfg(all(feature = "selftest-virtio-storage", not(feature = "virtio-block")))]
pub(super) fn read_disk<M: kitty_hal::DmaMemory>(
    queue: &mut kitty_pci::OwnedVirtioBlockQueue<M>,
    notify: &impl kitty_hal::RegisterBlock,
    notify_offset: u64,
    capacity: u64,
) -> Result<&'static str, &'static str> {
    use core::cell::RefCell;

    struct Disk<'a, M: kitty_hal::DmaMemory, N> {
        queue: RefCell<&'a mut kitty_pci::OwnedVirtioBlockQueue<M>>,
        notify: &'a N,
        offset: u64,
        capacity: u64,
    }

    impl<M: kitty_hal::DmaMemory, N: kitty_hal::RegisterBlock> ReadSectors for Disk<'_, M, N> {
        fn sector_bytes(&self) -> u32 {
            SECTOR_BYTES as u32
        }

        fn sector_count(&self) -> u64 {
            self.capacity
        }

        fn read_sectors(&self, first: u64, out: &mut [u8]) -> Result<(), ReadError> {
            let count = (out.len() / SECTOR_BYTES) as u64;
            if !out.len().is_multiple_of(SECTOR_BYTES)
                || first
                    .checked_add(count)
                    .is_none_or(|end| end > self.capacity)
            {
                return Err(ReadError);
            }
            let mut queue = self.queue.try_borrow_mut().map_err(|_| ReadError)?;
            for (index, sector) in out.as_chunks_mut::<SECTOR_BYTES>().0.iter_mut().enumerate() {
                queue
                    .read_sector(
                        first + index as u64,
                        sector,
                        self.notify,
                        self.offset,
                        10_000_000,
                    )
                    .map_err(|_| ReadError)?;
            }
            Ok(())
        }
    }

    let source = Disk {
        queue: RefCell::new(queue),
        notify,
        offset: notify_offset,
        capacity,
    };
    match verify(source)? {
        HeaderCopy::Primary => Ok("Primary"),
        HeaderCopy::Backup => Ok("Backup"),
    }
}
