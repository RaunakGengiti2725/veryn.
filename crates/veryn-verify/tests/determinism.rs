//! Exercise the actual pool, the classification callback and the report merge.
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
    sync::Mutex,
};
use veryn_core::{
    canon::{to_compact_document, to_pretty_document},
    evidence::UnknownCause,
    id::{RepoPath, SiteKind},
    report::Report,
    snapshot::{FileEntry, Language, PolicySource, Snapshot},
};
use veryn_lang::{prescan, ts::lower};
use veryn_store::capture::{self, CaptureOptions};
use veryn_verify::cold::{self, Driver, Phase};

const FIXTURES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../fixtures/ts");
const CP01: &str = "cp01_workspace_family";

fn mixed() -> Snapshot {
    let files = [
        ("a/same.ts", "export function first(){ trip(); }"),
        ("b/same.ts", "export function second(){\n/*α*/ save(); }"),
        ("broken.ts", "const = ;"),
        ("deep.ts", &"(".repeat(prescan::MAX_DEPTH + 1)),
        ("quiet.ts", "export function quiet() {}"),
    ]
    .into_iter()
    .map(|(name, src)| {
        (
            RepoPath::new(name).unwrap(),
            FileEntry::new(src, Language::TypeScript),
        )
    })
    .collect();
    Snapshot::new(
        files,
        Default::default(),
        Default::default(),
        PolicySource::new(RepoPath::new("policy.toml").unwrap(), "schema_version=0\n"),
    )
}

// Independent of the driver's observer. Constructors do not invoke the classifier.
fn classified_paths(snapshot: &Snapshot) -> Vec<RepoPath> {
    let files: Vec<_> = snapshot
        .files()
        .iter()
        .map(|(path, file)| (path, file.text().as_bytes()))
        .collect();
    let mut expected = Vec::new();
    for ((path, _), outcome) in files.iter().zip(lower::batch(&files, |_| SiteKind::Call)) {
        if let Ok(result) = outcome {
            for call in result.symbols.calls {
                if !call.construction {
                    expected.push((*path).clone());
                }
            }
        }
    }
    expected
}

#[derive(Default, Clone, Debug)]
struct Trace {
    scheduled: Vec<RepoPath>,
    started: Vec<(RepoPath, usize, Option<usize>)>,
    classified: Vec<(RepoPath, Option<usize>)>,
    merged: Vec<RepoPath>,
}

impl Trace {
    fn record(&mut self, phase: Phase, path: &RepoPath) {
        match phase {
            Phase::Scheduled => self.scheduled.push(path.clone()),
            Phase::Started { width, worker } => self.started.push((path.clone(), width, worker)),
            Phase::Classifying { worker } => self.classified.push((path.clone(), worker)),
            Phase::Merging => self.merged.push(path.clone()),
        }
    }

    fn check(
        &self,
        width: usize,
        paths: &[RepoPath],
        calls: &[RepoPath],
    ) -> Result<(), &'static str> {
        let same_paths = |mut order: Vec<RepoPath>| {
            order.sort();
            order == paths
        };
        if paths.is_empty() || !same_paths(self.scheduled.clone()) {
            return Err("schedule");
        }
        let starts: Vec<_> = self.started.iter().map(|(p, _, _)| p.clone()).collect();
        if width == 1 && starts != self.scheduled {
            return Err("serial order");
        }
        if !same_paths(starts) {
            return Err("starts");
        }
        let mut workers = BTreeMap::new();
        for (path, n, index) in &self.started {
            if *n != width || !index.is_some_and(|i| i < width) {
                return Err("pool");
            }
            workers.insert(path, index);
        }
        let mut observed = Vec::new();
        for (path, index) in &self.classified {
            if workers.get(path).copied() != Some(index) {
                return Err("classifier worker");
            }
            observed.push(path.clone());
        }
        observed.sort();
        if observed != calls {
            return Err("classifier paths");
        }
        if !same_paths(self.merged.clone()) {
            return Err("merge");
        }
        Ok(())
    }
}

fn observed(
    driver: &Driver,
    snapshot: &Snapshot,
    seed: Option<u64>,
    inject: bool,
) -> (Report, Trace) {
    let trace = Mutex::new(Trace::default());
    let report = driver
        .analyze_observed(snapshot, seed, |phase, path| {
            trace.lock().unwrap().record(phase, path);
            // All assertions run after recovery. This is the only intended unwind.
            if inject && matches!(phase, Phase::Classifying { .. }) && path.as_str() == "a/same.ts"
            {
                panic!("injected classification failure");
            }
        })
        .unwrap();
    (report, trace.into_inner().unwrap())
}

fn varied(orders: &BTreeSet<Vec<RepoPath>>, files: usize) -> bool {
    files < 3 || orders.len() >= 2
}

