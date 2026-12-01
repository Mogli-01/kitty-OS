//! CHANNEL objects: messages and handle transfer between processes
//! (Phase 12b, D-075, D-058).
//!
//! `channel_create` makes two connected endpoints. A message is up to
//! [`MAX_BYTES`] bytes, copied into the kernel, plus up to [`MAX_HANDLES`]
//! handles that **move** from the sender to the receiver:
//! - each needs `TRANSFER` in the sender, leaves the sender's table, and
//!   arrives with the rights the sender named, which can only be fewer;
//! - an endpoint of the channel itself cannot travel in it;
//! - a DISPLAY that the sender has mapped cannot leave (as in
//!   `process_spawn`).
//!
//! **No cycles** (security review of 12b): an endpoint inside a message is
//! "in flight". Messages carrying endpoints are refused (`E_BUSY`) towards
//! a side whose endpoint is in flight, and an endpoint whose queue holds
//! such messages cannot be sent. Both counts live under the same channel
//! lock, so they are never non-zero together: every endpoint that holds
//! another one sits in some process's table and is closed when that
//! process ends. A leaked cycle would otherwise keep MEMORY, PROCESS or
//! the INPUT/DISPLAY grants alive for the rest of the boot.
//!
//! Queues are bounded ([`QUEUE`] messages per direction, [`MAX_CHANNELS`]
//! channels in the system): a full queue is `E_AGAIN`, never a block in
//! `send`. `recv` blocks unless asked not to; a closed peer is `E_CLOSED`
//! once its messages are read.
//!
//! **Freeing:** a message can hold an endpoint whose queue holds another
//! endpoint, and so on. Dropping them recursively could overflow the
//! kernel stack, so closed endpoints hand their messages to [`GRAVEYARD`],
//! emptied by a loop (depth one, whatever the chain).
//!
//! **Waking:** each side has its own wait queue; `kill` wakes the channel
//! the process is blocked on (`Process::channel_wait`).

use alloc::collections::VecDeque;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use super::Process;
use super::handles::{HandleTable, Object, Rights};
use crate::mm::user::{UserSlice, copy_from_user, copy_to_user};
use crate::sched::wait::WaitQueue;
use crate::security::quota::{Charge, Resource};
use crate::sync::{IrqSpinLock, SpinLockGuard};
use crate::syscall::errno::{
    E_AGAIN, E_BADHANDLE, E_BUSY, E_CLOSED, E_FAULT, E_INVAL, E_NOMEM, E_PERM, E_TOOBIG,
};

/// Largest message body.
pub const MAX_BYTES: usize = 512;
/// Most handles in one message.
pub const MAX_HANDLES: usize = 8;
/// Messages waiting in one direction.
pub const QUEUE: usize = 16;
/// Channels alive in the whole system.
pub const MAX_CHANNELS: usize = 256;
/// Rights of a new endpoint handle.
pub const RIGHTS: Rights = Rights::READ
    .union(Rights::WRITE)
    .union(Rights::TRANSFER)
    .union(Rights::DUP);
/// `channel_recv` flag: return `E_AGAIN` instead of blocking.
pub const RECV_NONBLOCK: u64 = 1;

static LIVE: AtomicUsize = AtomicUsize::new(0);
/// Messages of closed endpoints, waiting to be dropped by a loop.
static GRAVEYARD: IrqSpinLock<VecDeque<Message>> = IrqSpinLock::new(VecDeque::new());
static DRAINING: AtomicBool = AtomicBool::new(false);

/// One message in a queue.
pub struct Message {
    bytes: Vec<u8>,
    handles: Vec<(Object, Rights)>,
    /// Whether it carries a CHANNEL endpoint (counted in `State::carrying`
    /// while queued).
    carries: bool,
}

impl Message {
    /// Takes the handles out, ending the "in flight" mark of every endpoint
    /// among them.
    fn release(&mut self) -> Vec<(Object, Rights)> {
        let handles = core::mem::take(&mut self.handles);
        for (object, _) in &handles {
            if let Object::Channel(endpoint) = object {
                let mut state = endpoint.channel.state.lock();
                let side = endpoint.side;
                state.in_flight[side] = state.in_flight[side].saturating_sub(1);
            }
        }
        handles
    }
}

impl Drop for Message {
    fn drop(&mut self) {
        // The handles (maybe endpoints, which `bury` their own queues) are
        // dropped after every channel lock is released.
        drop(self.release());
    }
}

