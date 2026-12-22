//! Observe only the public wire bytes here. The dispatch test in main.rs
//! verifies that the flags also reach the pool and the two shuffles.
use std::{
    fs, io,
    path::{Path, PathBuf},
    process::Command,
};
use veryn_core::{canon::to_compact_document, id::RepoPath, snapshot::Language};
use veryn_store::capture::{self, CaptureOptions};
use veryn_verify::cold;

#[path = "support/unparsed.rs"]
mod unparsed;

const FIXTURES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../fixtures/ts");

fn run(root: &Path, format: &str, flags: &[&str]) -> Vec<u8> {
    let output = Command::new(env!("CARGO_BIN_EXE_veryn"))
        .env("RAYON_NUM_THREADS", "3")
        .arg("analyze")
        .arg(root)
        .args(["--format", format])
        .args(flags)
        .output()
        .unwrap();
    assert_eq!(
        output.status.code(),
        Some(0),
        "{root:?} {flags:?} {output:?}"
    );
    assert!(output.stderr.is_empty(), "{output:?}");
    assert!(!output.stdout.is_empty() && output.stdout.ends_with(b"\n"));
    output.stdout
}

fn matrix(root: &Path) {
    let options =
        CaptureOptions::with_analyzed(cold::EXTENSIONS.map(|ext| (ext, Language::TypeScript)));
    let snapshot =
        capture::from_dir(root, &RepoPath::new("policy.toml").unwrap(), &options).unwrap();
    assert!(!snapshot.files().is_empty());
    let reference = to_compact_document(&cold::analyze(&snapshot).unwrap());
    let plain = run(root, "json", &[]);
    let deep = unparsed::deep_report(root, std::str::from_utf8(&plain).unwrap());
    assert_eq!(deep, reference);
    for threads in ["1", "8"] {
        for seed in ["1", "2", "3"] {
            let actual = run(
                root,
                "json",
                &["--threads", threads, "--debug-shuffle-input", seed],
            );
            assert_eq!(actual, plain, "{root:?} {threads} {seed}");
        }
    }
    eprintln!(
        "{} files={} threads=1,8 seeds=1,2,3 compact_bytes={}",
        root.file_name().unwrap().to_string_lossy(),
        snapshot.files().len(),
        plain.len()
    );
}

#[test]
fn all_static_fixtures_are_deterministic_and_checkpoint_stays_frozen() {
    let mut roots: Vec<_> = fs::read_dir(FIXTURES)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.is_dir())
        .collect();
    roots.sort();
    let cp = Path::new(FIXTURES).join("cp01_workspace_family");
    assert!(roots.contains(&cp));
    for root in roots {
        matrix(&root);
    }
    for (format, file, ordinary) in [
        ("summary", "expected.summary", &[][..]),
        ("json", "expected.json", &["--pretty"][..]),
    ] {
        let frozen = fs::read(cp.join(file)).unwrap();
        assert_eq!(run(&cp, format, ordinary), frozen);
        assert_eq!(
            run(
                &cp,
                format,
                &["--threads", "8", "--pretty", "--debug-shuffle-input", "0"]
            ),
            frozen
        );
    }
}

fn scratch() -> PathBuf {
    for n in 0.. {
        let root = Path::new(env!("CARGO_TARGET_TMPDIR"))
            .join(format!("mixed-{}-{n}", std::process::id()));
        match fs::create_dir(&root) {
            Ok(()) => return root,
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(error) => panic!("{error}"),
        }
    }
    unreachable!()
}

#[test]
fn interleaving_failures_and_healthy_inputs_keeps_the_same_bytes() {
    let root = scratch();
    fs::write(root.join("policy.toml"), "schema_version=0\n").unwrap();
    fs::write(root.join("depth.ts"), "(".repeat(1025)).unwrap();
    fs::write(root.join("bad.ts"), "const = ;").unwrap();
    fs::write(root.join("calls.ts"), "export function go(){someCall();}").unwrap();
    fs::write(root.join("quiet.ts"), "export function other(){}").unwrap();
    matrix(&root);
    let doc: serde_json::Value = serde_json::from_slice(&run(&root, "json", &[])).unwrap();
    let unknowns = doc["unknowns"].as_array().unwrap();
    assert_eq!(unknowns.len(), 2);
    assert_eq!(unknowns[0]["path"], "bad.ts");
    assert_eq!(unknowns[0]["cause"], "ParseError");
    assert_eq!(unknowns[1]["path"], "depth.ts");
    assert_eq!(unknowns[1]["cause"], "DepthCap");
    assert_eq!(doc["functions"].as_array().unwrap().len(), 2);
}

