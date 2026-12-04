use super::*;
use kitty_storage::{WriteAt, WriteError};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};
const CLEAN: u32 = 1 << 27;
const NO_ERROR: u32 = 1 << 26;
#[derive(Clone, Debug, Eq, PartialEq)]
enum Event {
    Write(u64, Vec<u8>),
    Flush,
}
#[derive(Default)]
struct Control {
    events: RefCell<Vec<Event>>,
    fail_at: Cell<Option<usize>>,
    read_fail: Cell<Option<u64>>,
}
struct WritableDisk {
    data: Disk,
    control: Rc<Control>,
}
impl ReadAt for WritableDisk {
    fn byte_len(&self) -> u64 {
        self.data.byte_len()
    }
    fn read_exact_at(&self, at: u64, out: &mut [u8]) -> Result<(), ReadError> {
        if self
            .control
            .read_fail
            .get()
            .is_some_and(|fail| (at..at + out.len() as u64).contains(&fail))
        {
            return Err(ReadError);
        }
        self.data.read_exact_at(at, out)
    }
}
impl WriteAt for WritableDisk {
    fn write_all_at(&mut self, at: u64, input: &[u8]) -> Result<(), WriteError> {
        if at
            .checked_add(input.len() as u64)
            .is_none_or(|end| end > self.byte_len())
        {
            return Err(WriteError::Bounds);
        }
        let count = self.control.events.borrow().len();
        self.control
            .events
            .borrow_mut()
            .push(Event::Write(at, input.to_vec()));
        let mut position = at;
        let mut input = input;
        while !input.is_empty() {
            let start = (position % 512) as usize;
            let copied = input.len().min(512 - start);
            self.data.sector(position / 512)[start..start + copied]
                .copy_from_slice(&input[..copied]);
            input = &input[copied..];
            position += copied as u64;
        }
        if self.control.fail_at.get() == Some(count) {
            Err(WriteError::Io)
        } else {
            Ok(())
        }
    }
    fn flush(&mut self) -> Result<(), WriteError> {
        let count = self.control.events.borrow().len();
        self.control.events.borrow_mut().push(Event::Flush);
        if self.control.fail_at.get() == Some(count) {
            Err(WriteError::Io)
        } else {
            Ok(())
        }
    }
}
fn limits() -> AllocationLimits {
    AllocationLimits {
        max_volume_clusters: CLUSTERS,
        max_directory_entries: 128,
        max_pending_directories: 8,
    }
}
fn mirror(disk: &mut Disk) {
    let blocks: Vec<_> = disk
        .sectors
        .range(u64::from(RESERVED)..u64::from(RESERVED + FAT_SECTORS))
        .map(|(key, block)| (*key, *block))
        .collect();
    for (key, block) in blocks {
        disk.sectors.insert(key + u64::from(FAT_SECTORS), block);
    }
}
fn make_source(attributes: u8) -> WritableDisk {
    let mut data = Disk::new();
    data.link(0, 0x0fff_fff8);
    data.link(1, EOC);
    data.entry(2, 0, entry(b"FILE    TXT", attributes, 3, 518));
    data.link(3, 7);
    data.link(7, EOC);
    data.cluster(3).fill(b'A');
    data.cluster(7)[..6].fill(b'B');
    mirror(&mut data);
    WritableDisk {
        data,
        control: Rc::new(Control::default()),
    }
}
fn mount(source: WritableDisk) -> WritableFat32<WritableDisk> {
    Fat32::mount(source)
        .unwrap()
        .into_writable(limits())
        .unwrap_or_else(|_| panic!("writable mount"))
}
fn status(disk: &Disk, copy: u32) -> u32 {
    let mut raw = [0; 4];
    disk.read_exact_at(u64::from(RESERVED + copy * FAT_SECTORS) * 512 + 4, &mut raw)
        .unwrap();
    u32::from_le_bytes(raw)
}

