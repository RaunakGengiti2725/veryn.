#![cfg(unix)]

use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use serde_json::Value;

const TARGETS: [(&str, &str); 4] = [
    ("aarch64-apple-darwin", "veryn-darwin-arm64"),
    ("x86_64-apple-darwin", "veryn-darwin-x64"),
    ("x86_64-unknown-linux-gnu", "veryn-linux-x64-gnu"),
    ("aarch64-unknown-linux-gnu", "veryn-linux-arm64-gnu"),
];

fn success(out: Output) -> Vec<u8> {
    assert!(out.status.success(), "{out:?}");
    out.stdout
}

struct Fixture(PathBuf);

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

impl Fixture {
    fn new(version: &str) -> Self {
        let dir = success(
            Command::new("mktemp")
                .args([
                    "-d",
                    &format!("{}/npm stage.XXXXXXXX", std::env::temp_dir().display()),
                ])
                .output()
                .unwrap(),
        );
        let fixture = Self(String::from_utf8(dir).unwrap().trim_end().into());
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
        success(
            Command::new("cp")
                .arg("-R")
                .arg(root.join("npm"))
                .arg(&fixture.0)
                .output()
                .unwrap(),
        );
        let dist = fixture.0.join("dist");
        fs::create_dir(&dist).unwrap();
        for (target, _) in TARGETS {
            let archive = format!("veryn-{version}-{target}.tar.gz");
            fs::write(
                dist.join("veryn"),
                format!("#!/bin/sh\necho 'stub {target}'\n"),
            )
            .unwrap();
            fs::write(dist.join("extra"), "not a binary").unwrap();
            success(
                Command::new("tar")
                    .current_dir(&dist)
                    .args(["-czf", &archive, "veryn", "extra"])
                    .output()
                    .unwrap(),
            );
            Self::write_checksum(&dist, &archive);
        }
        fixture
    }

    fn write_checksum(dist: &Path, archive: &str) {
        let checksum = success(Command::new("bash").current_dir(dist).args(["-c", "if command -v shasum >/dev/null; then shasum -a 256 \"$1\"; else sha256sum \"$1\"; fi", "sum", archive]).output().unwrap());
        fs::write(dist.join(format!("{archive}.sha256")), checksum).unwrap();
    }

    fn stage(&self, version: &str) -> Output {
        Command::new("bash")
            .current_dir(&self.0)
            .args(["npm/stage.sh", "dist", "npm", version])
            .output()
            .unwrap()
    }

    fn binary(&self, package: &str) -> PathBuf {
        self.0.join("npm/platforms").join(package).join("bin/veryn")
    }

    fn rejected(&self, target: &str, package: &str) {
        let out = self.stage("dev");
        assert!(!out.status.success(), "{out:?}");
        assert!(
            String::from_utf8_lossy(&out.stderr).contains(target),
            "{out:?}"
        );
        assert!(!self.binary(package).exists());
    }
}

#[test]
fn stage_places_each_binary_with_mode_755() {
    let f = Fixture::new("dev");
    success(f.stage("dev"));
    for (target, package) in TARGETS {
        let bin = f.binary(package);
        assert_eq!(bin.metadata().unwrap().permissions().mode() & 0o7777, 0o755);
        assert!(!bin.with_file_name("extra").exists());
        assert_eq!(
            success(Command::new(bin).output().unwrap()),
            format!("stub {target}\n").as_bytes()
        );
    }
}

#[test]
fn stage_rejects_archive_without_regular_veryn() {
    let target = TARGETS[0].0;
    let archive = format!("veryn-dev-{target}.tar.gz");
    for member in ["veryn", "extra"] {
        let f = Fixture::new("dev");
        let dist = f.0.join("dist");
        let outside = f.0.join("outside");
        fs::rename(dist.join("veryn"), &outside).unwrap();
        fs::set_permissions(&outside, fs::Permissions::from_mode(0o600)).unwrap();
        symlink(&outside, dist.join("veryn")).unwrap();
        success(
            Command::new("tar")
                .current_dir(&dist)
                .args(["-czf", &archive, member])
                .output()
                .unwrap(),
        );
        Fixture::write_checksum(&dist, &archive);
        let out = f.stage("dev");
        assert_eq!(
            outside.metadata().unwrap().permissions().mode() & 0o7777,
            0o600
        );
        assert!(!out.status.success(), "{member}: {out:?}");
        let error = String::from_utf8_lossy(&out.stderr);
        assert!(error.contains(target), "{member}: {error}");
    }
}

