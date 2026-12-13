//! File-level parallelism. Only owned frontend results cross the worker boundary.

mod batch;

use rayon::{ThreadPool, ThreadPoolBuilder, prelude::*};
use veryn_core::{id::RepoPath, report::Report, snapshot::Snapshot};
use veryn_lang::{frontend::WORKER_STACK_SIZE, ts::lower};

use super::{CallModel, Error, bind};

/// An explicit pool with a fixed width and enough stack for the frontend.
pub struct Driver {
    pool: ThreadPool,
}

/// Scheduling diagnostics for determinism tests. Never serialized into a report.
#[doc(hidden)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Phase {
    Scheduled,
    Started { width: usize, worker: Option<usize> },
    Classifying { worker: Option<usize> },
    Merging,
}

impl Driver {
    /// Zero selects Rayon's environment-dependent default and oversized
    /// counts get clamped. Neither can honor an explicit width.
    pub fn supports_threads(threads: usize) -> bool {
        (1..=rayon::max_num_threads()).contains(&threads)
    }

    pub fn new(threads: usize) -> Result<Self, Error> {
        if !Self::supports_threads(threads) {
            return Err(Error::InvalidThreads(threads));
        }
        let pool = ThreadPoolBuilder::new()
            .num_threads(threads)
            .stack_size(WORKER_STACK_SIZE)
            .build()?;
        Ok(Self { pool })
    }

    /// The seed perturbs scheduling and merge order only.
    pub fn analyze(&self, snapshot: &Snapshot, seed: Option<u64>) -> Result<Report, Error> {
        self.analyze_observed(snapshot, seed, |_, _| {})
    }

    #[doc(hidden)]
    pub fn analyze_observed(
        &self,
        snapshot: &Snapshot,
        seed: Option<u64>,
        observe: impl Fn(Phase, &RepoPath) + Sync,
    ) -> Result<Report, Error> {
        super::run(snapshot, Some((self, seed)), observe)
    }

    pub(super) fn lower<'a>(
        &self,
        files: Vec<(&'a RepoPath, &[u8])>,
        model: &CallModel<'_>,
        seed: Option<u64>,
        observe: &(impl Fn(Phase, &RepoPath) + Sync),
    ) -> Vec<(&'a RepoPath, lower::Outcome)> {
        self.schedule(files, seed, observe, |path, bytes| {
            lower::file_on_worker(path, bytes, |call| {
                observe(
                    Phase::Classifying {
                        worker: self.pool.current_thread_index(),
                    },
                    path,
                );
                bind::classify(model, call)
            })
        })
    }

    pub(super) fn schedule<'a, T: Send>(
        &self,
        mut files: Vec<(&'a RepoPath, &[u8])>,
        seed: Option<u64>,
        observe: &(impl Fn(Phase, &RepoPath) + Sync),
        process: impl Fn(&RepoPath, &[u8]) -> T + Sync,
    ) -> Vec<(&'a RepoPath, T)> {
        let mut rng = seed.map(SplitMix64);
        if let Some(rng) = &mut rng {
            rng.shuffle(&mut files);
        }
        for (path, _) in &files {
            observe(Phase::Scheduled, path);
        }
        // Indexed collection keeps results in work-list order regardless of
        // completion timing. The path stays paired with success or failure.
        let mut results: Vec<_> = self.pool.install(|| {
            files
                .into_par_iter()
                .map(|(path, bytes)| {
                    observe(
                        Phase::Started {
                            width: self.pool.current_num_threads(),
                            worker: self.pool.current_thread_index(),
                        },
                        path,
                    );
                    let result = process(path, bytes);
                    (path, result)
                })
                .collect()
        });
        // Draw a second permutation independently of the workers' timing.
        if let Some(rng) = &mut rng {
            rng.shuffle(&mut results);
        }
        results
    }
}

struct SplitMix64(u64);

impl SplitMix64 {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    fn shuffle<T>(&mut self, items: &mut [T]) {
        for i in (1..items.len()).rev() {
            items.swap(i, (self.next() % (i as u64 + 1)) as usize);
        }
    }
}

#[test]
fn counts_outside_rayons_exact_range_never_start_a_pool() {
    for n in [0, rayon::max_num_threads() + 1, usize::MAX] {
        assert!(matches!(Driver::new(n),Err(Error::InvalidThreads(actual)) if actual==n));
    }
    assert!(Driver::supports_threads(rayon::max_num_threads()));
}

#[test]
fn splitmix64_uses_the_full_seed_and_wraps() {
    let mut stream = SplitMix64(0);
    assert_eq!(stream.next(), 0xe220_a839_7b1d_cdaf);
    assert_eq!(stream.next(), 0x6e78_9e6a_a1b9_65f4);
    assert_eq!(SplitMix64(u64::MAX).next(), 0xe4d9_7177_1b65_2c20);
}
