use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
    sync::atomic::{AtomicU64, Ordering},
};

struct TempDir(PathBuf);

impl TempDir {
    fn new(label: &str) -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let seq = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "veryn-init-from-{label}-{}-{seq}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create temp dir");
        Self(dir)
    }

    fn write(&self, rel: &str, content: &[u8]) -> PathBuf {
        let path = self.0.join(rel);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("create parent dirs");
        }
        fs::write(&path, content).expect("write file");
        path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn veryn(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_veryn"))
        .args(args)
        .output()
        .expect("run veryn")
}

fn write_small_ts_project(tmp: &TempDir) {
    tmp.write(
        "src/app.ts",
        b"import { requireUser } from \"./auth\";\nimport { db } from \"./db\";\nexport function handler(user: any) {\n  requireUser(user);\n  db.query(\"SELECT 1\");\n}\n",
    );
}

fn migration_block(stdout: &str) -> &str {
    let idx = stdout
        .find("\n# --- Migrated from ")
        .unwrap_or_else(|| panic!("missing migration block in:\n{stdout}"));
    &stdout[idx..]
}

fn list_dir_entries(dir: &Path) -> BTreeSet<String> {
    fs::read_dir(dir)
        .expect("read_dir")
        .map(|e| e.expect("entry").file_name().to_string_lossy().into_owned())
        .collect()
}

#[test]
fn init_from_coderabbit_report() {
    let tmp = TempDir::new("coderabbit_report");
    let proj = tmp.0.join("proj");
    fs::create_dir_all(&proj).unwrap();
    fs::create_dir_all(proj.join("src")).unwrap();
    fs::write(
        proj.join("src/app.ts"),
        "import { requireUser } from \"./auth\";\nimport { db } from \"./db\";\nexport function handler(user: any) {\n  requireUser(user);\n  db.query(\"SELECT 1\");\n}\n",
    )
    .unwrap();

    let cfg = tmp.write(
        ".coderabbit.yaml",
        concat!(
            "language: en-US\n",
            "reviews:\n",
            "  profile: chill\n",
            "  path_filters:\n",
            "    - \"src/**\"\n",
            "    - \"!dist/**\"\n",
            "  path_instructions:\n",
            "    - path: \"src/api/**\"\n",
            "      instructions: \"Every handler must call requireUser.\"\n",
        )
        .as_bytes(),
    );

    let base_out = veryn(&["init", proj.to_str().unwrap(), "--print"]);
    assert_eq!(base_out.status.code(), Some(0));
    let base_stdout = String::from_utf8(base_out.stdout).unwrap();

    let from_out = veryn(&[
        "init",
        proj.to_str().unwrap(),
        "--print",
        "--from",
        "coderabbit",
        cfg.to_str().unwrap(),
    ]);
    assert_eq!(
        from_out.status.code(),
        Some(0),
        "stderr: {}",
        String::from_utf8_lossy(&from_out.stderr)
    );
    assert!(from_out.stderr.is_empty());
    let from_stdout = String::from_utf8(from_out.stdout).unwrap();

    let cfg_json = serde_json::to_string(cfg.to_str().unwrap()).unwrap();
    let expected_block = format!(
        "\n\
# --- Migrated from CodeRabbit ({cfg_json}). Nothing below changes any veryn result. ---\n\
# Path filters: veryn has no path filter. It analyzes every source file it can capture and reports what it cannot analyze as Unknown, so excluding paths would hide checks.\n\
#   include \"src/**\"\n\
#   exclude \"dist/**\"\n\
# Review instructions: no veryn equivalent yet. veryn checks policy predicates, not prose; to enforce a rule, write it as a guard in policy.toml.\n\
#   \"src/api/**\": \"Every handler must call requireUser.\"\n\
# Not migrated (no veryn equivalent):\n\
#   language\n\
#   reviews.profile\n"
    );
    assert_eq!(from_stdout, format!("{base_stdout}{expected_block}"));
}

