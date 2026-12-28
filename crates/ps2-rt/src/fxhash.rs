//! Fast hash table for the small integer keys of the PS2 kernel.
//!
//! Role: replace the `RandomState` (SipHash) of `std::collections::HashMap`
//! on the three hot tables indexed by an `i32` (semaphores, threads,
//! DECI2 sockets). The profile of the game thread (scene snap1390) attributes 2.6 %
//! of the time to `RandomState::hash_one<&i32>`.
//! Inputs: `i32` keys (kernel identifiers, typically 0..100).
//! Outputs: `FxHashMap`, same API as `HashMap`; only the hash function
//! changes. The iteration order was already not guaranteed with `RandomState`.
//! Origin: FNV-1a style Firefox (FxHash), constant 0x517c_c1b7_2722_0a95.

use std::hash::{BuildHasherDefault, Hasher};

/// Odd multiplier of FxHash (chosen to mix the high and low bits).
const FX_MULTIPLIER: u64 = 0x517c_c1b7_2722_0a95;

/// Non-cryptographic hasher, deterministic and very good on small integers.
#[derive(Default)]
pub struct FxHasher {
    hash: u64,
}

impl Hasher for FxHasher {
    #[inline]
    fn finish(&self) -> u64 {
        // o_ee: final mixing (like rustc-hash 2); without it a single key
        // comes out unchanged, and addresses aligned on 16 (IO registers)
        // all fall into the same buckets.
        self.hash.wrapping_mul(FX_MULTIPLIER).rotate_left(26)
    }

    /// The kernel keys are `i32`: `Hash for i32` calls `write_i32`.
    /// The other widths are handled by the generic path below.
    #[inline]
    fn write_i32(&mut self, value: i32) {
        self.hash = self
            .hash
            .wrapping_mul(FX_MULTIPLIER)
            .rotate_left(5)
            ^ (value as u32 as u64);
    }

    #[inline]
    fn write_i64(&mut self, value: i64) {
        self.hash = self
            .hash
            .wrapping_mul(FX_MULTIPLIER)
            .rotate_left(5)
            ^ (value as u64);
    }

    #[inline]
    fn write_u32(&mut self, value: u32) {
        self.hash = self
            .hash
            .wrapping_mul(FX_MULTIPLIER)
            .rotate_left(5)
            ^ (value as u64);
    }

    #[inline]
    fn write_u64(&mut self, value: u64) {
        self.hash = self
            .hash
            .wrapping_mul(FX_MULTIPLIER)
            .rotate_left(5)
            ^ value;
    }

    fn write(&mut self, bytes_value: &[u8]) {
        for slice_value in bytes_value.chunks_exact(8) {
            let mut buffer_value = [0u8; 8];
            buffer_value.copy_from_slice(slice_value);
            self.write_u64(u64::from_le_bytes(buffer_value));
        }
        let rest = bytes_value.len() % 8;
        if rest != 0 {
            let mut buffer_value = [0u8; 8];
            buffer_value[..rest].copy_from_slice(&bytes_value[bytes_value.len() - rest..]);
            self.write_u64(u64::from_le_bytes(buffer_value));
        }
    }
}

/// `HashMap` with the FxHash hasher (API identical to `std::collections::HashMap`).
pub type FxHashMap<K, V> =
    std::collections::HashMap<K, V, BuildHasherDefault<FxHasher>>;

#[cfg(test)]
mod tests {
    use super::*;
    use std::hash::BuildHasher as _;

    #[test]
    fn keys_i32_insertion_and_read() {
        let mut table: FxHashMap<i32, u32> = FxHashMap::default();
        for id in -16..64 {
            table.insert(id, id.wrapping_mul(3) as u32);
        }
        assert_eq!(table.len(), 80);
        for id in -16..64 {
            assert_eq!(table.get(&id).copied(), Some(id.wrapping_mul(3) as u32));
        }
        assert_eq!(table.remove(&0), Some(0));
        assert!(!table.contains_key(&0));
    }

    #[test]
    fn hashing_deterministic_and_distinct() {
        let build_value = || BuildHasherDefault::<FxHasher>::default().hash_one(7i32);
        assert_eq!(build_value(), build_value());
        assert_ne!(
            BuildHasherDefault::<FxHasher>::default().hash_one(7i32),
            BuildHasherDefault::<FxHasher>::default().hash_one(8i32)
        );
    }
}
