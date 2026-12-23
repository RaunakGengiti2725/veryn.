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
        &["v0.1.0", "v1.0.0-preview.1", "v1.2.3-rc.1"],
        &[
            "latest", "", "*", "v1.0.0*", "v1 0", "../x", "-v1", ".tag", "_tag", "v/1",
        ],
        "veryn action: version must be a release tag such as v1.0.0-preview.1",
    );
}

const ACTION_EXAMPLES: [(&str, &str, &str, &str); 2] = [
    (
        "action/action.yml",
        "docs/ci.md",
        "action",
        "v1.0.0-preview.1",
    ),
    (
        "action/comment/action.yml",
        "action/README.md",
        "action/comment",
        "v1.0.0-preview.1",
    ),
];

// Pair top-level fences before selecting the workflow. An unsupported fence
// could hide another example, so accept only the guide's YAML and owner rules.
fn example_workflow<'a>(lines: &'a [&'a str]) -> Result<&'a [&'a str], &'static str> {
    if lines
        .iter()
        .any(|line| line.contains("<!--") || line.trim_start().starts_with('<'))
    {
        return Err("html");
    }
    // Include quoted or list-prefixed fences here so the exact match below rejects them.
    let mut fences = lines
        .iter()
        .enumerate()
        .filter(|(_, line)| line.contains("```") || line.contains("~~~"));
    let mut workflow = None;
    while let Some((start, opener)) = fences.next() {
        let Some((end, &"```")) = fences.next() else {
            return Err("fence");
        };
        match *opener {
            "```yaml" if workflow.is_none() => workflow = Some(&lines[start + 1..end]),
            "```text" => (),
            _ => return Err("fence"),
        }
    }
    workflow.ok_or("fence")
}

// Match only the literal input and workflow layouts used in these two examples.
fn check_action_example(
    manifest: &str,
    doc: &str,
    path: &str,
    version: &str,
) -> Result<(), &'static str> {
    let manifest = manifest.replace("\r\n", "\n");
    let inputs = manifest
        .split_once("\ninputs:\n")
        .and_then(|(_, rest)| rest.split_once("\nruns:\n"))
        .ok_or("inputs")?
        .0;
    let mut entries = inputs.split("\n  repository:\n").skip(1);
    let mut defaults = entries
        .next()
        .ok_or("repository")?
        .lines()
        .take_while(|line| line.starts_with("    "))
        .filter_map(|line| line.strip_prefix("    default: "));
    let repository = defaults.next().ok_or("default")?;
    if repository != "RaunakGengiti2725/veryn."
        || defaults.next().is_some()
        || entries.next().is_some()
    {
        return Err("default");
    }

    let lines: Vec<_> = doc.lines().collect();
    let workflow = example_workflow(&lines)?;
    let start = workflow
        .iter()
        .position(|line| *line == "    steps:")
        .ok_or("steps")?;
    let mut selected = None;
    for step in workflow[start + 1..].chunk_by(|_, next| !next.starts_with("      - ")) {
        let target = step[0].strip_prefix("      - uses: ").ok_or("step")?;
        if target.starts_with("actions/checkout@") {
            continue;
        }
        if selected.replace((target, step)).is_some() {
            return Err("duplicate step");
        }
    }
    let (target, step) = selected.ok_or("step")?;
    if target != format!("{repository}/{path}@<commit-sha>") {
        return Err("uses");
    }
    if step.get(1) != Some(&"        with:") {
        return Err("with");
    }
    let mut versions = Vec::new();
    for line in &step[2..] {
        let field = line.strip_prefix("          ").ok_or("input")?;
        if let Some(value) = field.strip_prefix("version: ") {
            versions.push(value);
        }
    }
    if versions != [version] {
        return Err("version");
    }
    Ok(())
}

#[test]
fn action_repository_examples_match_defaults() {
    for (manifest, doc, path, version) in ACTION_EXAMPLES {
        let (manifest, doc) = (read(manifest), read(doc));
        assert_eq!(check_action_example(&manifest, &doc, path, version), Ok(()));
        assert_eq!(
            check_action_example(
                &manifest.replace('\n', "\r\n"),
                &doc.replace('\n', "\r\n"),
                path,
                version,
            ),
            Ok(())
        );
    }
}

#[test]
fn action_repository_examples_reject_drift() {
    for (manifest, doc, path, version) in ACTION_EXAMPLES {
        let (manifest, doc) = (read(manifest), read(doc));
        let other = if path == "action" {
            "action/comment"
        } else {
            "action"
        };
        let uses = format!("RaunakGengiti2725/veryn./{path}@<commit-sha>");
        let input = format!("          version: {version}\n");
        let changed = manifest.replace(
            "default: RaunakGengiti2725/veryn.",
            "default: RaunakGengiti2725/veryn",
        );
        assert_eq!(
            check_action_example(&changed, &doc, path, version),
            Err("default")
        );

        let checkout =
            format!("    steps:\n      - uses: actions/checkout@v6\n        with:\n{input}");
        let moved = doc
            .replace(&input, "")
            .replacen("    steps:\n", &checkout, 1);
        let trimmed = doc.replace(&uses, &uses.replace("veryn.", "veryn"));
        let swapped = doc.replace(&uses, &uses.replace(path, other));
        let release = doc.replace(&uses, &uses.replace("<commit-sha>", version));
        let extra = format!(
            "      - uses: RaunakGengiti2725/veryn./{path}@other\n        with:\n{input}```"
        );
        let lines: Vec<_> = trimmed.lines().collect();
        let conflict = example_workflow(&lines).unwrap().join("\n");
        let quoted = conflict.replace('\n', "\n> ");
        let commented =
            doc.replacen("```yaml\n", "<!--\n```yaml\n", 1)
                .replacen("\n```\n", "\n```\n-->\n", 1);
        for (open, close) in [
            ("```yaml", "```"),
            ("```yml", "```"),
            ("````yaml", "````"),
            ("~~~yaml", "~~~"),
        ] {
            let duplicate = format!("{doc}\n{open}\n{conflict}\n{close}");
            assert_eq!(
                check_action_example(&manifest, &duplicate, path, version),
                Err("fence"),
                "{path}: {open}"
            );
        }
        for (case, edited, reason) in [
            ("period", trimmed, "uses"),
            ("directory", swapped, "uses"),
            ("release ref", release, "uses"),
            ("checkout version", moved, "version"),
            (
                "duplicate step",
                doc.replacen("\n```\n", &format!("\n{extra}\n"), 1),
                "duplicate step",
            ),
            ("hidden", format!("````text\n{doc}\n````"), "fence"),
            ("commented", commented, "html"),
            (
                "quoted",
                format!("{doc}\n> ```yaml\n> {quoted}\n> ```"),
                "fence",
            ),
            ("missing close", doc.replacen("\n```\n", "\n", 1), "fence"),
        ] {
            let decoy = format!("      - uses: {uses}\n        with:\n{input}\n{edited}");
            assert_eq!(
                check_action_example(&manifest, &decoy, path, version),
                Err(reason),
                "{path}: {case}"
            );
        }
    }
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
    assert_eq!(
        folders,
        BTreeSet::from([".claude", ".cursor", ".codex", ".opencode"])
    );
    assert_eq!(
        rules.lines().collect::<Vec<_>>(),
        [
            "/policy.toml @your-team",
            "/.github/ @your-team",
            "/.claude/ @your-team",
            "/.cursor/ @your-team",
            "/.codex/ @your-team",
            "/.opencode/ @your-team",
        ]
    );
    assert!(doc.contains("/services/api/policy.toml"));
    assert!(
        read("action/README.md")
            .contains("uses: RaunakGengiti2725/veryn./action/comment@<commit-sha>")
    );
}
