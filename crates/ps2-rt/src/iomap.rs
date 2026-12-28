//! Table of the EE hardware registers (`Ctx::io`): dense array + hash fallback.
//!
//! Role: replace `FxHashMap<u32, u32>` on the hot path of the DMAC registers
//! (`dreg`/`dset`, `io_write`) by direct access to an array. The addresses
//! 0x1000_0000..0x1001_0000 (timers, IPU, GIF, VIF, DMAC channels and control) are
//! stored in an array of words indexed by `(address - base) / 4` with a
//! presence bitmap; any other key (or unaligned key) goes into the hash map.
//! Inputs: `u32` addresses, `u32` values.
//! Outputs: same API as `HashMap<u32, u32>` for the methods used
//! (`get`, `insert`, `clear`, `len`, `keys_value`, `Index`); identical semantics
//! (an absent key stays distinct from a key worth 0).
//! Switch: `FFX_EE5=0` uses only the hash map (original path).

use crate::fxhash::FxHashMap;

/// First address covered by the dense array.
const BASE_DENSE: u32 = 0x1000_0000;
/// Number of words of the dense array (64 KiB of registers).
const WORDS_DENSE: usize = 0x4000;

#[derive(Clone)]
pub struct IoMap {
    values_value: Vec<u32>,
    /// One bit per word: 1 = the key has been inserted.
    presence: Vec<u64>,
    dense_count: usize,
    others_value: FxHashMap<u32, u32>,
    dense_active: bool,
}

impl Default for IoMap {
    fn default() -> Self {
        Self::new()
    }
}

impl IoMap {
    pub fn new() -> Self {
        Self::with_dense(crate::ee5_active())
    }

    /// `dense_active = false`: everything goes through the hash map (original behavior).
    pub fn with_dense(dense_active: bool) -> Self {
        IoMap {
            values_value: if dense_active { vec![0; WORDS_DENSE] } else { Vec::new() },
            presence: if dense_active { vec![0; WORDS_DENSE / 64] } else { Vec::new() },
            dense_count: 0,
            others_value: FxHashMap::default(),
            dense_active,
        }
    }

    /// Index in the dense array, or `None` if the key goes into the hash map.
    #[inline(always)]
    fn index_value(&self, key_value: u32) -> Option<usize> {
        let delta = key_value.wrapping_sub(BASE_DENSE);
        if self.dense_active && delta < (WORDS_DENSE as u32) * 4 && delta & 3 == 0 {
            Some((delta >> 2) as usize)
        } else {
            None
        }
    }

    #[inline]
    pub fn get(&self, key_value: &u32) -> Option<&u32> {
        match self.index_value(*key_value) {
            Some(i) => {
                if self.presence[i >> 6] >> (i & 63) & 1 != 0 {
                    Some(&self.values_value[i])
                } else {
                    None
                }
            }
            None => self.others_value.get(key_value),
        }
    }

    #[inline]
    pub fn insert(&mut self, key_value: u32, value: u32) -> Option<u32> {
        match self.index_value(key_value) {
            Some(i) => {
                let mask_value = 1u64 << (i & 63);
                let before_value = if self.presence[i >> 6] & mask_value != 0 {
                    Some(self.values_value[i])
                } else {
                    self.presence[i >> 6] |= mask_value;
                    self.dense_count += 1;
                    None
                };
                self.values_value[i] = value;
                before_value
            }
            None => self.others_value.insert(key_value, value),
        }
    }

    pub fn clear(&mut self) {
        self.presence.iter_mut().for_each(|p| *p = 0);
        self.dense_count = 0;
        self.others_value.clear();
    }

    pub fn len(&self) -> usize {
        self.dense_count + self.others_value.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Keys present (unspecified order, like `HashMap::keys`).
    pub fn keys_value(&self) -> Vec<u32> {
        let mut v: Vec<u32> = (0..self.values_value.len())
            .filter(|&i| self.presence[i >> 6] >> (i & 63) & 1 != 0)
            .map(|i| BASE_DENSE + 4 * i as u32)
            .collect();
        v.extend(self.others_value.keys().copied());
        v
    }
}

impl std::ops::Index<&u32> for IoMap {
    type Output = u32;
    fn index(&self, key_value: &u32) -> &u32 {
        self.get(key_value).expect("key absent from IoMap")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    /// Compares IoMap (dense and fallback) with a HashMap over random operations.
    #[test]
    fn equal_a_hashmap_on_sequences_random() {
        for dense in [true, false] {
            let mut seed_value = 0x9e37_79b9_7f4a_7c15u64;
            let mut random = move || {
                seed_value ^= seed_value << 13;
                seed_value ^= seed_value >> 7;
                seed_value ^= seed_value << 17;
                seed_value
            };
            let mut a = IoMap::with_dense(dense);
            let mut b: HashMap<u32, u32> = HashMap::new();
            for _ in 0..200_000 {
                let r = random();
                let key_value = match r & 3 {
                    0 => 0x1000_8000 + (((r >> 8) as u32 & 0xff) << 4),
                    1 => 0x1000_e000 + (((r >> 8) as u32 & 0x3f) << 4),
                    2 => (r >> 8) as u32 & 0x2000_ffff, // dense mix / out of range / unaligned
                    _ => 0x1000_ffff & ((r >> 8) as u32 | 0x1000_0000),
                };
                let v = (r >> 32) as u32;
                if (r >> 5) & 7 == 0 {
                    assert_eq!(a.get(&key_value), b.get(&key_value));
                } else {
                    assert_eq!(a.insert(key_value, v), b.insert(key_value, v));
                }
            }
            assert_eq!(a.len(), b.len());
            let mut ka: Vec<u32> = a.keys_value();
            let mut kb: Vec<u32> = b.keys().copied().collect();
            ka.sort_unstable();
            kb.sort_unstable();
            assert_eq!(ka, kb);
            for k in kb {
                assert_eq!(a[&k], b[&k]);
            }
            a.clear();
            assert_eq!(a.len(), 0);
            assert_eq!(a.get(&0x1000_8000), None);
        }
    }

    #[test]
    #[ignore]
    fn micro_bench_dmac_hashing_against_dense() {
        use std::time::Instant;
        for dense in [false, true] {
            let mut m = IoMap::with_dense(dense);
            for k in 0..64u32 {
                m.insert(0x1000_8000 + 16 * k, k);
            }
            let t = Instant::now();
            let mut s = 0u32;
            for i in 0..20_000_000u32 {
                let key_value = 0x1000_8000 + 16 * (i & 63);
                s = s.wrapping_add(*m.get(&key_value).unwrap());
                m.insert(key_value, s);
            }
            eprintln!("dense={dense}: {:?} (sum {s})", t.elapsed());
        }
    }
}
