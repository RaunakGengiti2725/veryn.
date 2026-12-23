//! Reuse each captured project for the diff and boundary scans. The graph
//! also receives excluded files so changes to them remain visible by name.
use super::{
    Progress, Result,
    git::{File, Files, Pair, exportable},
    phase,
};
use serde_json::{Value, json};
use std::{path::Path, sync::Arc, thread, time::Instant};
use veryn_core::{
    canon::{ToCanonical, to_compact_document},
    id::{ContentDigest, RepoPath},
    snapshot::{
        CapturedPath, PolicySource, ProjectEntry, ProjectSnapshot, ReadErrorKind, Route,
        SkipReason, SourceFile, project::route_for,
    },
};
use veryn_lang::{
    graph::{self, Tree},
    links,
};
use veryn_store::capture::ProjectOptions;
use veryn_verify::cold;

fn json_doc(value: &impl ToCanonical) -> Result<Value> {
    serde_json::from_str(&to_compact_document(value)).map_err(|_| "invalid analysis output".into())
}

// Reconstruct the same project entries as directory capture, including
// excluded directory names in the digest. No overlay needs a second copy
// of the project on disk.
fn sources(files: &Files, git_directory: bool) -> Result<ProjectSnapshot> {
    let options = ProjectOptions::new(Arc::new(cold::classify_project_path));
    let mut entries = std::collections::BTreeMap::new();
    let mut excluded = std::collections::BTreeSet::new();
    if git_directory {
        excluded.insert(CapturedPath::from_bytes(b".git"));
    }
    let mut policy = None;
    for (name, file) in files {
        let File::Bytes(bytes) = file else { continue };
        if !exportable(name) {
            continue;
        }
        let raw = name.as_os_str().as_encoded_bytes();
        // The walk stops at the outermost excluded directory.
        if let Some(dir) = name
            .ancestors()
            .skip(1)
            .filter(|parent| {
                parent
                    .file_name()
                    .and_then(|x| x.to_str())
                    .is_some_and(|s| options.excluded_dir_names.contains(s))
            })
            .last()
        {
            excluded.insert(CapturedPath::from_bytes(dir.as_os_str().as_encoded_bytes()));
            continue;
        }
        let path = RepoPath::from_bytes(raw).map_err(|_| "invalid project path")?;
        if name == Path::new("policy.toml") {
            let text = std::str::from_utf8(bytes).map_err(|_| "cannot capture project")?;
            policy = Some(PolicySource::new(path, text));
            continue;
        }
        if name
            .iter()
            .next()
            .is_some_and(|s| s.eq_ignore_ascii_case(std::ffi::OsStr::new("policy.toml")))
        {
            return Err("ambiguous policy path".into());
        }
        let entry = match route_for(&path, (options.classifier)(&path)) {
            Route::Grammar(g) => ProjectEntry::Captured(SourceFile::new(g, Arc::clone(bytes))),
            other => ProjectEntry::NotOpened(other),
        };
        entries.insert(CapturedPath::from_bytes(raw), entry);
    }
    ProjectSnapshot::new(policy, entries, excluded).map_err(|_| "cannot route sources".into())
}

fn tree(files: &Files) -> Tree {
    let mut tree = Tree::new();
    for (name, file) in files {
        let raw = name.as_os_str().as_encoded_bytes();
        let (reason, digest) = match file {
            File::Bytes(bytes) => {
                if let Ok(path) = RepoPath::from_bytes(raw) {
                    tree.insert(path, bytes.clone());
                    continue;
                }
                let reason = if name.to_str().is_none() {
                    SkipReason::NonUtf8Path
                } else {
                    SkipReason::UnportablePath
                };
                (reason, Some(ContentDigest::of_bytes(bytes)))
            }
            File::Guarded(reason, digest) => (
                match *reason {
                    "too_large" => SkipReason::TooLarge,
                    "binary" => SkipReason::NonUtf8,
                    _ => SkipReason::UnsupportedLanguage,
                },
                *digest,
            ),
            File::Link(target) => (SkipReason::Symlink, Some(ContentDigest::of_bytes(target))),
            File::Unreadable(id) => (
                SkipReason::ReadError(ReadErrorKind::Other),
                id.as_ref().map(|id| ContentDigest::of_bytes(id.as_bytes())),
            ),
        };
        tree.skip(CapturedPath::from_bytes(raw), reason, digest);
    }
    tree
}
fn diff(base: &ProjectSnapshot, head: &ProjectSnapshot) -> Result<Value> {
    if base.policy().is_none() && head.policy().is_none() {
        return Ok(Value::Null);
    }
    let threads = thread::available_parallelism().map_or(1, usize::from);
    let driver = cold::Driver::new(threads).map_err(|_| "cannot start the analysis")?;
    let analyze = |snapshot: &ProjectSnapshot| {
        driver
            .analyze_project(snapshot, None)
            .map_err(|_| "analysis failed; check policy.toml")
    };
    let b = analyze(base)?;
    let h = analyze(head)?;
    serde_json::from_str(&crate::diff::comparison(&b, &h))
        .map_err(|_| "invalid diff document".into())
}
// Both scans use exactly the same source bytes and account for the same
// skipped routes as the standalone links commands.
fn links(snapshot: &ProjectSnapshot, rpc: bool) -> Result<Value> {
    let mut sources = Vec::new();
    let mut skipped = Vec::new();
    for (name, entry) in snapshot.entries() {
        if let Some(source) = entry.source() {
            let path = RepoPath::from_bytes(&name.to_bytes()).map_err(|_| "invalid source path")?;
            sources.push((path, source.bytes().as_ref()));
        } else {
            match entry.route() {
                Some(Route::Grammar(g)) => skipped.push(g.as_str().to_owned()),
                Some(Route::UnsupportedLanguage(lang)) => skipped.push(lang.as_str().to_owned()),
                Some(Route::Declaration) => skipped.push("typescript".to_owned()),
                _ => {}
            }
        }
    }
    let files = sources
        .iter()
        .map(|(path, bytes)| (path, *bytes))
        .collect::<Vec<_>>();
    macro_rules! scan {
        ($report:expr) => {{
            let mut report = $report;
            for language in skipped {
                *report.coverage.not_scanned.entry(language).or_default() += 1;
            }
            json_doc(&report)
        }};
    }
    if rpc {
        scan!(links::rpc::scan(&files))
    } else {
        scan!(links::scan(&files))
    }
}

