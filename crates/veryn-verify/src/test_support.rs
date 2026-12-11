//! Shared helpers for this crate's unit tests.

use proptest::prelude::ProptestConfig;
use proptest::test_runner::RngSeed;

/// Fixed seed, the same as veryn-core's (the A1 date, 2026-12-10), so every
/// property-test run explores the same cases (repeatable gates).
pub(crate) const PROPTEST_SEED: u64 = 20_261_210;

/// 10,000 cases per property (IMPLEMENTATION_PLAN.md §10 A1), a fixed seed, and no
/// failure-persistence files written into the source tree.
pub(crate) fn proptest_config() -> ProptestConfig {
    ProptestConfig {
        cases: 10_000,
        failure_persistence: None,
        rng_seed: RngSeed::Fixed(PROPTEST_SEED),
        ..ProptestConfig::default()
    }
}

/// SplitMix64 (dependency rule 5: no `rand` in veryn code). Drives the random renderings
/// of a policy document in the digest tests.
pub(crate) struct SplitMix64(pub(crate) u64);

impl SplitMix64 {
    pub(crate) fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    /// A value in `0..bound` (`bound > 0`). The modulo bias is irrelevant here.
    pub(crate) fn below(&mut self, bound: usize) -> usize {
        (self.next_u64() % bound as u64) as usize
    }

    pub(crate) fn coin(&mut self) -> bool {
        self.next_u64() & 1 == 1
    }

    /// Fisher–Yates shuffle.
    pub(crate) fn shuffle<T>(&mut self, items: &mut [T]) {
        for index in (1..items.len()).rev() {
            items.swap(index, self.below(index + 1));
        }
    }
}
