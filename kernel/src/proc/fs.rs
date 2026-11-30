//! Read-only DIR and FILE objects backed by initrd or an opt-in disk mount
//! (Phase 6d, docs/FASE6.md §6, D-058, D-064).
//!
//! There are no global paths: a process can only open something
//! *relative to a directory handle it already has* (`open_at`). The path
//! is untrusted: it must be relative, made of plain components (no empty,
//! `.` or `..` component), so it can never leave the directory of the
//! handle. Everything is read-only; nothing here can write.

use alloc::string::String;
use alloc::sync::Arc;

use kitty_vfs::{InitrdFs, Inode};

use crate::sync::IrqSpinLock;

/// Longest relative path accepted by `open_at`.
pub const MAX_PATH: usize = 255;

/// A directory of the root, by canonical absolute path (`/`, `/sbin`).
pub struct Dir {
    path: String,
    #[cfg(feature = "disk-fs")]
    disk: Option<Arc<DiskFs>>,
}

#[cfg(feature = "disk-fs")]
type DiskReader = kitty_storage::gpt::OwnedPartitionView<
    kitty_storage::SectorReader<crate::devices::virtio_block::Disk>,
>;
#[cfg(feature = "disk-fs")]
type DiskFs = kitty_fat32::Fat32<DiskReader>;

/// An immutable file identity with its backing storage retained.
#[derive(Clone)]
pub enum File {
    Initrd(kitty_vfs::File<'static>),
    #[cfg(feature = "disk-fs")]
    Disk(Arc<kitty_fat32::SharedFile<DiskReader>>),
}

impl File {
    pub fn len(&self) -> usize {
        match self {
            Self::Initrd(file) => file.len(),
            #[cfg(feature = "disk-fs")]
            Self::Disk(file) => file.len() as usize,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn read_at(&self, offset: u64, out: &mut [u8]) -> Result<usize, FsError> {
        match self {
            Self::Initrd(file) => Ok(file.read_at(offset, out)),
            #[cfg(feature = "disk-fs")]
            Self::Disk(file) => file.read_at(offset, out).map_err(|_| FsError::Io),
        }
    }

    pub fn same(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Initrd(a), Self::Initrd(b)) => a == b,
            #[cfg(feature = "disk-fs")]
            (Self::Disk(a), Self::Disk(b)) => Arc::ptr_eq(a, b),
            #[cfg(feature = "disk-fs")]
            _ => false,
        }
    }
}

impl Dir {
    /// Its canonical path (for diagnostics; no kernel addresses).
    pub fn path(&self) -> &str {
        &self.path
    }
}

/// What `open_at` found.
pub enum Opened {
    /// A file.
    File(File),
    /// A directory.
    Dir(Arc<Dir>),
}

/// Why `open_at` failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FsError {
    /// Malformed path (absolute, empty, `.`/`..`, too long, not UTF-8).
    BadPath,
    /// Nothing there.
    NotFound,
    /// No root mounted (booted without an initrd).
    NoRoot,
    /// Storage failed or the filesystem is corrupt.
    Io,
}

static ROOT: IrqSpinLock<Option<Arc<InitrdFs<'static>>>> = IrqSpinLock::new(None);

/// Mounts the validated initrd as the processes' root. First call wins.
pub fn mount(archive: &'static [u8]) -> Result<(), kitty_vfs::Error> {
    let fs = InitrdFs::mount(archive)?;
    let mut root = ROOT.lock();
    if root.is_none() {
        *root = Some(Arc::new(fs));
    }
    Ok(())
}

/// The root directory, if a root is mounted.
pub fn root_dir() -> Option<Arc<Dir>> {
    ROOT.lock().as_ref().map(|_| {
        Arc::new(Dir {
            path: String::from("/"),
            #[cfg(feature = "disk-fs")]
            disk: None,
        })
    })
}

/// Checks that `rel` is a relative path of plain components.
fn valid_relative(rel: &str) -> bool {
    !rel.is_empty()
        && rel.len() <= MAX_PATH
        && !rel.starts_with('/')
        && rel
            .split('/')
            .all(|c| !c.is_empty() && c != "." && c != ".." && !c.contains('\0'))
}

