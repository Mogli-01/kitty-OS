//! Shared read-only operations for archive and block-backed filesystems.

mod writable;
pub use writable::{FileKey, WritableFileSystem};

use crate::{DirectoryEntry, Error, File, InitrdFs, Inode, Kind, ReadDir};

/// An open read-only file, bounded to its declared length.
/// A failed read may have changed part of the destination. Only consume
/// the destination when the operation succeeds.
pub trait ReadOnlyFile {
    fn len(&self) -> u64;
    fn is_empty(&self) -> bool {
        self.len() == 0
    }
    fn read_at(&mut self, offset: u64, out: &mut [u8]) -> Result<usize, Error>;
}

/// Entry names borrow from the entry itself, allowing both archive-backed
/// names and names decoded from a disk directory without extra allocation.
pub trait EntryInfo {
    fn name(&self) -> &str;
    fn kind(&self) -> Kind;
}

/// Read-only filesystem operations for trusted kernel code. Paths are
/// canonical and absolute. This interface grants no process access rights;
/// the kernel must check capabilities before calling it. Sources must stay
/// stable while borrowed views exist. Immutable mounts and owned read-only
/// files require a stable source throughout their lifetime; writable owners
/// permit changes only through an exclusive borrow, excluding borrowed views.
pub trait FileSystem {
    type File<'fs>: ReadOnlyFile
    where
        Self: 'fs;
    type Entry<'fs>: EntryInfo
    where
        Self: 'fs;
    type ReadDir<'fs>: Iterator<Item = Result<Self::Entry<'fs>, Error>>
    where
        Self: 'fs;

    fn open(&self, path: &str) -> Result<Self::File<'_>, Error>;
    fn read_dir(&self, path: &str) -> Result<Self::ReadDir<'_>, Error>;
}

impl ReadOnlyFile for File<'_> {
    fn len(&self) -> u64 {
        File::len(*self) as u64
    }

    fn read_at(&mut self, offset: u64, out: &mut [u8]) -> Result<usize, Error> {
        Ok(File::read_at(*self, offset, out))
    }
}

impl EntryInfo for DirectoryEntry<'_> {
    fn name(&self) -> &str {
        self.name
    }
    fn kind(&self) -> Kind {
        self.kind
    }
}

pub struct InitrdEntries<'fs, 'image>(ReadDir<'fs, 'image>);

impl<'image> Iterator for InitrdEntries<'_, 'image> {
    type Item = Result<DirectoryEntry<'image>, Error>;

    fn next(&mut self) -> Option<Self::Item> {
        self.0.next().map(Ok)
    }
}

impl<'image> FileSystem for InitrdFs<'image> {
    type File<'fs>
        = File<'image>
    where
        Self: 'fs;
    type Entry<'fs>
        = DirectoryEntry<'image>
    where
        Self: 'fs;
    type ReadDir<'fs>
        = InitrdEntries<'fs, 'image>
    where
        Self: 'fs;

    fn open(&self, path: &str) -> Result<Self::File<'_>, Error> {
        match self.lookup(path)? {
            Inode::File(file) => Ok(file),
            Inode::Directory => Err(Error::NotFile),
        }
    }

    fn read_dir(&self, path: &str) -> Result<Self::ReadDir<'_>, Error> {
        InitrdFs::read_dir(self, path).map(InitrdEntries)
    }
}

fn fat_error(error: kitty_fat32::Error) -> Error {
    match error {
        kitty_fat32::Error::Read => Error::Read,
        kitty_fat32::Error::InvalidPath => Error::InvalidPath,
        kitty_fat32::Error::NotFound => Error::NotFound,
        kitty_fat32::Error::NotDirectory => Error::NotDirectory,
        kitty_fat32::Error::NotFile => Error::NotFile,
        other => Error::Fat32(other),
    }
}

impl<R: kitty_fat32::ReadAt> ReadOnlyFile for kitty_fat32::File<'_, R> {
    fn len(&self) -> u64 {
        u64::from(kitty_fat32::File::len(self))
    }

    fn read_at(&mut self, offset: u64, out: &mut [u8]) -> Result<usize, Error> {
        kitty_fat32::File::read_at(self, offset, out).map_err(fat_error)
    }
}

impl<R: kitty_fat32::ReadAt> ReadOnlyFile for kitty_fat32::SharedFile<R> {
    fn len(&self) -> u64 {
        u64::from(kitty_fat32::SharedFile::len(self))
    }

    fn read_at(&mut self, offset: u64, out: &mut [u8]) -> Result<usize, Error> {
        kitty_fat32::SharedFile::read_at(self, offset, out).map_err(fat_error)
    }
}

impl EntryInfo for kitty_fat32::DirectoryEntry {
    fn name(&self) -> &str {
        kitty_fat32::DirectoryEntry::name(self)
    }
    fn kind(&self) -> Kind {
        match self.kind {
            kitty_fat32::Kind::File => Kind::File,
            kitty_fat32::Kind::Directory => Kind::Directory,
        }
    }
}

pub struct Fat32Entries<'fs, R>(kitty_fat32::ReadDir<'fs, R>);

impl<R: kitty_fat32::ReadAt> Iterator for Fat32Entries<'_, R> {
    type Item = Result<kitty_fat32::DirectoryEntry, Error>;

    fn next(&mut self) -> Option<Self::Item> {
        self.0.next().map(|result| result.map_err(fat_error))
    }
}

impl<R: kitty_fat32::ReadAt> FileSystem for kitty_fat32::Fat32<R> {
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
        kitty_fat32::Fat32::open(self, path).map_err(fat_error)
    }

    fn read_dir(&self, path: &str) -> Result<Self::ReadDir<'_>, Error> {
        kitty_fat32::Fat32::read_dir(self, path)
            .map(Fat32Entries)
            .map_err(fat_error)
    }
}

#[cfg(test)]
mod tests;
