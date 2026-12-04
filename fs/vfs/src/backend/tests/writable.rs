use super::*;
use crate::{FileKey, WritableFileSystem};
use kitty_fat32::{AllocationLimits, WritableFat32};
use kitty_storage::{WriteAt, WriteError};
use std::{cell::Cell, rc::Rc};

#[derive(Default)]
struct Control {
    reads: Cell<usize>,
    writes: Cell<usize>,
    flushes: Cell<usize>,
    read_fail: Cell<Option<u64>>,
    write_fail: Cell<bool>,
    flush_fail: Cell<bool>,
}
struct WriteDisk {
    disk: Disk,
    control: Rc<Control>,
}
impl ReadAt for WriteDisk {
    fn byte_len(&self) -> u64 {
        self.disk.byte_len()
    }
    fn read_exact_at(&self, at: u64, out: &mut [u8]) -> Result<(), ReadError> {
        self.control.reads.set(self.control.reads.get() + 1);
        if self
            .control
            .read_fail
            .get()
            .is_some_and(|fail| (at..at + out.len() as u64).contains(&fail))
        {
            return Err(ReadError);
        }
        self.disk.read_exact_at(at, out)
    }
}
impl WriteAt for WriteDisk {
    fn write_all_at(&mut self, at: u64, mut input: &[u8]) -> Result<(), WriteError> {
        if at
            .checked_add(input.len() as u64)
            .is_none_or(|end| end > LENGTH)
        {
            return Err(WriteError::Bounds);
        }
        self.control.writes.set(self.control.writes.get() + 1);
        if self.control.write_fail.get() {
            return Err(WriteError::Io);
        }
        let mut position = at;
        while !input.is_empty() {
            let within = (position % SECTOR as u64) as usize;
            let count = input.len().min(SECTOR - within);
            self.disk
                .sectors
                .entry(position / SECTOR as u64)
                .or_insert([0; SECTOR])[within..within + count]
                .copy_from_slice(&input[..count]);
            position += count as u64;
            input = &input[count..];
        }
        Ok(())
    }
    fn flush(&mut self) -> Result<(), WriteError> {
        self.control.flushes.set(self.control.flushes.get() + 1);
        if self.control.flush_fail.get() {
            Err(WriteError::Io)
        } else {
            Ok(())
        }
    }
}
fn limits() -> AllocationLimits {
    AllocationLimits {
        max_volume_clusters: 65_525,
        max_directory_entries: 64,
        max_pending_directories: 4,
    }
}
fn mount(attributes: u8) -> (WritableFat32<WriteDisk>, Rc<Control>) {
    let mut disk = Disk::new();
    disk.sectors.get_mut(&(DATA + 1)).unwrap()[11] = attributes;
    let fat = *disk.sectors.get(&32).unwrap();
    disk.sectors.insert(32 + 512, fat);
    let control = Rc::new(Control::default());
    let fs = Fat32::mount(WriteDisk {
        disk,
        control: Rc::clone(&control),
    })
    .unwrap();
    (
        fs.into_writable(limits())
            .unwrap_or_else(|_| panic!("writable fixture")),
        control,
    )
}
fn operations(control: &Control) -> (usize, usize, usize) {
    (
        control.reads.get(),
        control.writes.get(),
        control.flushes.get(),
    )
}

fn exercise<S: WritableFileSystem>(fs: &mut S) -> S::Key {
    check_filesystem(fs);
    let key = fs.open_key("/bin/cat").unwrap();
    assert_eq!(FileKey::len(&key), 6);
    assert!(!FileKey::is_empty(&key));
    assert!(!FileKey::is_read_only(&key));
    fs.overwrite_key(&key, 1, b"kitty").unwrap();
    fs.flush().unwrap();
    let mut out = [0; 6];
    assert_eq!(fs.read_key(&key, 0, &mut out), Ok(6));
    assert_eq!(&out, b"0kitty");
    let mut borrowed = fs.open("/bin/cat").unwrap();
    assert_eq!(borrowed.read_at(0, &mut out), Ok(6));
    assert_eq!(&out, b"0kitty");
    key
}

