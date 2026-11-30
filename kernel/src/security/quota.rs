//! Resource quotas per group of processes (Phase 15, D-079).
//!
//! `mem_create`, `channel_create` and `process_spawn` need no special
//! right, so without a quota one application could take every MEMORY
//! page, channel or process slot the system allows and leave `init` and
//! the compositor unable to serve anyone.
//!
//! A quota belongs to a **group**, not to one process: a process that
//! could spawn children with fresh quotas would multiply its own. So:
//! - the processes the kernel starts (`init`, self-tests) are in a *root*
//!   group, which may **delegate**: every child it spawns gets a new
//!   *application* group (one per application launched by `init`);
//! - every other child joins its parent's group and shares its limits.
//!
//! Two limits apply to an application group:
//! - its own (a quarter of the system's), so one application cannot take
//!   everything;
//! - the **application pool**, shared by all application groups: the
//!   system limit minus a reserve only root groups may use, so all
//!   applications together can never starve `init` (security review of
//!   D-079). Root groups are bounded only by the system limits.
//!
//! What is charged is the **creator's** group, for as long as the object
//! lives: a [`Charge`] travels inside the object (also when its handle is
//! moved to another process, or only a mapping keeps it alive) and gives
//! the amount back when the object is dropped.

use alloc::sync::Arc;
use core::sync::atomic::{AtomicU64, Ordering};

/// MEMORY pages one application group may keep alive: 16 MiB.
pub const MEMORY_PAGES: u64 = 4096;
/// Channels one application group may keep alive.
pub const CHANNELS: u64 = 64;
/// Processes one application group may keep (alive or not yet released).
pub const PROCESSES: u64 = 32;
/// Refused calls one group may write to the audit log per second (D-080);
/// the rest are counted and reported in one `SUPPRESSED` record.
pub const AUDIT_DENIED_PER_SECOND: u64 = 32;

/// What a quota limits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Resource {
    /// Pages of MEMORY objects.
    MemoryPages,
    /// Channels (one per `channel_create`, both endpoints together).
    Channels,
    /// Processes (charged until the `Process` is released).
    Processes,
}

impl Resource {
    const ALL: [Resource; 3] = [
        Resource::MemoryPages,
        Resource::Channels,
        Resource::Processes,
    ];

    const fn index(self) -> usize {
        match self {
            Resource::MemoryPages => 0,
            Resource::Channels => 1,
            Resource::Processes => 2,
        }
    }

    /// Limit of one application group.
    pub const fn group_limit(self) -> u64 {
        match self {
            Resource::MemoryPages => MEMORY_PAGES,
            Resource::Channels => CHANNELS,
            Resource::Processes => PROCESSES,
        }
    }

    /// The system-wide limit (enforced by each subsystem).
    const fn system_limit(self) -> u64 {
        match self {
            Resource::MemoryPages => crate::mm::shared::MAX_TOTAL_PAGES,
            Resource::Channels => crate::proc::channel::MAX_CHANNELS as u64,
            Resource::Processes => crate::proc::MAX_PROCESSES as u64,
        }
    }

    /// What all application groups together may hold: the system limit
    /// minus one group's worth, kept for root groups.
    pub const fn pool_limit(self) -> u64 {
        self.system_limit().saturating_sub(self.group_limit())
    }
}

/// Usage of all application groups together.
static POOL: [AtomicU64; 3] = [AtomicU64::new(0), AtomicU64::new(0), AtomicU64::new(0)];

/// Adds `amount` to `counter` if the total stays within `limit`, in one
/// atomic step: two creators cannot both pass the last slot.
fn take(counter: &AtomicU64, amount: u64, limit: u64) -> bool {
    counter
        .try_update(Ordering::AcqRel, Ordering::Acquire, |used| {
            used.checked_add(amount).filter(|&total| total <= limit)
        })
        .is_ok()
}

/// Usage of one group.
#[derive(Debug)]
pub struct Quota {
    used: [AtomicU64; 3],
    /// Audit rate limit: current one-second window, records written in
    /// it, and refusals dropped since the last written one.
    audit_window: AtomicU64,
    audit_written: AtomicU64,
    audit_dropped: AtomicU64,
    /// Root group: children get groups of their own, and only the system
    /// limits apply.
    root: bool,
}

impl Quota {
    fn new(root: bool) -> Arc<Self> {
        Arc::new(Self {
            used: [AtomicU64::new(0), AtomicU64::new(0), AtomicU64::new(0)],
            audit_window: AtomicU64::new(u64::MAX),
            audit_written: AtomicU64::new(0),
            audit_dropped: AtomicU64::new(0),
            root,
        })
    }

    /// The group of a process started by the kernel.
    pub fn root() -> Arc<Self> {
        Self::new(true)
    }

    /// The group of a child spawned by a process in `parent`: a new
    /// application group if `parent` is a root group, else `parent`.
    pub fn for_child(parent: &Arc<Self>) -> Arc<Self> {
        if parent.root {
            Self::new(false)
        } else {
            Arc::clone(parent)
        }
    }