#[derive(Clone)]
struct Observation {
    status: i32,
    stdout: Vec<u8>,
    stderr: Vec<u8>,
    stats: Vec<u8>,
}

fn compare(expected: &Observation, actual: &Observation) -> Result<(), String> {
    if expected.status != actual.status {
        return Err(format!(
            "exit status {} instead of {}; stderr: {}",
            actual.status,
            expected.status,
            String::from_utf8_lossy(&actual.stderr)
        ));
    }
    for (field, before, after) in [
        ("stdout", &expected.stdout, &actual.stdout),
        ("stderr", &expected.stderr, &actual.stderr),
        ("stats", &expected.stats, &actual.stats),
    ] {
        if before != after {
            let offset = before.iter().zip(after).take_while(|(a, b)| a == b).count();
            return Err(format!("{field} differs at byte {offset}"));
        }
    }
    Ok(())
}

#[test]
fn a15_determinism_matrix_rejects_drift() {
    let reference = Observation {
        status: 0,
        stdout: b"ok\n".to_vec(),
        stderr: vec![],
        stats: b"123".to_vec(),
    };
    assert!(compare(&reference, &reference).is_ok());
    let mut changed = reference.clone();
    changed.stdout[1] = b'x';
    assert_eq!(
        compare(&reference, &changed).unwrap_err(),
        "stdout differs at byte 1"
    );
    let mut changed = reference.clone();
    changed.status = 1;
    assert!(
        compare(&reference, &changed)
            .unwrap_err()
            .contains("exit status")
    );
    let mut changed = reference.clone();
    changed.stats.pop();
    assert_eq!(
        compare(&reference, &changed).unwrap_err(),
        "stats differs at byte 2"
    );
    let mut changed = reference.clone();
    changed.stderr.push(b'!');
    assert_eq!(
        compare(&reference, &changed).unwrap_err(),
        "stderr differs at byte 0"
    );
}

struct ScratchDir(PathBuf);

impl ScratchDir {
    fn new() -> Self {
        for n in 0.. {
            let dir = std::env::temp_dir().join(format!("veryn-matrix-{}-{n}", std::process::id()));
            match fs::create_dir(&dir) {
                Ok(()) => return Self(dir),
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(error) => panic!("{error}"),
            }
        }
        unreachable!()
    }
}

impl Drop for ScratchDir {
    fn drop(&mut self) {
        if let Err(error) = fs::remove_dir_all(&self.0) {
            eprintln!("could not remove {:?}: {error}", self.0);
        }
    }
}

#[test]
fn a15_scratch_guard_removes_its_directory() {
    let sibling = ScratchDir::new();
    let marker = sibling.0.join("marker");
    fs::write(&marker, b"keep").unwrap();
    for panic_on_exit in [false, true] {
        let dir = ScratchDir::new();
        let path = dir.0.clone();
        fs::write(path.join("stats"), b"data").unwrap();
        let result = std::panic::catch_unwind(move || {
            let _guard = dir;
            assert!(!panic_on_exit, "exercise cleanup during unwinding");
        });
        assert_eq!(result.is_err(), panic_on_exit);
        assert!(!path.try_exists().unwrap());
        assert_eq!(fs::read(&marker).unwrap(), b"keep");
    }
}

#[test]
fn a15_error_exits_are_deterministic() {
    let project = ScratchDir::new();
    fs::write(project.0.join("policy.toml"), "schema_version = [\n").unwrap();
    // The parser requires --format first but validates threads and seed before rejecting its name.
    for (format, expected_status) in [("bogus", 64), ("json", 1)] {
        let mut reference = None;
        for threads in ["1", "2", "4", "10"] {
            for seed in ["1", "8"] {
                let mut command = Command::new(env!("CARGO_BIN_EXE_veryn"));
                command.arg("analyze").arg(&project.0).args([
                    "--format",
                    format,
                    "--threads",
                    threads,
                    "--debug-shuffle-input",
                    seed,
                ]);
                let output = command.output().unwrap();
                assert_eq!(output.status.code(), Some(expected_status), "{command:?}");
                assert!(output.stdout.is_empty(), "{command:?}");
                assert!(!output.stderr.is_empty(), "{command:?}");
                let actual = Observation {
                    status: expected_status,
                    stdout: output.stdout,
                    stderr: output.stderr,
                    stats: vec![],
                };
                if let Some(first) = &reference {
                    compare(first, &actual).unwrap_or_else(|error| panic!("{command:?}: {error}"));
                } else {
                    reference = Some(actual);
                }
            }
        }
    }
}

