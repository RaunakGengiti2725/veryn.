//! Shared by the integration tests: private temp directories, fixture paths, and the
//! real `veryn` binary to compare against. Helpers that need a running daemon are in
//! [`live`].
#![allow(dead_code)]

pub mod live;

use std::{
    env, fs,
    os::unix::fs::DirBuilderExt,
    path::{Path, PathBuf},
    process::{Command, Output},
    sync::{
        OnceLock,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};

use veryn_daemon::{Analyze, Format};

pub const TIMEOUT: Duration = Duration::from_secs(120);
pub const CP01: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../fixtures/ts/cp01_workspace_family"
);

/// A fresh mode-0700 directory with a short path: socket addresses hold about 104
/// bytes on macOS. Removed on drop.
pub struct Temp(pub PathBuf);

impl Temp {
    pub fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "vd-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::SeqCst)
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::DirBuilder::new().mode(0o700).create(&dir).unwrap();
        Self(dir)
    }

    pub fn socket(&self) -> PathBuf {
        self.0.join("d.sock")
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

pub fn analyze(root: impl AsRef<Path>) -> Analyze {
    Analyze {
        root: root.as_ref().to_owned(),
        format: Format::Json,
        coverage: false,
        threads: None,
    }
}

pub const FIXTURES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../fixtures");

/// The `veryn` binary, built by the cargo that is running this test (offline and
/// locked: every dependency was needed to compile the test). `CARGO_BIN_EXE_veryn`
/// exists only for the package that owns the binary, and one found lying in the
/// target directory could be stale. The build is real, not a no-op: `-p veryn-cli`
/// unifies features differently from a workspace test build, and it replaces the
/// `veryn` file, so a runner that runs packages concurrently could catch veryn-cli's
/// own tests mid-replacement.
pub fn veryn() -> &'static Path {
    static BIN: OnceLock<PathBuf> = OnceLock::new();
    BIN.get_or_init(|| {
        let cargo = env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
        let mut build = Command::new(cargo);
        build
            .current_dir(env!("CARGO_MANIFEST_DIR"))
            .args(["build", "--locked", "--offline"])
            .args(["-p", "veryn-cli", "--bin", "veryn"]);
        if !cfg!(debug_assertions) {
            build.arg("--release");
        }
        assert!(build.status().unwrap().success(), "could not build veryn");
        // The profile directory is an ancestor of this test binary; how many levels
        // up depends on the cargo version.
        let exe = env::current_exe().unwrap();
        exe.ancestors()
            .map(|dir| dir.join("veryn"))
            .find(|bin| bin.is_file())
            .expect("no veryn binary above the test binary")
    })
}

pub fn cli(root: &Path, flags: &[&str]) -> Output {
    Command::new(veryn())
        .arg("analyze")
        .arg(root)
        .args(flags)
        .output()
        .unwrap()
}

pub fn cli_stdout(root: &Path, flags: &[&str]) -> Vec<u8> {
    let output = cli(root, flags);
    assert!(output.status.success(), "{root:?} {flags:?}: {output:?}");
    assert!(!output.stdout.is_empty());
    output.stdout
}

/// Every option combination a request can carry, with the CLI flags that mean the same.
pub fn variants(root: &Path) -> Vec<(Analyze, Vec<&'static str>)> {
    let mut variants = Vec::new();
    for (format, pretty) in [(Format::Json, false), (Format::JsonPretty, true)] {
        for coverage in [false, true] {
            for (threads, count) in [(None, ""), (Some(1), "1"), (Some(3), "3")] {
                let mut flags = vec!["--format", "json"];
                if pretty {
                    flags.push("--pretty");
                }
                if coverage {
                    flags.push("--coverage");
                }
                if threads.is_some() {
                    flags.extend(["--threads", count]);
                }
                let request = Analyze {
                    root: root.to_owned(),
                    format,
                    coverage,
                    threads,
                };
                variants.push((request, flags));
            }
        }
    }
    variants
}

/// Byte equality, reporting where the two part ways instead of dumping documents.
#[track_caller]
pub fn assert_same(ours: &[u8], cli: &[u8], context: &str) {
    if ours == cli {
        return;
    }
    let at = ours.iter().zip(cli).take_while(|(a, b)| a == b).count();
    let excerpt = |bytes: &[u8]| {
        let (from, to) = (at.saturating_sub(60), bytes.len().min(at + 60));
        String::from_utf8_lossy(&bytes[from..to]).into_owned()
    };
    panic!(
        "{context}: the two differ at byte {at} (lengths {} and {})\n   ours: {:?}\n    cli: {:?}",
        ours.len(),
        cli.len(),
        excerpt(ours),
        excerpt(cli)
    );
}

pub fn copy_tree(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_tree(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), target).unwrap();
        }
    }
}
