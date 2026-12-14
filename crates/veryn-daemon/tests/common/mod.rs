//! Shared by the integration tests: private temp directories, fixture paths, and the
//! real `veryn` binary to compare against. Helpers that need a running daemon are in
//! [`live`].
#![allow(dead_code)]

pub mod live;

use std::{
    env, fs,
    os::unix::fs::DirBuilderExt,
    path::{Path, PathBuf},
    process::{Command, Output, Stdio},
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

/// The `veryn` binary, built by the cargo that is running this test.
///
/// `CARGO_BIN_EXE_veryn` exists only for the package that owns the binary, and a
/// binary-only package cannot be a dev-dependency. Asking cargo keeps the comparison
/// honest: a binary found lying in the target directory could be stale, and under
/// `-p veryn-daemon` nothing else builds it at all. It is offline and locked: every
/// dependency was needed to compile this test.
///
/// The cost. This is a real build, not a no-op, even under `cargo test --workspace`:
/// `-p veryn-cli` unifies features differently from a workspace test build, so cargo
/// recompiles the dependencies whose features differ (about twenty crates and some
/// tens of seconds, once per target directory and toolchain). It also replaces the
/// `veryn` file in the target directory. Plain `cargo test` runs one test binary at a
/// time, so nothing else is using that file then; a runner that runs packages
/// concurrently (nextest) could catch veryn-cli's own tests mid-replacement.
pub fn veryn() -> &'static Path {
    static BIN: OnceLock<PathBuf> = OnceLock::new();
    BIN.get_or_init(|| {
        let cargo = env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
        let mut build = Command::new(cargo);
        build
            .current_dir(env!("CARGO_MANIFEST_DIR"))
            .args(["build", "--locked", "--offline", "--message-format=json"])
            .args(["-p", "veryn-cli", "--bin", "veryn"])
            .stderr(Stdio::inherit());
        if !cfg!(debug_assertions) {
            build.arg("--release");
        }
        let output = build.output().unwrap();
        assert!(output.status.success(), "could not build the veryn binary");
        let messages = String::from_utf8(output.stdout).unwrap();
        let artifact = messages
            .lines()
            .find(|line| line.contains(r#""name":"veryn""#) && line.contains(r#""kind":["bin"]"#))
            .expect("cargo reported no veryn binary");
        let (_, rest) = artifact
            .split_once(r#""executable":""#)
            .expect("cargo's message names no executable");
        PathBuf::from(json_string(rest))
    })
}

/// Decodes a JSON string body up to its closing quote. A checkout path may hold a
/// quote or a backslash, which cargo escapes.
pub fn json_string(body: &str) -> String {
    let mut text = String::new();
    let mut chars = body.chars();
    loop {
        match chars
            .next()
            .expect("unterminated string in cargo's message")
        {
            '"' => return text,
            '\\' => match chars
                .next()
                .expect("unterminated escape in cargo's message")
            {
                'b' => text.push('\u{8}'),
                'f' => text.push('\u{c}'),
                'n' => text.push('\n'),
                'r' => text.push('\r'),
                't' => text.push('\t'),
                'u' => {
                    let hex: String = chars.by_ref().take(4).collect();
                    let unit = u32::from_str_radix(&hex, 16).expect("bad \\u escape");
                    // A surrogate pair would need two escapes; cargo writes non-ASCII
                    // characters raw, so one here is a path this helper cannot read.
                    text.push(char::from_u32(unit).expect("surrogate escape in a path"));
                }
                literal @ ('"' | '\\' | '/') => text.push(literal),
                other => panic!("unknown escape \\{other} in cargo's message"),
            },
            plain => text.push(plain),
        }
    }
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
