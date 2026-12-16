use std::collections::BTreeSet;
use std::fs;
use std::path::Path;
use std::process::Command;

fn read(path: &str) -> String {
    fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .join(path),
    )
    .unwrap()
}

fn action() -> String {
    read("action/action.yml")
}

// Only accept the literal blocks and indentation used by this composite.
fn steps(text: &str) -> Vec<(&str, &str)> {
    let mut blocks = text.split("\n    - name: ");
    assert!(blocks.next().unwrap().ends_with("  steps:"));
    blocks
        .map(|block| {
            let (name, fields) = block.split_once('\n').unwrap();
            assert_eq!(
                fields
                    .lines()
                    .filter(|l| l.trim_start().starts_with("run:"))
                    .count(),
                1
            );
            assert_eq!(
                fields
                    .lines()
                    .filter(|l| l.trim_start().starts_with("shell:"))
                    .collect::<Vec<_>>(),
                ["      shell: bash"]
            );
            let (meta, body) = fields.split_once("      run: |\n").unwrap();
            assert!(body.starts_with("        set -euo pipefail\n"));
            assert!(
                body.lines()
                    .all(|l| l.is_empty() || l.starts_with("        "))
            );
            assert!(!meta.contains("${{") || meta.contains("      env:\n"));
            (name, body)
        })
        .collect()
}