    /// Whether children get a group of their own (root groups only).
    pub fn delegates(&self) -> bool {
        self.root
    }

    /// Whether one more refused call of this group may be written to the
    /// audit log now: `Some(n)` with the number dropped since the last
    /// written one (to report first), or `None` if this one is dropped.
    /// Approximate under races (a window may admit a few more); without a
    /// timer nothing is limited.
    pub fn audit_admit(&self) -> Option<u64> {
        let Some(now) = crate::time::monotonic_ms() else {
            return Some(self.audit_dropped.swap(0, Ordering::AcqRel));
        };
        let window = now / 1000;
        if self.audit_window.swap(window, Ordering::AcqRel) != window {
            self.audit_written.store(0, Ordering::Release);
        }
        if self.audit_written.fetch_add(1, Ordering::AcqRel) >= AUDIT_DENIED_PER_SECOND {
            self.audit_dropped.fetch_add(1, Ordering::AcqRel);
            return None;
        }
        Some(self.audit_dropped.swap(0, Ordering::AcqRel))
    }

    /// How much of `resource` the group holds now.
    pub fn used(&self, resource: Resource) -> u64 {
        self.used[resource.index()].load(Ordering::Acquire)
    }

    /// Charges `amount` of `resource`, or `None` if it would pass the
    /// group's limit or the application pool (nothing is charged then).
    pub fn charge(self: &Arc<Self>, resource: Resource, amount: u64) -> Option<Charge> {
        let i = resource.index();
        let limit = if self.root {
            u64::MAX
        } else {
            resource.group_limit()
        };
        if !take(&self.used[i], amount, limit) {
            return None;
        }
        if !self.root && !take(&POOL[i], amount, resource.pool_limit()) {
            self.used[i].fetch_sub(amount, Ordering::AcqRel);
            return None;
        }
        Some(Charge {
            quota: Arc::clone(self),
            resource,
            amount,
        })
    }
}

/// What all application groups hold now (self-tests).
pub fn pool_used(resource: Resource) -> u64 {
    POOL[resource.index()].load(Ordering::Acquire)
}

/// An amount held against a group; given back when dropped.
#[derive(Debug)]
pub struct Charge {
    quota: Arc<Quota>,
    resource: Resource,
    amount: u64,
}

impl Charge {
    /// The group charged.
    pub fn quota(&self) -> &Arc<Quota> {
        &self.quota
    }
}

impl Drop for Charge {
    fn drop(&mut self) {
        let i = self.resource.index();
        if !self.quota.root {
            POOL[i].fetch_sub(self.amount, Ordering::AcqRel);
        }
        self.quota.used[i].fetch_sub(self.amount, Ordering::AcqRel);
    }
}

/// Boot self-test of the rules that need no process: group limits are
/// exact, a refused charge takes nothing, dropping gives back, root
/// groups delegate and other groups are shared with children, and all
/// application groups together leave root groups their reserve. Uses
/// only counters (no memory is allocated); must run while no other
/// application group holds anything (before `init`).
pub fn selftest() -> Result<(), &'static str> {
    let root = Quota::root();
    // Audit rate limit: the first ones pass, then they are counted, and
    // the next one admitted reports them (retried if a window boundary
    // falls inside the test).
    if crate::time::monotonic_ms().is_some() {
        let mut checked = false;
        for _ in 0..3 {
            let group = Quota::for_child(&root);
            let start = crate::time::monotonic_ms().map(|ms| ms / 1000);
            let admitted = (0..AUDIT_DENIED_PER_SECOND + 8)
                .filter(|_| group.audit_admit().is_some())
                .count();
            let dropped = group.audit_dropped.load(Ordering::Acquire);
            if crate::time::monotonic_ms().map(|ms| ms / 1000) == start {
                if admitted as u64 != AUDIT_DENIED_PER_SECOND || dropped != 8 {
                    return Err("the audit rate limit let through the wrong number");
                }
                checked = true;
                break;
            }
        }
        if !checked {
            return Err("the audit rate limit test never ran inside one window");
        }
    }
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

    // Many applications together: they fill the pool, then the next one
    // is refused, yet a root group still gets its reserve.
    for resource in Resource::ALL {
        if pool_used(resource) != 0 {
            return Err("an application group held resources during the self-test");
        }
        let mut held = alloc::vec::Vec::new();
        let mut left = resource.pool_limit();
        while left > 0 {
            let amount = left.min(resource.group_limit());
            let group = Quota::for_child(&root);
            held.push(
                group
                    .charge(resource, amount)
                    .ok_or("the application pool refused a charge within it")?,
            );
            left -= amount;
        }
        let next = Quota::for_child(&root);
        if next.charge(resource, 1).is_some() || next.used(resource) != 0 {
            return Err("applications together passed the application pool");
        }
        if root.charge(resource, resource.group_limit()).is_none() {
            return Err("applications took the reserve of the root groups");
        }
        drop(held);
        if pool_used(resource) != 0 {
            return Err("dropped charges were not given back to the pool");
        }
    }
    Ok(())
}
