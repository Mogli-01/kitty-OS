//! Pure size-class and page-count policy shared with the host tests.

use core::alloc::Layout;

pub(crate) const CLASSES: [usize; 8] = [16, 32, 64, 128, 256, 512, 1024, 2048];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Allocation {
    Small(usize),
    Pages(u64),
}

/// Selects the smallest slab class or the number of data pages. The
/// caller reserves the guard page separately for a large allocation.
pub(crate) fn classify(layout: Layout, page_size: usize) -> Option<Allocation> {
    let size = layout.size().max(layout.align());
    if let Some(class) = CLASSES.iter().position(|&size_class| size_class >= size) {
        return Some(Allocation::Small(class));
    }
    if layout.align() > page_size {
        return None;
    }
    Some(Allocation::Pages(
        layout.size().div_ceil(page_size).max(1) as u64
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    const PAGE: usize = 4096;

    #[test]
    fn selects_each_small_class_at_its_boundaries() {
        let mut previous = 0;
        for (class, size) in CLASSES.into_iter().enumerate() {
            for layout in [
                Layout::from_size_align(previous + 1, 1).unwrap(),
                Layout::from_size_align(size, 1).unwrap(),
                Layout::from_size_align(1, size).unwrap(),
            ] {
                assert_eq!(classify(layout, PAGE), Some(Allocation::Small(class)));
            }
            previous = size;
        }
        let empty = Layout::from_size_align(0, 1).unwrap();
        assert_eq!(classify(empty, PAGE), Some(Allocation::Small(0)));
    }

    #[test]
    fn rounds_large_data_sizes_and_rejects_larger_alignment() {
        for (size, alignment, expected) in [
            (2049, 1, Some(Allocation::Pages(1))),
            (1, PAGE, Some(Allocation::Pages(1))),
            (PAGE, PAGE, Some(Allocation::Pages(1))),
            (PAGE + 1, 1, Some(Allocation::Pages(2))),
            (1, PAGE * 2, None),
            (
                isize::MAX as usize,
                1,
                Some(Allocation::Pages((isize::MAX as u64) / PAGE as u64 + 1)),
            ),
        ] {
            let layout = Layout::from_size_align(size, alignment).unwrap();
            assert_eq!(classify(layout, PAGE), expected);
        }
    }
}
