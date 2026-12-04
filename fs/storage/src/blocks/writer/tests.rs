extern crate std;
use super::*;
use std::{
    cell::{Cell, RefCell},
    vec,
    vec::Vec,
};

#[derive(Debug, Eq, PartialEq)]
enum Event {
    Read(u64, usize),
    Write(u64, usize),
    Flush,
}
struct Disk {
    bytes: u32,
    sectors: u64,
    data: Vec<u8>,
    events: RefCell<Vec<Event>>,
    fail_at: Option<usize>,
    calls: Cell<usize>,
}
impl Disk {
    fn new(bytes: u32) -> Self {
        Self {
            bytes,
            sectors: 4,
            data: (0..bytes as usize * 4).map(|i| (i % 251) as u8).collect(),
            events: RefCell::new(Vec::new()),
            fail_at: None,
            calls: Cell::new(0),
        }
    }
    fn fails(&self, event: Event) -> bool {
        self.events.borrow_mut().push(event);
        let at = self.calls.get();
        self.calls.set(at + 1);
        self.fail_at == Some(at)
    }
}
impl ReadSectors for Disk {
    fn sector_bytes(&self) -> u32 {
        self.bytes
    }
    fn sector_count(&self) -> u64 {
        self.sectors
    }
    fn read_sectors(&self, first: u64, out: &mut [u8]) -> Result<(), ReadError> {
        if self.fails(Event::Read(first, out.len())) {
            return Err(ReadError);
        }
        assert!(out.len().is_multiple_of(self.bytes as usize));
        let at = first as usize * self.bytes as usize;
        out.copy_from_slice(&self.data[at..at + out.len()]);
        Ok(())
    }
}
impl WriteSectors for Disk {
    fn write_sectors(&mut self, first: u64, input: &[u8]) -> Result<(), WriteError> {
        let failed = self.fails(Event::Write(first, input.len()));
        assert!(input.len().is_multiple_of(self.bytes as usize));
        let at = first as usize * self.bytes as usize;
        // A failed hardware operation may already have changed the medium.
        self.data[at..at + input.len()].copy_from_slice(input);
        if failed { Err(WriteError::Io) } else { Ok(()) }
    }
    fn flush(&mut self) -> Result<(), WriteError> {
        if self.fails(Event::Flush) {
            Err(WriteError::Io)
        } else {
            Ok(())
        }
    }
}

#[test]
fn byte_writes_preserve_every_other_byte_for_all_native_sizes() {
    for bytes in [512usize, 1024, 2048, 4096] {
        let mut writer = SectorWriter::new(Disk::new(bytes as u32)).unwrap();
        assert_eq!(writer.sector_bytes() as usize, bytes);
        let mut expected = writer.reader.device.data.clone();
        for (index, (offset, length)) in [
            (0, 0),
            (0, bytes),
            (1, 3),
            (bytes - 1, 2),
            (1, 2 * bytes + 2),
            (bytes, 2 * bytes),
            (3 * bytes, bytes),
            (4 * bytes, 0),
        ]
        .into_iter()
        .enumerate()
        {
            let input = vec![(index * 17) as u8; length];
            writer.write_all_at(offset as u64, &input).unwrap();
            expected[offset..offset + length].copy_from_slice(&input);
            assert_eq!(writer.reader.device.data, expected);
        }
        assert!(!writer.reader.device.events.borrow().contains(&Event::Flush));
        writer.flush().unwrap();
        let mut out = vec![0; bytes + 2];
        writer.read_exact_at((bytes - 1) as u64, &mut out).unwrap();
        assert_eq!(out, expected[bytes - 1..2 * bytes + 1]);
        assert_eq!(writer.into_inner().data, expected);
    }
}

#[test]
fn aligned_writes_batch_without_reads_and_partial_writes_read_each_edge_once() {
    let mut writer = SectorWriter::new(Disk::new(512)).unwrap();
    writer.write_all_at(512, &[7; 1024]).unwrap();
    assert_eq!(
        *writer.reader.device.events.borrow(),
        [Event::Write(1, 1024)]
    );
    writer.reader.device.events.borrow_mut().clear();
    writer.write_all_at(510, &[8; 1028]).unwrap();
    assert_eq!(
        *writer.reader.device.events.borrow(),
        [
            Event::Read(0, 512),
            Event::Write(0, 512),
            Event::Write(1, 1024),
            Event::Read(3, 512),
            Event::Write(3, 512),
        ]
    );
}

#[test]
fn invalid_geometry_bounds_and_empty_writes_never_touch_the_device() {
    for (bytes, sectors) in [(0, 4), (256, 4), (8192, 4), (512, 0), (4096, u64::MAX)] {
        let mut disk = Disk::new(512);
        disk.bytes = bytes;
        disk.sectors = sectors;
        assert!(matches!(SectorWriter::new(disk), Err(WriteError::Geometry)));
    }
    let mut writer = SectorWriter::new(Disk::new(512)).unwrap();
    for (offset, input) in [
        (2049, &[][..]),
        (2048, &[1][..]),
        (2047, &[1, 2][..]),
        (u64::MAX, &[1][..]),
    ] {
        assert_eq!(writer.write_all_at(offset, input), Err(WriteError::Bounds));
    }
    writer.write_all_at(0, &[]).unwrap();
    writer.write_all_at(2048, &[]).unwrap();
    assert!(writer.reader.device.events.borrow().is_empty());
    writer.write_all_at(2047, &[3]).unwrap();
}

#[test]
fn every_partial_write_failure_poisoned_without_rollback_retry_or_implicit_flush() {
    // Prefix read/write, batched middle, suffix read/write.
    for failure in 0..5 {
        let mut disk = Disk::new(512);
        disk.fail_at = Some(failure);
        let original = disk.data.clone();
        let mut writer = SectorWriter::new(disk).unwrap();
        assert_eq!(writer.write_all_at(510, &[7; 1028]), Err(WriteError::Io));
        assert_eq!(writer.reader.device.calls.get(), failure + 1);
        let calls = writer.reader.device.calls.get();
        assert_eq!(writer.write_all_at(0, &[1; 512]), Err(WriteError::Poisoned));
        assert_eq!(writer.write_all_at(0, &[]), Err(WriteError::Poisoned));
        assert_eq!(writer.flush(), Err(WriteError::Poisoned));
        let mut out = [0xa5; 1];
        assert_eq!(writer.read_exact_at(0, &mut out), Err(ReadError));
        assert_eq!(out, [0xa5]);
        assert_eq!(writer.reader.device.calls.get(), calls);
        assert!(!writer.reader.device.events.borrow().contains(&Event::Flush));
        if failure != 0 {
            assert_ne!(writer.into_inner().data, original);
        }
    }
}

#[test]
fn failed_flush_poisoned_after_writes_without_hiding_uncertain_durability() {
    let mut disk = Disk::new(512);
    disk.fail_at = Some(1);
    let mut writer = SectorWriter::new(disk).unwrap();
    writer.write_all_at(0, &[7; 512]).unwrap();
    assert_eq!(writer.flush(), Err(WriteError::Io));
    assert_eq!(writer.flush(), Err(WriteError::Poisoned));
    assert_eq!(writer.reader.device.calls.get(), 2);
    assert_eq!(&writer.into_inner().data[..512], &[7; 512]);
}