struct State {
    /// `queues[s]`: messages waiting to be read by side `s`.
    queues: [VecDeque<Message>; 2],
    /// Whether side `s` still has an endpoint.
    open: [bool; 2],
    /// Slots taken by sends in progress, per receiving side.
    reserved: [usize; 2],
    /// Messages (queued or being sent) holding an endpoint of side `s`:
    /// that endpoint is "in flight".
    in_flight: [usize; 2],
    /// Messages (queued or reserved) for side `s` that carry endpoints.
    carrying: [usize; 2],
}

/// The shared part of two endpoints.
pub struct Channel {
    state: IrqSpinLock<State>,
    /// Receivers blocked on side `s`.
    waiters: [WaitQueue; 2],
    /// The creator's quota group (D-079), given back with the channel.
    _quota: Option<Charge>,
}

impl Channel {
    /// Wakes every receiver of both sides (a process waiting here is being
    /// killed).
    pub(super) fn wake_all(&self) {
        self.waiters[0].wake_all();
        self.waiters[1].wake_all();
    }
}

impl Drop for Channel {
    fn drop(&mut self) {
        LIVE.fetch_sub(1, Ordering::AcqRel);
    }
}

/// One end of a channel (what a CHANNEL handle refers to).
pub struct Endpoint {
    channel: Arc<Channel>,
    side: usize,
}

impl Endpoint {
    fn peer(&self) -> usize {
        1 - self.side
    }

    /// Whether a receive would not block: a message waits, or the other
    /// end is closed (`object_wait`).
    pub(super) fn readable(&self) -> bool {
        let state = self.channel.state.lock();
        !state.queues[self.side].is_empty() || !state.open[self.peer()]
    }

    /// The queue receivers of this side wait on.
    pub(super) fn wait_queue(&self) -> &WaitQueue {
        &self.channel.waiters[self.side]
    }

    /// Whether `other` is an end of the same channel.
    fn same_channel(&self, other: &Endpoint) -> bool {
        Arc::ptr_eq(&self.channel, &other.channel)
    }
}

impl Drop for Endpoint {
    fn drop(&mut self) {
        let unread = {
            let mut state = self.channel.state.lock();
            state.open[self.side] = false;
            let unread = core::mem::take(&mut state.queues[self.side]);
            // Exact count (second security review of 12b): only the buried
            // messages leave it; a send still holding a reservation takes
            // its own away.
            let buried = unread.iter().filter(|m| m.carries).count();
            state.carrying[self.side] = state.carrying[self.side].saturating_sub(buried);
            unread
        };
        bury(unread);
        // A receiver blocked on the other side learns it is closed.
        self.channel.waiters[self.peer()].wake_all();
    }
}

/// Hands messages to the graveyard and empties it, unless a caller further
/// up (or another CPU) is already doing so: depth one, never recursion.
fn bury(messages: VecDeque<Message>) {
    if !messages.is_empty() {
        GRAVEYARD.lock().extend(messages);
    }
    loop {
        if DRAINING
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            // The drainer will see what we added.
            return;
        }
        loop {
            // Its own statement: the guard is released **before** the drop
            // (in a `while let`, the scrutinee's guard would live through
            // the body, and a nested `bury` would deadlock on it; security
            // review of 12b).
            let next = GRAVEYARD.lock().pop_front();
            let Some(message) = next else { break };
            // May close endpoints, which call `bury` again and return at
            // once (DRAINING is set).
            drop(message);
        }
        DRAINING.store(false, Ordering::Release);
        // Something may have arrived between the last pop and the store.
        if GRAVEYARD.lock().is_empty() {
            return;
        }
    }
}

/// Channels alive now (self-tests).
pub fn live() -> usize {
    LIVE.load(Ordering::Acquire)
}

/// Two connected endpoints for the boot self-test (kernel side).
pub fn selftest_pair() -> Option<(Arc<Endpoint>, Arc<Endpoint>)> {
    let (a, b) = create(None).ok()?;
    Some((Arc::new(a), Arc::new(b)))
}

