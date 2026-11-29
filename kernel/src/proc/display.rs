//! Exclusive framebuffer capability (D-058, D-062, issue #74).

use alloc::sync::Arc;
use core::sync::atomic::{AtomicBool, Ordering};

use super::Process;
use super::handles::{HandleError, Object, Rights};
use crate::boot_info::ChannelMask;
use crate::console::{self, FramebufferLease, PixelFormat};
use crate::mm::user::{UserSlice, copy_to_user};
use crate::mm::uspace::UserSpace;
use crate::syscall::errno::{E_BADHANDLE, E_BUSY, E_FAULT, E_NOENT, E_NOMEM, E_PERM};

/// The only capability for the boot framebuffer, normally given to init.
pub struct DisplayGrant {
    _private: (),
}

static GRANTED: AtomicBool = AtomicBool::new(false);

pub(super) const RIGHTS: Rights = Rights::MAP.union(Rights::TRANSFER);
const INFO_SIZE: usize = 40;

pub(super) fn grant() -> Option<Arc<DisplayGrant>> {
    if !console::display_available() {
        return None;
    }
    GRANTED
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
        .ok()?;
    Some(Arc::new(DisplayGrant { _private: () }))
}

impl Drop for DisplayGrant {
    fn drop(&mut self) {
        GRANTED.store(false, Ordering::Release);
    }
}

impl Process {
    /// Maps the framebuffer into the caller and copies out its description.
    /// Serializes close and the final MOVE check with the address-space
    /// lock. No handle-table lock is held while copying to user space.
    pub(crate) fn display_map(&self, handle: u32, out: u64) -> Result<i64, i64> {
        let mut loan = None;
        let result = (|| {
            let mut address_space = self.space.lock();
            let (object, rights) = self.handles.lock().get(handle).map_err(|_| E_BADHANDLE)?;
            if !matches!(object, Object::Display(_)) {
                return Err(E_BADHANDLE);
            }
            if !rights.contains(Rights::MAP) {
                return Err(E_PERM);
            }
            let space = address_space.as_mut().ok_or(E_BADHANDLE)?;
            if space.display_is_mapped() {
                return Err(E_BUSY);
            }
            let out = UserSlice::new(out, INFO_SIZE).map_err(|_| E_FAULT)?;
            loan = console::lend_framebuffer();
            let fb = loan.as_mut().ok_or(E_BUSY)?;
            let region = fb.display_region().ok_or(E_NOENT)?;
            let (_, mapped_len, offset) = region.layout();
            // Allow for a partial first page table and both parent levels.
            if !super::can_commit(mapped_len.div_ceil(2 * 1024 * 1024) + 4) {
                return Err(E_NOMEM);
            }
            let base = space.find_display_space(mapped_len).ok_or(E_NOMEM)?;
            let info = encode_info(fb, base + offset).ok_or(E_NOENT)?;
            // Copy before any framebuffer PTE exists. The output cannot
            // alias the new mapping, and a bad pointer leaves no mappings.
            copy_to_user(out, &info).map_err(|_| E_FAULT)?;
            if !fb.scrub_for_display() {
                return Err(E_NOENT);
            }
            let fb = loan.take().ok_or(E_BUSY)?;
            if let Err(fb) = space.install_display(base, region, fb) {
                loan = Some(fb);
                return Err(E_NOMEM);
            }
            Ok(0)
        })();
        // On error, redraw the console after releasing the locks.
        drop(loan);
        result
    }

    pub(crate) fn close_handle(&self, handle: u32) -> Result<(), HandleError> {
        let (object, loan) = {
            let mut space = self.space.lock();
            let (object, _) = self.handles.lock().take(handle)?;
            let loan = if matches!(object, Object::Display(_)) {
                space.as_mut().and_then(UserSpace::revoke_display)
            } else {
                None
            };
            (object, loan)
        };
        drop(loan);
        drop(object);
        Ok(())
    }
}

fn encode_info(fb: &FramebufferLease, address: u64) -> Option<[u8; INFO_SIZE]> {
    fn mask(channel: ChannelMask) -> u16 {
        (u16::from(channel.shift) << 8) | u16::from(channel.size)
    }

    let width = u32::try_from(fb.width()).ok()?;
    let height = u32::try_from(fb.height()).ok()?;
    let pitch = u32::try_from(fb.pitch()).ok()?;
    let len = u64::from(pitch) * u64::from(height);
    let format = u32::from(fb.format() == PixelFormat::Bgra8888);
    let (red, green, blue) = fb.channels()?;
    let mut bytes = [0; INFO_SIZE];
    bytes[0..8].copy_from_slice(&address.to_le_bytes());
    bytes[8..16].copy_from_slice(&len.to_le_bytes());
    for (slot, value) in bytes[16..32]
        .as_chunks_mut::<4>()
        .0
        .iter_mut()
        .zip([width, height, pitch, format])
    {
        *slot = value.to_le_bytes();
    }
    for (slot, value) in bytes[32..38]
        .as_chunks_mut::<2>()
        .0
        .iter_mut()
        .zip([red, green, blue])
    {
        *slot = mask(value).to_le_bytes();
    }
    Some(bytes)
}