/// Also says whether the deadline stopped a part of the graph.
pub(super) fn graph(pair: &Pair, deadline: Option<Instant>) -> Result<(Value, bool)> {
    let (graph, late) = graph::build_until(&tree(&pair.base), &tree(&pair.head), deadline);
    Ok((json_doc(&graph)?, late))
}

fn attempt<T>(run: impl FnOnce() -> Result<T>) -> Result<T> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(run))
        .unwrap_or_else(|_| Err("analysis interrupted".into()))
}

pub(super) fn overlays(pair: &Pair, send: impl Fn(Progress) -> Result<()>) -> Result<()> {
    send(Progress::Stage("capture"))?;
    let start = Instant::now();
    let inputs = attempt(|| {
        Ok((
            sources(&pair.base, pair.git_directory)?,
            sources(&pair.head, pair.git_directory)?,
        ))
    });
    phase("capture", start);
    let (base, head) = match inputs {
        Ok(pair) => pair,
        Err(e) => {
            for name in ["diff", "http", "rpc"] {
                send(Progress::Overlay(name, Err(e.clone())))?;
            }
            return Ok(());
        }
    };
    send(Progress::Stage("diff"))?;
    let start = Instant::now();
    let result = attempt(|| diff(&base, &head));
    phase("diff", start);
    send(Progress::Overlay("diff", result))?;
    for name in ["http", "rpc"] {
        send(Progress::Stage(name))?;
        let start = Instant::now();
        let result = attempt(|| {
            thread::scope(|scope| {
                let old = scope.spawn(|| links(&base, name == "rpc"));
                let new = links(&head, name == "rpc")?;
                let old = old.join().map_err(|_| "link scan stopped")??;
                Ok(json!({"base":old,"head":new}))
            })
        });
        phase(name, start);
        send(Progress::Overlay(name, result))?;
    }
    Ok(())
}

pub(super) fn html(doc: &Value) -> Result<String> {
    veryn_render::map::dossier(format!("{doc}\n").as_bytes())
}
pub(super) fn labels(doc: &Value) -> Vec<(String, String)> {
    let a = veryn_render::map::assessment(doc);
    a.pills
        .into_iter()
        .chain(a.rollout)
        .map(|p| (p.word, p.reason))
        .collect()
}

#[test]
fn policy_and_project_digests_match_directory_capture() {
    use crate::check::Temp;
    use std::fs;

    let fixture =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/ts/f03_alt_branch_join");
    let options = ProjectOptions::new(Arc::new(cold::classify_project_path));
    let policy_path = RepoPath::new("policy.toml").unwrap();
    for case in [
        "sink",
        "nested exclusion",
        "regular file",
        "non-UTF-8",
        "invalid policy",
    ] {
        let root = Temp::new().unwrap();
        let mut files = Files::new();
        let mut add = |name: &str, bytes: Vec<u8>| {
            let dst = root.0.join(name);
            fs::create_dir_all(dst.parent().unwrap()).unwrap();
            fs::write(&dst, &bytes).unwrap();
            files.insert(name.into(), File::Bytes(bytes.into()));
        };
        for name in ["src/auth.ts", "src/db.ts", "src/workspace.ts"] {
            add(name, fs::read(fixture.join(name)).unwrap());
        }
        let policy = if case == "invalid policy" {
            b"bad toml [".to_vec()
        } else {
            fs::read(fixture.join("policy.toml")).unwrap()
        };
        add("policy.toml", policy);
        match case {
            "nested exclusion" => add("src/.venv/venv/inner.ts", b"ignored".to_vec()),
            "regular file" => add("src/venv", b"ordinary file".to_vec()),
            "non-UTF-8" => add("src/raw.ts", vec![0xff, 0xfe]),
            _ => (),
        }
        let memory = sources(&files, false).unwrap();
        let disk = veryn_store::capture::project(&root.0, &policy_path, &options).unwrap();
        assert_eq!(
            memory.policy().unwrap().raw_digest(),
            disk.policy().unwrap().raw_digest(),
            "{case} policy_digest"
        );
        assert_eq!(
            memory.excluded_dirs(),
            disk.excluded_dirs(),
            "{case} excluded_dirs"
        );
        assert_eq!(
            memory.skipped().count(),
            disk.skipped().count(),
            "{case} skipped"
        );
        assert_eq!(memory.digest(), disk.digest(), "{case} project_digest");
        assert_eq!(memory.manifest(), disk.manifest(), "{case} manifest");
    }
}
