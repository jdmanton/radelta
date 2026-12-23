//! Static probability models, 16-bit serialization and normalization.

use super::{RANS_L, SCALE_BITS, TOTAL};
use crate::format::{put_u16, Reader};
use crate::types::{RadeltaError, Result};

// Dimensions for both models are derived from the validated q maximum.
pub(super) const MAX_Q_ALPHABET: usize = 256;

const MAX_R_ALPHABET: usize = 511;

const MAX_MODEL_CONTEXTS: usize = super::context::q_context_count(MAX_Q_ALPHABET);

#[derive(Debug, Clone, Copy, Default)]
pub(super) struct EncodeSymbol {
    pub(super) reciprocal: u64,
    pub(super) renorm_threshold: u32,
    pub(super) cum: u16,
    pub(super) complement: u16,
}

#[derive(Debug, Clone)]
pub(super) struct StaticModel {
    pub(super) contexts: usize,
    pub(super) alphabet: usize,
    pub(super) freq: Vec<u16>,
    // Sorted nonempty contexts, derived while training or parsing. Sparse
    // models need not rescan every empty row to serialize or build tables.
    pub(super) active_contexts: Vec<usize>,
    pub(super) cum: Vec<u16>,
    // Only models trained for compression need an encoder lookup table.
    pub(super) encode: Vec<EncodeSymbol>,
}

impl StaticModel {
    fn entries(contexts: usize, alphabet: usize) -> Result<usize> {
        let valid_contexts = (1..=MAX_MODEL_CONTEXTS).contains(&contexts);
        if !valid_contexts || !(1..=MAX_R_ALPHABET).contains(&alphabet) {
            return Err(RadeltaError("invalid probability model dimensions".into()));
        }
        Ok(contexts * alphabet)
    }

    pub(super) fn from_counts(counts: &[u64], contexts: usize, alphabet: usize) -> Result<Self> {
        if counts.len() != Self::entries(contexts, alphabet)? {
            return Err(RadeltaError("model count-array size mismatch".into()));
        }
        let total = TOTAL;
        let mut active_contexts = Vec::new();
        let mut freq = vec![0u16; counts.len()];
        let mut cum = vec![0u16; counts.len()];
        let mut encode = vec![EncodeSymbol::default(); counts.len()];
        let reciprocals = Self::encoding_reciprocals();
        let mut scratch = NormalizationScratch::default();
        let renorm_factor = (RANS_L >> SCALE_BITS) << 8;

        for ctx in 0..contexts {
            let row = &counts[ctx * alphabet..(ctx + 1) * alphabet];
            let f = &mut freq[ctx * alphabet..(ctx + 1) * alphabet];
            normalize_row_into(row, total, f, &mut scratch)?;
            if f.iter().all(|&v| v == 0) {
                continue;
            }
            active_contexts.push(ctx);
            let mut c = 0usize;
            for sym in 0..alphabet {
                let fv = f[sym] as usize;
                cum[ctx * alphabet + sym] = c as u16;
                if fv != 0 {
                    encode[ctx * alphabet + sym] = EncodeSymbol {
                        reciprocal: reciprocals[fv],
                        renorm_threshold: renorm_factor * fv as u32,
                        cum: c as u16,
                        complement: (total - fv) as u16,
                    };
                    c += fv;
                }
            }
            if c != total {
                return Err(RadeltaError(format!(
                    "normalized row {ctx} sums to {c}, expected {total}"
                )));
            }
        }

        Ok(Self {
            contexts,
            alphabet,
            freq,
            active_contexts,
            cum,
            encode,
        })
    }

