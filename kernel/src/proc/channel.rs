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
//! **Known limit:** two channels whose endpoints sit in each other's
//! queues keep each other alive (a cycle). That leak is bounded by
//! [`MAX_CHANNELS`] and the queue sizes; the per-user quotas of Phase 15
//! will bound it per user.

use alloc::collections::VecDeque;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use super::Process;
use super::handles::{Object, Rights};
use crate::mm::user::{UserSlice, copy_from_user, copy_to_user};
use crate::sched::wait::WaitQueue;
use crate::sync::IrqSpinLock;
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
/// Every blocked receiver waits here: woken by any send, close or kill.
static RECEIVERS: WaitQueue = WaitQueue::new();
/// Messages of closed endpoints, waiting to be dropped by a loop.
static GRAVEYARD: IrqSpinLock<VecDeque<Message>> = IrqSpinLock::new(VecDeque::new());
static DRAINING: AtomicBool = AtomicBool::new(false);

/// One message in a queue.
pub struct Message {
    bytes: Vec<u8>,
    handles: Vec<(Object, Rights)>,
}

struct State {
    /// `queues[s]`: messages waiting to be read by side `s`.
    queues: [VecDeque<Message>; 2],
    /// Whether side `s` still has an endpoint.
    open: [bool; 2],
    /// Slots taken by sends in progress, per receiving side.
    reserved: [usize; 2],
}

/// The shared part of two endpoints.
pub struct Channel {
    state: IrqSpinLock<State>,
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
            core::mem::take(&mut state.queues[self.side])
        };
        bury(unread);
        // A receiver blocked on the other side learns it is closed.
        RECEIVERS.wake_all();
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
        while let Some(message) = GRAVEYARD.lock().pop_front() {
            // Outside the lock: may close endpoints, which call `bury`
            // again and return at once (DRAINING is set).
            drop(message);
        }
        DRAINING.store(false, Ordering::Release);
        // Something may have arrived between the last pop and the store.
        if GRAVEYARD.lock().is_empty() {
            return;
        }
    }
}

/// Wakes every blocked receiver (a process is being killed).
pub fn wake_receivers() {
    RECEIVERS.wake_all();
}

/// Channels alive now (self-tests).
pub fn live() -> usize {
    LIVE.load(Ordering::Acquire)
}

/// Two connected endpoints for the boot self-test (kernel side).
pub fn selftest_pair() -> Option<(Arc<Endpoint>, Arc<Endpoint>)> {
    let (a, b) = create().ok()?;
    Some((Arc::new(a), Arc::new(b)))
}

