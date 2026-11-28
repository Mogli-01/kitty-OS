#![no_main]

use std::alloc::Layout;

use libfuzzer_sys::fuzz_target;

#[path = "../../kernel/src/mm/heap_layout.rs"]
mod heap_layout;
use heap_layout::{Allocation, CLASSES, classify};

const PAGE: usize = 4096;

fuzz_target!(|input: &[u8]| {
    let Some((size, rest)) = input.split_first_chunk::<8>() else {
        return;
    };
    let [alignment, scale, ..] = rest else {
        return;
    };
    let size = u64::from_le_bytes(*size) >> (scale & 63);
    let align = 1_usize << (usize::from(*alignment) % usize::BITS as usize);
    let Ok(size) = usize::try_from(size) else {
        return;
    };
    let Ok(layout) = Layout::from_size_align(size, align) else {
        return;
    };

    match classify(layout, PAGE) {
        Some(Allocation::Small(index)) => {
            let class = CLASSES[index];
            assert!(class >= size && class >= align);
            assert!(class.is_multiple_of(align) && PAGE.is_multiple_of(class));
            assert!(index == 0 || CLASSES[index - 1] < size.max(align));
        }
        Some(Allocation::Pages(pages)) => {
            assert!(size.max(align) > CLASSES[CLASSES.len() - 1]);
            assert!(PAGE.is_multiple_of(align));
            let bytes = u128::from(pages) * PAGE as u128;
            assert!(bytes >= size as u128 && pages > 0);
            assert!(pages == 1 || bytes - (PAGE as u128) < size as u128);
        }
        None => assert!(align > PAGE),
    }
});
