use std::{fs, path::Path};

fn read(path: &str) -> String {
    fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .join(path),
    )
    .unwrap()
}

#[test]
fn deny_config_policy() {
    let text = read("deny.toml");
    let headers: Vec<_> = text
        .lines()
        .map(str::trim)
        .filter(|line| line.starts_with('['))
        .collect();
    assert!(!headers.iter().any(|line| line.starts_with("[[")));
    assert_eq!(
        headers,
        [
            "[graph]",
            "[licenses]",
            "[bans]",
            "[sources]",
            "[advisories]"
        ]
    );
    let section = |name: &str| {
        text.split_once(&format!("[{name}]\n"))
            .unwrap()
            .1
            .split("\n[")
            .next()
            .unwrap()
    };
    for (name, expected) in [
        ("graph", &["all-features"][..]),
        ("licenses", &["allow", "confidence-threshold", "version"]),
        (
            "bans",
            &["allow-wildcard-paths", "multiple-versions", "wildcards"],
        ),
        (
            "sources",
            &[
                "allow-git",
                "allow-registry",
                "unknown-git",
                "unknown-registry",
            ],
        ),
        ("advisories", &["ignore", "version"]),
    ] {
        let mut keys = Vec::new();
        let mut in_array = false;
        for line in section(name).lines().map(str::trim) {
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            if in_array {
                in_array = line != "]";
                continue;
            }
            let (key, value) = line.split_once(" = ").unwrap();
            keys.push(key);
            in_array = value == "[";
        }
        assert!(!in_array, "Unclosed array in [{name}]");
        keys.sort_unstable();
        assert_eq!(keys, expected, "[{name}]");
    }
    for name in ["licenses", "advisories"] {
        assert!(
            section(name).lines().any(|line| line == "version = 2"),
            "[{name}]"
        );
    }
    for rule in [
        "multiple-versions = \"warn\"",
        "allow-wildcard-paths = true",
    ] {
        assert!(section("bans").lines().any(|line| line == rule), "{rule}");
    }
    let licenses = section("licenses");
    let mut allowed = licenses
        .split_once("allow = [")
        .unwrap()
        .1
        .split_once(']')
        .unwrap()
        .0
        .split(',')
        .map(str::trim)
        .filter(|item| !item.is_empty())
        .map(|item| item.strip_prefix('"').unwrap().strip_suffix('"').unwrap())
        .collect::<Vec<_>>();
    allowed.sort_unstable();
    assert_eq!(
        allowed,
        [
            "Apache-2.0",
            "Apache-2.0 WITH LLVM-exception",
            "CC0-1.0",
            "ISC",
            "MIT",
            "MIT-0",
            "Unicode-3.0",
            "Unlicense",
            "Zlib",
        ]
    );
    assert!(
        licenses
            .lines()
            .any(|line| line == "confidence-threshold = 0.93")
    );
    for rule in [
        "unknown-registry = \"deny\"",
        "unknown-git = \"deny\"",
        "allow-registry = [\"https://github.com/rust-lang/crates.io-index\"]",
        "allow-git = []",
    ] {
        assert!(
            section("sources").lines().any(|line| line == rule),
            "{rule}"
        );
    }
    assert!(
        section("advisories")
            .lines()
            .any(|line| line == "ignore = []")
    );
    assert!(
        section("bans")
            .lines()
            .any(|line| line == "wildcards = \"deny\"")
    );
    assert!(
        section("graph")
            .lines()
            .any(|line| line == "all-features = true")
    );
}

#[test]
fn deny_workflow_pinned() {
    let text = read(".github/workflows/deny.yml");
    assert!(!text.contains("secrets."));
    assert!(!text.contains("pull_request_target"));
    assert!(!text.contains("continue-on-error"));
    assert!(
        !text
            .lines()
            .map(str::trim)
            .any(|line| line.starts_with("if:") || line.starts_with("- if:"))
    );
    let paths = "    paths: [Cargo.lock, '**/Cargo.toml', deny.toml, .github/workflows/deny.yml]";
    for (line, count) in [
        (paths, 2),
        ("  schedule:", 1),
        ("  workflow_dispatch:", 1),
        ("    timeout-minutes: 20", 2),
        ("    name: cargo-deny policy", 1),
        ("    name: cargo-deny advisories", 1),
    ] {
        assert_eq!(
            text.lines().filter(|&item| item == line).count(),
            count,
            "{line}"
        );
    }
    assert_eq!(text.matches("permissions:").count(), 1);
    assert_eq!(
        text.split_once("permissions:\n")
            .unwrap()
            .1
            .split_once("\n\n")
            .unwrap()
            .0,
        "  contents: read"
    );
    let ci = read(".github/workflows/ci.yml");
    let checkout = ci
        .lines()
        .find(|line| line.contains("uses: actions/checkout@"))
        .unwrap();
    let actions: Vec<_> = text.lines().filter(|line| line.contains("uses:")).collect();
    assert_eq!(actions, [checkout; 2]);
    assert_eq!(text.matches("persist-credentials: false").count(), 2);
    let install = "- run: cargo +1.100.1 install cargo-deny --locked --version 0.22.3";
    let commands: Vec<_> = text
        .lines()
        .map(str::trim)
        .filter(|line| line.contains("cargo "))
        .collect();
    assert_eq!(
        commands,
        [
            install,
            "- run: cargo +1.100.1 deny --locked check licenses bans sources",
            install,
            "- run: cargo +1.100.1 deny check advisories",
        ]
    );
}