/// Two connected endpoints.
fn create() -> Result<(Endpoint, Endpoint), i64> {
    LIVE.try_update(Ordering::AcqRel, Ordering::Acquire, |n| {
        (n < MAX_CHANNELS).then_some(n + 1)
    })
    .map_err(|_| E_NOMEM)?;
    let channel = Arc::new(Channel {
        state: IrqSpinLock::new(State {
            queues: [VecDeque::new(), VecDeque::new()],
            open: [true, true],
            reserved: [0, 0],
        }),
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
        let (a, b) = create()?;
        let mut table = self.handles.lock();
        let first = table
            .insert(Object::Channel(Arc::new(a)), RIGHTS)
            .map_err(|_| E_NOMEM)?;
        match table.insert(Object::Channel(Arc::new(b)), RIGHTS) {
            Ok(second) => Ok(i64::from(first) | (i64::from(second) << 32)),
            Err(_) => {
                let taken = table.take(first);
                drop(table);
                drop(taken);
                Err(E_NOMEM)
            }
        }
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

        // Reserve a place in the peer's queue first, so a full queue never
        // takes the handles away.
        let peer = endpoint.peer();
        {
            let mut state = endpoint.channel.state.lock();
            if !state.open[peer] {
                return Err(E_CLOSED);
            }
            if state.queues[peer].len() + state.reserved[peer] >= QUEUE {
                return Err(E_AGAIN);
            }
            state.reserved[peer] += 1;
        }
        let taken = self.take_for_transfer(&endpoint, grants, &mut handles);
        let mut state = endpoint.channel.state.lock();
        state.reserved[peer] -= 1;
        // On error nothing was taken: the reservation is already undone.
        taken?;
        let message = Message { bytes, handles };
        if !state.open[peer] {
            // Closed meanwhile: the message (and its handles) is dropped.
            drop(state);
            bury(VecDeque::from([message]));
            return Err(E_CLOSED);
        }
        state.queues[peer].push_back(message);
        drop(state);
        RECEIVERS.wake_all();
        Ok(0)
    }

    /// Checks every handle to send, then takes them all out of the table
    /// (all or none). Address space, then handle table, as everywhere.
    fn take_for_transfer(
        &self,
        endpoint: &Endpoint,
        grants: &[(u32, Rights)],
        out: &mut Vec<(Object, Rights)>,
    ) -> Result<(), i64> {
        let space = self.space.lock();
        let mut table = self.handles.lock();
        for &(handle, want) in grants {
            let (object, have) = table.get(handle).map_err(|_| E_BADHANDLE)?;
            if !have.contains(Rights::TRANSFER) || !have.contains(want) {
                return Err(E_PERM);
            }
            match &object {
                Object::Channel(other) if other.same_channel(endpoint) => return Err(E_INVAL),
                Object::Display(_) if space.as_ref().is_some_and(|s| s.display_is_mapped()) => {
                    return Err(E_BUSY);
                }
                _ => {}
            }
        }
        for &(handle, want) in grants {
            let (object, _) = table.take(handle).map_err(|_| E_BADHANDLE)?;
            out.push((object, want));
        }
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
        let message = loop {
            let room = self.handles.lock().room();
            {
                let mut state = endpoint.channel.state.lock();
                if let Some(front) = state.queues[side].front() {
                    if front.bytes.len() > len || front.handles.len() > max {
                        return Err(E_TOOBIG);
                    }
                    if front.handles.len() > room {
                        return Err(E_NOMEM);
                    }
                    if let Some(message) = state.queues[side].pop_front() {
                        break message;
                    }
                }
                if !state.open[endpoint.peer()] {
                    return Err(E_CLOSED);
                }
            }
            if flags & RECV_NONBLOCK != 0 {
                return Err(E_AGAIN);
            }
            RECEIVERS.wait_until(|| {
                let state = endpoint.channel.state.lock();
                !state.queues[side].is_empty() || !state.open[endpoint.peer()] || self.is_killed()
            });
            if self.is_killed() {
                return Err(E_AGAIN);
            }
        };
        self.deliver(message, buf, list)
    }

    /// Inserts the message's handles and copies it out. A bad user pointer
    /// loses the message: the handles just inserted are closed again.
    fn deliver(&self, message: Message, buf: u64, list: u64) -> Result<i64, i64> {
        let Message { bytes, handles } = message;
        let count = handles.len();
        let mut numbers = [0u8; MAX_HANDLES * 4];
        let mut inserted = [0u32; MAX_HANDLES];
        let mut done = 0;
        let mut lost = false;
        {
            let mut table = self.handles.lock();
            for (object, rights) in handles {
                match table.insert(object, rights) {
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
                    // Room was checked; only a racing insert could fail.
                    Err(_) => lost = true,
                }
            }
        }
        let copied = !lost
            && UserSlice::new(buf, bytes.len())
                .and_then(|out| copy_to_user(out, &bytes))
                .is_ok()
            && UserSlice::new(list, count * 4)
                .and_then(|out| copy_to_user(out, numbers.get(..count * 4).unwrap_or(&[])))
                .is_ok();
        if !copied {
            let mut closed = Vec::new();
            {
                let mut table = self.handles.lock();
                for &h in inserted.iter().take(done) {
                    if let Ok(entry) = table.take(h) {
                        closed.push(entry);
                    }
                }
            }
            drop(closed);
            return Err(if lost { E_NOMEM } else { E_FAULT });
        }
        Ok(bytes.len() as i64 | ((count as i64) << 32))
    }
}