/// Opens `rel` inside `dir`.
pub fn open_at(dir: &Dir, rel: &str) -> Result<Opened, FsError> {
    if !valid_relative(rel) {
        return Err(FsError::BadPath);
    }
    let mut path = String::new();
    path.try_reserve(dir.path.len() + 1 + rel.len())
        .map_err(|_| FsError::BadPath)?;
    path.push_str(&dir.path);
    if !path.ends_with('/') {
        path.push('/');
    }
    path.push_str(rel);
    #[cfg(feature = "disk-fs")]
    {
        if let Some(volume) = &dir.disk {
            return open_disk(Arc::clone(volume), path);
        }
        if path == "/disk" || path.starts_with("/disk/") {
            let volume = DISK.lock().as_ref().map(Arc::clone);
            if let Some(volume) = volume {
                let path = if path == "/disk" { "/" } else { &path[5..] };
                return open_disk(volume, String::from(path));
            }
        }
    }
    let fs = ROOT
        .lock()
        .as_ref()
        .map(Arc::clone)
        .ok_or(FsError::NoRoot)?;
    match fs.lookup(&path) {
        Ok(Inode::File(file)) => Ok(Opened::File(File::Initrd(file))),
        Ok(Inode::Directory) => Ok(Opened::Dir(Arc::new(Dir {
            path,
            #[cfg(feature = "disk-fs")]
            disk: None,
        }))),
        Err(kitty_vfs::Error::NotFound) => Err(FsError::NotFound),
        Err(_) => Err(FsError::BadPath),
    }
}

/// Self-test of the path rules (no root needed).
pub fn selftest_paths() -> bool {
    let bad = ["", "/etc", "../etc", "etc/..", "./x", "a//b", "a/", "a\0b"];
    let good = ["etc", "etc/kitty.txt", "sbin/init"];
    bad.iter().all(|p| !valid_relative(p)) && good.iter().all(|p| valid_relative(p))
}

#[cfg(feature = "disk-fs")]
static DISK: IrqSpinLock<Option<Arc<DiskFs>>> = IrqSpinLock::new(None);

/// Boot-thread-only mount of GPT partition 1 at /disk. Never replaces an
/// initrd entry or an existing mount; no storage I/O runs under ROOT/DISK.
#[cfg(feature = "disk-fs")]
pub fn mount_disk() -> Result<(), &'static str> {
    if DISK.lock().is_some() {
        return Ok(());
    }
    let root = ROOT
        .lock()
        .as_ref()
        .map(Arc::clone)
        .ok_or("no initrd root")?;
    if root.lookup("/disk") != Err(kitty_vfs::Error::NotFound) {
        return Err("initrd already owns /disk");
    }
    let device = crate::devices::virtio_block::disk().ok_or("no block device")?;
    let reader = kitty_storage::SectorReader::new(device).map_err(|_| "invalid disk geometry")?;
    let gpt = kitty_storage::gpt::Gpt::read(reader, 512).map_err(|_| "invalid GPT")?;
    let copy = gpt.header_copy();
    let partition = gpt.into_partition(1).map_err(|_| "missing partition 1")?;
    let volume = kitty_fat32::Fat32::mount(partition).map_err(|_| "invalid FAT32")?;
    let volume = Arc::new(volume);
    let mut mount = DISK.lock();
    if mount.is_none() {
        *mount = Some(volume);
    }
    drop(mount);
    crate::console::debug_print(format_args!(
        "[vfs] disk mounted read-only at /disk ({copy:?} GPT)\n"
    ));
    Ok(())
}

#[cfg(feature = "disk-fs")]
fn open_disk(volume: Arc<DiskFs>, path: String) -> Result<Opened, FsError> {
    match volume.open_shared(&path) {
        Ok(file) => Ok(Opened::File(File::Disk(Arc::new(file)))),
        Err(kitty_fat32::Error::NotFile) => {
            volume.read_dir(&path).map_err(disk_error)?;
            Ok(Opened::Dir(Arc::new(Dir {
                path,
                disk: Some(volume),
            })))
        }
        Err(error) => Err(disk_error(error)),
    }
}

#[cfg(feature = "disk-fs")]
fn disk_error(error: kitty_fat32::Error) -> FsError {
    match error {
        kitty_fat32::Error::NotFound => FsError::NotFound,
        kitty_fat32::Error::InvalidPath | kitty_fat32::Error::NotDirectory => FsError::BadPath,
        _ => FsError::Io,
    }
}

#[cfg(feature = "selftest-disk-fs")]
mod disk_test;
#[cfg(feature = "selftest-disk-fs")]
pub use disk_test::run as selftest_disk;
