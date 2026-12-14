use std::fs;
use std::path::Path;

const TARGETS: [&str; 4] = [
    "x86_64-unknown-linux-gnu",
    "aarch64-unknown-linux-gnu",
    "aarch64-apple-darwin",
    "x86_64-apple-darwin",
];

fn read(path: &str) -> String {
    fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .join(path),
    )
    .unwrap()
}

fn workflow() -> String {
    read(".github/workflows/release.yml")
}

#[test]
fn release_workflow_triggers_and_permissions() {
    let text = workflow();
    let (header, jobs) = text.split_once("\njobs:\n").unwrap();
    assert_eq!(text.matches("\non:").count(), 1);
    assert_eq!(
        header
            .split_once("\non:\n")
            .unwrap()
            .1
            .split_once("\nconcurrency:")
            .unwrap()
            .0,
        "  push:\n    tags: ['v*']\n  workflow_dispatch:\n  pull_request:\n    paths: ['.github/workflows/release.yml']\n\npermissions:\n  contents: read\n"
    );
    assert!(!text.contains("pull_request_target"));
    let (_, publish) = jobs.split_once("\n  publish:\n").unwrap();
    assert!(publish.starts_with(
        "    if: github.event_name == 'push' && startsWith(github.ref, 'refs/tags/v')\n"
    ));
    assert!(publish.contains("\n    permissions:\n      contents: write\n"));
    assert_eq!(text.matches("permissions:").count(), 3);
    assert_eq!(text.matches("contents: read").count(), 2);
    assert_eq!(text.matches("contents: write").count(), 1);
}

#[test]
fn release_workflow_builds_locked_pinned() {
    const UNPINNED: &[&str] = &[];
    let text = workflow();
    let ci = read(".github/workflows/ci.yml");
    let checkout = ci
        .lines()
        .find(|s| s.contains("actions/checkout@"))
        .unwrap();
    assert!(text.lines().any(|line| line == checkout));
    assert!(text.contains("persist-credentials: false"));
    assert!(
        text.contains("cargo +1.100.1 build --release --locked -p veryn-cli --bin veryn --target")
    );
    for target in TARGETS {
        assert!(text.contains(&format!("- target: {target}\n")));
    }
    for line in text.lines() {
        if let Some((_, command)) = line.split_once("cargo ") {
            assert!(command.starts_with("+1.100.1 "), "{line}");
            assert!(
                command.split_whitespace().any(|arg| arg == "--locked"),
                "{line}"
            );
        }
        if let Some((_, action)) = line.split_once("uses:") {
            let action = action.trim();
            if !UNPINNED.contains(&action) {
                let (reference, version) = action.split_once(" # v").expect(action);
                let (_, sha) = reference.rsplit_once('@').unwrap();
                assert!(
                    !version.is_empty()
                        && sha.len() == 40
                        && sha.bytes().all(|b| b.is_ascii_hexdigit()),
                    "{line}"
                );
            }
        }
    }
    assert!(text.contains("analyze \"$fixture\" --format json --pretty --threads 1"));
    assert!(text.contains("cmp \"$fixture/expected.json\""));
}

#[test]
fn release_workflow_has_no_remote_scripts() {
    let text = workflow().to_ascii_lowercase();
    let compact: String = text.split_whitespace().collect();
    for forbidden in [
        "curl",
        "wget",
        "|sh",
        "|bash",
        "secrets.",
        "secrets[",
        "actions/cache@",
    ] {
        assert!(!compact.contains(forbidden), "{forbidden}");
    }
    for action in text.lines().filter_map(|line| line.split_once("uses:")) {
        assert!(matches!(
            action.1.trim().split('@').next(),
            Some("actions/checkout" | "actions/upload-artifact" | "actions/download-artifact")
        ));
    }
}

#[test]
fn install_doc_release_sections() {
    const PREFIX: &str = r#"# Build and run veryn offline

Start at the root of this checkout. You need its `Cargo.lock`, Rust 1.100.1
available through rustup, a native C/C++ toolchain and linker, and the locked
dependencies in Cargo's local cache. This builds from source without a registry
release. It does not bootstrap a new machine or enable hooks.

```sh
cargo +1.100.1 build --offline --locked -p veryn-cli --bin veryn
```

For a native debug build, Cargo puts the executable in `target/debug` or,
if you set `CARGO_TARGET_DIR`, in that directory's `debug` subdirectory.
These POSIX shell commands use the build directly. On Windows the executable
name is `veryn.exe`.

```sh
binary="${CARGO_TARGET_DIR:-target}/debug/veryn"
fixture="$PWD/fixtures/ts/cp01_workspace_family"
"$binary" analyze "$fixture" --format json --pretty --threads 1
"$binary" analyze "$fixture" --format summary --threads 2
```

Compare the `veryn.analysis/0` JSON with `expected.json` in the fixture.
The summary reports three obligations: one established under the model,
one static candidate and one unknown. Exit 0 means the command produced
a report, not that every obligation passed. Exit 64 means incorrect usage,
1 means a runtime error, and 2 is reserved.

To run a separate copy, choose a new empty directory, copy the executable
there with its execute permissions intact and set `binary` to the copy's
absolute path. Keep `fixture` pointed at the checkout. The lockfile pins
dependency versions, not identical binary bytes across hosts.

## Check prerequisites
"#;
    let doc = read("docs/install.md");
    assert!(doc.starts_with(PREFIX));
    let (_, additions) = doc.split_once("\n## Install with cargo\n").unwrap();
    let (cargo, binaries) = additions.split_once("\n## Prebuilt binaries\n").unwrap();
    assert!(
        cargo
            .lines()
            .any(|s| s == "cargo +1.100.1 install --locked --path crates/veryn-cli")
    );
    for phrase in TARGETS
        .into_iter()
        .chain(["shasum -a 256 -c", "sha256sum -c"])
    {
        assert!(binaries.contains(phrase), "{phrase}");
    }
    for claim in ["signed", "notarized", "verified by"] {
        assert!(!doc.to_ascii_lowercase().contains(claim));
    }
}