/// Two connected endpoints, holding `charge` (the creator's quota group,
/// D-079) until both are gone.
fn create(charge: Option<Charge>) -> Result<(Endpoint, Endpoint), i64> {
    LIVE.try_update(Ordering::AcqRel, Ordering::Acquire, |n| {
        (n < MAX_CHANNELS).then_some(n + 1)
    })
    .map_err(|_| E_NOMEM)?;
    let channel = Arc::new(Channel {
        state: IrqSpinLock::new(State {
            queues: [VecDeque::new(), VecDeque::new()],
            open: [true, true],
            reserved: [0, 0],
            in_flight: [0, 0],
            carrying: [0, 0],
        }),
        waiters: [WaitQueue::new(), WaitQueue::new()],
        _quota: charge,
    });
    Ok((
        Endpoint {
            channel: Arc::clone(&channel),
            side: 0,
        },
        Endpoint { channel, side: 1 },
    ))
}

impl Process {
    /// The endpoint behind `handle` if it has `needed`.
    fn endpoint(&self, handle: u64, needed: Rights) -> Result<Arc<Endpoint>, i64> {
        let handle = u32::try_from(handle).map_err(|_| E_BADHANDLE)?;
        let (object, rights) = self.handles.lock().get(handle).map_err(|_| E_BADHANDLE)?;
        let Object::Channel(endpoint) = object else {
            return Err(E_INVAL);
        };
        if !rights.contains(needed) {
            return Err(E_PERM);
        }
        Ok(endpoint)
    }

    /// `channel_create() -> h0 | h1 << 32`.
    pub(crate) fn channel_create(&self) -> Result<i64, i64> {
        if self.handles.lock().room() < 2 {
            return Err(E_NOMEM);
        }
        let charge = self.quota.charge(Resource::Channels, 1).ok_or_else(|| {
            self.audit(crate::audit::Kind::QuotaExceeded, 1, E_NOMEM);
            E_NOMEM
        })?;
        let (a, b) = create(Some(charge))?;
        // Anything refused is dropped after the table lock (security review
        // of 12b: never drop an endpoint under it).
        let mut refused = [None, None];
        let result = {
            let mut table = self.handles.lock();
            match table.insert_or_return(Object::Channel(Arc::new(a)), RIGHTS) {
                Err(object) => {
                    refused[0] = Some(object);
                    Err(E_NOMEM)
                }
                Ok(first) => match table.insert_or_return(Object::Channel(Arc::new(b)), RIGHTS) {
                    Ok(second) => Ok(i64::from(first) | (i64::from(second) << 32)),
                    Err(object) => {
                        refused[0] = Some(object);
                        refused[1] = table.take(first).ok().map(|(o, _)| o);
                        Err(E_NOMEM)
                    }
                },
            }
        };
        drop(refused);
        result
    }

