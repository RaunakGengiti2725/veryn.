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
    assert_eq!(plain, reference.as_bytes());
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