#[test]
fn overwrites_fragmented_file_preserving_every_other_byte_and_finishes_clean() {
    let source = make_source(0);
    let control = Rc::clone(&source.control);
    let mut expected = source.data.sectors.clone();
    expected.get_mut(&u64::from(DATA_SECTOR)).unwrap()[11] = 0x20;
    expected.get_mut(&u64::from(DATA_SECTOR + 1)).unwrap()[510..].copy_from_slice(b"ki");
    expected.get_mut(&u64::from(DATA_SECTOR + 5)).unwrap()[..3].copy_from_slice(b"tty");
    let mut fs = mount(source);
    assert_eq!(fs.audit_report().unwrap().clusters, 3);
    assert!(control.events.borrow().is_empty());
    fs.overwrite("/file.txt", 510, b"kitty").unwrap();
    for copy in 0..2 {
        assert_eq!(
            status(&fs.read_only().unwrap().source.data, copy),
            EOC & !CLEAN
        );
    }
    let mut out = [0; 10];
    fs.read_only()
        .unwrap()
        .open("/FILE.TXT")
        .unwrap()
        .read_at(508, &mut out)
        .unwrap();
    assert_eq!(&out, b"AAkittyBBB");
    let events = control.events.borrow().clone();
    assert_eq!(
        &events[..3],
        [
            Event::Write(
                u64::from(RESERVED) * 512 + 4,
                (EOC & !CLEAN).to_le_bytes().to_vec()
            ),
            Event::Write(
                u64::from(RESERVED + FAT_SECTORS) * 512 + 4,
                (EOC & !CLEAN).to_le_bytes().to_vec()
            ),
            Event::Flush,
        ]
    );
    assert_eq!(
        events[3],
        Event::Write(u64::from(DATA_SECTOR) * 512 + 11, std::vec![0x20])
    );
    fs.flush().unwrap();
    assert_eq!(
        status(&fs.read_only().unwrap().source.data, 0),
        EOC & !CLEAN
    );
    let fs = fs.finish().unwrap_or_else(|_| panic!("clean finish"));
    assert_eq!(fs.source.data.sectors, expected);
    let events = control.events.borrow();
    assert_eq!(
        &events[events.len() - 4..],
        [
            Event::Flush,
            Event::Write(u64::from(RESERVED) * 512 + 4, EOC.to_le_bytes().to_vec()),
            Event::Write(
                u64::from(RESERVED + FAT_SECTORS) * 512 + 4,
                EOC.to_le_bytes().to_vec()
            ),
            Event::Flush,
        ]
    );
}

#[test]
fn preflight_rejects_bad_paths_bounds_and_read_only_files_without_dirtying_volume() {
    let source = make_source(0x20);
    let control = Rc::clone(&source.control);
    let mut fs = mount(source);
    for (path, offset, input, error) in [
        ("/FILE.TXT", 518, &b"x"[..], Error::Bounds),
        ("/FILE.TXT", u64::MAX, &b"x"[..], Error::Bounds),
        ("/FILE.TXT", 519, &b""[..], Error::Bounds),
        ("/missing", 0, &b"x"[..], Error::NotFound),
        ("/../FILE.TXT", 0, &b"x"[..], Error::InvalidPath),
        ("/", 0, &b"x"[..], Error::NotFile),
    ] {
        assert_eq!(fs.overwrite(path, offset, input), Err(error));
    }
    fs.overwrite("/FILE.TXT", 518, b"").unwrap();
    fs.finish().unwrap_or_else(|_| panic!("empty finish"));
    assert!(control.events.borrow().is_empty());
    let source = make_source(1);
    let control = Rc::clone(&source.control);
    let mut fs = mount(source);
    assert_eq!(fs.overwrite("/FILE.TXT", 0, b"x"), Err(Error::ReadOnlyFile));
    assert!(control.events.borrow().is_empty());
}