fn matrix(snapshot: &Snapshot) -> Report {
    let paths: Vec<_> = snapshot.files().keys().cloned().collect();
    let calls = classified_paths(snapshot);
    let reference = cold::analyze(snapshot).unwrap();
    assert!(!paths.is_empty());
    assert_eq!(reference.coverage.files, paths);
    let bytes = to_compact_document(&reference);
    let digest = blake3::hash(bytes.as_bytes());
    let mut by_seed = BTreeMap::new();
    for width in [1, 2, 4, 10] {
        let driver = Driver::new(width).unwrap();
        let mut work = BTreeSet::new();
        let mut merges = BTreeSet::new();
        for seed in 1..=8 {
            let (report, trace) = observed(&driver, snapshot, Some(seed), false);
            assert_eq!(trace.check(width, &paths, &calls), Ok(()), "{trace:?}");
            assert_eq!(report.coverage.files, paths);
            let compact = to_compact_document(&report);
            assert!(!compact.is_empty());
            assert_eq!(blake3::hash(compact.as_bytes()), digest);
            assert_eq!(compact, bytes);
            let order = (trace.scheduled, trace.merged);
            assert_eq!(by_seed.entry(seed).or_insert_with(|| order.clone()), &order);
            work.insert(order.0);
            merges.insert(order.1);
        }
        assert!(varied(&work, paths.len()), "fixed work order");
        assert!(varied(&merges, paths.len()), "fixed merge order");
        if paths.len() >= 3 {
            assert!(
                by_seed.values().any(|(a, b)| a != b),
                "merge simply copied the schedule"
            );
        }
        eprintln!(
            "files={} threads={width} seeds=8 schedules={} merges={} classified={} digest={digest}",
            paths.len(),
            work.len(),
            merges.len(),
            calls.len()
        );
    }
    reference
}

#[test]
fn every_static_typescript_directory_matches_sequential_bytes() {
    let roots: BTreeSet<_> = fs::read_dir(FIXTURES)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|p| p.is_dir())
        .collect();
    let checkpoint = Path::new(FIXTURES).join(CP01);
    assert!(roots.contains(&checkpoint));
    let options =
        CaptureOptions::with_analyzed(cold::EXTENSIONS.map(|ext| (ext, Language::TypeScript)));
    for root in roots {
        eprintln!("fixture {}", root.file_name().unwrap().to_string_lossy());
        let snapshot =
            capture::from_dir(&root, &RepoPath::new("policy.toml").unwrap(), &options).unwrap();
        let report = matrix(&snapshot);
        if root == checkpoint {
            assert_eq!(report.obligations.len(), 3);
            assert_eq!(
                to_pretty_document(&report),
                fs::read_to_string(root.join("expected.json")).unwrap()
            );
        }
    }
}

#[test]
fn mixed_success_and_frontend_panic_preserve_file_identity() {
    let snapshot = mixed();
    let reference = matrix(&snapshot);
    let calls = classified_paths(&snapshot);
    let paths = &reference.coverage.files;
    assert_eq!(calls.len(), 2);
    assert_eq!(reference.unknowns.len(), 2);
    for width in [1, 8] {
        let driver = Driver::new(width).unwrap();
        for seed in [None, Some(0), Some(u64::MAX)] {
            let (report, trace) = observed(&driver, &snapshot, seed, true);
            assert_eq!(trace.check(width, paths, &calls), Ok(()));
            if seed.is_none() {
                assert_eq!(&trace.scheduled, paths);
                assert_eq!(&trace.merged, paths);
                if width == 1 {
                    assert_eq!(
                        trace
                            .classified
                            .iter()
                            .map(|(p, _)| p.clone())
                            .collect::<Vec<_>>(),
                        calls
                    );
                }
            }
            let failures: Vec<_> = report
                .unknowns
                .iter()
                .map(|u| {
                    assert!(u.at.is_none() && u.function.is_none());
                    (u.path.as_str(), u.cause)
                })
                .collect();
            assert_eq!(
                failures,
                [
                    ("a/same.ts", UnknownCause::FrontendPanic),
                    ("broken.ts", UnknownCause::ParseError),
                    ("deep.ts", UnknownCause::DepthCap)
                ]
            );
            assert_eq!(report.coverage.files, *paths);
            assert_eq!(report.inputs.digest(), reference.inputs.digest());
            let functions: Vec<_> = report
                .functions
                .iter()
                .map(|f| (f.key.repo_path().as_str(), f.key.qualified_symbol()))
                .collect();
            assert_eq!(functions, [("b/same.ts", "second"), ("quiet.ts", "quiet")]);
            let recovered = driver.analyze(&snapshot, seed).unwrap();
            assert_eq!(
                to_compact_document(&recovered),
                to_compact_document(&reference)
            );
        }
    }
}

#[test]
fn observations_reject_missing_duplicate_and_off_pool_events() {
    let snapshot = mixed();
    let (report, trace) = observed(&Driver::new(1).unwrap(), &snapshot, None, false);
    let paths = &report.coverage.files;
    let calls = classified_paths(&snapshot);
    let check = |mutate: fn(&mut Trace), why| {
        let mut changed = trace.clone();
        mutate(&mut changed);
        assert_eq!(changed.check(1, paths, &calls), Err(why));
    };
    check(|t| t.scheduled.clear(), "schedule");
    check(|t| t.started.swap(0, 1), "serial order");
    check(|t| t.started[0].1 = 8, "pool");
    check(|t| t.started[0].2 = None, "pool");
    check(|t| t.classified.clear(), "classifier paths");
    check(|t| t.classified[0].1 = None, "classifier worker");
    check(|t| t.merged[0] = t.merged[1].clone(), "merge");
    assert!(!varied(&[paths.clone()].into(), paths.len()));
    assert!(!Driver::supports_threads(0));
    assert!(!Driver::supports_threads(rayon::max_num_threads() + 1));
}
