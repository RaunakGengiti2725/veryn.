use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

const TARGETS: [(&str, &str, &str, &str); 4] = [
    (
        "aarch64-apple-darwin",
        "veryn-darwin-arm64",
        "darwin",
        "arm64",
    ),
    ("x86_64-apple-darwin", "veryn-darwin-x64", "darwin", "x64"),
    (
        "x86_64-unknown-linux-gnu",
        "veryn-linux-x64-gnu",
        "linux",
        "x64",
    ),
    (
        "aarch64-unknown-linux-gnu",
        "veryn-linux-arm64-gnu",
        "linux",
        "arm64",
    ),
];

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn npm() -> PathBuf {
    root().join("npm")
}

fn render(cargo: &str) -> Vec<(String, String)> {
    let package = cargo.split_once("[workspace.package]").unwrap().1;
    let field = |key: &str| {
        package
            .lines()
            .map(str::trim)
            .take_while(|s| !s.starts_with('['))
            .find_map(|line| {
                let (name, value) = line.split_once('=')?;
                (name.trim() == key).then(|| serde_json::from_str::<String>(value.trim()).unwrap())
            })
    };
    let version = field("version").unwrap();
    let mut base =
        json!({"private": true, "version": version, "license": field("license").unwrap()});
    if let Some(repository) = field("repository") {
        base["repository"] = json!(repository);
    }
    let bytes = |value: Value| serde_json::to_string_pretty(&value).unwrap() + "\n";
    let mut main = base.clone();
    main["name"] = json!("veryn");
    main["bin"] = json!({"veryn": "bin/veryn.js"});
    let mut manifests = Vec::new();
    for (_, name, os, cpu) in TARGETS {
        main["optionalDependencies"][name] = json!(version);
        let mut platform = base.clone();
        platform["name"] = json!(name);
        platform["os"] = json!([os]);
        platform["cpu"] = json!([cpu]);
        platform["files"] = json!(["bin/veryn"]);
        manifests.push((format!("platforms/{name}/package.json"), bytes(platform)));
    }
    manifests.push(("veryn/package.json".into(), bytes(main)));
    manifests
}

#[test]
fn npm_packages_match_cargo_metadata() {
    let cargo = fs::read_to_string(root().join("Cargo.toml")).unwrap();
    for (relative, expected) in render(&cargo) {
        let path = npm().join(&relative);
        if std::env::var("VERYN_BLESS_NPM").as_deref() == Ok("1") {
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, &expected).unwrap();
        }
        assert_eq!(fs::read_to_string(path).unwrap(), expected, "{relative}");
    }
}

fn manifest(path: &Path) -> Value {
    serde_json::from_slice(&fs::read(path).unwrap_or_else(|e| panic!("{}: {e}", path.display())))
        .unwrap()
}

fn check_tree(dir: &Path, check: &impl Fn(&Path)) {
    for entry in fs::read_dir(dir).unwrap() {
        let entry = entry.unwrap();
        let path = entry.path();
        check(&path);
        if entry.file_type().unwrap().is_dir() {
            check_tree(&path, check);
        }
    }
}

#[test]
fn npm_packages_have_no_install_scripts() {
    check_tree(&npm(), &|path| {
        let name = path.file_name().unwrap().to_str().unwrap();
        assert!(
            !matches!(name, ".npmrc" | "binding.gyp" | "install.js"),
            "{}",
            path.display()
        );
        if name == "package.json" {
            assert!(
                manifest(path).get("scripts").is_none(),
                "{}",
                path.display()
            );
        }
    });
}

#[test]
fn npm_packages_stay_private() {
    check_tree(&npm(), &|path| {
        if path.ends_with("package.json") {
            assert_eq!(manifest(path)["private"], true, "{}", path.display());
        }
    });
}