    /// `channel_send(h, buf, len, handles, n) -> 0`.
    pub(crate) fn channel_send(
        &self,
        handle: u64,
        buf: u64,
        len: u64,
        list: u64,
        count: u64,
    ) -> Result<i64, i64> {
        let len = usize::try_from(len).map_err(|_| E_TOOBIG)?;
        let count = usize::try_from(count).map_err(|_| E_TOOBIG)?;
        if len > MAX_BYTES || count > MAX_HANDLES {
            return Err(E_TOOBIG);
        }
        let endpoint = self.endpoint(handle, Rights::WRITE)?;
        // Body and handle list copied **once** into the kernel.
        let mut bytes = Vec::new();
        bytes.try_reserve_exact(len).map_err(|_| E_NOMEM)?;
        bytes.resize(len, 0);
        copy_from_user(&mut bytes, UserSlice::new(buf, len).map_err(|_| E_FAULT)?)
            .map_err(|_| E_FAULT)?;
        let mut raw = [0u8; MAX_HANDLES * 8];
        let wanted = raw.get_mut(..count * 8).ok_or(E_TOOBIG)?;
        copy_from_user(
            wanted,
            UserSlice::new(list, count * 8).map_err(|_| E_FAULT)?,
        )
        .map_err(|_| E_FAULT)?;
        let mut grants = [(0u32, Rights::READ); MAX_HANDLES];
        for (slot, chunk) in grants.iter_mut().zip(wanted.as_chunks::<8>().0) {
            let [h0, h1, h2, h3, r0, r1, r2, r3] = *chunk;
            let rights = Rights::from_bits(u32::from_le_bytes([r0, r1, r2, r3])).ok_or(E_INVAL)?;
            *slot = (u32::from_le_bytes([h0, h1, h2, h3]), rights);
        }
        let grants = grants.get(..count).ok_or(E_TOOBIG)?;
        if grants
            .iter()
            .enumerate()
            .any(|(i, (h, _))| grants[..i].iter().any(|(o, _)| o == h))
        {
            return Err(E_INVAL);
        }
        let mut handles = Vec::new();
        handles.try_reserve_exact(count).map_err(|_| E_NOMEM)?;
        // Whether endpoints travel (read-only look; checked again when they
        // are taken).
        let carries = {
            let table = self.handles.lock();
            grants
                .iter()
                .any(|&(h, _)| matches!(table.get(h), Ok((Object::Channel(_), _))))
        };

        // Reserve a place in the peer's queue first, so a full queue never
        // takes the handles away. No cycles (D-075): endpoints never go to
        // a side whose endpoint is itself in flight.
        let peer = endpoint.peer();
        {
            let mut state = endpoint.channel.state.lock();
            if !state.open[peer] {
                return Err(E_CLOSED);
            }
            if state.queues[peer].len() + state.reserved[peer] >= QUEUE {
                return Err(E_AGAIN);
            }
            if carries && state.in_flight[peer] > 0 {
                return Err(E_BUSY);
            }
            // Every outstanding reservation can publish without growing
            // the queue after its sender has given up its handles.
            let pending = state.reserved[peer];
            state.queues[peer]
                .try_reserve(pending + 1)
                .map_err(|_| E_NOMEM)?;
            state.reserved[peer] += 1;
            if carries {
                state.carrying[peer] += 1;
            }
        }
        let taken = self.take_for_transfer(&endpoint, grants, carries, &mut handles);
        let mut state = endpoint.channel.state.lock();
        state.reserved[peer] -= 1;
        if let Err(error) = taken {
            if carries {
                state.carrying[peer] = state.carrying[peer].saturating_sub(1);
            }
            return Err(error);
        }
        let message = Message {
            bytes,
            handles,
            carries,
        };
        if !state.open[peer] {
            // The queue accepted the send before the peer closed, and
            // the handles have already moved. Report success, as for a
            // queued send discarded by a later close.
            if carries {
                state.carrying[peer] = state.carrying[peer].saturating_sub(1);
            }
            drop(state);
            drop(message);
            return Ok(0);
        }
        state.queues[peer].push_back(message);
        drop(state);
        endpoint.channel.waiters[peer].wake_all();
        Ok(0)
    }

    /// Checks every handle to send, marks the endpoints among them in
    /// flight, then takes them all out of the table (all or none). Address
    /// space, then handle table, then a channel's state: never the other
    /// way round.
    fn take_for_transfer(
        &self,
        endpoint: &Endpoint,
        grants: &[(u32, Rights)],
        carries: bool,
        out: &mut Vec<(Object, Rights)>,
    ) -> Result<(), i64> {
        let space = self.space.lock();
        let mut table = self.handles.lock();
        let mut travelling: [Option<Arc<Endpoint>>; MAX_HANDLES] = Default::default();
        for (slot, &(handle, want)) in travelling.iter_mut().zip(grants) {
            let (object, have) = table.get(handle).map_err(|_| E_BADHANDLE)?;
            if !have.contains(Rights::TRANSFER) || !have.contains(want) {
                return Err(E_PERM);
            }
            match object {
                Object::Channel(other) if other.same_channel(endpoint) || !carries => {
                    return Err(E_INVAL);
                }
                Object::Channel(other) => *slot = Some(other),
                Object::Display(_) if space.as_ref().is_some_and(|s| s.display_is_mapped()) => {
                    return Err(E_BUSY);
                }
                _ => {}
            }
        }
        // An endpoint with endpoints waiting in its queue stays put (no
        // cycles, D-075); otherwise it is in flight from now on.
        for (marked, other) in travelling.iter().flatten().enumerate() {
            let mut state = other.channel.state.lock();
            if state.carrying[other.side] > 0 {
                drop(state);
                for undo in travelling.iter().flatten().take(marked) {
                    let mut state = undo.channel.state.lock();
                    state.in_flight[undo.side] -= 1;
                }
                return Err(E_BUSY);
            }
            state.in_flight[other.side] += 1;
        }
        for &(handle, want) in grants {
            let (object, _) = table.take(handle).map_err(|_| E_BADHANDLE)?;
            out.push((object, want));
        }
        drop(table);
        drop(space);
        // A moved INPUT changes reader, just as in process_spawn. Clear
        // the old reader's events before publishing the queued message.
        if out
            .iter()
            .any(|(object, _)| matches!(object, Object::Input(_)))
        {
            crate::input::flush();
        }
        // The clones (never the last references: the table had them).
        drop(travelling);
        Ok(())
    }

