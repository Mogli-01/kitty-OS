//! Validation of a user-memory range before copyin or copyout.

/// A user range must end at or below the canonical lower-half boundary.
pub(crate) const USER_END: u64 = 0x0000_8000_0000_0000;
/// Upper bound for a single copy.
pub(crate) const MAX_COPY: usize = 1 << 20;

pub(crate) fn accepts_user_range(address: u64, length: usize) -> bool {
    length <= MAX_COPY
        && address
            .checked_add(length as u64)
            .is_some_and(|end| end <= USER_END)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checks_the_whole_range_and_the_copy_limit() {
        assert!(accepts_user_range(USER_END - 1, 1));
        assert!(accepts_user_range(USER_END, 0));
        assert!(accepts_user_range(0, MAX_COPY));
        assert!(!accepts_user_range(USER_END - 1, 2));
        assert!(!accepts_user_range(USER_END + 1, 0));
        assert!(!accepts_user_range(0, MAX_COPY + 1));
        assert!(!accepts_user_range(u64::MAX - 1, 2));
    }
}