#[test]
fn npm_platform_matrix_matches_release_targets() {
    let workflow = fs::read_to_string(root().join(".github/workflows/release.yml")).unwrap();
    let mut targets: Vec<_> = workflow
        .lines()
        .filter_map(|line| line.trim().strip_prefix("- target: "))
        .collect();
    targets.sort_unstable();
    let mut expected = TARGETS.map(|t| t.0);
    expected.sort_unstable();
    assert_eq!(targets, expected);
    let main = manifest(&npm().join("veryn/package.json"));
    let deps = main["optionalDependencies"].as_object().unwrap();
    assert_eq!(deps.len(), TARGETS.len());
    let platforms = npm().join("platforms");
    let mut names: BTreeSet<_> = fs::read_dir(&platforms)
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    for (_, name, os, cpu) in TARGETS {
        assert!(names.remove(std::ffi::OsStr::new(name)), "{name}");
        let package = manifest(&platforms.join(name).join("package.json"));
        assert_eq!(package["name"], name);
        assert_eq!(package["os"], json!([os]));
        assert_eq!(package["cpu"], json!([cpu]));
        assert_eq!(deps[name], package["version"]);
    }
    assert!(names.is_empty());
}

#[test]
fn npm_launcher_has_no_network_or_env() {
    let launcher = fs::read_to_string(npm().join("veryn/bin/veryn.js")).unwrap();
    let compact: String = launcher.split_whitespace().collect();
    for forbidden in [
        "http",
        "https",
        "net",
        "dns",
        "fetch",
        "tls",
        "dgram",
        "process.env",
        "exec(",
        "execSync",
        "shell:",
    ] {
        assert!(!compact.contains(forbidden), "{forbidden}");
    }
}

#[cfg(unix)]
mod launcher {
    use super::*;
    use std::os::unix::fs::PermissionsExt;
    use std::process::{Command, Output};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::SystemTime;

    fn fixture_dir() -> PathBuf {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let stamp = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        std::env::temp_dir().join(format!("veryn-npm-{}-{n}-{stamp}", std::process::id()))
    }

