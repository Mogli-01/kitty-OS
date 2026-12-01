//! Kernel audit log (Phase 15, D-080).
//!
//! A fixed ring of records about security-relevant events: a capability
//! check refused (`E_PERM`), a quota refused, a process spawned or killed
//! by a fault. Only a holder of the `AUDIT` handle (given to `init`, the
//! administrator's session, at boot) can read it, with `audit_read`.
//!
//! Rules:
//! - **never blocks, never allocates:** recording takes one `IrqSpinLock`
//!   around a fixed array, so any kernel path may record;
//! - **records hold no kernel addresses:** the `object` field is a syscall
//!   number, a pid, a vector or a resource index;
//! - **loss is never silent:** the ring overwrites its oldest record when
//!   full, and a reader that fell behind first gets a `LOST` record with
//!   how many it missed;
//! - **one repeat is one record:** an event equal to the last one (same
//!   process, kind, object and result) only increments that record's
//!   `count` while no reader has received it yet; after that a repeat is
//!   a new record, so nothing can hide behind a record already read
//!   (security review of D-080);
//! - **refusals are rate-limited per quota group** (`Process::audit_denied`):
//!   one application cannot push everyone else's records out by
//!   alternating refused calls; what is dropped is reported as
//!   `SUPPRESSED`.

use alloc::sync::Arc;

use crate::sync::IrqSpinLock;

/// Records kept.
pub const CAPACITY: usize = 256;
/// Rights of the `AUDIT` handle: read it and hand it on, never copy it.
pub const RIGHTS: crate::proc::handles::Rights =
    crate::proc::handles::Rights::READ.union(crate::proc::handles::Rights::TRANSFER);
/// Bytes of one record in `audit_read`'s output.
pub const RECORD_BYTES: usize = 40;
/// Most records one `audit_read` returns.
pub const MAX_READ: usize = 16;

/// Kind of event (`kind` field, stable ABI).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u16)]
pub enum Kind {
    /// The reader missed `object` records (the ring wrapped).
    Lost = 0,
    /// A syscall (`object` = its number) was refused with `E_PERM`.
    CapDenied = 1,
    /// A quota refused a creation (`object` = 0 MEMORY, 1 channels,
    /// 2 processes).
    QuotaExceeded = 2,
    /// The process spawned a child (`object` = the child's pid).
    ProcessSpawn = 3,
    /// The process was killed by a fault (`object` = the CPU vector).
    ProcessFault = 4,
    /// `object` refused calls of the process's quota group were not
    /// recorded (over the rate limit) since its last recorded one.
    Suppressed = 5,
}

/// One event.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Record {
    /// Position in the log (increases by one per record, from 0).
    pub seq: u64,
    /// When it was recorded (last repeat), ns since the timer started; 0
    /// without a timer.
    pub time_ns: u64,
    /// The process that caused it (0 = the kernel).
    pub pid: u32,
    /// Its owner (Phase 15; 0 = system for now).
    pub uid: u32,
    pub kind: Kind,
    /// What it is about (never a kernel address, see [`Kind`]).
    pub object: u32,
    /// 0 or an error code.
    pub result: i32,
    /// How many times it happened in a row (at least 1).
    pub count: u32,
}

impl Record {
    const EMPTY: Record = Record {
        seq: 0,
        time_ns: 0,
        pid: 0,
        uid: 0,
        kind: Kind::Lost,
        object: 0,
        result: 0,
        count: 0,
    };

    /// The little-endian layout `audit_read` writes (documented in
    /// INTERFACES.md).
    pub fn encode(&self) -> [u8; RECORD_BYTES] {
        let mut out = [0u8; RECORD_BYTES];
        let fields: [(usize, &[u8]); 8] = [
            (0, &self.seq.to_le_bytes()),
            (8, &self.time_ns.to_le_bytes()),
            (16, &self.pid.to_le_bytes()),
            (20, &self.uid.to_le_bytes()),
            (24, &(self.kind as u16).to_le_bytes()),
            (28, &self.object.to_le_bytes()),
            (32, &self.result.to_le_bytes()),
            (36, &self.count.to_le_bytes()),
        ];
        for (at, bytes) in fields {
            if let Some(slot) = out.get_mut(at..at + bytes.len()) {
                slot.copy_from_slice(bytes);
            }
        }
        out
    }

    fn same_event(&self, other: &Record) -> bool {
        self.pid == other.pid
            && self.uid == other.uid
            && self.kind == other.kind
            && self.object == other.object
            && self.result == other.result
    }
}

/// The ring itself (one global instance; self-tests build their own).
struct Ring {
    records: [Record; CAPACITY],
    /// Sequence number of the next record.
    next: u64,
    /// Records before this one were handed to a reader: never folded into.
    delivered: u64,
}

impl Ring {
    const fn new() -> Self {
        Self {
            records: [Record::EMPTY; CAPACITY],
            next: 0,
            delivered: 0,
        }
    }

    fn slot(seq: u64) -> usize {
        (seq % CAPACITY as u64) as usize
    }

    /// Oldest sequence number still held.
    fn oldest(&self) -> u64 {
        self.next.saturating_sub(CAPACITY as u64)
    }

    fn push(&mut self, mut record: Record) {
        let delivered = self.delivered;
        if let Some(last) = self
            .next
            .checked_sub(1)
            .filter(|&seq| seq >= delivered)
            .and_then(|seq| self.records.get_mut(Self::slot(seq)))
            && last.same_event(&record)
        {
            last.count = last.count.saturating_add(1);
            last.time_ns = record.time_ns;
            return;
        }
        record.seq = self.next;
        record.count = 1;
        if let Some(slot) = self.records.get_mut(Self::slot(self.next)) {
            *slot = record;
        }
        self.next += 1;
    }

