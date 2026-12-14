use super::{CallModel, Driver, Phase, WORKER_STACK_SIZE, bind};
use crate::{
    policy,
    resolution::{ResolutionBatch, ResolutionError},
};
use std::thread;
use veryn_core::{id::RepoPath, snapshot::Snapshot};
use veryn_lang::resolve::{ResolutionSettings, graph::ExportGraph};

impl Driver {
    /// Resolve captured files on one scoped lowering worker without creating a pool.
    pub fn resolve_serial(
        snapshot: &Snapshot,
        settings: &ResolutionSettings,
    ) -> Result<ResolutionBatch, ResolutionError> {
        resolve(snapshot, settings, None, |_, _| {})
    }

    /// Resolve captured files on this pool. The seed affects processing order only.
    pub fn resolve_parallel(
        &self,
        snapshot: &Snapshot,
        settings: &ResolutionSettings,
        seed: Option<u64>,
    ) -> Result<ResolutionBatch, ResolutionError> {
        resolve(snapshot, settings, Some((self, seed)), |_, _| {})
    }
}

fn resolve(
    snapshot: &Snapshot,
    settings: &ResolutionSettings,
    parallel: Option<(&Driver, Option<u64>)>,
    observe: impl Fn(Phase, &RepoPath) + Sync,
) -> Result<ResolutionBatch, ResolutionError> {
    let policy = policy::parse(snapshot.policy().text())?;
    let (policy, _) = policy::selectors::restrict(&policy, snapshot);
    let model = CallModel::new(&policy);
    // The graph owns the unclassified index and selects the bytes for each importer.
    let graph = ExportGraph::new(snapshot);
    let process = |path: &RepoPath| {
        graph.resolve_on_worker(settings.inputs(path), |call| {
            let worker = parallel.and_then(|(driver, _)| driver.pool.current_thread_index());
            observe(Phase::Classifying { worker }, path);
            bind::classify(&model, call)
        })
    };
    let results = if let Some((driver, seed)) = parallel {
        let files = snapshot
            .files()
            .iter()
            .map(|(p, file)| (p, file.text().as_bytes()))
            .collect();
        driver.schedule(files, seed, &observe, |path, _| process(path))
    } else {
        for path in snapshot.files().keys() {
            observe(Phase::Scheduled, path);
        }
        thread::scope(|scope| {
            thread::Builder::new()
                .stack_size(WORKER_STACK_SIZE)
                .spawn_scoped(scope, || {
                    snapshot
                        .files()
                        .keys()
                        .map(|path| {
                            observe(
                                Phase::Started {
                                    width: 1,
                                    worker: None,
                                },
                                path,
                            );
                            (path, process(path))
                        })
                        .collect::<Vec<_>>()
                })
                .map_err(ResolutionError::Spawn)?
                .join()
                .map_err(|_| ResolutionError::Join)
        })?
    };
    let outcomes = results
        .into_iter()
        .map(|(path, result)| {
            observe(Phase::Merging, path);
            (path.clone(), result)
        })
        .collect();
    Ok(ResolutionBatch {
        settings_digest: settings.digest(),
        outcomes,
    })
}

#[cfg(test)]
#[path = "batch_tests.rs"]
mod tests;
