#![no_main]

use libfuzzer_sys::fuzz_target;

#[path = "../../kernel/src/syscall/grant_record.rs"]
mod grant_record;
#[path = "../../kernel/src/mm/user_range.rs"]
mod user_range;

use grant_record::decode_grant;
use user_range::{MAX_COPY, USER_END, accepts_user_range};

fuzz_target!(|input: &[u8]| {
    let Some((record, rest)) = input.split_first_chunk::<16>() else {
        return;
    };
    let [selector, ..] = rest else {
        return;
    };

    let (address, length) = record.split_at(8);
    let address = u64::from_le_bytes(address.try_into().expect("eight address bytes"));
    let length = u64::from_le_bytes(length.try_into().expect("eight length bytes"));
    let address = match selector % 3 {
        0 => address,
        1 => address % (USER_END + 1),
        _ => USER_END.saturating_sub(u64::from(address as u16)),
    };
    let length = if selector & 1 == 0 {
        length
    } else {
        length % (2 * MAX_COPY as u64)
    };
    if let Ok(length) = usize::try_from(length) {
        let end = u128::from(address) + length as u128;
        assert_eq!(
            accepts_user_range(address, length),
            length <= MAX_COPY && end <= u128::from(USER_END)
        );
    }

    let mut grant = *record;
    if selector & 2 != 0 {
        grant[12..].fill(0);
    }
    if let Some(words) = decode_grant(&grant) {
        for (offset, word) in words.into_iter().enumerate() {
            assert_eq!(word.to_le_bytes(), grant[offset * 4..offset * 4 + 4]);
        }
        assert_eq!(&grant[12..], &[0; 4]);
    } else {
        assert_ne!(&grant[12..], &[0; 4]);
    }
});