fn observe(root: &Path, format: &str, flags: &[&str], stats: Option<&Path>) -> Observation {
    let mut command = Command::new(env!("CARGO_BIN_EXE_veryn"));
    command
        .arg("analyze")
        .arg(root)
        .args(["--format", format])
        .args(flags);
    if let Some(path) = stats {
        command.arg("--stats-out").arg(path);
    }
    let output = command.output().unwrap();
    let status = output
        .status
        .code()
        .expect("analyze terminated without an exit code");
    assert_eq!(
        status,
        0,
        "{command:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(!output.stdout.is_empty(), "{command:?}: empty stdout");
    let stats = stats.map_or_else(Vec::new, |path| {
        let bytes = fs::read(path).unwrap();
        assert!(!bytes.is_empty(), "{command:?}: empty stats");
        bytes
    });
    Observation {
        status,
        stdout: output.stdout,
        stderr: output.stderr,
        stats,
    }
}

#[test]
#[ignore = "A15 matrix: run with --include-ignored"]
fn a15_determinism_matrix() {
    const MIN_TS_ROOTS: usize = 41;
    const MIN_CONFORMANCE_ROOTS: usize = 19;
    const MIN_UNIVERSAL_ROOTS: usize = 1;
    let ts = Path::new(FIXTURES);
    let fixtures = ts.parent().unwrap();
    let families = [
        (ts.to_owned(), MIN_TS_ROOTS),
        (fixtures.join("conformance"), MIN_CONFORMANCE_ROOTS),
        (fixtures.join("universal"), MIN_UNIVERSAL_ROOTS),
    ];
    let mut roots = Vec::new();
    for (family, _) in &families {
        roots.extend(
            fs::read_dir(family)
                .unwrap()
                .map(|entry| entry.unwrap().path())
                .filter(|path| path.is_dir()),
        );
    }
    roots.sort();
    assert!(roots.contains(&ts.join("cp01_workspace_family")));
    assert!(roots.contains(&fixtures.join("universal/mixed")));
    assert!(roots.contains(&fixtures.join("conformance/python")));
    assert!(roots.contains(&fixtures.join("conformance/go")));
    assert!(roots.contains(&fixtures.join("conformance/typescript")));
    for (family, minimum) in families {
        let count = roots
            .iter()
            .filter(|root| root.starts_with(&family))
            .count();
        assert!(count >= minimum, "{family:?}: only {count} roots");
    }

    let scratch = ScratchDir::new();
    for root in roots {
        let relative = root.strip_prefix(fixtures).unwrap();
        let name = relative.display();
        let dir = scratch.0.join(relative);
        fs::create_dir_all(&dir).unwrap();
        let json = observe(&root, "json", &[], None);
        let summary = observe(&root, "summary", &[], None);
        let gcc = observe(&root, "gcc", &[], None);
        let coverage = observe(&root, "json", &["--coverage"], None);
        // A fresh path for every write prevents a stale file from passing.
        let stats = observe(&root, "json", &[], Some(&dir.join("plain")));
        let mut counts = [0; 5];
        for threads in ["1", "2", "4", "10"] {
            for seed in 1..=8 {
                let seed = seed.to_string();
                let flags = ["--threads", threads, "--debug-shuffle-input", &seed];
                let check =
                    |reference: &Observation, format: &str, flags: &[&str], path: Option<&Path>| {
                        let actual = observe(&root, format, flags, path);
                        compare(reference, &actual).unwrap_or_else(|error| {
                            panic!("{root:?} --format {format} {flags:?} stats={path:?}: {error}")
                        });
                    };
                check(&json, "json", &flags, None);
                counts[0] += 1;
                if matches!(threads, "1" | "10") && matches!(seed.as_str(), "1" | "8") {
                    check(&summary, "summary", &flags, None);
                    counts[1] += 1;
                    let path = dir.join(format!("{threads}-{seed}"));
                    check(&stats, "json", &flags, Some(&path));
                    counts[2] += 1;
                    check(&gcc, "gcc", &flags, None);
                    counts[3] += 1;
                    let coverage_flags = [
                        "--coverage",
                        "--threads",
                        threads,
                        "--debug-shuffle-input",
                        &seed,
                    ];
                    check(&coverage, "json", &coverage_flags, None);
                    counts[4] += 1;
                }
            }
        }
        eprintln!(
            "{name} runs={} threads=1,2,4,10 seeds=1..8 json_bytes={} stats_bytes={}",
            counts.iter().sum::<usize>(),
            json.stdout.len(),
            stats.stats.len(),
        );
        assert_eq!(counts, [32, 4, 4, 4, 4], "{name}: incomplete matrix");
    }
}
