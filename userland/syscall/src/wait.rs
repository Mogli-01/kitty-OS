use core::time::Duration;

#[cfg(any(test, all(target_arch = "x86_64", target_os = "none")))]
use super::Error;

pub const MAX_WAIT_OBJECTS: usize = 32;

/// How long an `object_wait` call can block.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WaitTimeout {
    Poll,
    /// Positive fractions of a millisecond round up. Zero polls.
    After(Duration),
    Forever,
}

#[cfg(any(test, all(target_arch = "x86_64", target_os = "none")))]
impl WaitTimeout {
    pub(super) fn milliseconds(self) -> Result<u64, Error> {
        match self {
            Self::Poll => Ok(0),
            Self::Forever => Ok(u64::MAX),
            Self::After(duration) => {
                let milliseconds = u64::try_from(duration.as_nanos().div_ceil(1_000_000))
                    .map_err(|_| Error::TOO_BIG)?;
                if milliseconds == u64::MAX {
                    return Err(Error::TOO_BIG);
                }
                Ok(milliseconds)
            }
        }
    }
}

/// Positions marked ready by the kernel, in the order supplied to `object_wait`.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ReadyObjects(u32);

impl ReadyObjects {
    pub fn bits(self) -> u32 {
        self.0
    }

    pub fn contains(self, index: usize) -> bool {
        index < MAX_WAIT_OBJECTS && self.0 & (1 << index) != 0
    }

    #[cfg(any(test, all(target_arch = "x86_64", target_os = "none")))]
    pub(super) fn from_kernel(bits: u64, count: usize) -> Result<Self, Error> {
        let bits = u32::try_from(bits).map_err(|_| Error::INVALID)?;
        let unused = MAX_WAIT_OBJECTS.checked_sub(count).ok_or(Error::TOO_BIG)?;
        let valid = u32::MAX.checked_shr(unused as u32).unwrap_or(0);
        if bits & !valid != 0 {
            return Err(Error::INVALID);
        }
        Ok(Self(bits))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finite_timeouts_round_up_and_cannot_turn_into_forever() {
        assert_eq!(WaitTimeout::Poll.milliseconds(), Ok(0));
        assert_eq!(WaitTimeout::After(Duration::ZERO).milliseconds(), Ok(0));
        assert_eq!(
            WaitTimeout::After(Duration::from_nanos(1)).milliseconds(),
            Ok(1)
        );
        assert_eq!(
            WaitTimeout::After(Duration::from_micros(1001)).milliseconds(),
            Ok(2)
        );
        assert_eq!(
            WaitTimeout::After(Duration::from_millis(u64::MAX - 1)).milliseconds(),
            Ok(u64::MAX - 1)
        );
        assert_eq!(
            WaitTimeout::After(Duration::from_millis(u64::MAX)).milliseconds(),
            Err(Error::TOO_BIG)
        );
        assert_eq!(
            WaitTimeout::After(Duration::MAX).milliseconds(),
            Err(Error::TOO_BIG)
        );
        assert_eq!(WaitTimeout::Forever.milliseconds(), Ok(u64::MAX));
    }

    #[test]
    fn ready_masks_are_limited_to_the_handles_passed_to_the_kernel() {
        assert_eq!(ReadyObjects::from_kernel(0, 0), Ok(ReadyObjects(0)));
        assert_eq!(ReadyObjects::from_kernel(1, 0), Err(Error::INVALID));
        assert_eq!(ReadyObjects::from_kernel(2, 1), Err(Error::INVALID));
        assert_eq!(ReadyObjects::from_kernel(1 << 32, 32), Err(Error::INVALID));
        let highest = ReadyObjects::from_kernel(1 << 31, 32).unwrap();
        assert_eq!(highest.bits(), 1 << 31);
        assert!(highest.contains(31));
        assert!(!highest.contains(32));
        assert!(!highest.contains(usize::MAX));
        assert!(!highest.contains(0));
    }
}
