//! Read a known fragmented file through GPT and the logical-sector adapter.

use kitty_fat32::Fat32;
use kitty_storage::{
    ReadError, ReadSectors, SectorReader,
    gpt::{Gpt, HeaderCopy},
};
use kitty_vfs::{File, InitrdFs, Inode};

const SECTOR_BYTES: usize = 512;

/// Immutable file from the validated initrd, exposed only in whole sectors.
struct Image<'a>(File<'a>);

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

pub(super) fn check(root: &InitrdFs<'_>) {
    use crate::console::debug_print;

    match read_fixture(root) {
        Ok(copy) => debug_print(format_args!(
            "[storage] GPT/FAT32 sector read verified ({copy:?} GPT)\n"
        )),
        Err(error) => debug_print(format_args!("[storage] sector read test failed: {error}\n")),
    }
}

fn read_fixture(root: &InitrdFs<'_>) -> Result<HeaderCopy, &'static str> {
    let Ok(Inode::File(image)) = root.lookup("/test/storage.img") else {
        return Err("missing test image");
    };
    if !image.len().is_multiple_of(SECTOR_BYTES) {
        return Err("partial sector in test image");
    }

    let disk = SectorReader::new(Image(image)).map_err(|_| "invalid sector geometry")?;
    let sector_bytes = disk.sector_bytes();
    let gpt = Gpt::read(disk, sector_bytes).map_err(|_| "invalid GPT")?;
    let partition = gpt.partition(1).ok_or("missing test partition")?;
    let volume = Fat32::mount(partition).map_err(|_| "cannot mount FAT32")?;
    let mut file = volume
        .open("/KITTY.TXT")
        .map_err(|_| "cannot open test file")?;
    let mut data = [0; SECTOR_BYTES + 8];
    let count = file
        .read_at((SECTOR_BYTES - 4) as u64, &mut data)
        .map_err(|_| "cannot read test file")?;
    if count != data.len()
        || data[..4] != [b'A'; 4]
        || data[4..4 + SECTOR_BYTES] != [b'B'; SECTOR_BYTES]
        || data[4 + SECTOR_BYTES..] != [b'C'; 4]
    {
        return Err("unexpected test file contents");
    }
    let eof = (2 * SECTOR_BYTES + 4) as u64;
    if file.read_at(eof, &mut data) != Ok(0) {
        return Err("read past the end of the test file");
    }
    Ok(gpt.header_copy())
}