#[test]
fn generic_vfs_keys_allow_mutation_and_borrowed_views_observe_current_data() {
    let (mut fs, control) = mount(0x20);
    let key = exercise(&mut fs);
    assert!(control.writes.get() > 0);
    assert!(control.flushes.get() > 0);
    let fs = fs.finish().unwrap_or_else(|_| panic!("finish"));
    let fs = fs
        .into_writable(limits())
        .unwrap_or_else(|_| panic!("remount"));
    let before = operations(&control);
    assert_eq!(
        fs.read_key(&key, 0, &mut [0; 6]),
        Err(Error::Fat32(kitty_fat32::Error::ForeignFile))
    );
    assert_eq!(operations(&control), before);
    let fresh = fs.open_key("/bin/cat").unwrap();
    let mut out = [0; 6];
    assert_eq!(fs.read_key(&fresh, 0, &mut out), Ok(6));
    assert_eq!(&out, b"0kitty");
}

#[test]
fn vfs_preserves_lookup_and_read_errors() {
    let (fs, control) = mount(0x20);
    assert!(matches!(fs.open_key("/bin"), Err(Error::NotFile)));
    assert!(matches!(fs.open_key("/missing"), Err(Error::NotFound)));
    for path in ["bin/cat", "/bin/../cat", "/bin//cat", "/bin/cat/"] {
        assert!(matches!(fs.open_key(path), Err(Error::InvalidPath)));
    }
    let key = fs.open_key("/bin/cat").unwrap();
    control.read_fail.set(Some((DATA + 2) * SECTOR as u64));
    let mut out = [0xa5; 6];
    assert_eq!(fs.read_key(&key, 0, &mut out), Err(Error::Read));
    assert_eq!(out, [0xa5; 6]);
}

#[test]
fn vfs_preserves_bounds_read_only_and_foreign_key_refusals_before_io() {
    let (mut fs, control) = mount(1);
    let key = fs.open_key("/bin/cat").unwrap();
    assert!(FileKey::is_read_only(&key));
    let before = operations(&control);
    assert_eq!(
        fs.overwrite_key(&key, 0, b"x"),
        Err(Error::Fat32(kitty_fat32::Error::ReadOnlyFile))
    );
    assert_eq!(operations(&control), before);
    let (mut fs, control) = mount(0x20);
    let own = fs.open_key("/bin/cat").unwrap();
    let before = operations(&control);
    let mut out = [0xa5; 6];
    assert_eq!(
        fs.read_key(&key, u64::MAX, &mut out),
        Err(Error::Fat32(kitty_fat32::Error::ForeignFile))
    );
    assert_eq!(
        fs.overwrite_key(&key, 0, b""),
        Err(Error::Fat32(kitty_fat32::Error::ForeignFile))
    );
    assert_eq!(fs.read_key(&own, u64::MAX, &mut out), Ok(0));
    assert_eq!(fs.overwrite_key(&own, 6, b""), Ok(()));
    assert_eq!(
        fs.overwrite_key(&own, 6, b"x"),
        Err(Error::Fat32(kitty_fat32::Error::Bounds))
    );
    assert_eq!(
        fs.overwrite_key(&own, u64::MAX, b"x"),
        Err(Error::Fat32(kitty_fat32::Error::Bounds))
    );
    assert_eq!(out, [0xa5; 6]);
    assert_eq!(operations(&control), before);
}

#[test]
fn vfs_preserves_write_flush_failures_and_poison_across_both_interfaces() {
    for fail_write in [true, false] {
        let (mut fs, control) = mount(0x20);
        let key = fs.open_key("/bin/cat").unwrap();
        if fail_write {
            control.write_fail.set(true);
            assert_eq!(
                fs.overwrite_key(&key, 0, b"kitty"),
                Err(Error::Fat32(kitty_fat32::Error::Write))
            );
        } else {
            fs.overwrite_key(&key, 0, b"kitty").unwrap();
            control.flush_fail.set(true);
            assert_eq!(
                WritableFileSystem::flush(&mut fs),
                Err(Error::Fat32(kitty_fat32::Error::Write))
            );
        }
        let before = operations(&control);
        let poison = Error::Fat32(kitty_fat32::Error::Poisoned);
        assert_eq!(fs.read_key(&key, 0, &mut [0; 6]), Err(poison));
        assert_eq!(fs.overwrite_key(&key, 0, b"kitty"), Err(poison));
        assert_eq!(WritableFileSystem::flush(&mut fs), Err(poison));
        assert!(matches!(fs.open_key("/bin/cat"), Err(e) if e == poison));
        assert!(matches!(FileSystem::open(&fs, "/bin/cat"), Err(e) if e == poison));
        assert!(matches!(FileSystem::read_dir(&fs, "/bin"), Err(e) if e == poison));
        assert_eq!(operations(&control), before);
    }
}
