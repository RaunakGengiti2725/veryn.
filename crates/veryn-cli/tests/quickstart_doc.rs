use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
    sync::atomic::{AtomicU64, Ordering},
    time::Instant,
};

const QUICKSTART_DOC: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../docs/quickstart.md");
const README_DOC: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../README.md");
const CP01_FIXTURE: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../fixtures/ts/cp01_workspace_family"
);
const DIFF_HEADER: &str = "veryn. diff v0: comparison of two cold analyses, not a relational proof";
const POLICY_SENTENCE: &str =
    "`veryn analyze` reads only `policy.toml` and never reads `policy.draft.toml`.";
const SIMULATED_SENTENCE: &str =
    "The hook commands are tested with simulated events, not with live agent sessions.";

static NEXT_TEMP_ID: AtomicU64 = AtomicU64::new(0);

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(label: &str) -> Self {
        let base = std::env::temp_dir();
        let pid = std::process::id();
        loop {
            let id = NEXT_TEMP_ID.fetch_add(1, Ordering::Relaxed);
            let path = base.join(format!("veryn quickstart {label} {pid}-{id}"));
            match fs::create_dir(&path) {
                Ok(()) => return Self { path },
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => panic!("failed to create temp dir {}: {e}", path.display()),
            }
        }
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn read_doc(path: &str) -> String {
    fs::read_to_string(path).unwrap_or_else(|e| panic!("failed to read {path}: {e}"))
}

fn sh_blocks_by_section(doc: &str) -> Vec<(String, Vec<Vec<String>>)> {
    let mut sections: Vec<(String, Vec<Vec<String>>)> = Vec::new();
    let mut in_sh = false;
    let mut current_block: Vec<String> = Vec::new();

    for line in doc.lines() {
        if let Some(heading) = line.strip_prefix("## ") {
            assert!(!in_sh, "unclosed sh block before heading {heading}");
            sections.push((heading.to_string(), Vec::new()));
            continue;
        }
        if line.trim() == "```sh" {
            assert!(!in_sh, "nested sh block");
            in_sh = true;
            current_block.clear();
            continue;
        }
        if in_sh && line.trim() == "```" {
            in_sh = false;
            if let Some((_, blocks)) = sections.last_mut() {
                blocks.push(std::mem::take(&mut current_block));
            }
            continue;
        }
        if in_sh {
            let trimmed = line.trim();
            if !trimmed.is_empty() {
                current_block.push(trimmed.to_string());
            }
        }
    }
    assert!(!in_sh, "unclosed sh block at end of document");
    sections
}

fn step_veryn_commands(doc: &str) -> Vec<String> {
    let sections = sh_blocks_by_section(doc);
    let mut commands = Vec::new();
    for (heading, blocks) in sections {
        if matches!(
            heading.as_str(),
            "2. Write a starter policy"
                | "3. Analyze"
                | "4. Compare two runs"
                | "5. Connect an agent"
        ) {
            for block in blocks {
                for line in block {
                    if line.starts_with("veryn ") {
                        commands.push(line);
                    }
                }
            }
        }
    }
    commands
}

fn copy_dir_all(src: &Path, dst: &Path) {
    fs::create_dir_all(dst).unwrap_or_else(|e| panic!("mkdir {}: {e}", dst.display()));
    for entry in fs::read_dir(src).unwrap_or_else(|e| panic!("readdir {}: {e}", src.display())) {
        let entry = entry.unwrap();
        let ty = entry.file_type().unwrap();
        let from = entry.path();
        let to = dst.join(entry.file_name());
        if ty.is_dir() {
            copy_dir_all(&from, &to);
        } else {
            fs::copy(&from, &to)
                .unwrap_or_else(|e| panic!("copy {} -> {}: {e}", from.display(), to.display()));
        }
    }
}

fn list_files_recursive(root: &Path) -> Vec<PathBuf> {
    fn walk(base: &Path, dir: &Path, out: &mut Vec<PathBuf>) {
        for entry in fs::read_dir(dir).unwrap() {
            let entry = entry.unwrap();
            let path = entry.path();
            if entry.file_type().unwrap().is_dir() {
                walk(base, &path, out);
            } else {
                out.push(path.strip_prefix(base).unwrap().to_path_buf());
            }
        }
    }
    let mut out = Vec::new();
    walk(root, root, &mut out);
    out.sort();
    out
}

fn words_of(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    for ch in text.chars() {
        if ch.is_ascii_alphanumeric() {
            cur.push(ch);
        } else if !cur.is_empty() {
            out.push(std::mem::take(&mut cur));
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

#[test]
fn quickstart_has_every_section() {
    let doc = read_doc(QUICKSTART_DOC);
    let first_line = doc.lines().next().expect("quickstart.md is empty");
    assert_eq!(first_line, "# Walkthrough: from install to the agent loop");

    let headings: Vec<&str> = doc.lines().filter(|line| line.starts_with('#')).collect();
    assert_eq!(
        headings,
        vec![
            "# Walkthrough: from install to the agent loop",
            "## 1. Install",
            "## 2. Write a starter policy",
            "## 3. Analyze",
            "## 4. Compare two runs",
            "## 5. Connect an agent",
            "## What this walkthrough does not show",
        ]
    );
}

#[test]
fn quickstart_commands_come_from_usage() {
    let bin = env!("CARGO_BIN_EXE_veryn");

    let root_out = Command::new(bin)
        .args(["help", "all"])
        .output()
        .expect("failed to run veryn help all");
    assert_eq!(root_out.status.code(), Some(0));
    let hooks_out = Command::new(bin)
        .arg("hooks")
        .output()
        .expect("failed to run veryn hooks");
    assert_eq!(hooks_out.status.code(), Some(64));

    let usage = format!(
        "{}\n{}",
        String::from_utf8_lossy(&root_out.stdout),
        String::from_utf8_lossy(&hooks_out.stderr)
    );
    assert!(
        usage.contains("veryn analyze") && usage.contains("veryn hooks init"),
        "usage floor failed; captured usage:\n{usage}"
    );

    let usage_lines: Vec<&str> = usage.lines().collect();
    let doc = read_doc(QUICKSTART_DOC);
    let commands = step_veryn_commands(&doc);
    assert_eq!(
        commands.len(),
        4,
        "expected exactly 4 veryn commands in steps 2 to 5, got {commands:?}"
    );

    for cmd in &commands {
        let tokens: Vec<&str> = cmd.split_whitespace().collect();
        let needle = match tokens.as_slice() {
            ["veryn", "hooks", "init", ..] => "veryn hooks init".to_string(),
            ["veryn", sub, ..] => format!("veryn {sub}"),
            _ => panic!("unexpected command shape: {cmd}"),
        };
        let matching_line = usage_lines
            .iter()
            .copied()
            .find(|line| line.contains(&needle))
            .unwrap_or_else(|| panic!("no usage line for `{needle}` (from `{cmd}`) in:\n{usage}"));
        for flag in tokens.iter().copied().filter(|t| t.starts_with("--")) {
            assert!(
                matching_line.contains(flag),
                "flag `{flag}` from `{cmd}` missing from usage line `{matching_line}`"
            );
        }
    }
}

#[test]
fn quickstart_install_matches_readme() {
    let doc = read_doc(QUICKSTART_DOC);
    let doc_sections = sh_blocks_by_section(&doc);
    let install_blocks = doc_sections
        .iter()
        .find(|(h, _)| h == "1. Install")
        .map(|(_, b)| b)
        .expect("missing 1. Install section");
    assert_eq!(install_blocks.len(), 1, "expected one sh block in step 1");
    let doc_lines = &install_blocks[0];

    let readme = read_doc(README_DOC);
    let readme_sections = sh_blocks_by_section(&readme);
    let quick_start_blocks = readme_sections
        .iter()
        .find(|(h, _)| h == "Quick start")
        .map(|(_, b)| b)
        .expect("missing Quick start section in README.md");
    assert!(
        !quick_start_blocks.is_empty(),
        "expected at least one sh block under README Quick start"
    );
    let readme_cargo_lines: Vec<String> = quick_start_blocks[0]
        .iter()
        .filter(|line| line.starts_with("cargo "))
        .cloned()
        .collect();

    assert_eq!(readme_cargo_lines.len(), 3);
    assert_eq!(doc_lines.len(), 3);
    assert_eq!(doc_lines, &readme_cargo_lines);
}

#[test]
fn quickstart_walk_runs_on_fixture_copies() {
    let bin = env!("CARGO_BIN_EXE_veryn");
    let doc = read_doc(QUICKSTART_DOC);
    let commands = step_veryn_commands(&doc);
    assert_eq!(
        commands.len(),
        4,
        "expected exactly 4 veryn commands in steps 2 to 5, got {commands:?}"
    );

    let temp = TempDir::new("walk");
    let base = temp.path().join("base");
    let head = temp.path().join("head");
    copy_dir_all(Path::new(CP01_FIXTURE), &base);
    copy_dir_all(Path::new(CP01_FIXTURE), &head);

    let original_policy = fs::read(base.join("policy.toml")).expect("read base policy.toml");

    for (idx, cmd_line) in commands.iter().enumerate() {
        let step_num = idx + 2;
        let tokens: Vec<&str> = cmd_line.split_whitespace().collect();
        assert_eq!(tokens.first().copied(), Some("veryn"));
        let args: Vec<String> = tokens[1..]
            .iter()
            .map(|&tok| match tok {
                "<dir>" | "<base>" | "<project>" => base.to_string_lossy().into_owned(),
                "<head>" => head.to_string_lossy().into_owned(),
                "<claude|cursor|codex>" => "claude".to_string(),
                other => other.to_string(),
            })
            .collect();

        let files_before = if idx == 3 {
            Some(list_files_recursive(&base))
        } else {
            None
        };

        let start = Instant::now();
        let output = Command::new(bin)
            .args(&args)
            .output()
            .unwrap_or_else(|e| panic!("failed to run step {step_num} ({cmd_line}): {e}"));
        let elapsed_ms = start.elapsed().as_millis();
        eprintln!("quickstart step {step_num}: {elapsed_ms} ms");

        let code = output.status.code();
        let stdout = String::from_utf8_lossy(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);

        match idx {
            0 => {
                assert_eq!(
                    code,
                    Some(0),
                    "step 2 (init) failed: code={code:?} stderr={stderr}"
                );
                assert!(
                    base.join("policy.draft.toml").is_file(),
                    "step 2 did not write policy.draft.toml"
                );
                let after_policy = fs::read(base.join("policy.toml")).expect("re-read policy.toml");
                assert_eq!(after_policy, original_policy, "step 2 modified policy.toml");
            }
            1 => {
                assert_eq!(
                    code,
                    Some(0),
                    "step 3 (analyze) failed: code={code:?} stderr={stderr}"
                );
                assert_eq!(
                    stdout.lines().next(),
                    Some("veryn. summary v0"),
                    "unexpected analyze header: {stdout}"
                );
            }
            2 => {
                assert!(
                    matches!(code, Some(0 | 3)),
                    "step 4 (diff) returned unexpected exit {code:?}; stderr={stderr}"
                );
                assert_eq!(
                    stdout.lines().next(),
                    Some(DIFF_HEADER),
                    "unexpected diff header: {stdout}"
                );
            }
            3 => {
                assert_eq!(
                    code,
                    Some(0),
                    "step 5 (hooks) failed: code={code:?} stderr={stderr}"
                );
                assert!(
                    stdout.contains("\"command\": \"veryn hook claude\""),
                    "hooks output missing expected command: {stdout}"
                );
                let files_after = list_files_recursive(&base);
                assert_eq!(
                    files_before.unwrap(),
                    files_after,
                    "hooks --print modified files in base"
                );
            }
            _ => unreachable!(),
        }
    }
}

#[test]
fn quickstart_makes_no_claims_or_private_references() {
    let doc = read_doc(QUICKSTART_DOC);

    for forbidden in [
        concat!("/Use", "rs/"),
        concat!("handoffs", "/"),
        concat!("IMPLEMENTATION", "_PLAN"),
        concat!("VERYN_V7_1", "_SPEC"),
        concat!("DEADLINE", "-PLAN"),
    ] {
        assert!(
            !doc.contains(forbidden),
            "forbidden private reference `{forbidden}` found in quickstart.md"
        );
    }

    let banned_words = [
        "green",
        "passes",
        "passed",
        "compatible",
        "compatibility",
        "certified",
        "official",
        "guarantee",
        "guaranteed",
    ];
    for word in words_of(&doc) {
        let lower = word.to_ascii_lowercase();
        assert!(
            !banned_words.contains(&lower.as_str()),
            "banned word `{word}` found in quickstart.md"
        );
        if let Some(rest) = word.strip_prefix('D') {
            let digits = rest.chars().take_while(|c| c.is_ascii_digit()).count();
            assert!(
                digits < 3,
                "decision number `{word}` found in quickstart.md"
            );
        }
        if matches!(
            word.as_str(),
            "F1" | "F2" | "F3" | "F4" | "F5" | "F6" | "F7"
        ) {
            panic!("exit gate id `{word}` found in quickstart.md");
        }
    }

    assert!(
        doc.contains(POLICY_SENTENCE),
        "missing exact policy sentence in quickstart.md"
    );
    assert!(
        doc.contains(SIMULATED_SENTENCE),
        "missing exact simulated-events sentence in quickstart.md"
    );
}