#[test]
fn init_from_greptile_report() {
    let tmp = TempDir::new("greptile_report");
    let proj = tmp.0.join("proj");
    fs::create_dir_all(proj.join("src")).unwrap();
    fs::write(proj.join("src/a.ts"), "export const x = 1;\n").unwrap();

    let cfg = tmp.write(
        "greptile.json",
        br#"{"ignorePatterns": "dist/**\nbuild/**", "instructions": "Check auth.", "strictness": 2, "commentTypes": ["logic"]}"#,
    );

    let out = veryn(&[
        "init",
        proj.to_str().unwrap(),
        "--print",
        "--from",
        "greptile",
        cfg.to_str().unwrap(),
    ]);
    assert_eq!(
        out.status.code(),
        Some(0),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(out.stderr.is_empty());
    let stdout = String::from_utf8(out.stdout).unwrap();
    let cfg_json = serde_json::to_string(cfg.to_str().unwrap()).unwrap();
    let expected_block = format!(
        "\n\
# --- Migrated from Greptile ({cfg_json}). Nothing below changes any veryn result. ---\n\
# Path filters: veryn has no path filter. It analyzes every source file it can capture and reports what it cannot analyze as Unknown, so excluding paths would hide checks.\n\
#   exclude \"dist/**\"\n\
#   exclude \"build/**\"\n\
# Review instructions: no veryn equivalent yet. veryn checks policy predicates, not prose; to enforce a rule, write it as a guard in policy.toml.\n\
#   \"**\": \"Check auth.\"\n\
# Not migrated (no veryn equivalent):\n\
#   commentTypes\n\
#   strictness\n"
    );
    assert_eq!(migration_block(&stdout), expected_block);
}

#[test]
fn init_from_twins_agree() {
    let tmp = TempDir::new("twins_agree");
    let proj = tmp.0.join("proj");
    fs::create_dir_all(proj.join("src")).unwrap();
    fs::write(proj.join("src/a.ts"), "export const x = 1;\n").unwrap();

    let cr_cfg = tmp.write(
        ".coderabbit.yaml",
        concat!(
            "reviews:\n",
            "  path_filters:\n",
            "    - \"!dist/**\"\n",
            "    - \"!build/**\"\n",
            "  path_instructions:\n",
            "    - path: \"**\"\n",
            "      instructions: \"Check auth.\"\n",
        )
        .as_bytes(),
    );
    let gr_cfg = tmp.write(
        "greptile.json",
        br#"{"ignorePatterns": ["dist/**", "build/**"], "instructions": "Check auth."}"#,
    );

    let cr_out = veryn(&[
        "init",
        proj.to_str().unwrap(),
        "--print",
        "--from",
        "coderabbit",
        cr_cfg.to_str().unwrap(),
    ]);
    assert_eq!(cr_out.status.code(), Some(0));
    let cr_stdout = String::from_utf8(cr_out.stdout).unwrap();

    let gr_out = veryn(&[
        "init",
        proj.to_str().unwrap(),
        "--print",
        "--from",
        "greptile",
        gr_cfg.to_str().unwrap(),
    ]);
    assert_eq!(gr_out.status.code(), Some(0));
    let gr_stdout = String::from_utf8(gr_out.stdout).unwrap();

    let cr_after_first = migration_block(&cr_stdout)
        .strip_prefix('\n')
        .unwrap()
        .split_once('\n')
        .unwrap()
        .1;
    let gr_after_first = migration_block(&gr_stdout)
        .strip_prefix('\n')
        .unwrap()
        .split_once('\n')
        .unwrap()
        .1;
    assert_eq!(cr_after_first, gr_after_first);
}

#[test]
fn init_from_never_changes_analysis() {
    let cr_yaml = concat!(
        "reviews:\n",
        "  path_filters:\n",
        "    - \"!src/**\"\n",
        "  path_instructions:\n",
        "    - path: \"src/**\"\n",
        "      instructions: \"Always check auth.\"\n",
    )
    .as_bytes();

    // (i) Dir with the config inside and no policy.toml: compare analyze stdout
    // after plain `veryn init` vs after `veryn init --force --from coderabbit`.
    let tmp = TempDir::new("never_changes_analysis_no_policy");
    write_small_ts_project(&tmp);
    let cfg = tmp.write(".coderabbit.yaml", cr_yaml);

    let plain_init = veryn(&["init", tmp.0.to_str().unwrap()]);
    assert_eq!(
        plain_init.status.code(),
        Some(0),
        "plain init stderr: {}",
        String::from_utf8_lossy(&plain_init.stderr)
    );
    let entries_after_plain = list_dir_entries(&tmp.0);
    let analyze_a = veryn(&["analyze", tmp.0.to_str().unwrap()]);
    assert!(
        matches!(analyze_a.status.code(), Some(0 | 3)),
        "analyze A failed: {:?}",
        analyze_a.status.code()
    );

    let from_init = veryn(&[
        "init",
        tmp.0.to_str().unwrap(),
        "--force",
        "--from",
        "coderabbit",
        cfg.to_str().unwrap(),
    ]);
    assert_eq!(
        from_init.status.code(),
        Some(0),
        "from init stderr: {}",
        String::from_utf8_lossy(&from_init.stderr)
    );
    let analyze_b = veryn(&["analyze", tmp.0.to_str().unwrap()]);
    assert_eq!(analyze_a.status.code(), analyze_b.status.code());
    assert_eq!(analyze_a.stdout, analyze_b.stdout);
    assert_eq!(list_dir_entries(&tmp.0), entries_after_plain);
    assert!(!tmp.0.join("policy.toml").exists());

    // (ii) Twin dir with a fixed inert policy.toml (config passed from outside so
    // analyze emits the default veryn.analysis/0 JSON): `veryn analyze <dir> --format json`
    // is byte-identical before and after `veryn init <dir> --from coderabbit <cfg>`.
    let twin = TempDir::new("never_changes_analysis_with_policy");
    write_small_ts_project(&twin);
    let policy_bytes = b"schema_version = 0\n";
    let policy_path = twin.write("policy.toml", policy_bytes);

    let before_json = veryn(&["analyze", twin.0.to_str().unwrap(), "--format", "json"]);
    assert!(
        matches!(before_json.status.code(), Some(0 | 3)),
        "analyze json before failed: {:?}, stderr: {}",
        before_json.status.code(),
        String::from_utf8_lossy(&before_json.stderr)
    );

    let twin_init = veryn(&[
        "init",
        twin.0.to_str().unwrap(),
        "--from",
        "coderabbit",
        cfg.to_str().unwrap(),
    ]);
    assert_eq!(
        twin_init.status.code(),
        Some(0),
        "twin init stderr: {}",
        String::from_utf8_lossy(&twin_init.stderr)
    );

    let after_json = veryn(&["analyze", twin.0.to_str().unwrap(), "--format", "json"]);
    assert_eq!(before_json.status.code(), after_json.status.code());
    assert_eq!(before_json.stdout, after_json.stdout);
    assert_eq!(fs::read(&policy_path).unwrap(), policy_bytes);
}

#[test]
fn init_from_malformed_fails_closed() {
    let tmp = TempDir::new("malformed");
    let proj = tmp.0.join("proj");
    fs::create_dir_all(proj.join("src")).unwrap();
    fs::write(proj.join("src/a.ts"), "export const x = 1;\n").unwrap();

    let sentinel = b"# existing draft sentinel\nschema_version = 0\n";
    let draft_path = proj.join("policy.draft.toml");
    fs::write(&draft_path, sentinel).unwrap();

    let yaml_cases: Vec<(&str, Vec<u8>, Option<usize>)> = vec![
        ("tab_indent", b"reviews:\n\tprofile: chill\n".to_vec(), Some(2)),
        ("anchor", b"language: &a en-US\n".to_vec(), Some(1)),
        ("alias", b"language: *a\n".to_vec(), Some(1)),
        (
            "plain_bang_item",
            b"reviews:\n  path_filters:\n    - !dist/**\n".to_vec(),
            Some(3),
        ),
        ("flow_mapping", b"extra: {a: 1}\n".to_vec(), Some(1)),
        (
            "duplicate_key",
            b"language: en-US\nlanguage: fr-FR\n".to_vec(),
            Some(2),
        ),
        (
            "path_filters_string",
            b"reviews:\n  path_filters: \"src/**\"\n".to_vec(),
            Some(2),
        ),
        (
            "missing_instructions",
            b"reviews:\n  path_instructions:\n    - path: \"src/**\"\n".to_vec(),
            Some(3),
        ),
        (
            "block_keep_plus",
            b"reviews:\n  path_instructions:\n    - path: \"src/**\"\n      instructions: |+\n        hi\n".to_vec(),
            Some(4),
        ),
        (
            "multiline_plain",
            b"language: en-US\n  continued\n".to_vec(),
            Some(2),
        ),
        ("non_utf8", vec![0xff, 0xfe, b'\n'], None),
        ("oversize", vec![b'a'; 1_048_577], None),
    ];

    for (label, bytes, expected_line) in yaml_cases {
        let cfg = tmp.write(&format!("cr_{label}.yaml"), &bytes);
        let out = veryn(&[
            "init",
            proj.to_str().unwrap(),
            "--force",
            "--from",
            "coderabbit",
            cfg.to_str().unwrap(),
        ]);
        assert_eq!(out.status.code(), Some(1), "case {label} must exit 1");
        assert!(out.stdout.is_empty(), "case {label} stdout must be empty");
        let stderr = String::from_utf8(out.stderr).unwrap();
        let trimmed = stderr.trim_end_matches('\n');
        assert!(
            trimmed.starts_with(&format!("veryn: {}: coderabbit config: ", cfg.display())),
            "case {label} bad stderr prefix: {stderr:?}"
        );
        if let Some(line) = expected_line {
            let suffix = format!(" (line {line})");
            assert!(
                trimmed.ends_with(&suffix),
                "case {label} expected suffix {suffix:?}, got: {stderr:?}"
            );
        }
        assert_eq!(
            fs::read(&draft_path).unwrap(),
            sentinel,
            "case {label} must not touch policy.draft.toml"
        );
    }

    let greptile_cases: [(&str, &[u8]); 4] = [
        ("not_json", b"{not json"),
        ("top_array", b"[1, 2, 3]"),
        ("ignore_number", br#"{"ignorePatterns": 3}"#),
        ("instructions_array", br#"{"instructions": ["x"]}"#),
    ];

    for (label, bytes) in greptile_cases {
        let cfg = tmp.write(&format!("gr_{label}.json"), bytes);
        let out = veryn(&[
            "init",
            proj.to_str().unwrap(),
            "--force",
            "--from",
            "greptile",
            cfg.to_str().unwrap(),
        ]);
        assert_eq!(out.status.code(), Some(1), "case {label} must exit 1");
        assert!(out.stdout.is_empty(), "case {label} stdout must be empty");
        let stderr = String::from_utf8(out.stderr).unwrap();
        assert!(
            stderr.starts_with(&format!("veryn: {}: greptile config: ", cfg.display())),
            "case {label} bad stderr prefix: {stderr:?}"
        );
        assert_eq!(
            fs::read(&draft_path).unwrap(),
            sentinel,
            "case {label} must not touch policy.draft.toml"
        );
    }
}

#[test]
fn init_from_unknown_keys_by_name() {
    let tmp = TempDir::new("unknown_keys");
    let proj = tmp.0.join("proj");
    fs::create_dir_all(proj.join("src")).unwrap();
    fs::write(proj.join("src/a.ts"), "export const x = 1;\n").unwrap();

    let cfg = tmp.write(
        ".coderabbit.yaml",
        concat!(
            "zeta_top: VALUE-SENTINEL\n",
            "alpha_top: VALUE-SENTINEL\n",
            "reviews:\n",
            "  z_rev: VALUE-SENTINEL\n",
            "  a_rev: VALUE-SENTINEL\n",
            "  path_instructions:\n",
            "    - path: \"src/**\"\n",
            "      instructions: \"Check.\"\n",
            "      extra_key: VALUE-SENTINEL\n",
        )
        .as_bytes(),
    );

    let out = veryn(&[
        "init",
        proj.to_str().unwrap(),
        "--from",
        "coderabbit",
        cfg.to_str().unwrap(),
    ]);
    assert_eq!(
        out.status.code(),
        Some(0),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8(out.stdout).unwrap();
    let draft = fs::read_to_string(proj.join("policy.draft.toml")).unwrap();
    assert!(!stdout.contains("VALUE-SENTINEL"));
    assert!(!draft.contains("VALUE-SENTINEL"));

    let block = migration_block(&draft);
    let not_migrated = block
        .split_once("# Not migrated (no veryn equivalent):\n")
        .unwrap()
        .1;
    assert_eq!(
        not_migrated,
        "#   alpha_top\n#   reviews.a_rev\n#   reviews.path_instructions[0].extra_key\n#   reviews.z_rev\n#   zeta_top\n"
    );
}

#[test]
fn init_from_text_is_data() {
    let tmp = TempDir::new("text_is_data");
    let proj = tmp.0.join("proj");
    fs::create_dir_all(proj.join("src")).unwrap();
    fs::write(proj.join("src/a.ts"), "export const x = 1;\n").unwrap();

    let cfg = tmp.write(
        ".coderabbit.yaml",
        concat!(
            "reviews:\n",
            "  path_instructions:\n",
            "    - path: \"src/a\\n\\u2028\\u0085\\u202e\\\"\\\\# x[policy]\"\n",
            "      instructions: \"line1\\n\\u2028\\u0085\\u202e\\\"\\\\# x[policy]\"\n",
        )
        .as_bytes(),
    );

    let out = veryn(&[
        "init",
        proj.to_str().unwrap(),
        "--print",
        "--from",
        "coderabbit",
        cfg.to_str().unwrap(),
    ]);
    assert_eq!(
        out.status.code(),
        Some(0),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8(out.stdout).unwrap();
    let block = migration_block(&stdout).strip_prefix('\n').unwrap();
    let lines: Vec<&str> = block.lines().collect();
    assert_eq!(lines.len(), 7, "unexpected block lines:\n{block}");
    for line in &lines {
        assert!(line.starts_with('#'), "line must start with #: {line:?}");
    }
    assert_eq!(
        lines[4],
        r#"#   "src/a\n\u2028\u0085\u202e\"\\# x[policy]": "line1\n\u2028\u0085\u202e\"\\# x[policy]""#
    );
}

#[test]
fn init_from_usage() {
    let tmp = TempDir::new("usage");
    let proj = tmp.0.join("proj");
    fs::create_dir_all(proj.join("src")).unwrap();
    fs::write(proj.join("src/a.ts"), "export const x = 1;\n").unwrap();
    let cfg = tmp.write("c.yaml", b"language: en-US\n");
    let p = proj.to_str().unwrap();
    let c = cfg.to_str().unwrap();

    let expected_usage =
        "usage: veryn init <dir> [--print] [--force] [--from <coderabbit|greptile> <config>]\n";

    let bad_invocations: Vec<Vec<&str>> = vec![
        vec!["init", p, "--from"],
        vec!["init", p, "--from", "coderabbit"],
        vec!["init", p, "--from", "sourcery", c],
        vec!["init", p, "--from", "coderabbit", "-x"],
        vec![
            "init",
            p,
            "--from",
            "coderabbit",
            c,
            "--from",
            "greptile",
            c,
        ],
    ];

    for args in bad_invocations {
        let out = veryn(&args);
        assert_eq!(out.status.code(), Some(64), "args={args:?}");
        assert!(out.stdout.is_empty(), "args={args:?}");
        assert_eq!(
            String::from_utf8(out.stderr).unwrap(),
            expected_usage,
            "args={args:?}"
        );
    }

    let missing = tmp.0.join("does-not-exist.yaml");
    let out = veryn(&["init", p, "--from", "coderabbit", missing.to_str().unwrap()]);
    assert_eq!(out.status.code(), Some(1));
    assert!(out.stdout.is_empty());
    assert!(!proj.join("policy.draft.toml").exists());
}

#[test]
fn init_from_yaml_subset_accepts() {
    let tmp = TempDir::new("yaml_subset");
    let proj = tmp.0.join("proj");
    fs::create_dir_all(proj.join("src")).unwrap();
    fs::write(proj.join("src/a.ts"), "export const x = 1;\n").unwrap();

    let cfg = tmp.write(
        ".coderabbit.yaml",
        concat!(
            "# top comment\n",
            "---\n",
            "\"language\": 'it''s fine' # trailing comment\n",
            "reviews:\n",
            "  path_filters: [] # empty seq\n",
            "  path_instructions:\n",
            "    - path: \"src/\\t\\u00e9/**\" # unicode and tab\n",
            "      instructions: |\n",
            "        first line\n",
            "        second line\n",
            "    - path: 'src/folded/**'\n",
            "      instructions: >-\n",
            "        folded one\n",
            "        folded two\n",
            "\n",
            "        next para\n",
        )
        .as_bytes(),
    );

    let out = veryn(&[
        "init",
        proj.to_str().unwrap(),
        "--print",
        "--from",
        "coderabbit",
        cfg.to_str().unwrap(),
    ]);
    assert_eq!(
        out.status.code(),
        Some(0),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8(out.stdout).unwrap();
    let block = migration_block(&stdout);
    let cfg_json = serde_json::to_string(cfg.to_str().unwrap()).unwrap();
    let expected = format!(
        "\n\
# --- Migrated from CodeRabbit ({cfg_json}). Nothing below changes any veryn result. ---\n\
# Path filters: veryn has no path filter. It analyzes every source file it can capture and reports what it cannot analyze as Unknown, so excluding paths would hide checks.\n\
#   none\n\
# Review instructions: no veryn equivalent yet. veryn checks policy predicates, not prose; to enforce a rule, write it as a guard in policy.toml.\n\
#   \"src/\\t\u{00e9}/**\": \"first line\\nsecond line\\n\"\n\
#   \"src/folded/**\": \"folded one folded two\\nnext para\"\n\
# Not migrated (no veryn equivalent):\n\
#   language\n"
    );
    assert_eq!(block, expected);
}

#[test]
fn init_from_summary_line() {
    let tmp = TempDir::new("summary_line");
    let proj = tmp.0.join("proj");
    fs::create_dir_all(proj.join("src")).unwrap();
    fs::write(
        proj.join("src/app.ts"),
        "import { requireUser } from \"./auth\";\nimport { db } from \"./db\";\nexport function handler(user: any) {\n  requireUser(user);\n  db.query(\"SELECT 1\");\n}\n",
    )
    .unwrap();

    let cfg = tmp.write(
        ".coderabbit.yaml",
        concat!(
            "language: en-US\n",
            "reviews:\n",
            "  profile: chill\n",
            "  path_filters:\n",
            "    - \"src/**\"\n",
            "    - \"!dist/**\"\n",
            "  path_instructions:\n",
            "    - path: \"src/api/**\"\n",
            "      instructions: \"Every handler must call requireUser.\"\n",
        )
        .as_bytes(),
    );

    let out = veryn(&[
        "init",
        proj.to_str().unwrap(),
        "--from",
        "coderabbit",
        cfg.to_str().unwrap(),
    ]);
    assert_eq!(
        out.status.code(),
        Some(0),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8(out.stdout).unwrap();
    let last_line = stdout.lines().last().unwrap_or("");
    assert_eq!(
        last_line,
        "Migrated from CodeRabbit: 2 path filters, 1 review instructions, 2 settings not migrated. None of them changes a veryn result; see the end of policy.draft.toml."
    );
}

#[test]
fn init_from_draft_stays_valid_policy() {
    let tmp = TempDir::new("valid-policy");
    let proj = tmp.0.join("proj");
    fs::create_dir_all(proj.join("src")).unwrap();
    fs::write(proj.join("src/a.ts"), "export const x = 1;\n").unwrap();

    let cfg = tmp.write(
        ".coderabbit.yaml",
        concat!(
            "reviews:\n",
            "  path_instructions:\n",
            "    - path: \"src/**\"\n",
            "      instructions: \"keep\\u007f\\u009bclean\"\n",
        )
        .as_bytes(),
    );

    let out = veryn(&[
        "init",
        proj.to_str().unwrap(),
        "--from",
        "coderabbit",
        cfg.to_str().unwrap(),
    ]);
    assert_eq!(
        out.status.code(),
        Some(0),
        "init stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );

    let draft_path = proj.join("policy.draft.toml");
    let draft = fs::read_to_string(&draft_path).unwrap();
    assert!(
        draft.contains("\\u007f\\u009b"),
        "expected \\u007f\\u009b in draft:\n{draft}"
    );
    fs::copy(&draft_path, proj.join("policy.toml")).unwrap();

    let analyzed = veryn(&["analyze", proj.to_str().unwrap()]);
    let stderr = String::from_utf8_lossy(&analyzed.stderr);
    assert_eq!(
        analyzed.status.code(),
        Some(0),
        "analyze failed; stderr: {stderr}"
    );
    assert!(
        !stderr.to_ascii_lowercase().contains("toml"),
        "unexpected TOML message on stderr: {stderr}"
    );
}

#[test]
fn init_from_error_stays_on_one_line() {
    let tmp = TempDir::new("err-one-line");
    let proj = tmp.0.join("proj");
    fs::create_dir_all(proj.join("src")).unwrap();
    fs::write(proj.join("src/a.ts"), "export const x = 1;\n").unwrap();

    let cfg = tmp.write(
        ".coderabbit.yaml",
        b"\"a\\u202e\\nb\": 1\n\"a\\u202e\\nb\": 2\n",
    );

    let out = veryn(&[
        "init",
        proj.to_str().unwrap(),
        "--from",
        "coderabbit",
        cfg.to_str().unwrap(),
    ]);
    assert_eq!(out.status.code(), Some(1));
    assert!(out.stdout.is_empty());
    let stderr = String::from_utf8(out.stderr).unwrap();
    assert_eq!(
        stderr.lines().count(),
        1,
        "expected 1 stderr line: {stderr:?}"
    );
    let is_hidden = |c: char| {
        c.is_control()
            || matches!(
                c,
                '\u{061C}'
                    | '\u{200E}'
                    | '\u{200F}'
                    | '\u{2028}'
                    | '\u{2029}'
                    | '\u{202A}'..='\u{202E}'
                    | '\u{2066}'..='\u{2069}'
            )
    };
    let line = stderr.strip_suffix('\n').unwrap_or(&stderr);
    for c in line.chars() {
        assert!(
            !is_hidden(c),
            "stderr contained raw hidden char U+{:04X}: {stderr:?}",
            c as u32
        );
    }
}