    fn encoding_reciprocals() -> &'static [u64] {
        use std::sync::OnceLock;
        static TABLE: OnceLock<Vec<u64>> = OnceLock::new();
        TABLE.get_or_init(|| {
            let numerator = (TOTAL as u64) << 32;
            std::iter::once(0)
                .chain((1..=TOTAL).map(|freq| numerator.div_ceil(freq as u64)))
                .collect()
        })
    }

    #[inline(always)]
    pub(super) fn encode_symbol(&self, ctx: usize, sym: usize) -> Result<&EncodeSymbol> {
        if ctx >= self.contexts || sym >= self.alphabet {
            return Err(RadeltaError("model index out of range".into()));
        }
        let i = ctx * self.alphabet + sym;
        let symbol = self
            .encode
            .get(i)
            .ok_or_else(|| RadeltaError("model does not have an encode table".into()))?;
        if symbol.renorm_threshold == 0 {
            return Err(RadeltaError(format!(
                "attempted to encode unseen symbol {sym} in context {ctx}"
            )));
        }
        Ok(symbol)
    }

    // Each nonempty row starts with its absolute context. The next words
    // assign 1..=128 slots to a symbol until all 512 slots have been used.
    pub(super) fn serialize(&self) -> Vec<u8> {
        let mut out = Vec::new();
        for &ctx in &self.active_contexts {
            put_u16(&mut out, ctx as u16);
            let start = ctx * self.alphabet;
            for (sym, &f) in self.freq[start..start + self.alphabet].iter().enumerate() {
                let mut left = f;
                while left > 0 {
                    let run = left.min(128);
                    put_u16(&mut out, ((run - 1) << 9) | sym as u16);
                    left -= run;
                }
            }
        }
        out
    }

    pub(super) fn deserialize(data: &[u8], contexts: usize, alphabet: usize) -> Result<Self> {
        let entries = Self::entries(contexts, alphabet)?;
        if data.is_empty() || !data.len().is_multiple_of(2) {
            return Err(RadeltaError("invalid model byte length".into()));
        }
        let mut rd = Reader::new(data);
        let mut freq = vec![0u16; entries];
        let mut cum = vec![0u16; entries];
        let mut active_contexts = Vec::new();
        let mut next_ctx = 0;
        while !rd.is_done() {
            let ctx = rd.u16()? as usize;
            if ctx < next_ctx || ctx >= contexts {
                return Err(RadeltaError("invalid model context".into()));
            }
            next_ctx = ctx + 1;
            active_contexts.push(ctx);
            let start = ctx * alphabet;
            let mut remaining = TOTAL as u16;
            let mut min_sym = 0;
            while remaining > 0 {
                let word = rd.u16()?;
                let sym = (word & 511) as usize;
                let run = (word >> 9) + 1;
                if sym < min_sym || sym >= alphabet || run > remaining {
                    return Err(RadeltaError("invalid model run".into()));
                }
                freq[start + sym] += run;
                remaining -= run;
                // Only a full run may have a continuation for the same symbol.
                min_sym = sym + usize::from(run < 128);
            }
            // Each symbol must have one cumulative start across all its runs.
            let mut sum = 0;
            for i in start..start + alphabet {
                cum[i] = sum;
                sum += freq[i];
            }
        }
        Ok(Self {
            contexts,
            alphabet,
            freq,
            active_contexts,
            cum,
            encode: Vec::new(),
        })
    }
}

#[derive(Default)]
struct NormalizationScratch {
    remainders: Vec<(u128, usize)>,
    order: Vec<usize>,
}

