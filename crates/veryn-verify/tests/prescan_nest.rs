use std::{fs, path::Path};
use veryn_core::{
    id::RepoPath,
    snapshot::{FileEntry, Language, PolicySource, Snapshot},
    task::{ResolvedClass, TaskState},
};
use veryn_verify::cold;

#[test]
fn cold_f03_with_flat_pad_preserves_verdict() {
    let root = Path::new(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../fixtures/ts/f03_alt_branch_join"
    ));
    let mut files = std::collections::BTreeMap::new();
    for item in fs::read_dir(root.join("src")).unwrap() {
        let path = item.unwrap().path();
        let key = RepoPath::new(path.strip_prefix(root).unwrap().to_str().unwrap()).unwrap();
        files.insert(
            key,
            FileEntry::new(fs::read_to_string(path).unwrap(), Language::TypeScript),
        );
    }
    let analyze = |files| {
        let policy = PolicySource::new(
            RepoPath::new("policy.toml").unwrap(),
            fs::read_to_string(root.join("policy.toml")).unwrap(),
        );
        let snapshot = Snapshot::new(files, Default::default(), Default::default(), policy);
        let report = cold::analyze(&snapshot).unwrap();
        assert!(report.unknowns.is_empty(), "{:?}", report.unknowns);
        assert!(report.coverage.unmodeled_sinks.is_empty());
        let [finding] = report.obligations.as_slice() else {
            panic!("expected exactly one obligation")
        };
        assert_eq!(
            finding.task.state,
            TaskState::Resolved(ResolvedClass::EstablishedUnderModel)
        );
        finding.task.obligation.clone()
    };
    let original = analyze(files.clone());
    let pad: String = (0..200)
        .map(|i| format!("export function pad{i}(v: number) {{ const x = v; return x; }}\n"))
        .collect();
    files.insert(
        RepoPath::new("src/pad.ts").unwrap(),
        FileEntry::new(pad, Language::TypeScript),
    );
    assert_eq!(analyze(files), original);
}