    struct Fixture {
        dir: PathBuf,
        name: String,
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.dir);
        }
    }

    impl Fixture {
        fn new() -> Option<Self> {
            let output = Command::new("node")
                .args(["-p", "process.platform + '-' + process.arch"])
                .output();
            if matches!(&output, Err(e) if e.kind() == std::io::ErrorKind::NotFound) {
                assert_eq!(
                    std::env::var("VERYN_SKIP_NODE_TESTS").as_deref(),
                    Ok("1"),
                    "node not found"
                );
                eprintln!("skipped: node not found");
                return None;
            }
            let output = output.unwrap();
            assert!(output.status.success());
            let host = String::from_utf8(output.stdout).unwrap();
            let (_, name, _, _) = TARGETS
                .iter()
                .find(|(_, _, os, cpu)| format!("{os}-{cpu}") == host.trim())
                .expect("unsupported Node host");
            let dir = fixture_dir();
            fs::create_dir(&dir).unwrap();
            fs::copy(npm().join("veryn/bin/veryn.js"), dir.join("veryn.js")).unwrap();
            Some(Self {
                dir,
                name: name.to_string(),
            })
        }

        fn package(&self) -> PathBuf {
            let dir = self.dir.join("node_modules").join(&self.name);
            fs::create_dir_all(dir.join("bin")).unwrap();
            fs::copy(
                npm()
                    .join("platforms")
                    .join(&self.name)
                    .join("package.json"),
                dir.join("package.json"),
            )
            .unwrap();
            dir.join("bin/veryn")
        }

        fn stub(&self, script: &str, mode: u32) {
            let binary = self.package();
            fs::write(&binary, format!("#!/bin/sh\n{script}\n")).unwrap();
            fs::set_permissions(binary, fs::Permissions::from_mode(mode)).unwrap();
        }

        fn run(&self, args: &[&str]) -> Output {
            Command::new("node")
                .current_dir(&self.dir)
                .arg("veryn.js")
                .args(args)
                .output()
                .unwrap()
        }

        fn fails(&self, reason: &str) {
            let output = self.run(&[]);
            let stderr = String::from_utf8(output.stderr).unwrap();
            assert_eq!(output.status.code(), Some(1), "{stderr}");
            assert!(
                stderr.contains(&self.name) && stderr.contains(reason),
                "{stderr}"
            );
        }
    }

    #[test]
    fn npm_launcher_fixture_dir_names_are_unique() {
        let names: BTreeSet<PathBuf> = (0..1000).map(|_| fixture_dir()).collect();
        assert_eq!(names.len(), 1000);
    }

    #[test]
    fn npm_launcher_fixtures_use_distinct_dirs() {
        let Some(a) = Fixture::new() else { return };
        let Some(b) = Fixture::new() else { return };
        assert_ne!(a.dir, b.dir);
        assert!(a.dir.join("veryn.js").is_file());
        assert!(b.dir.join("veryn.js").is_file());
    }

    #[test]
    fn npm_launcher_propagates_args_and_exit() {
        let Some(f) = Fixture::new() else { return };
        f.stub("printf '%s\\n' \"$@\"\nexit 3", 0o755);
        let output = f.run(&["analyze", "a b", "--format", "json"]);
        assert_eq!(output.status.code(), Some(3), "{output:?}");
        assert_eq!(output.stdout, b"analyze\na b\n--format\njson\n");
    }

    #[test]
    fn npm_launcher_rejects_unsupported_platform() {
        let Some(f) = Fixture::new() else { return };
        f.fails("missing");
        for (os, arch, package, reason) in [
            ("linux", "x64", "veryn-linux-x64-gnu", "musl"),
            ("darwin", "ia32", "veryn-darwin-ia32", "unsupported"),
            ("win32", "arm64", "veryn-win32-arm64", "unsupported"),
        ] {
            let output = Command::new("node")
                .current_dir(&f.dir)
                .args([
                    "-e",
                    r#"
                    Object.defineProperties(process, {
                        platform: {value: process.argv[1]},
                        arch: {value: process.argv[2]},
                        report: {value: {getReport: () => ({header: {}})}}
                    });
                    require('./veryn.js');
                "#,
                    os,
                    arch,
                ])
                .output()
                .unwrap();
            let stderr = String::from_utf8(output.stderr).unwrap();
            assert_eq!(output.status.code(), Some(1), "{stderr}");
            assert!(
                stderr.contains(package) && stderr.contains(reason),
                "{stderr}"
            );
        }
    }

    #[test]
    fn npm_launcher_fails_when_binary_cannot_run() {
        let Some(f) = Fixture::new() else { return };
        f.package();
        f.fails("missing");
        f.stub("exit 0", 0o644);
        f.fails("EACCES");
    }

    #[test]
    fn npm_launcher_reports_signal_exit() {
        let Some(f) = Fixture::new() else { return };
        f.stub("kill -TERM $$", 0o755);
        f.fails("SIGTERM");
    }

    #[test]
    fn npm_launcher_excludes_env_before_glibc_report() {
        let Some(f) = Fixture::new() else { return };
        let output = Command::new("node")
            .current_dir(&f.dir)
            .args([
                "-e",
                r#"
                Object.defineProperties(process, {
                    platform: {value: "linux"},
                    arch: {value: "x64"},
                    report: {value: {
                        excludeEnv: false,
                        getReport() {
                            return {header: this.excludeEnv === true ? {glibcVersionRuntime: "2.35"} : {}};
                        }
                    }}
                });
                require('./veryn.js');
                "#,
            ])
            .output()
            .unwrap();
        let stderr = String::from_utf8(output.stderr).unwrap();
        assert_eq!(output.status.code(), Some(1), "{stderr}");
        assert!(
            stderr.contains("veryn-linux-x64-gnu")
                && stderr.contains("missing")
                && !stderr.contains("musl"),
            "{stderr}"
        );
    }
}