#[allow(clippy::unnecessary_sort_by)]
fn normalize_row_into(
    counts: &[u64],
    target: usize,
    out: &mut [u16],
    scratch: &mut NormalizationScratch,
) -> Result<()> {
    out.fill(0);
    let sum: u128 = counts.iter().map(|&v| v as u128).sum();
    if sum == 0 {
        return Ok(());
    }
    let nz = counts.iter().filter(|&&v| v != 0).count();
    if nz > target {
        return Err(RadeltaError(format!(
            "{nz} nonzero symbols exceed normalization total {target}"
        )));
    }

    if nz == 1 {
        out[counts.iter().position(|&v| v != 0).unwrap()] = target as u16;
        return Ok(());
    }
    let rems = &mut scratch.remainders;
    rems.clear();
    let mut total = 0usize;
    // Real image counts normally fit in a hardware divide. The bound covers
    // every numerator as well as the denominator; extreme u64 counts retain
    // u128 arithmetic.
    let narrow = sum <= u64::MAX as u128 / target as u128;

    for (sym, &c) in counts.iter().enumerate() {
        if c == 0 {
            continue;
        }
        let num = c as u128 * target as u128;
        let (quotient, remainder) = if narrow {
            (
                (num as u64 / sum as u64) as usize,
                (num as u64 % sum as u64) as u128,
            )
        } else {
            ((num / sum) as usize, num % sum)
        };
        let mut base = quotient;
        if base == 0 {
            base = 1;
        }
        out[sym] = base as u16;
        total += base;
        rems.push((remainder, sym));
    }

    if total < target {
        rems.sort_unstable_by(|a, b| b.0.cmp(&a.0));
        let mut i = 0usize;
        while total < target {
            let sym = rems[i % rems.len()].1;
            out[sym] = out[sym].saturating_add(1);
            total += 1;
            i += 1;
        }
    } else if total > target {
        let order = &mut scratch.order;
        order.clear();
        order.extend(
            out.iter()
                .enumerate()
                .filter_map(|(i, &f)| (f > 1).then_some(i)),
        );
        while total > target {
            order.sort_unstable_by_key(|&i| std::cmp::Reverse(out[i]));
            let mut changed = false;
            for &sym in order.iter() {
                if total == target {
                    break;
                }
                if out[sym] > 1 {
                    out[sym] -= 1;
                    total -= 1;
                    changed = true;
                }
            }
            if !changed {
                return Err(RadeltaError("could not normalize frequency row".into()));
            }
        }
    }

    Ok(())
}

