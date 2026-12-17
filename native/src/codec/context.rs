//! Causal spatial contexts for square-root symbols.

use crate::types::Dims;

// The sum indexes fractional means without division or rounding.
#[inline(always)]
pub(super) fn compact_context(l: u8, u: u8, z: u8) -> usize {
    l as usize + u as usize + z as usize
}

pub(super) const fn compact_count(q_alphabet: usize) -> usize {
    3 * q_alphabet
}

pub(super) const fn q_context_count(q_alphabet: usize) -> usize {
    compact_count(q_alphabet) + q_alphabet + 1
}

#[inline(always)]
pub(super) fn q_context(
    q: &[u8],
    dims: Dims,
    block_z0: usize,
    local_z: usize,
    y: usize,
    x: usize,
    q_alphabet: usize,
) -> usize {
    let compact_count = compact_count(q_alphabet);
    let gz = block_z0 + local_z;
    let plane = dims.x * dims.y;
    let idx = gz * plane + y * dims.x + x;

    if x == 0 {
        return compact_count + q_alphabet;
    }
    let l = q[idx - 1];
    if y == 0 {
        return compact_count + l as usize;
    }
    let u = q[idx - dims.x];
    let pz = if local_z == 0 {
        ((l as u16 + u as u16) / 2) as u8
    } else {
        q[idx - plane]
    };
    compact_context(l, u, pz)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::Dims;

    #[test]
    fn mean_context_preserves_fractional_predictor_and_uses_first_plane_rows() {
        assert_eq!(compact_context(10, 10, 10), 30);
        assert_eq!(compact_context(10, 10, 11), 31);
        assert!(compact_context(255, 255, 255) < 256 * 3);
        assert_eq!(q_context_count(256), 1025);

        let dims = Dims { x: 3, y: 2, z: 1 };
        let q = [7, 20, 30, 10, 12, 14];
        let expected = compact_context(10, 20, 15);
        assert_eq!(q_context(&q, dims, 0, 0, 1, 1, 31), expected);
    }
}