    /// `channel_recv(h, buf, len, handles, max, flags) -> bytes | n << 32`.
    pub(crate) fn channel_recv(&self, args: [u64; 6]) -> Result<i64, i64> {
        let [handle, buf, len, list, max, flags] = args;
        if flags & !RECV_NONBLOCK != 0 {
            return Err(E_INVAL);
        }
        let len = usize::try_from(len).map_err(|_| E_TOOBIG)?.min(MAX_BYTES);
        let max = usize::try_from(max).map_err(|_| E_TOOBIG)?.min(MAX_HANDLES);
        UserSlice::new(buf, len).map_err(|_| E_FAULT)?;
        UserSlice::new(list, max * 4).map_err(|_| E_FAULT)?;
        let endpoint = self.endpoint(handle, Rights::READ)?;
        let side = endpoint.side;
        loop {
            {
                // Keep the reservation valid until the handles are
                // installed. The lock order is table, then channel.
                let mut table = self.handles.lock();
                let mut state = endpoint.channel.state.lock();
                if let Some(front) = state.queues[side].front() {
                    if front.bytes.len() > len || front.handles.len() > max {
                        return Err(E_TOOBIG);
                    }
                    table
                        .reserve_entries(front.handles.len())
                        .map_err(|_| E_NOMEM)?;
                    if let Some(message) = state.queues[side].pop_front() {
                        if message.carries {
                            state.carrying[side] = state.carrying[side].saturating_sub(1);
                        }
                        drop(state);
                        return self.deliver(message, buf, list, table);
                    }
                }
                if !state.open[endpoint.peer()] {
                    return Err(E_CLOSED);
                }
            }
            if flags & RECV_NONBLOCK != 0 {
                return Err(E_AGAIN);
            }
            // `kill` wakes the channel recorded here (after setting the
            // flag the condition checks, so it is never missed).
            *self.channel_wait.lock() = Some(Arc::clone(&endpoint.channel));
            endpoint.channel.waiters[side].wait_until(|| {
                let state = endpoint.channel.state.lock();
                !state.queues[side].is_empty() || !state.open[endpoint.peer()] || self.is_killed()
            });
            let waited = self.channel_wait.lock().take();
            drop(waited);
            if self.is_killed() {
                return Err(E_AGAIN);
            }
        }
    }

    /// Inserts the message's handles and copies it out. A bad user pointer
    /// loses the message: the handles just inserted are closed again. No
    /// object is ever dropped under the table lock.
    fn deliver(
        &self,
        mut message: Message,
        buf: u64,
        list: u64,
        mut table: SpinLockGuard<'_, HandleTable>,
    ) -> Result<i64, i64> {
        let handles = message.release();
        let count = handles.len();
        let mut numbers = [0u8; MAX_HANDLES * 4];
        let mut inserted = [0u32; MAX_HANDLES];
        let mut done = 0;
        let mut refused: [Option<Object>; MAX_HANDLES] = Default::default();
        for ((object, rights), rejected) in handles.into_iter().zip(&mut refused) {
            match table.insert_or_return(object, rights) {
                Ok(h) => {
                    if let (Some(n), Some(slot)) = (
                        numbers.get_mut(done * 4..done * 4 + 4),
                        inserted.get_mut(done),
                    ) {
                        n.copy_from_slice(&h.to_le_bytes());
                        *slot = h;
                    }
                    done += 1;
                }
                Err(object) => *rejected = Some(object),
            }
        }
        drop(table);
        let lost = refused.iter().any(Option::is_some);
        drop(refused);
        let copied = !lost
            && UserSlice::new(buf, message.bytes.len())
                .and_then(|out| copy_to_user(out, &message.bytes))
                .is_ok()
            && UserSlice::new(list, count * 4)
                .and_then(|out| copy_to_user(out, numbers.get(..count * 4).unwrap_or(&[])))
                .is_ok();
        if !copied {
            let mut closed: [Option<(Object, Rights)>; MAX_HANDLES] = Default::default();
            {
                let mut table = self.handles.lock();
                for (&h, slot) in inserted.iter().zip(&mut closed).take(done) {
                    *slot = table.take(h).ok();
                }
            }
            drop(closed);
            return Err(if lost { E_NOMEM } else { E_FAULT });
        }
        Ok(message.bytes.len() as i64 | ((count as i64) << 32))
    }
}