#[test]
fn stage_rejects_checksum_mismatch_before_extracting() {
    let (target, package) = TARGETS[0];
    let f = Fixture::new("dev");
    let archive = f.0.join(format!("dist/veryn-dev-{target}.tar.gz"));
    let manifest = archive.with_extension("gz.sha256");
    let other = f.0.join(format!("dist/veryn-dev-{}.tar.gz", TARGETS[1].0));
    let original = fs::read_to_string(&manifest).unwrap();
    let wrong = fs::read_to_string(other.with_extension("gz.sha256")).unwrap();
    for invalid in [wrong, original.repeat(2), original.replace("  ", " *")] {
        fs::write(&manifest, invalid).unwrap();
        f.rejected(target, package);
    }
    fs::write(manifest, original).unwrap();
    // Keep the replacement extractable so the test detects premature extraction.
    fs::copy(other, archive).unwrap();
    f.rejected(target, package);
}

#[test]
fn stage_rejects_missing_archive_or_checksum() {
    for (target, package) in TARGETS {
        for suffix in ["", ".sha256"] {
            let f = Fixture::new("dev");
            let file = f.0.join(format!("dist/veryn-dev-{target}.tar.gz{suffix}"));
            fs::rename(file, f.0.join("withheld")).unwrap();
            f.rejected(target, package);
        }
    }
}

#[test]
fn stage_rejects_unsafe_version() {
    let f = Fixture::new("dev");
    for version in ["", "*", "v1 0", "../x", "-v1", ".dev", "v1+2"] {
        let out = f.stage(version);
        assert!(!out.status.success());
        let error = String::from_utf8_lossy(&out.stderr);
        assert!(
            error.contains("invalid version") && error.contains(TARGETS[0].0),
            "{error}"
        );
    }
    success(f.stage("dev"));
    success(Fixture::new("v0.1.0").stage("v0.1.0"));
}

fn job() -> &'static str {
    include_str!("../../../.github/workflows/release.yml")
        .split_once("\n  npm-pack:\n")
        .unwrap()
        .1
        .split_once("\n  publish:\n")
        .unwrap()
        .0
}

fn unpublished(text: &str) {
    for forbidden in [
        "npm publish",
        "npm login",
        "npm adduser",
        "--registry",
        "NODE_AUTH_TOKEN",
        "NPM_TOKEN",
        "registry-url",
        "curl",
        "wget",
    ] {
        assert!(!text.contains(forbidden), "{forbidden}");
    }
}

#[test]
fn release_npm_job_is_unpublished_and_read_only() {
    let job = job();
    unpublished(job);
    assert!(job.contains("    permissions:\n      contents: read\n"));
    assert!(job.contains("    needs: build\n"));
    assert!(!job.contains(": write"));
    assert_eq!(job.matches("run:").count(), 1);
    let body = job
        .split_once("shell: bash\n        run: |\n")
        .unwrap()
        .1
        .split_once("\n      - ")
        .unwrap()
        .0;
    assert!(body.trim_start().starts_with("set -euo pipefail\n"));
    assert!(!body.contains("${{"));
}

#[test]
fn release_npm_job_stages_before_packing() {
    let job = job();
    let stage = job.find("npm/stage.sh dist npm \"$VERSION\"").unwrap();
    let pack = job.find("npm pack").unwrap();
    assert!(stage < pack && pack < job.find("actions/upload-artifact@").unwrap());
    assert!(job.contains("if-no-files-found: error"));
    assert!(job.contains("path: dist\n          pattern: veryn-*\n          merge-multiple: true"));
}

#[test]
fn stage_script_has_no_network_or_publish() {
    unpublished(include_str!("../../../npm/stage.sh"));
}

#[test]
fn npm_pack_dry_run_lists_only_expected_files() {
    let f = Fixture::new("dev");
    success(f.stage("dev"));
    for dir in std::iter::once("veryn".to_owned())
        .chain(TARGETS.map(|(_, name)| format!("platforms/{name}")))
    {
        let output = Command::new("npm")
            .current_dir(f.0.join("npm").join(&dir))
            .env("npm_config_update_notifier", "false")
            .env("npm_config_cache", f.0.join("cache"))
            .args(["pack", "--dry-run", "--json", "--offline"])
            .output();
        if let Err(e) = &output
            && e.kind() == std::io::ErrorKind::NotFound
            && std::env::var("VERYN_SKIP_NODE_TESTS").as_deref() == Ok("1")
        {
            eprintln!("skipped: npm not found");
            return;
        }
        let packs: Value = serde_json::from_slice(&success(output.unwrap())).unwrap();
        assert_eq!(packs.as_array().unwrap().len(), 1);
        let mut files: Vec<_> = packs[0]["files"]
            .as_array()
            .unwrap()
            .iter()
            .map(|file| file["path"].as_str().unwrap())
            .collect();
        files.sort_unstable();
        if dir == "veryn" {
            assert_eq!(files, ["README.md", "bin/veryn.js", "package.json"]);
        } else {
            assert_eq!(files, ["bin/veryn", "package.json"]);
        }
    }
}
