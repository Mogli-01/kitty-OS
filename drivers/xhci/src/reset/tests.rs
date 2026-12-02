use core::cell::Cell;

use super::*;

const COMMAND: u64 = 0x40;
const STATUS: u64 = COMMAND + 4;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Step {
    Read(u64, Option<u32>),
    Write(u64, u32, Option<()>),
}

use Step::{Read, Write};

struct Controller<'a> {
    steps: &'a [Step],
    next: Cell<usize>,
}

impl Controller<'_> {
    fn advance(&self) -> Step {
        let next = self.next.get();
        let step = self.steps[next];
        self.next.set(next + 1);
        step
    }
}

impl RegisterBlock for Controller<'_> {
    fn read32(&self, offset: u64) -> Option<u32> {
        if offset < COMMAND {
            return match offset {
                0x00 => Some(0x0100_0040),
                0x04 => Some(0x0800_1040),
                0x10 => Some(1),
                0x14 => Some(0x2000),
                0x18 => Some(0x1000),
                _ => panic!("unexpected capability offset {offset:#x}"),
            };
        }
        match self.advance() {
            Read(expected, value) if expected == offset => value,
            step => panic!("read of {offset:#x} during {step:?}"),
        }
    }

    fn write32(&self, offset: u64, value: u32) -> Option<()> {
        match self.advance() {
            Write(expected, data, result) if (expected, data) == (offset, value) => result,
            step => panic!("write of {value:#x} to {offset:#x} during {step:?}"),
        }
    }

    fn read64(&self, _: u64) -> Option<u64> {
        panic!("unexpected 64-bit read");
    }

    fn write64(&self, _: u64, _: u64) -> Option<()> {
        panic!("unexpected 64-bit write");
    }
}

fn exercise(steps: &[Step], polls: u32) -> Result<Capabilities, ResetError> {
    let controller = Controller {
        steps,
        next: Cell::new(0),
    };
    let result = halt_and_reset(&controller, 0x4000, polls);
    assert_eq!(controller.next.get(), steps.len());
    result
}

#[test]
fn halts_a_running_controller_before_reset_and_waits_until_ready() {
    const PRESERVED: u32 = 1 << 14;
    let caps = exercise(
        &[
            Read(STATUS, Some(NOT_READY)),
            Read(STATUS, Some(0)),
            Read(
                COMMAND,
                Some(PRESERVED | RUN | INTERRUPT_ENABLE | SYSTEM_ERROR_ENABLE | WRAP_EVENT_ENABLE),
            ),
            Write(COMMAND, PRESERVED, Some(())),
            Read(STATUS, Some(0)),
            Read(STATUS, Some(HALTED)),
            Write(COMMAND, PRESERVED | RESET, Some(())),
            Read(COMMAND, Some(RESET)),
            Read(COMMAND, Some(0)),
            Read(STATUS, Some(NOT_READY | HALTED)),
            Read(STATUS, Some(HALTED)),
        ],
        2,
    )
    .unwrap();
    assert_eq!(caps.operational.start, COMMAND);
}

#[test]
fn refuses_to_write_to_a_busy_or_unready_controller() {
    assert_eq!(
        exercise(&[Read(STATUS, Some(NOT_READY))], 1),
        Err(ResetError::InitialReadyTimeout)
    );
    assert_eq!(exercise(&[], 0), Err(ResetError::InitialReadyTimeout));
    for action in [RESET, LIGHT_RESET, SAVE_STATE, RESTORE_STATE] {
        assert_eq!(
            exercise(
                &[Read(STATUS, Some(HALTED)), Read(COMMAND, Some(action))],
                1
            ),
            Err(ResetError::CommandInProgress)
        );
    }
}

#[test]
fn each_stage_fails_closed_when_its_poll_budget_expires() {
    let steps = [
        Read(STATUS, Some(0)),
        Read(COMMAND, Some(RUN)),
        Write(COMMAND, 0, Some(())),
        Read(STATUS, Some(0)),
        Read(STATUS, Some(HALTED)),
        Write(COMMAND, RESET, Some(())),
        Read(COMMAND, Some(RESET)),
        Read(COMMAND, Some(0)),
        Read(STATUS, Some(NOT_READY)),
        Read(STATUS, Some(HALTED)),
    ];
    let mut halt_timeout = steps;
    halt_timeout[4] = Read(STATUS, Some(0));
    assert_eq!(
        exercise(&halt_timeout[..5], 2),
        Err(ResetError::HaltTimeout)
    );
    let mut reset_timeout = steps;
    reset_timeout[7] = Read(COMMAND, Some(RESET));
    assert_eq!(
        exercise(&reset_timeout[..8], 2),
        Err(ResetError::ResetTimeout)
    );
    let mut ready_timeout = steps;
    ready_timeout[9] = Read(STATUS, Some(NOT_READY));
    assert_eq!(exercise(&ready_timeout, 2), Err(ResetError::ReadyTimeout));
}

#[test]
fn reports_mmio_errors_and_refuses_a_bad_final_status() {
    for missing in [None, Some(u32::MAX)] {
        assert_eq!(
            exercise(&[Read(STATUS, missing)], 1),
            Err(ResetError::RegisterUnavailable(STATUS))
        );
    }
    assert_eq!(
        exercise(
            &[
                Read(STATUS, Some(HALTED)),
                Read(COMMAND, Some(0)),
                Write(COMMAND, 0, None),
            ],
            1,
        ),
        Err(ResetError::RegisterUnavailable(COMMAND))
    );
    for status in [0, HALTED | SYSTEM_ERROR, HALTED | CONTROLLER_ERROR] {
        assert_eq!(
            exercise(
                &[
                    Read(STATUS, Some(HALTED)),
                    Read(COMMAND, Some(0)),
                    Write(COMMAND, 0, Some(())),
                    Read(STATUS, Some(HALTED)),
                    Write(COMMAND, RESET, Some(())),
                    Read(COMMAND, Some(0)),
                    Read(STATUS, Some(status)),
                ],
                1,
            ),
            Err(ResetError::UnexpectedStatus(status))
        );
    }
}
