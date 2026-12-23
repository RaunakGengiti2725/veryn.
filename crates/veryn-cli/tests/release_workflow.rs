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

#[test]
fn preview_tag_matches_the_binary_and_only_stages_release_archives() {
    let text = workflow();
    let tag = format!("v{}", env!("CARGO_PKG_VERSION"));
    assert_eq!(tag, "v1.0.0-preview.1");
    for (manifest, guide) in [
        ("action/action.yml", "docs/ci.md"),
        ("action/comment/action.yml", "action/README.md"),
    ] {
        assert!(read(guide).contains(&format!("          version: {tag}\n")));
        assert!(read(manifest).contains(&format!("description: Release tag, such as {tag}.")));
    }
    assert_eq!(text.matches("RELEASE_TAG:").count(), 1);
    assert!(text.contains(&format!("\n  RELEASE_TAG: {tag}\n")));
    let (_, publish) = text.split_once("\n  publish:\n").unwrap();
    assert!(publish.contains("\n    needs: [smoke, first-map]\n"));
    assert!(publish.contains(r#"[[ "$GITHUB_REF_NAME" == "$RELEASE_TAG" ]] || exit 1"#));
    assert!(publish.contains(r#"files+=("$dir/$archive" "$dir/$archive.sha256")"#));
    assert_eq!(text.matches("gh release ").count(), 1);
    assert!(!text.contains("npm publish"));
    assert!(!text.contains("brew "));
    assert!(text.contains("  npm-pack:\n    if: github.ref_type != 'tag'\n"));
}

#[test]
fn fresh_runners_smoke_every_download_before_drafting() {
    let text = workflow();
    let smoke = text
        .split_once("\n  smoke:\n")
        .unwrap()
        .1
        .split_once("\n  npm-pack:\n")
        .unwrap()
        .0;
    assert!(smoke.starts_with("    needs: build\n"));
    assert!(!smoke.contains("continue-on-error"));
    assert!(!smoke.contains("if:"));
    assert!(!smoke.contains("cargo "));
    let mut checked = smoke
        .lines()
        .filter_map(|line| line.strip_prefix("            target: "))
        .collect::<Vec<_>>();
    checked.sort_unstable();
    let mut expected = TARGETS;
    expected.sort_unstable();
    assert_eq!(checked, expected);

    let mut remaining = smoke;
    for step in [
        "actions/download-artifact@",
        "name: veryn-${{ matrix.target }}",
        "set -euo pipefail",
        r#"archive="veryn-$RELEASE_TAG-$TARGET.tar.gz""#,
        r#"cmp - "$archive.sha256""#,
        r#"tar -xzf "$archive" -C "$clean""#,
        r#"cd "$clean""#,
        "*) exit 1 ;;",
        "version=$(./veryn --version)",
        r#"[[ "$version" == "veryn ${RELEASE_TAG#v}" ]] || exit 1"#,
        r#"./veryn analyze "$fixture" --format json --pretty --threads 1 > actual.json"#,
        r#"cmp "$fixture/expected.json" actual.json"#,
    ] {
        remaining = remaining
            .split_once(step)
            .unwrap_or_else(|| panic!("missing {step}"))
            .1;
    }
}

#[test]
fn first_map_checks_local_archives_on_native_runners() {
    let text = workflow();
    let job = text
        .split_once("\n  first-map:\n")
        .unwrap()
        .1
        .split_once("\n  smoke:\n")
        .unwrap()
        .0;
    for forbidden in [
        "continue-on-error",
        "if:",
        "permissions:",
        "merge-multiple: true",
        "github.token",
    ] {
        assert!(!job.contains(forbidden), "{forbidden}");
    }
    for line in [
        "    needs: build",
        "      fail-fast: false",
        "    runs-on: ${{ matrix.runner }}",
        "    timeout-minutes: 10",
        "      TARGET: ${{ matrix.target }}",
        "          persist-credentials: false",
        "          pattern: veryn-*",
        "          path: dist",
        "          set -euo pipefail",
    ] {
        assert!(job.lines().any(|s| s == line), "missing {line}");
    }
    let matrix = job
        .split_once("        include:\n")
        .unwrap()
        .1
        .split_once("    runs-on:")
        .unwrap()
        .0;
    let expected: String = ["ubuntu-24.04", "ubuntu-24.04-arm", "macos-latest"]
        .into_iter()
        .zip(TARGETS)
        .map(|(runner, target)| {
            format!("          - runner: {runner}\n            target: {target}\n")
        })
        .collect();
    assert_eq!(matrix, expected);
    let actions = |s: &str| s.trim().strip_prefix("- uses: ").map(String::from);
    let actual: Vec<_> = job.lines().filter_map(actions).collect();
    let smoke = text
        .split_once("\n  smoke:\n")
        .unwrap()
        .1
        .split_once("\n  npm-pack:\n")
        .unwrap()
        .0;
    assert_eq!(actual.len(), 2);
    assert_eq!(
        actual,
        smoke.lines().filter_map(actions).collect::<Vec<_>>()
    );
    assert!(actual[0].starts_with("actions/checkout@"));
    assert!(actual[1].starts_with("actions/download-artifact@"));
    let mut rest = job;
    for step in [
        r#"python3 -I scripts/pin-installer.py "$RELEASE_TAG" dist > "$installer""#,
        r#"python3 -I tests/first_map.py "$installer" "$archive""#,
        "--installer-sha",
        "--archive-sha",
        "--binary-sha",
        "--root",
    ] {
        rest = rest
            .split_once(step)
            .unwrap_or_else(|| panic!("missing {step}"))
            .1;
    }
}

#[test]
fn linux_builds_check_the_glibc_floor_before_packaging() {
    let release = workflow();
    let build = release.split_once("\n  first-map:\n").unwrap().0;
    let smoke = release.split_once("\n  smoke:\n").unwrap().1;
    for (target, runner) in TARGETS.iter().zip(["ubuntu-22.04", "ubuntu-22.04-arm"]) {
        assert!(build.contains(&format!(
            "- target: {target}\n            runner: {runner}\n"
        )));
        let newer = runner.replace("22.04", "24.04");
        assert!(smoke.contains(&format!(
            "- runner: {newer}\n            target: {target}\n"
        )));
    }
    assert!(!release.contains("debian:12"));
    assert!(!build.contains("continue-on-error"));
    assert!(!build.contains("--ld-path"));
    assert!(!build.contains("tomllib"));
    let (before, _) = build
        .split_once("Package binary and compute SHA-256")
        .unwrap();
    let (_, after_build) = before
        .split_once(r#"cargo +1.100.1 build --release --locked -p veryn-cli --bin veryn --target "$TARGET""#)
        .unwrap();
    let (_, guard) = after_build
        .split_once("if: endsWith(matrix.target, '-unknown-linux-gnu')")
        .unwrap();
    assert!(guard.contains("set -euo pipefail"));
    assert!(guard.contains("LC_ALL=C readelf -VW \"target/$TARGET/release/veryn\" |\n            python3 -I tests/installer.py --check-glibc"));
    for path in ["docs/install.md", "docs/npm.md", "docs/release-notes.md"] {
        assert!(
            read(path).contains("Linux requires glibc 2.34 or newer"),
            "{path}"
        );
    }
}

#[test]
fn both_linux_builds_start_quietly_on_debian() {
    let ci = read(".github/workflows/ci.yml");
    let debian = ci.split_once("\n  first-map-linux:\n").unwrap().1;
    assert!(!debian.contains("continue-on-error"));
    assert!(!debian.contains("tomllib"));
    assert!(!debian.contains("--ld-path"));
    for (arch, runner, target, platform) in [
        ("ARM64", "ubuntu-22.04-arm", TARGETS[1], "linux/arm64"),
        ("x86_64", "ubuntu-22.04", TARGETS[0], "linux/amd64"),
    ] {
        assert!(debian.contains(&format!(
            "- name: Linux {arch} on Debian 12\n            runner: {runner}\n            target: {target}\n            platform: {platform}\n"
        )));
    }
    let mut rest = debian;
    for step in [
        "name: ${{ matrix.name }}",
        "runs-on: ${{ matrix.runner }}",
        "TARGET: ${{ matrix.target }}",
        "PLATFORM: ${{ matrix.platform }}",
        r#"cargo +1.100.1 build --release --locked -p veryn-cli --bin veryn --target "$TARGET""#,
        "set -euo pipefail",
        r#"docker pull --platform "$PLATFORM" debian:12"#,
        r#"docker run --rm --network none --read-only --platform "$PLATFORM""#,
        r#"-w /work debian:12"#,
        r#"actual=$(./veryn --version)"#,
        r#"test "$actual" = "veryn $1""#,
        r#"exec ./veryn analyze "$2" --format json --pretty --threads 1"#,
        r#"> actual.json 2> actual.stderr || status=$?"#,
        "cat actual.stderr >&2",
        r#"test "$status" -eq 0"#,
        "test ! -s actual.stderr",
        r#"cmp "$fixture/expected.json" actual.json"#,
    ] {
        rest = rest
            .split_once(step)
            .unwrap_or_else(|| panic!("missing {step}"))
            .1;
    }
}
