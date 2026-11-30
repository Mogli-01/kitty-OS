//! Resource quotas per group of processes (Phase 15, D-079).
//!
//! `mem_create` and `channel_create` need no handle (D-074, D-075), so
//! without a quota one process could take every MEMORY page and channel
//! the system allows and leave the compositor unable to serve anyone.
//!
//! A quota belongs to a **group**, not to one process: a process that
//! could spawn children with fresh quotas would multiply its own. So:
//! - the processes the kernel starts (`init`, self-tests) get a *root*
//!   group, which may **delegate**: every child it spawns gets a new group
//!   of its own (one per application launched by `init`);
//! - every other child joins its parent's group and shares its limits.
//!
//! What is charged is the **creator's** group, for as long as the object
//! lives: a [`Charge`] travels inside the object (also when its handle is
//! moved to another process, or only a mapping keeps it alive) and gives
//! the amount back when the object is dropped.

use alloc::sync::Arc;
use core::sync::atomic::{AtomicU64, Ordering};

/// MEMORY pages one group may keep alive: 16 MiB, a quarter of the system
/// limit (`mm::shared::MAX_TOTAL_PAGES`), so no group can starve the rest.
pub const MEMORY_PAGES: u64 = 4096;
/// Channels one group may keep alive: a quarter of the system limit
/// (`proc::channel::MAX_CHANNELS`).
pub const CHANNELS: u64 = 64;

/// What a quota limits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Resource {
    /// Pages of MEMORY objects.
    MemoryPages,
    /// Channels (one per `channel_create`, both endpoints together).
    Channels,
}

impl Resource {
    const fn limit(self) -> u64 {
        match self {
            Resource::MemoryPages => MEMORY_PAGES,
            Resource::Channels => CHANNELS,
        }
    }
}

/// Usage of one group.
#[derive(Debug)]
pub struct Quota {
    memory_pages: AtomicU64,
    channels: AtomicU64,
    /// Whether children get a group of their own (root groups only).
    delegates: bool,
}

impl Quota {
    fn new(delegates: bool) -> Arc<Self> {
        Arc::new(Self {
            memory_pages: AtomicU64::new(0),
            channels: AtomicU64::new(0),
            delegates,
        })
    }

    /// The group of a process started by the kernel.
    pub fn root() -> Arc<Self> {
        Self::new(true)
    }

    /// The group of a child spawned by a process in `parent`: a new one
    /// if `parent` delegates, else `parent` itself.
    pub fn for_child(parent: &Arc<Self>) -> Arc<Self> {
        if parent.delegates {
            Self::new(false)
        } else {
            Arc::clone(parent)
        }
    }

    /// Whether children get a group of their own.
    pub fn delegates(&self) -> bool {
        self.delegates
    }

    fn counter(&self, resource: Resource) -> &AtomicU64 {
        match resource {
            Resource::MemoryPages => &self.memory_pages,
            Resource::Channels => &self.channels,
        }
    }

    /// How much of `resource` the group holds now.
    pub fn used(&self, resource: Resource) -> u64 {
        self.counter(resource).load(Ordering::Acquire)
    }

    /// Charges `amount` of `resource`, or `None` if it would pass the
    /// limit (nothing is charged then). Check and add are one atomic step:
    /// two creators in the same group cannot both pass the last slot.
    pub fn charge(self: &Arc<Self>, resource: Resource, amount: u64) -> Option<Charge> {
        self.counter(resource)
            .try_update(Ordering::AcqRel, Ordering::Acquire, |used| {
                used.checked_add(amount)
                    .filter(|&total| total <= resource.limit())
            })
            .ok()?;
        Some(Charge {
            quota: Arc::clone(self),
            resource,
            amount,
        })
    }
}

/// An amount held against a group; given back when dropped.
#[derive(Debug)]
pub struct Charge {
    quota: Arc<Quota>,
    resource: Resource,
    amount: u64,
}

impl Drop for Charge {
    fn drop(&mut self) {
        self.quota
            .counter(self.resource)
            .fetch_sub(self.amount, Ordering::AcqRel);
    }
}

/// Boot self-test of the rules that need no process: limits are exact,
/// a refused charge takes nothing, dropping gives back, root groups
/// delegate and other groups are shared with children.
pub fn selftest() -> Result<(), &'static str> {
    let root = Quota::root();
    let app = Quota::for_child(&root);
    if Arc::ptr_eq(&root, &app) || app.delegates() {
        return Err("a child of a root group did not get a group of its own");
    }
    if !Arc::ptr_eq(&app, &Quota::for_child(&app)) {
        return Err("a child of an application escaped its parent's group");
    }
    let all = app
        .charge(Resource::Channels, CHANNELS)
        .ok_or("the whole channel quota could not be charged")?;
    if app.charge(Resource::Channels, 1).is_some() || app.used(Resource::Channels) != CHANNELS {
        return Err("a charge past the channel quota was accepted");
    }
    if app.charge(Resource::MemoryPages, u64::MAX).is_some() || app.used(Resource::MemoryPages) != 0
    {
        return Err("an overflowing charge changed the usage");
    }
    drop(all);
    if app.used(Resource::Channels) != 0 || app.charge(Resource::Channels, 1).is_none() {
        return Err("a dropped charge was not given back");
    }
    Ok(())
}