    /// Records from `cursor` on into `out`: a `LOST` record first if
    /// `cursor` is older than the ring. Returns how many were written and
    /// the cursor after them; changes nothing (the caller commits).
    fn peek(&self, cursor: u64, out: &mut [Record]) -> (usize, u64) {
        let mut cursor = cursor.min(self.next);
        let mut n = 0;
        let oldest = self.oldest();
        if cursor < oldest
            && let Some(slot) = out.first_mut()
        {
            *slot = Record {
                seq: cursor,
                object: u32::try_from(oldest - cursor).unwrap_or(u32::MAX),
                count: 1,
                ..Record::EMPTY
            };
            n = 1;
            cursor = oldest;
        }
        while cursor < self.next
            && let Some(slot) = out.get_mut(n)
        {
            if let Some(record) = self.records.get(Self::slot(cursor)) {
                *slot = *record;
            }
            n += 1;
            cursor += 1;
        }
        (n, cursor)
    }
}

static LOG: IrqSpinLock<Ring> = IrqSpinLock::new(Ring::new());

/// Records an event. Never blocks or allocates; any context.
pub fn record(pid: u32, uid: u32, kind: Kind, object: u32, result: i32) {
    let time_ns = crate::time::monotonic_ns().unwrap_or(0);
    LOG.lock().push(Record {
        seq: 0,
        time_ns,
        pid,
        uid,
        kind,
        object,
        result,
        count: 1,
    });
}

/// A reader's position in the log: what an `AUDIT` handle refers to.
pub struct Reader {
    /// Next sequence number to return. Only moves forward, under its own
    /// lock; a commit applies only if nobody moved it since the peek.
    cursor: IrqSpinLock<u64>,
}

impl core::fmt::Debug for Reader {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str("audit::Reader")
    }
}

impl Reader {
    fn new(cursor: u64) -> Self {
        Self {
            cursor: IrqSpinLock::new(cursor),
        }
    }

    /// Fills `out` with the next records without consuming them; returns
    /// how many and a token for [`Reader::commit`].
    pub fn peek(&self, out: &mut [Record]) -> (usize, Commit) {
        let cursor = *self.cursor.lock();
        let (n, next) = LOG.lock().peek(cursor, out);
        (
            n,
            Commit {
                from: cursor,
                to: next,
            },
        )
    }

    /// Consumes what [`Reader::peek`] returned (once the caller has
    /// delivered it). A concurrent read through the same handle that
    /// committed first wins; this one then changes nothing.
    pub fn commit(&self, commit: Commit) {
        {
            let mut cursor = self.cursor.lock();
            if *cursor == commit.from {
                *cursor = commit.to;
            }
        }
        // What was handed out is never folded into again.
        let mut log = LOG.lock();
        log.delivered = log.delivered.max(commit.to);
    }
}

/// What a [`Reader::peek`] would consume.
#[derive(Clone, Copy, Debug)]
pub struct Commit {
    from: u64,
    to: u64,
}

/// Whether the boot grant was handed out.
static GRANTED: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);

/// The `AUDIT` object for `init` (the administrator's session): once per
/// boot, reading from the first record. `None` the second time.
pub fn grant() -> Option<Arc<Reader>> {
    GRANTED
        .compare_exchange(
            false,
            true,
            core::sync::atomic::Ordering::AcqRel,
            core::sync::atomic::Ordering::Acquire,
        )
        .ok()?;
    Some(Arc::new(Reader::new(0)))
}

/// A reader of only what is recorded from now on (self-tests).
pub fn selftest_reader() -> Arc<Reader> {
    Arc::new(Reader::new(LOG.lock().next))
}

/// Boot self-test of the ring rules on a private ring: order and
/// sequence numbers, repeats folded into one record, the `LOST` record of
/// a reader that fell behind, and the record layout.
pub fn selftest() -> Result<(), &'static str> {
    let mut ring = alloc::boxed::Box::new(Ring::new());
    let event = |object| Record {
        seq: 0,
        time_ns: 0,
        pid: 7,
        uid: 0,
        kind: Kind::CapDenied,
        object,
        result: crate::syscall::errno::E_PERM as i32,
        count: 1,
    };
    ring.push(event(1));
    ring.push(event(1));
    ring.push(event(2));
    let mut out = [Record::EMPTY; 4];
    let (n, next) = ring.peek(0, &mut out);
    if n != 2 || next != 2 || out[0].count != 2 || out[1].seq != 1 || out[1].object != 2 {
        return Err("audit ring: repeats or sequence numbers wrong");
    }
    // Once handed out, a repeat is a new record (nothing hides in it).
    ring.delivered = next;
    ring.push(event(2));
    if ring.next != 3 {
        return Err("audit ring: a repeat was folded into a delivered record");
    }
    // Wrap it: a reader at 0 has lost everything before the oldest.
    for i in 0..(CAPACITY as u32 + 10) {
        ring.push(event(100 + i));
    }
    let (n, next) = ring.peek(0, &mut out);
    let oldest = ring.oldest();
    if n != 4
        || out[0].kind != Kind::Lost
        || u64::from(out[0].object) != oldest
        || out[1].seq != oldest
        || next != oldest + 3
    {
        return Err("audit ring: a reader that fell behind did not get LOST");
    }
    let bytes = out[1].encode();
    if bytes.get(0..8) != Some(&oldest.to_le_bytes()[..])
        || bytes.get(16..20) != Some(&7u32.to_le_bytes()[..])
        || bytes.get(24..26) != Some(&1u16.to_le_bytes()[..])
        || bytes.get(36..40) != Some(&1u32.to_le_bytes()[..])
    {
        return Err("audit record layout wrong");
    }
    Ok(())
}
