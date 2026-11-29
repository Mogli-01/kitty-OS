//! Receive-only COM2 wired to ISA IRQ 3.

use alloc::collections::VecDeque;
use core::num::NonZeroU16;

use kitty_uart::{Error, InterruptCause, Uart16550};

use crate::arch::irq::{self, Vector};
use crate::arch::legacy::{self, LegacyDevice, LegacyPorts};
use crate::sched::WaitQueue;
use crate::sync::IrqSpinLock;

const IRQ_LINE: u8 = 3;
const RX_CAPACITY: usize = 256;
const IRQ_BUDGET: usize = 64;

struct Receiver {
    port: Uart16550<LegacyPorts>,
    bytes: VecDeque<u8>,
    lost: bool,
}

static RECEIVER: IrqSpinLock<Option<Receiver>> = IrqSpinLock::new(None);
static READERS: WaitQueue = WaitQueue::new();

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ReadError {
    Unavailable,
    DataLost,
}

/// Waits for at least one byte from COM2 in thread context. A hardware error
/// or a full receive queue is reported before delivering further bytes.
pub fn read(dst: &mut [u8]) -> Result<usize, ReadError> {
    if dst.is_empty() {
        return Ok(0);
    }
    let mut result = Err(ReadError::Unavailable);
    READERS.wait_until(|| {
        let mut state = RECEIVER.lock();
        let Some(receiver) = state.as_mut() else {
            return true;
        };
        if core::mem::take(&mut receiver.lost) {
            result = Err(ReadError::DataLost);
            return true;
        }
        let count = dst.len().min(receiver.bytes.len());
        if count == 0 {
            return false;
        }
        for (slot, byte) in dst.iter_mut().zip(receiver.bytes.drain(..count)) {
            *slot = byte;
        }
        result = Ok(count);
        true
    });
    result
}

fn on_irq(_: Vector) {
    let mut state = RECEIVER.lock();
    let Some(receiver) = state.as_mut() else {
        return;
    };
    if !matches!(
        receiver.port.interrupt_cause(),
        Ok(Some(
            InterruptCause::ReceiveData
                | InterruptCause::ReceiveTimeout
                | InterruptCause::ReceiveLineStatus
        ))
    ) {
        return;
    }
    receiver.receive();
    drop(state);
    READERS.wake_all();
}

impl Receiver {
    fn receive(&mut self) {
        for _ in 0..IRQ_BUDGET {
            match self.port.try_read() {
                Ok(Some(byte)) if self.bytes.len() < RX_CAPACITY => self.bytes.push_back(byte),
                Ok(Some(_)) | Err(Error::Receive(_)) => self.lost = true,
                Ok(None) => return,
                Err(_) => {
                    self.lost = true;
                    return;
                }
            }
        }
        // The FIFO might still be asserting the IRQ. Re-arm the source so
        // an edge-triggered controller can deliver the remaining input.
        let rearmed = self
            .port
            .set_receive_interrupts(false)
            .and_then(|()| self.port.set_receive_interrupts(true));
        if rearmed.is_err() {
            self.lost = true;
        }
    }
}

pub(super) fn init() {
    let Some(ports) = legacy::claim(LegacyDevice::Com2) else {
        return;
    };
    let mut port = Uart16550::new(ports);
    match port.probe() {
        Ok(true) => {}
        Ok(false) => {
            #[cfg(feature = "selftest-uart-rx")]
            crate::kprintln!("[uart] COM2 absent");
            return;
        }
        Err(error) => {
            crate::kprintln!("[uart] COM2 probe failed: {error:?}");
            return;
        }
    }
    let mut bytes = VecDeque::new();
    if bytes.try_reserve_exact(RX_CAPACITY).is_err() {
        crate::kprintln!("[uart] COM2 receive queue unavailable");
        return;
    }
    if let Err(error) = port.configure(NonZeroU16::MIN) {
        crate::kprintln!("[uart] COM2 configuration failed: {error:?}");
        return;
    }

    *RECEIVER.lock() = Some(Receiver {
        port,
        bytes,
        lost: false,
    });
    if let Err(error) = irq::register_isa(IRQ_LINE, on_irq) {
        RECEIVER.lock().take();
        crate::kprintln!("[uart] IRQ3 registration failed: {error:?}");
        return;
    }
    let mut state = RECEIVER.lock();
    let Some(receiver) = state.as_mut() else {
        return;
    };
    let armed = receiver.port.set_receive_interrupts(true);
    drop(state);
    if let Err(error) = armed {
        // Arming already attempted to disable the device on failure.
        if irq::unregister_isa(IRQ_LINE).is_ok() {
            RECEIVER.lock().take();
        }
        crate::kprintln!("[uart] COM2 receive interrupts unavailable: {error:?}");
        return;
    }
    crate::kprintln!("[uart] COM2 receive ready on IRQ3");

    #[cfg(feature = "selftest-uart-rx")]
    if let Err(error) = crate::sched::spawn("uart-probe", selftest) {
        crate::kprintln!("[uart-test] could not start receiver: {error:?}");
    }
}

#[cfg(feature = "selftest-uart-rx")]
fn selftest() {
    for (expected, marker) in [
        (
            b"kitty".as_slice(),
            "[uart-test] first receive interrupt passed",
        ),
        (
            b"-os!".as_slice(),
            "[uart-test] second receive interrupt passed",
        ),
    ] {
        let mut received = [0; 8];
        let mut done = 0;
        while done < expected.len() {
            let Ok(count) = read(&mut received[done..expected.len()]) else {
                crate::kprintln!("[uart-test] receive failed");
                return;
            };
            done += count;
        }
        if &received[..done] != expected {
            crate::kprintln!("[uart-test] unexpected bytes");
            return;
        }
        crate::kprintln!("{marker}");
    }
}
