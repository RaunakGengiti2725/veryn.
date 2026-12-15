use std::collections::BTreeSet;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn read(path: &str) -> String {
    fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .join(path),
    )
    .unwrap()
}

fn action() -> String {
    read("action/comment/action.yml")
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
fn comment_action_is_composite_with_pinned_inputs() {
    let text = action();
    let inputs = text
        .split_once("\ninputs:\n")
        .unwrap()
        .1
        .split_once("\nruns:\n  using: composite\n")
        .unwrap()
        .0;
    let fields: Vec<_> = inputs
        .lines()
        .filter(|l| !l.starts_with("    description:"))
        .collect();
    assert_eq!(
        fields,
        [
            "  version:",
            "    required: true",
            "  pr:",
            "    required: true",
            "  base:",
            "    required: true",
            "  head:",
            "    default: .",
            "  repository:",
            "    default: RaunakGengiti2725/veryn",
            "  author:",
            "    default: github-actions[bot]",
        ]
    );
    assert_eq!(
        steps(&text).iter().map(|s| s.0).collect::<Vec<_>>(),
        [
            "version", "pr", "target", "download", "verify", "extract", "diff", "render", "post",
            "verdict"
        ]
    );
    assert!(text.contains("- name: diff\n      id: diff\n"));
}

#[test]
fn comment_action_shares_install_steps() {
    let original = read("action/action.yml");
    let text = action();
    for name in ["version", "target", "download", "verify", "extract"] {
        let prefix = format!("\n    - name: {name}\n");
        let block = |s: &str| {
            s.split_once(&prefix)
                .unwrap()
                .1
                .split_once("\n    - name: ")
                .unwrap()
                .0
                .to_owned()
        };
        assert_eq!(block(&original), block(&text), "{name}");
    }
}

#[test]
fn comment_action_inputs_reach_shell_only_through_env() {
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
        "TARGET: ${{ steps.target.outputs.target }}",
        "PR: ${{ inputs.pr }}",
        "BASE: ${{ inputs.base }}",
        "HEAD_PATH: ${{ inputs.head }}",
        "AUTHOR: ${{ inputs.author }}",
        "GH_TOKEN: ${{ github.token }}",
        "STATUS: ${{ steps.diff.outputs.status }}",
    ] {
        assert!(values.contains(binding), "{binding}");
    }
}

#[test]
fn comment_action_has_no_remote_scripts_or_privilege() {
    let sticky = read("action/comment/sticky.sh");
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
        assert!(!text.contains(token) && !sticky.contains(token), "{token}");
    }
    for token in ["eval", "source "] {
        assert!(!sticky.contains(token), "{token}");
    }
}

const MARKER: &str = "<!-- veryn-comment v1 -->";
const BOT: &str = "github-actions[bot]";
const LIST: &str = r#"api	--paginate	repos/team/project/issues/12/comments	--jq	.[] | [.id, .user.login, (.body | split("\n") | .[0])] | @tsv"#;

struct Runner(PathBuf);

