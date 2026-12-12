use veryn_core::{
    id::RepoPath,
    snapshot::{FileEntry, Language, PolicySource, Snapshot},
};
use veryn_lang::resolve::ResolutionSettings;
use veryn_verify::{
    cold::Driver,
    resolution::{ResolutionBatch, ResolutionError},
};

fn path(name: &str) -> RepoPath {
    RepoPath::new(name).unwrap()
}

fn run(
    source: Option<&str>,
    marker: bool,
    pooled: bool,
) -> Result<ResolutionBatch, ResolutionError> {
    let files = source
        .into_iter()
        .map(|s| (path("main.ts"), FileEntry::new(s, Language::TypeScript)))
        .collect();
    let snapshot = Snapshot::new(
        files,
        Default::default(),
        Default::default(),
        PolicySource::new(path("policy.toml"), "schema_version=0"),
    );
    let edges = marker
        .then(|| (path("unused.ts"), "./other".into()))
        .into_iter()
        .collect();
    let settings = ResolutionSettings::new(1, edges, [path("main.ts")], Default::default());
    if pooled {
        Driver::new(2)
            .unwrap()
            .resolve_parallel(&snapshot, &settings, Some(u64::MAX))
    } else {
        Driver::resolve_serial(&snapshot, &settings)
    }
}

#[test]
fn owned_results_survive_the_snapshot_settings_and_pool() {
    let src = Some("function f(x){ require(x) }");
    let batch = run(src, false, true).unwrap();
    assert_eq!(batch, run(src, false, false).unwrap());
    assert_eq!(
        batch.outcomes[&path("main.ts")]
            .as_ref()
            .unwrap()
            .dynamic
            .len(),
        1
    );
}

#[test]
fn unused_marker_changes_even_an_empty_batch() {
    let empty = run(None, false, false).unwrap();
    let marked = run(None, true, true).unwrap();
    assert!(empty.outcomes.is_empty());
    assert_eq!(empty.outcomes, marked.outcomes);
    assert_ne!(empty.settings_digest, marked.settings_digest);
    assert_eq!(marked, run(None, true, false).unwrap());
}