#[test]
fn conversion_rejects_dirty_error_mirror_crosslink_and_io_faults_without_writes() {
    for variant in 0..6 {
        let mut source = make_source(0x20);
        let error = match variant {
            0 => {
                source.data.link(1, EOC & !CLEAN);
                mirror(&mut source.data);
                Error::UncleanVolume
            }
            1 => {
                source.data.link(1, EOC & !NO_ERROR);
                mirror(&mut source.data);
                Error::UncleanVolume
            }
            2 => {
                source.data.link_in(1, 8, EOC);
                Error::InconsistentFat
            }
            3 => {
                source.data.entry(2, 1, entry(b"ALIAS   TXT", 0x20, 3, 518));
                Error::CrossLinkedCluster
            }
            4 => {
                source
                    .control
                    .read_fail
                    .set(Some(u64::from(RESERVED + FAT_SECTORS) * 512));
                Error::Read
            }
            _ => {
                source.data.link(1, 0);
                mirror(&mut source.data);
                Error::UncleanVolume
            }
        };
        let control = Rc::clone(&source.control);
        let (fs, actual) = Fat32::mount(source)
            .unwrap()
            .into_writable(limits())
            .err()
            .unwrap();
        assert_eq!(actual, error);
        assert!(control.events.borrow().is_empty());
        assert!(fs.open("/FILE.TXT").is_ok());
    }
}

#[test]
fn failures_at_every_dirty_archive_and_data_stage_poison_without_retry() {
    for failure in 0..6 {
        let source = make_source(0);
        let control = Rc::clone(&source.control);
        let mut fs = mount(source);
        control.fail_at.set(Some(failure));
        assert_eq!(fs.overwrite("/FILE.TXT", 510, b"kitty"), Err(Error::Write));
        assert_eq!(control.events.borrow().len(), failure + 1);
        assert_eq!(fs.overwrite("/FILE.TXT", 0, b"x"), Err(Error::Poisoned));
        assert_eq!(fs.flush(), Err(Error::Poisoned));
        assert!(matches!(fs.read_only(), Err(Error::Poisoned)));
        assert_eq!(fs.audit_report(), Err(Error::Poisoned));
        let (fs, error) = fs.finish().err().unwrap();
        assert_eq!(error, Error::Poisoned);
        drop(fs);
        assert_eq!(control.events.borrow().len(), failure + 1);
    }
}

#[test]
fn failures_at_each_finish_stage_do_not_return_a_clean_readable_mount() {
    for failure in 0..4 {
        let source = make_source(0x20);
        let control = Rc::clone(&source.control);
        let mut fs = mount(source);
        fs.overwrite("/FILE.TXT", 0, b"kitty").unwrap();
        let calls = control.events.borrow().len();
        control.fail_at.set(Some(calls + failure));
        let (fs, error) = fs.finish().err().unwrap();
        assert_eq!(error, Error::Write);
        assert!(matches!(fs.read_only(), Err(Error::Poisoned)));
        assert_eq!(fs.audit_report(), Err(Error::Poisoned));
        drop(fs);
        assert_eq!(control.events.borrow().len(), calls + failure + 1);
    }
}

#[test]
fn read_failure_after_partial_data_write_poisoned_and_dropped_mount_performs_no_io() {
    let source = make_source(0x20);
    let control = Rc::clone(&source.control);
    let mut fs = mount(source);
    control
        .read_fail
        .set(Some(u64::from(RESERVED) * 512 + 3 * 4));
    assert_eq!(fs.overwrite("/FILE.TXT", 510, b"kitty"), Err(Error::Read));
    assert!(matches!(fs.read_only(), Err(Error::Poisoned)));
    let calls = control.events.borrow().len();
    drop(fs);
    assert_eq!(control.events.borrow().len(), calls);
}

#[test]
fn inactive_fat_is_untouched_and_unfinished_mount_stays_dirty() {
    let mut source = make_source(0x20);
    source.data.boot()[40..42].copy_from_slice(&0x81u16.to_le_bytes());
    source.data.link(1, 0);
    source.data.link(3, 0);
    let original = source.data.sectors[&u64::from(RESERVED)];
    let mut fs = mount(source);
    fs.overwrite("/FILE.TXT", 0, b"kitty").unwrap();
    let source = fs.into_source();
    assert_eq!(source.data.sectors[&u64::from(RESERVED)], original);
    assert_eq!(status(&source.data, 1), EOC & !CLEAN);
    let (_, error) = Fat32::mount(source)
        .unwrap()
        .into_writable(limits())
        .err()
        .unwrap();
    assert_eq!(error, Error::UncleanVolume);
}
