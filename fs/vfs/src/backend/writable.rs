//! Owned file metadata and operations through one exclusive filesystem owner.
use super::{Error, Fat32Entries, FileSystem, fat_error};
use kitty_fat32::WritableFat32;
use kitty_storage::WriteAt;

/// Owned metadata key, with no source or filesystem borrow. This is not a
/// process capability. Getters expose cached metadata even after retirement;
/// only the filesystem owner can validate the key and perform I/O.
pub trait FileKey {
    fn len(&self) -> u64;
    fn is_empty(&self) -> bool {
        self.len() == 0
    }
    fn is_read_only(&self) -> bool;
}

/// Fixed-size writes through the live, exclusive owner. Keys may outlive that
/// owner, but foreign/retired keys must fail before I/O, even at EOF or for
/// empty operations. A failed read may partly change the output; consume it
/// only on success. Writes are not multi-sector atomic and may partly succeed.
///
/// The caller checks process rights and serializes access without holding an
/// IRQ-disabling lock across disk I/O. Inputs must be private stable buffers,
/// not user mappings that can change during an operation. Flush persists data
/// but does not finish a mount or mark it clean; clean shutdown is backend-
/// specific. Allocation, size and READ_ONLY changes are outside this contract.
pub trait WritableFileSystem: FileSystem {
    type Key: FileKey;

    fn open_key(&self, path: &str) -> Result<Self::Key, Error>;
    fn read_key(&self, key: &Self::Key, offset: u64, out: &mut [u8]) -> Result<usize, Error>;
    fn overwrite_key(&mut self, key: &Self::Key, offset: u64, input: &[u8]) -> Result<(), Error>;
    fn flush(&mut self) -> Result<(), Error>;
}

impl FileKey for kitty_fat32::FileKey {
    fn len(&self) -> u64 {
        kitty_fat32::FileKey::len(self)
    }
    fn is_read_only(&self) -> bool {
        kitty_fat32::FileKey::is_read_only(self)
    }
}

impl<R: WriteAt> FileSystem for WritableFat32<R> {
    type File<'fs>
        = kitty_fat32::File<'fs, R>
    where
        Self: 'fs;
    type Entry<'fs>
        = kitty_fat32::DirectoryEntry
    where
        Self: 'fs;
    type ReadDir<'fs>
        = Fat32Entries<'fs, R>
    where
        Self: 'fs;

    fn open(&self, path: &str) -> Result<Self::File<'_>, Error> {
        self.read_only()
            .map_err(fat_error)?
            .open(path)
            .map_err(fat_error)
    }
    fn read_dir(&self, path: &str) -> Result<Self::ReadDir<'_>, Error> {
        self.read_only()
            .map_err(fat_error)?
            .read_dir(path)
            .map(Fat32Entries)
            .map_err(fat_error)
    }
}

impl<R: WriteAt> WritableFileSystem for WritableFat32<R> {
    type Key = kitty_fat32::FileKey;

    fn open_key(&self, path: &str) -> Result<Self::Key, Error> {
        self.open_file(path).map_err(fat_error)
    }
    fn read_key(&self, key: &Self::Key, offset: u64, out: &mut [u8]) -> Result<usize, Error> {
        self.read_file(key, offset, out).map_err(fat_error)
    }
    fn overwrite_key(&mut self, key: &Self::Key, offset: u64, input: &[u8]) -> Result<(), Error> {
        self.overwrite_file(key, offset, input).map_err(fat_error)
    }
    fn flush(&mut self) -> Result<(), Error> {
        WritableFat32::flush(self).map_err(fat_error)
    }
}
