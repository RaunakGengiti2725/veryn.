use std::{
    env::consts::EXE_SUFFIX,
    fs::{self, File},
    io,
    path::{Path, PathBuf},
    process::{Command, Output},
    sync::OnceLock,
    time::{SystemTime, UNIX_EPOCH},
};

const BUILT: &str = env!("CARGO_BIN_EXE_veryn");
const FIXTURE: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../fixtures/ts/cp01_workspace_family"
);

fn stage(source: &Path, destination: &Path) -> io::Result<()> {
    let mut input = File::open(source)?;
    let mut output = File::create_new(destination)?;
    io::copy(&mut input, &mut output)?;
    drop(output);
    if fs::read(source)? != fs::read(destination)? {
        return Err(io::Error::other("staged executable differs from the build"));
    }
    fs::set_permissions(destination, input.metadata()?.permissions())
}

fn scratch() -> &'static Path {
    static ROOT: OnceLock<PathBuf> = OnceLock::new();
    ROOT.get_or_init(|| {
        let stamp = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
        let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!(
            "veryn \u{2603} {} {}",
            std::process::id(),
            stamp.as_nanos()
        ));
        fs::create_dir(&root).unwrap();
        fs::create_dir(root.join("cwd")).unwrap();
        root
    })
}

fn staged() -> &'static Path {
    static COPY: OnceLock<PathBuf> = OnceLock::new();
    COPY.get_or_init(|| {
        let path = scratch().join(format!("veryn{EXE_SUFFIX}"));
        stage(Path::new(BUILT), &path).unwrap();
        path
    })
}

fn invoke(binary: &Path, root: &Path, flags: &[&str]) -> Output {
    assert!(binary.is_absolute() && root.is_absolute());
    Command::new(binary)
        .env_clear()
        .current_dir(scratch().join("cwd"))
        .arg("analyze")
        .arg(root)
        .args(flags)
        .output()
        .unwrap()
}

fn report(binary: &Path, flags: &[&str]) -> Vec<u8> {
    let output = invoke(binary, Path::new(FIXTURE), flags);
    assert_eq!(output.status.code(), Some(0));
    assert!(output.stderr.is_empty());
    assert!(!output.stdout.is_empty());
    output.stdout
}

#[test]
fn staged_binary_matches_checkout() {
    for format in ["json", "summary"] {
        let expected = report(Path::new(BUILT), &["--format", format, "--threads", "1"]);
        for threads in ["1", "2"] {
            let actual = report(staged(), &["--format", format, "--threads", threads]);
            assert_eq!(actual, expected);
        }
    }
}

#[test]
fn staged_binary_errors() {
    let absent = scratch().join("absent");
    for (root, format, code, prefix) in [
        (absent.as_path(), "json", 1, "veryn:"),
        (Path::new(FIXTURE), "xml", 64, "usage:"),
    ] {
        let output = invoke(staged(), root, &["--format", format]);
        assert_eq!(output.status.code(), Some(code));
        assert!(output.stdout.is_empty());
        assert!(output.stderr.starts_with(prefix.as_bytes()));
    }
}

#[test]
fn staged_binary_preserves_existing_destination() {
    let path = scratch().join("occupied");
    fs::write(&path, b"keep").unwrap();
    let error = stage(Path::new(BUILT), &path).unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::AlreadyExists);
    assert_eq!(fs::read(path).unwrap(), b"keep");
}

#[test]
fn first_commands_after_install() {
    for (doc, heading) in [
        (
            include_str!("../../../docs/install.md"),
            "## Install with cargo",
        ),
        (include_str!("../../../docs/quickstart.md"), "## 1. Install"),
        (
            include_str!("../../../docs/npm.md"),
            "## How the launcher selects a binary",
        ),
    ] {
        let section = doc
            .split_once(heading)
            .unwrap()
            .1
            .split("\n## ")
            .next()
            .unwrap();
        let commands: Vec<_> = section
            .split('`')
            .skip(1)
            .step_by(2)
            .filter_map(|code| code.strip_prefix("veryn "))
            .collect();
        assert_eq!(commands, ["--version", "--help"], "{heading}");
        for flag in commands {
            let out = Command::new(BUILT).arg(flag).output().unwrap();
            assert!(
                out.status.success() && out.stderr.is_empty(),
                "{heading}: {out:?}"
            );
            if flag == "--version" {
                assert_eq!(
                    out.stdout,
                    concat!("veryn ", env!("CARGO_PKG_VERSION"), "\n").as_bytes()
                );
            } else {
                assert!(
                    out.stdout
                        .starts_with(b"veryn. Review your changes locally.")
                );
                let full = Command::new(BUILT).args(["help", "all"]).output().unwrap();
                assert!(full.status.success() && full.stderr.is_empty());
                assert!(full.stdout.starts_with(b"usage: veryn analyze "));
            }
        }
    }
}

#[test]
fn install_doc_commands() {
    let doc = include_str!("../../../docs/install.md");
    for line in [
        "cargo +1.100.1 build --offline --locked -p veryn-cli --bin veryn",
        r#"binary="${CARGO_TARGET_DIR:-target}/debug/veryn""#,
        r#"fixture="$PWD/fixtures/ts/cp01_workspace_family""#,
        "cargo +1.98.0 check --workspace --all-targets --locked --offline",
    ] {
        assert!(doc.lines().any(|s| s == line), "{line}");
    }
    for (flags, oracle) in [
        ("--format json --pretty --threads 1", "expected.json"),
        ("--format summary --threads 2", "expected.summary"),
    ] {
        let line = format!(r#""$binary" analyze "$fixture" {flags}"#);
        assert!(doc.lines().any(|s| s == line), "{line}");
        let args: Vec<_> = flags.split_ascii_whitespace().collect();
        let actual = report(staged(), &args);
        assert_eq!(actual, report(Path::new(BUILT), &args));
        assert_eq!(actual, fs::read(Path::new(FIXTURE).join(oracle)).unwrap());
        if oracle == "expected.json" {
            let json: serde_json::Value = serde_json::from_slice(&actual).unwrap();
            assert_eq!(json["schema"], "veryn.analysis/0");
        }
    }
}