impl Runner {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("veryn-comment-{name}-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let bin = dir.join("veryn");
        fs::create_dir(&bin).unwrap();
        for (file, body) in [
            (
                "gh",
                r#"#!/bin/bash
set -eu
IFS=$'\t'
printf '%s\n' "$*" >> "$RUNNER_TEMP/log"
if [[ "$2" == --paginate ]]; then
  printf '%s\n' "$ROWS"
  exit "${LIST_STATUS:-0}"
fi
"#,
            ),
            (
                "veryn",
                r#"#!/bin/bash
set -eu
if [[ "$1" == diff && "$2" == 'base dir' && "$3" == 'head dir' && "$4" == --format && "$5" == json && $# == 5 ]]; then
  echo '{}'
  exit "$DIFF_STATUS"
fi
if [[ "$1" == comment && "$2" == "$RUNNER_TEMP/veryn/diff.json" && "$3" == --out && "$4" == "$RUNNER_TEMP/veryn/comment.md" && $# == 4 ]]; then
  echo '<!-- veryn-comment v1 -->' > "$4"
  exit 0
fi
exit 91
"#,
            ),
        ] {
            let path = bin.join(file);
            fs::write(&path, body).unwrap();
            fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
        }
        fs::write(dir.join("log"), "").unwrap();
        fs::write(bin.join("comment.md"), format!("{MARKER}\nreport text\n")).unwrap();
        Self(dir)
    }

    fn bash(&self) -> Command {
        let mut cmd = Command::new("bash");
        cmd.env_clear()
            .current_dir(&self.0)
            .env("PATH", format!("{}/veryn:/usr/bin:/bin", self.0.display()))
            .env("RUNNER_TEMP", &self.0)
            .env(
                "GITHUB_ACTION_PATH",
                Path::new(env!("CARGO_MANIFEST_DIR")).join("../../action/comment"),
            )
            .env("GITHUB_OUTPUT", self.0.join("output"))
            .env("PR", "12")
            .env("GITHUB_REPOSITORY", "team/project")
            .env("AUTHOR", BOT)
            .env("ROWS", "");
        cmd
    }

    fn post(&self, rows: &str, method: &str, endpoint: &str) -> Output {
        let out = self
            .bash()
            .args(["-c", &script(&action(), "post")])
            .env("ROWS", rows)
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        let body = self.0.join("veryn/comment.md");
        assert_eq!(
            fs::read_to_string(self.0.join("log")).unwrap(),
            format!(
                "{LIST}\napi\t-X\t{method}\trepos/team/project/issues/{endpoint}\t-F\tbody=@{}\n",
                body.display()
            )
        );
        out
    }
}

impl Drop for Runner {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

#[test]
fn sticky_creates_when_absent() {
    Runner::new("absent").post(&format!("1\t{BOT}\tOther comment"), "POST", "12/comments");
}

#[test]
fn sticky_updates_in_place() {
    let rows =
        format!("9\t{BOT}\t{MARKER}\n7\t{BOT}\t{MARKER}\n3\tmallory\t{MARKER}\n2\t{BOT}\tother");
    let out = Runner::new("update").post(&rows, "PATCH", "comments/7");
    assert_eq!(
        out.stderr,
        b"veryn comment action: also found sticky comments 9, left unchanged\n"
    );
    Runner::new("numeric").post(
        &format!("11\t{BOT}\t{MARKER}\n7\t{BOT}\t{MARKER}"),
        "PATCH",
        "comments/7",
    );
}

#[test]
fn sticky_ignores_foreign_marker() {
    Runner::new("foreign").post(&format!("3\tmallory\t{MARKER}"), "POST", "12/comments");
}

#[test]
fn sticky_rejects_bad_input() {
    let runner = Runner::new("invalid");
    let text = action();
    for (pr, repo) in [
        ("12; touch x", "a/b"),
        ("0", "a/b"),
        ("01", "a/b"),
        ("12345678901", "a/b"),
        ("12", "a/b c"),
    ] {
        for step in ["pr", "post"] {
            let out = runner
                .bash()
                .args(["-c", &script(&text, step)])
                .env("PR", pr)
                .env("GITHUB_REPOSITORY", repo)
                .output()
                .unwrap();
            assert_eq!(out.status.code(), Some(2), "{step} {pr} {repo}");
            assert!(out.stderr.starts_with(b"veryn comment action:"));
        }
    }
    let sticky = read("action/comment/sticky.sh");
    for exists in [false, true] {
        if exists {
            fs::write(runner.0.join("bad"), format!("other\n{MARKER}\n")).unwrap();
        }
        let out = runner
            .bash()
            .args(["-c", &sticky, "sticky", "12", "bad"])
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(2));
    }
    assert!(!runner.0.join("x").exists());
    assert_eq!(fs::read_to_string(runner.0.join("log")).unwrap(), "");
    let out = runner
        .bash()
        .args(["-c", &script(&text, "post")])
        .env("LIST_STATUS", "4")
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(4));
    assert_eq!(
        fs::read_to_string(runner.0.join("log")).unwrap(),
        format!("{LIST}\n")
    );
}

#[test]
fn diff_step_passes_only_0_and_3() {
    let runner = Runner::new("diff");
    let text = action();
    let output = runner.0.join("output");
    for (status, code, expected) in [("0", 0, "status=0\n"), ("3", 0, "status=3\n"), ("1", 1, "")] {
        fs::write(&output, "").unwrap();
        let out = runner
            .bash()
            .args(["-c", &script(&text, "diff")])
            .env("BASE", "base dir")
            .env("HEAD_PATH", "head dir")
            .env("DIFF_STATUS", status)
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(code), "{out:?}");
        assert_eq!(fs::read_to_string(&output).unwrap(), expected);
        assert_eq!(
            fs::read_to_string(runner.0.join("veryn/diff.json")).unwrap(),
            "{}\n"
        );
        if code == 0 {
            assert!(
                runner
                    .bash()
                    .args(["-c", &script(&text, "render")])
                    .status()
                    .unwrap()
                    .success()
            );
            assert_eq!(
                runner
                    .bash()
                    .args(["-c", &script(&text, "verdict")])
                    .env("STATUS", status)
                    .status()
                    .unwrap()
                    .code(),
                Some(status.parse().unwrap())
            );
        }
    }
}