#[cfg(test)]
#[allow(clippy::unnecessary_sort_by)]
fn reference_normalize_row(counts: &[u64], target: usize) -> Result<Vec<u16>> {
    let sum: u128 = counts.iter().map(|&v| v as u128).sum();
    if sum == 0 {
        return Ok(vec![0u16; counts.len()]);
    }
    let nz = counts.iter().filter(|&&v| v != 0).count();
    if nz > target {
        return Err(RadeltaError(format!(
            "{nz} nonzero symbols exceed normalization total {target}"
        )));
    }

    let mut out = vec![0u16; counts.len()];
    let mut rems: Vec<(u128, usize)> = Vec::with_capacity(nz);
    let mut total = 0usize;

    for (sym, &c) in counts.iter().enumerate() {
        if c == 0 {
            continue;
        }
        let num = c as u128 * target as u128;
        let mut base = (num / sum) as usize;
        if base == 0 {
            base = 1;
        }
        out[sym] = base as u16;
        total += base;
        rems.push((num % sum, sym));
    }

    if total < target {
        rems.sort_unstable_by(|a, b| b.0.cmp(&a.0));
        let mut i = 0usize;
        while total < target {
            let sym = rems[i % rems.len()].1;
            out[sym] = out[sym].saturating_add(1);
            total += 1;
            i += 1;
        }
    } else if total > target {
        let mut order: Vec<usize> = out
            .iter()
            .enumerate()
            .filter_map(|(i, &f)| if f > 1 { Some(i) } else { None })
            .collect();
        while total > target {
            order.sort_unstable_by_key(|&i| std::cmp::Reverse(out[i]));
            let mut changed = false;
            for &sym in &order {
                if total == target {
                    break;
                }
                if out[sym] > 1 {
                    out[sym] -= 1;
                    total -= 1;
                    changed = true;
                }
            }
            if !changed {
                return Err(RadeltaError("could not normalize frequency row".into()));
            }
        }
    }

    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::super::block::{packed_q_decode_table, packed_r_decode_table, PACKED_INVALID};
    use super::*;

    #[test]
    fn compact_model_roundtrips_alphabet_extremes() {
        let total = TOTAL;
        for alphabet in [1, 2, 127, 128, 256, MAX_R_ALPHABET] {
            let contexts = 260;
            let mut counts = vec![0u64; contexts * alphabet];
            counts[alphabet - 1] = 123;
            for sym in 0..alphabet {
                counts[129 * alphabet + sym] = (sym as u64 + 1) * 7;
            }
            counts[259 * alphabet] = 99;
            counts[260 * alphabet - 1] += 77;
            let model = StaticModel::from_counts(&counts, contexts, alphabet).unwrap();
            let blob = model.serialize();
            assert!(blob.len().is_multiple_of(2));
            let decoded = StaticModel::deserialize(&blob, contexts, alphabet).unwrap();
            assert_eq!(model.active_contexts, [0, 129, 259]);
            assert_eq!(decoded.active_contexts, model.active_contexts);
            assert_eq!(decoded.freq, model.freq);
            assert_eq!(decoded.cum, model.cum);
            assert_eq!(decoded.contexts, contexts);
            assert_eq!(decoded.alphabet, alphabet);
            let table = packed_r_decode_table(&decoded).unwrap();
            assert_eq!(table, packed_r_decode_table(&model).unwrap());
            for ctx in [0, 129, 259] {
                for sym in 0..alphabet {
                    let i = ctx * alphabet + sym;
                    if model.freq[i] != 0 {
                        let start = model.cum[i] as usize;
                        let end = start + model.freq[i] as usize - 1;
                        assert_eq!((table[ctx * total + start] & 0x1ff) as usize, sym);
                        assert_eq!((table[ctx * total + end] & 0x1ff) as usize, sym);
                    }
                }
            }
            assert_eq!(table[total], PACKED_INVALID);
        }
        let empty = StaticModel::from_counts(&[0; 24], 3, 8).unwrap();
        assert!(empty.active_contexts.is_empty());
        assert!(empty.serialize().is_empty());

        let mut counts = vec![0; MAX_MODEL_CONTEXTS];
        counts[MAX_MODEL_CONTEXTS - 1] = 1;
        let sparse = StaticModel::from_counts(&counts, MAX_MODEL_CONTEXTS, 1).unwrap();
        let blob = sparse.serialize();
        assert_eq!(blob.len(), 10);
        let decoded = StaticModel::deserialize(&blob, MAX_MODEL_CONTEXTS, 1).unwrap();
        assert_eq!(decoded.freq, sparse.freq);
    }

    #[test]
    fn runs_have_one_cumulative_start_per_symbol() {
        let mut counts = vec![0; 60];
        counts[51] = 300;
        counts[59] = 212;
        let model = StaticModel::from_counts(&counts, 6, 10).unwrap();
        let bytes = [5, 0, 1, 254, 1, 254, 1, 86, 9, 254, 9, 166];
        assert_eq!(model.serialize(), bytes);
        let decoded = StaticModel::deserialize(&bytes, 6, 10).unwrap();
        assert_eq!(decoded.freq, model.freq);
        assert_eq!(decoded.cum[59], 300);
        assert_eq!(decoded.serialize(), bytes);
        for end in 0..bytes.len() {
            assert!(StaticModel::deserialize(&bytes[..end], 6, 10).is_err());
        }
    }

    #[test]
    fn every_two_symbol_split_roundtrips() {
        for f in 1..512 {
            let model = StaticModel::from_counts(&[f, 512 - f], 1, 2).unwrap();
            let decoded = StaticModel::deserialize(&model.serialize(), 1, 2).unwrap();
            assert_eq!(decoded.freq, model.freq);
            assert_eq!(decoded.cum, model.cum);
        }
    }

    #[test]
    fn malformed_runs_are_rejected() {
        let full = 127u16 << 9;
        let invalid = |words: &[u16]| {
            let mut bytes = Vec::new();
            for &word in words {
                put_u16(&mut bytes, word);
            }
            assert!(StaticModel::deserialize(&bytes, 2, 3).is_err());
        };
        invalid(&[2, full, full, full, full]); // Unknown context.
        invalid(&[0, full, full, full, full | 3]); // Unknown symbol.
        invalid(&[0, full | 1, full, full, full]); // Decreasing symbols.
        invalid(&[0, 0, full, full, full, 126 << 9]); // Short continuation.
        invalid(&[0, full, full, full, 1, full | 2]); // Row exceeds 512.
        invalid(&[0, full, full, full, full, 1]); // Empty final row.
        for next in [0, 1] {
            invalid(&[1, full, full, full, full, next, full, full, full, full]);
        }
    }

    #[test]
    fn static_model_serialization_roundtrip() {
        let counts = vec![10u64, 5, 0, 1, 0, 3, 9, 2];
        let model = StaticModel::from_counts(&counts, 2, 4).unwrap();
        let blob = model.serialize();
        let decoded = StaticModel::deserialize(&blob, 2, 4).unwrap();
        assert_eq!(decoded.contexts, model.contexts);
        assert_eq!(decoded.alphabet, model.alphabet);
        assert_eq!(decoded.freq, model.freq);
        assert_eq!(decoded.cum, model.cum);
        assert!(decoded.encode.is_empty());
        assert!(decoded.encode_symbol(0, 0).is_err());
        assert_eq!(
            packed_q_decode_table(&decoded).unwrap(),
            packed_q_decode_table(&model).unwrap()
        );
    }

    #[test]
    fn reused_normalization_matches_reference_including_ties_and_overflow_counts() {
        let mut scratch = NormalizationScratch::default();
        let mut random = 0x987654321abcdef0u64;
        let target = TOTAL;
        for len in [1, 2, 7, 128, 256, 511] {
            if len > target {
                continue;
            }
            for case in 0..64 {
                let counts: Vec<_> = (0..len)
                    .map(|i| {
                        random ^= random << 13;
                        random ^= random >> 7;
                        random ^= random << 17;
                        match case {
                            0 => 0,
                            1 => u64::MAX,
                            2 => {
                                if i == len / 2 {
                                    u64::MAX
                                } else {
                                    0
                                }
                            }
                            3 => {
                                if i == 0 {
                                    u64::MAX
                                } else {
                                    1
                                }
                            }
                            4 => 1,
                            _ => {
                                if random & 3 == 0 {
                                    0
                                } else {
                                    random % 1000
                                }
                            }
                        }
                    })
                    .collect();
                let mut actual = vec![u16::MAX; len];
                normalize_row_into(&counts, target, &mut actual, &mut scratch).unwrap();
                assert_eq!(
                    actual,
                    reference_normalize_row(&counts, target).unwrap(),
                    "len={len}, case={case}"
                );
            }
        }
        let table = StaticModel::encoding_reciprocals();
        assert!(std::ptr::eq(table, StaticModel::encoding_reciprocals()));
        assert_eq!(table[0], 0);
        for (freq, &reciprocal) in table.iter().enumerate().skip(1) {
            assert_eq!(reciprocal, ((target as u64) << 32).div_ceil(freq as u64));
        }
    }

    #[test]
    fn normalized_nonempty_rows_sum_to_rans_total() {
        let counts = [100u64, 20, 3, 0, 1, 0, 7];
        let mut freq = vec![0; counts.len()];
        normalize_row_into(
            &counts,
            TOTAL,
            &mut freq,
            &mut NormalizationScratch::default(),
        )
        .unwrap();
        assert_eq!(freq.iter().map(|&v| v as usize).sum::<usize>(), TOTAL);
        for (&count, &f) in counts.iter().zip(freq.iter()) {
            assert_eq!(count == 0, f == 0);
        }
    }
}
