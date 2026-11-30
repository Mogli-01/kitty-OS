//! `object_wait`: sleep until one of several objects is ready (Phase 13
//! kernel prerequisite, D-078).
//!
//! The compositor waits for input **or** a message from any of its
//! clients. Each object keeps its own wait queue; the thread registers on
//! all of them at once (`WaitQueue::wait_any`), plus its process's kill
//! queue and, with a timeout, the timer queue woken on every tick.
//!
//! "Ready" means a read would not block:
//! - CHANNEL: a message is queued, or the other end is closed (the read
//!   then gives `E_CLOSED`);
//! - INPUT: events (or the lost marker) are waiting.
//!
//! Every handle needs `READ`. Nothing is consumed: `object_wait` only says
//! which objects to read next.

use alloc::sync::Arc;
use alloc::vec::Vec;

use super::Process;
use super::channel::Endpoint;
use super::handles::{Object, Rights};
use crate::mm::user::{UserSlice, copy_from_user};
use crate::sched::wait::{WaitQueue, wait_any};
use crate::syscall::errno::{E_AGAIN, E_BADHANDLE, E_FAULT, E_INVAL, E_NOMEM, E_PERM, E_TOOBIG};

/// Room for the compositor's 24 clients, control channel and input.
pub const MAX_OBJECTS: usize = 32;
/// `timeout_ms` that never expires.
pub const FOREVER: u64 = u64::MAX;

/// An object a process can wait on.
enum Waitable {
    Channel(Arc<Endpoint>),
    Input,
}

impl Waitable {
    fn ready(&self) -> bool {
        match self {
            Waitable::Channel(endpoint) => endpoint.readable(),
            Waitable::Input => crate::input::readable(),
        }
    }

    fn queue(&self) -> &WaitQueue {
        match self {
            Waitable::Channel(endpoint) => endpoint.wait_queue(),
            Waitable::Input => crate::input::wait_queue(),
        }
    }
}

impl Process {
    /// `object_wait(handles, n, timeout_ms) -> ready mask` (bit `i` for
    /// handle `i`; 0 if the time ran out).
    pub(crate) fn object_wait(&self, list: u64, count: u64, timeout_ms: u64) -> Result<i64, i64> {
        let count = usize::try_from(count).map_err(|_| E_TOOBIG)?;
        if count > MAX_OBJECTS {
            return Err(E_TOOBIG);
        }
        // The list is copied once, then checked.
        let mut raw = [0u8; MAX_OBJECTS * 4];
        let bytes = raw.get_mut(..count * 4).ok_or(E_TOOBIG)?;
        copy_from_user(bytes, UserSlice::new(list, count * 4).map_err(|_| E_FAULT)?)
            .map_err(|_| E_FAULT)?;
        let mut objects = Vec::new();
        objects.try_reserve_exact(count).map_err(|_| E_NOMEM)?;
        {
            let table = self.handles.lock();
            for chunk in bytes.as_chunks::<4>().0 {
                let handle = u32::from_le_bytes(*chunk);
                let (object, rights) = table.get(handle).map_err(|_| E_BADHANDLE)?;
                if !rights.contains(Rights::READ) {
                    return Err(E_PERM);
                }
                objects.push(match object {
                    Object::Channel(endpoint) => Waitable::Channel(endpoint),
                    Object::Input(_) => Waitable::Input,
                    _ => return Err(E_INVAL),
                });
            }
        }
        // Waiting on nothing with no time limit would only end with kill.
        if count == 0 && timeout_ms == FOREVER {
            return Err(E_INVAL);
        }
        // A finite timeout needs a clock; 0 only polls. The clock counts
        // whole ticks, so one more tick keeps the wait from ending early.
        let deadline = match timeout_ms {
            0 | FOREVER => None,
            ms => Some(
                crate::time::monotonic_ms()
                    .zip(crate::time::tick_ms())
                    .ok_or(E_INVAL)?
                    .0
                    .saturating_add(ms)
                    .saturating_add(crate::time::tick_ms().unwrap_or(0)),
            ),
        };
        let mask = || {
            objects
                .iter()
                .enumerate()
                .filter(|(_, object)| object.ready())
                .fold(0i64, |mask, (i, _)| mask | (1 << i))
        };
        let ready = mask();
        if ready != 0 || timeout_ms == 0 {
            return Ok(ready);
        }
        // Runs after the thread is on the timer queue (`wait_any` checks
        // its condition last): re-arms the deadline while it is not over.
        let expired = || match deadline {
            None => false,
            Some(d) if crate::time::monotonic_ms().is_none_or(|now| now >= d) => true,
            Some(d) => {
                crate::time::arm(d);
                false
            }
        };
        let mut queues: Vec<&WaitQueue> = Vec::new();
        queues
            .try_reserve_exact(objects.len() + 2)
            .map_err(|_| E_NOMEM)?;
        queues.extend(objects.iter().map(Waitable::queue));
        queues.push(&self.kill_wait);
        if deadline.is_some() {
            queues.push(crate::time::timer_queue());
        }
        wait_any(&queues, || mask() != 0 || self.is_killed() || expired());
        if self.is_killed() {
            return Err(E_AGAIN);
        }
        Ok(mask())
    }
}
