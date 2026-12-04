//! Disposable FAT32 overwrite fixture over the real polling NVMe queue.
use super::WritableSource;
use crate::console::debug_print;
use core::cell::RefCell;
use kitty_fat32::{AllocationLimits, Error, Fat32};
use kitty_storage::{
    SectorWriter,
    gpt::{Error as GptError, Gpt},
};

use kitty_vfs::{Error as VfsError, FileKey, WritableFileSystem};

const PAYLOAD: &[u8] = b"kitty-fat32";
fn limits() -> AllocationLimits {
    AllocationLimits {
        max_volume_clusters: 65_525,
        max_directory_entries: 128,
        max_pending_directories: 8,
    }
}

pub(super) fn verify<M: kitty_hal::DmaMemory>(
    queue: &mut kitty_nvme::WriteQueue<M>,
    registers: &impl kitty_hal::RegisterBlock,
) -> Result<(), &'static str> {
    let geometry = queue.geometry();
    let bytes = geometry.sector_bytes();
    debug_print(format_args!("[fat32] NVMe native sectors: {bytes} bytes\n"));
    let source = WritableSource {
        queue: RefCell::new(queue),
        registers,
        geometry,
    };
    let disk = SectorWriter::new(source).map_err(|_| "FAT write geometry")?;
    let gpt = Gpt::read(disk, bytes).map_err(|_| "FAT write GPT")?;
    let copy = gpt.header_copy();
    let partition = match gpt.into_writable_partition(1) {
        Ok(partition) => partition,
        Err((_, GptError::ReadOnlyPartition)) => {
            debug_print(format_args!("[fat32] refused: read-only partition\n"));
            return Ok(());
        }
        Err(_) => return Err("FAT write partition"),
    };
    let volume = Fat32::mount(partition).map_err(|_| "FAT write mount")?;
    let mut writer = match volume.into_writable(limits()) {
        Ok(writer) => writer,
        Err((_, error)) => {
            let reason = match error {
                Error::UncleanVolume => "unclean volume",
                Error::InconsistentFat => "FAT mirror mismatch",
                Error::CrossLinkedCluster => "cross-linked clusters",
                _ => return Err("FAT write validation"),
            };
            debug_print(format_args!("[fat32] refused: {reason}\n"));
            return Ok(());
        }
    };
    let key = writer.open_key("/KITTY.TXT").map_err(|_| "FAT file key")?;
    if FileKey::len(&key) != u64::from(2 * bytes + 4) || FileKey::is_empty(&key) {
        return Err("VFS file key metadata");
    }
    let cloned = key.try_clone().map_err(|_| "FAT clone key")?;
    for (offset, input) in [
        (u64::MAX, PAYLOAD),
        (u64::from(2 * bytes + 4), b"x".as_slice()),
    ] {
        if !matches!(
            writer.overwrite_key(&key, offset, input),
            Err(VfsError::Fat32(Error::Bounds | Error::ReadOnlyFile))
        ) {
            return Err("FAT overwrite bounds");
        }
    }
    match writer.overwrite_key(&cloned, u64::from(bytes - 2), PAYLOAD) {
        Ok(()) => {}
        Err(VfsError::Fat32(Error::ReadOnlyFile)) => {
            writer
                .finish()
                .map_err(|_| "read-only file dirtied mount")?;
            debug_print(format_args!("[fat32] refused: read-only file\n"));
            return Ok(());
        }
        Err(VfsError::Fat32(Error::Write)) => {
            if WritableFileSystem::flush(&mut writer) != Err(VfsError::Fat32(Error::Poisoned))
                || writer.overwrite_key(&key, 0, PAYLOAD) != Err(VfsError::Fat32(Error::Poisoned))
                || writer.read_only().is_ok()
            {
                return Err("failed FAT write was reusable");
            }
            debug_print(format_args!(
                "[fat32] refused: backend write; mount poisoned\n"
            ));
            return Ok(());
        }
        Err(_) => return Err("FAT overwrite"),
    }
    WritableFileSystem::flush(&mut writer).map_err(|_| "FAT data flush")?;
    let mut out = [0; 11];
    writer
        .read_key(&key, u64::from(bytes - 2), &mut out)
        .map_err(|_| "FAT keyed read-back")?;
    if out != PAYLOAD {
        return Err("FAT read-back contents");
    }
    if cfg!(feature = "selftest-nvme-fat-unfinished") {
        let volume = Fat32::mount(writer.into_source()).map_err(|_| "unfinished FAT mount")?;
        if !matches!(
            volume.into_writable(limits()),
            Err((_, Error::UncleanVolume))
        ) {
            return Err("unfinished FAT volume became clean");
        }
        debug_print(format_args!(
            "[fat32] NVMe unfinished write verified: data flushed, dirty remount refused\n"
        ));
    } else {
        let volume = writer.finish().map_err(|_| "FAT clean finish")?;
        let mut writer = volume
            .into_writable(limits())
            .map_err(|_| "FAT clean remount")?;
        let mut denied = [0xa5; 11];
        if writer.read_key(&key, 0, &mut denied) != Err(VfsError::Fat32(Error::ForeignFile))
            || writer.overwrite_key(&cloned, 0, PAYLOAD) != Err(VfsError::Fat32(Error::ForeignFile))
            || denied != [0xa5; 11]
        {
            return Err("stale FAT key reached remounted source");
        }
        let fresh = writer.open_key("/KITTY.TXT").map_err(|_| "fresh FAT key")?;
        writer
            .read_key(&fresh, u64::from(bytes - 2), &mut out)
            .map_err(|_| "fresh FAT key read")?;
        if out != PAYLOAD {
            return Err("fresh FAT key contents");
        }
        writer.finish().map_err(|_| "FAT unchanged finish")?;
        debug_print(format_args!("[vfs] NVMe writable file keys verified\n"));
        debug_print(format_args!(
            "[fat32] NVMe file keys verified: clone, current contents, stale mount refused\n"
        ));
        debug_print(format_args!(
            "[fat32] NVMe overwrite verified: {copy:?} GPT, clean finish/remount\n"
        ));
    }
    Ok(())
}
