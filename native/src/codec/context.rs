//! Plane-local contexts for square-root symbols.

// Interior sums use 0..=2*A-2. First rows use A more contexts, and
// all first-column samples share the final context.
pub(super) const fn q_context_count(alphabet: usize) -> usize {
    3 * alphabet
}

#[inline(always)]
pub(super) fn q_context<T: Copy + Into<usize>>(
    q: &[T],
    i: usize,
    width: usize,
    y: usize,
    x: usize,
    alphabet: usize,
) -> usize {
    if x == 0 {
        3 * alphabet - 1
    } else if y == 0 {
        2 * alphabet - 1 + q[i - 1].into()
    } else {
        q[i - 1].into() + q[i - width].into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plane_contexts_are_disjoint_and_ignore_previous_planes() {
        let q = [255u8, 255, 255, 255, 7, 20, 10, 12];
        assert_eq!(q_context_count(256), 768);
        assert_eq!(q_context(&q, 3, 2, 1, 1, 256), 510);
        assert_eq!(q_context(&q, 4, 2, 0, 0, 256), 767);
        assert_eq!(q_context(&q, 5, 2, 0, 1, 256), 518);
        assert_eq!(q_context(&q, 6, 2, 1, 0, 256), 767);
        assert_eq!(q_context(&q, 7, 2, 1, 1, 256), 30);
    }
}