fn script(text: &str, name: &str) -> String {
    let bodies: Vec<_> = steps(text).into_iter().filter(|s| s.0 == name).collect();
    assert_eq!(bodies.len(), 1, "{name}");
    bodies[0]
        .1
        .lines()
        .map(|l| l.strip_prefix("        ").unwrap_or(l))
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn action_is_composite_with_pinned_inputs() {
    let text = action();
    assert!(text.contains("\nruns:\n  using: composite\n"));
    let inputs = text
        .split_once("\ninputs:\n")
        .unwrap()
        .1
        .split_once("\nruns:")
        .unwrap()
        .0;
    for (name, value) in [
        ("version", "required: true"),
        ("path", "default: ."),
        ("format", "default: gcc"),
        ("repository", "default: RaunakGengiti2725/veryn."),
    ] {
        let fields: Vec<_> = inputs
            .split_once(&format!("  {name}:\n"))
            .unwrap()
            .1
            .lines()
            .take_while(|l| l.starts_with("    "))
            .map(str::trim)
            .collect();
        assert!(fields.contains(&value));
        if name == "version" {
            assert!(!fields.iter().any(|l| l.starts_with("default:")));
        }
    }
    assert_eq!(
        steps(&text).iter().map(|s| s.0).collect::<Vec<_>>(),
        [
            "version", "format", "target", "download", "verify", "extract", "analyze"
        ]
    );
}

#[test]
fn action_maps_exactly_the_release_targets() {
    let release = read(".github/workflows/release.yml");
    let targets: BTreeSet<_> = release
        .lines()
        .filter_map(|l| l.trim().strip_prefix("- target: "))
        .collect();
    let body = script(&action(), "target");
    let mapped: BTreeSet<_> = body
        .lines()
        .filter_map(|l| l.split_once(") target="))
        .map(|(_, v)| v.strip_suffix(" ;;").unwrap())
        .collect();
    assert_eq!(targets.len(), 4);
    assert_eq!(mapped, targets);
}

#[test]
fn action_target_mapping_script_runs() {
    let body = script(&action(), "target");
    let dir = std::env::temp_dir().join(format!("veryn-action-{}", std::process::id()));
    for (os, arch, target) in [
        ("Linux", "X64", "x86_64-unknown-linux-gnu"),
        ("Linux", "ARM64", "aarch64-unknown-linux-gnu"),
        ("macOS", "ARM64", "aarch64-apple-darwin"),
        ("macOS", "X64", "x86_64-apple-darwin"),
        ("Windows", "X64", ""),
        ("Linux", "ARM", ""),
    ] {
        fs::create_dir(&dir).unwrap();
        let file = dir.join("output");
        fs::write(&file, "").unwrap();
        let out = Command::new("bash")
            .args(["-c", &body])
            .env("RUNNER_OS", os)
            .env("RUNNER_ARCH", arch)
            .env("GITHUB_OUTPUT", &file)
            .output()
            .unwrap();
        let line = fs::read_to_string(&file).unwrap();
        fs::remove_file(file).unwrap();
        fs::remove_dir(&dir).unwrap();
        if target.is_empty() {
            assert_eq!(out.status.code(), Some(1));
            assert_eq!(
                out.stderr,
                format!("veryn action: unsupported runner {os}/{arch}\n").as_bytes()
            );
            assert!(line.is_empty());
        } else {
            assert!(out.status.success());
            assert_eq!(line, format!("target={target}\n"));
        }
    }
}

#[test]
fn action_verifies_checksum_before_extracting() {
    let text = action();
    let verify = script(&text, "verify");
    let cd = verify.find("cd \"$RUNNER_TEMP/veryn\"").unwrap();
    for command in ["shasum -a 256 -c", "sha256sum -c"] {
        assert!(cd < verify.find(command).unwrap());
        assert!(text.find(command).unwrap() < text.find("tar -xzf").unwrap());
    }
    assert!(script(&text,"download").contains(r#"gh release download "$VERSION" --repo "$REPOSITORY" --pattern "veryn-$VERSION-$TARGET.tar.gz" --pattern "veryn-$VERSION-$TARGET.tar.gz.sha256" --dir "$RUNNER_TEMP/veryn""#));
}

#[test]
fn action_inputs_reach_shell_only_through_env() {
    let text = action();
    for (_, body) in steps(&text) {
        assert!(!body.contains("${{"));
    }
    let mut env = false;
    let mut values = BTreeSet::new();
    for line in text.lines() {
        if !line.starts_with("        ") {
            env = line == "      env:";
        }
        if line.contains("${{") {
            assert!(env, "{line}");
            values.insert(line.trim());
        }
    }
    for binding in [
        "VERSION: ${{ inputs.version }}",
        "REPOSITORY: ${{ inputs.repository }}",
        "FORMAT: ${{ inputs.format }}",
        "INPUT_PATH: ${{ inputs.path }}",
        "TARGET: ${{ steps.target.outputs.target }}",
        "GH_TOKEN: ${{ github.token }}",
    ] {
        assert!(values.contains(binding), "{binding}");
    }
}

#[test]
fn action_has_no_remote_scripts_or_privilege() {
    let text = action();
    for token in [
        "curl",
        "wget",
        "| sh",
        "| bash",
        "sudo",
        "continue-on-error",
        "|| true",
        "uses:",
    ] {
        assert!(!text.contains(token), "{token}");
    }
}

#[test]
fn action_propagates_verdict_exit() {
    let text = action();
    let (name, body) = *steps(&text).last().unwrap();
    assert_eq!(name, "analyze");
    assert_eq!(
        body.trim().lines().last().unwrap().trim(),
        r#""$RUNNER_TEMP/veryn/veryn" analyze "$INPUT_PATH" --format "$FORMAT""#
    );
}

fn validate(step: &str, variable: &str, valid: &[&str], invalid: &[&str], diagnostic: &str) {
    let body = script(&action(), step);
    for input in valid.iter().chain(invalid) {
        let out = Command::new("bash")
            .args(["-c", &body])
            .env(variable, input)
            .output()
            .unwrap();
        if valid.contains(input) {
            assert!(out.status.success(), "{input:?}");
        } else {
            assert_eq!(out.status.code(), Some(2), "{input:?}");
            assert_eq!(out.stderr, format!("{diagnostic}\n").as_bytes());
        }
    }
}

#[test]
fn action_rejects_unknown_format() {
    validate(
        "format",
        "FORMAT",
        &["json", "summary", "gcc"],
        &["sarif", "", "JSON"],
        "veryn action: format must be json, summary or gcc",
    );
}

#[test]
fn action_rejects_latest_and_glob_versions() {
    validate(
        "version",
        "VERSION",
        &["v0.1.0", "v1.2.3-rc.1"],
        &[
            "latest", "", "*", "v1.0.0*", "v1 0", "../x", "-v1", ".tag", "_tag", "v/1",
        ],
        "veryn action: version must be a release tag such as v0.1.0",
    );
}

#[test]
fn ci_doc_covers_codeowners_and_gaps() {
    let doc = read("docs/ci.md");
    let ci = read(".github/workflows/ci.yml");
    let pin = ci
        .lines()
        .find(|l| l.contains("uses: actions/checkout@"))
        .unwrap();
    assert!(doc.lines().any(|l| l == pin));
    for line in [
        "/policy.toml @your-team",
        "/.claude/ @your-team",
        "contents: read",
        "uses: RaunakGengiti2725/veryn./action@<commit-sha>",
        "full commit SHA",
    ] {
        assert!(doc.contains(line), "{line}");
    }
    let gaps = doc
        .split_once("## What this action does not do yet\n")
        .unwrap()
        .1;
    let status = "It does not fail the job on findings: veryn analyze exits 0 whenever the analysis completes, even when obligations are StaticCandidate, Unknown or Unresolved, so a passing check means the analysis ran, not that any property holds.";
    assert!(gaps.contains(status));
    assert!(read("action/README.md").contains(status));
    for item in [
        "trusted-base policy",
        "policy in the checked-out tree",
        "merge_group",
        "exact merge-tree verdict",
        "SARIF output and upload",
        "Windows runners",
        "only static tests",
        "never run on a hosted runner",
        "The checksum file comes from the same release, so it detects corruption but not tampering.",
        "Signed provenance",
    ] {
        assert!(gaps.contains(item), "{item}");
    }
}

#[test]
fn owner_rules_cover_policy_workflows_and_every_hook_provider() {
    let doc = read("docs/ci.md");
    let rules = doc
        .split_once("## Require owner review")
        .unwrap()
        .1
        .split_once("```text\n")
        .unwrap()
        .1
        .split_once("\n```")
        .unwrap()
        .0;
    let config = read("crates/veryn-cli/src/hook/config.rs");
    let folders: BTreeSet<_> = config
        .lines()
        .filter(|line| line.trim_start().starts_with("Provider::"))
        .filter_map(|line| {
            line.split_once("=> (\"")?
                .1
                .split_once('/')
                .map(|pair| pair.0)
        })
        .collect();
    assert_eq!(folders, BTreeSet::from([".claude", ".cursor", ".codex"]));
    assert_eq!(
        rules.lines().collect::<Vec<_>>(),
        [
            "/policy.toml @your-team",
            "/.github/ @your-team",
            "/.claude/ @your-team",
            "/.cursor/ @your-team",
            "/.codex/ @your-team",
        ]
    );
    assert!(doc.contains("/services/api/policy.toml"));
    assert!(
        read("action/README.md")
            .contains("uses: RaunakGengiti2725/veryn./action/comment@<commit-sha>")
    );
}
