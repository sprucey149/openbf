//! Deterministic seeded PRNG for Galactic Conquest.
//!
//! No wall clock, no OS entropy: two peers or two test runs with the same seed
//! always produce the exact same sequence and save bytes.

use serde::{Deserialize, Serialize};

/// SplitMix64 generator with serializable state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct GcRng {
    state: u64,
}

impl GcRng {
    pub fn from_seed(seed: u64) -> Self {
        Self { state: seed }
    }

    pub fn next_u64(&mut self) -> u64 {
        self.state = self.state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    pub fn next_u32(&mut self) -> u32 {
        (self.next_u64() >> 32) as u32
    }

    /// Uniform integer in `0..bound` (returns 0 if `bound == 0`).
    pub fn gen_range(&mut self, bound: usize) -> usize {
        if bound <= 1 {
            return 0;
        }
        let b = bound as u64;
        let zone = u64::MAX - (u64::MAX % b);
        loop {
            let v = self.next_u64();
            if v < zone {
                return (v % b) as usize;
            }
        }
    }

    /// Deterministic Fisher-Yates shuffle.
    pub fn shuffle<T>(&mut self, slice: &mut [T]) {
        for i in (1..slice.len()).rev() {
            let j = self.gen_range(i + 1);
            slice.swap(i, j);
        }
    }

    /// Weighted index pick over non-negative integer weights.
    /// Returns `None` if all weights are 0 or `weights` is empty.
    pub fn pick_weighted(&mut self, weights: &[u64]) -> Option<usize> {
        let total: u64 = weights.iter().copied().sum();
        if total == 0 {
            return None;
        }
        let mut target = self.gen_range_u64(total);
        for (idx, &w) in weights.iter().enumerate() {
            if target < w {
                return Some(idx);
            }
            target -= w;
        }
        Some(weights.len() - 1)
    }

    pub fn gen_range_u64(&mut self, bound: u64) -> u64 {
        if bound <= 1 {
            return 0;
        }
        let zone = u64::MAX - (u64::MAX % bound);
        loop {
            let v = self.next_u64();
            if v < zone {
                return v % bound;
            }
        }
    }
}
