use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};

static COUNTER: AtomicU64 = AtomicU64::new(0);

struct TempDir(PathBuf);

impl TempDir {
    fn new(label: &str) -> Self {
        let id = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "veryn-cover-gaps-{}-{}-{id}",
            std::process::id(),
            label
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create temp dir");
        Self(dir)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("repo root")
}

fn copy_dir(src: &Path, dst: &Path) {
    fs::create_dir_all(dst).expect("create dst");
    for entry in fs::read_dir(src).expect("read src") {
        let entry = entry.expect("entry");
        let name = entry.file_name();
        if name == "expected.json" {
            continue;
        }
        let from = entry.path();
        let to = dst.join(&name);
        if entry.file_type().expect("type").is_dir() {
            copy_dir(&from, &to);
        } else {
            fs::copy(&from, &to).expect("copy file");
        }
    }
}

fn run_veryn(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_veryn"))
        .args(args)
        .output()
        .expect("run veryn")
}

fn run_ok(args: &[&str]) -> String {
    let out = run_veryn(args);
    assert_eq!(
        out.status.code(),
        Some(0),
        "veryn {:?} failed (code {:?}): stderr={}",
        args,
        out.status.code(),
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).expect("utf8 stdout")
}

#[test]
fn unpromoted_c_file_marks_all_eight_commands_incomplete_and_diff_exits_3() {
    let dir = TempDir::new("c-all-eight");
    let work = TempDir::new("c-all-eight-work");
    copy_dir(&repo_root().join("fixtures/ts/loop_guard"), dir.path());
    fs::write(
        dir.path().join("extra.c"),
        "int helper(void) { return 1; }\n",
    )
    .expect("write c");

    let dir_s = dir.path().to_str().unwrap();
    let report_path = work.path().join("report.json");
    let diff_json_path = work.path().join("diff.json");
    let view_html_path = work.path().join("view.html");

    // 1. diff (summary & json): exit 3, complete=false, skipped_files
    let diff_summary = run_veryn(&["diff", dir_s, dir_s]);
    assert_eq!(diff_summary.status.code(), Some(3));
    let diff_summary_out = String::from_utf8(diff_summary.stdout).unwrap();
    assert!(
        diff_summary_out.contains("comparable=true complete=false policy_changed=false"),
        "diff summary: {diff_summary_out}"
    );
    assert!(
        diff_summary_out.contains("incomplete base: skipped_files"),
        "diff summary: {diff_summary_out}"
    );
    assert!(
        diff_summary_out.contains("incomplete head: skipped_files"),
        "diff summary: {diff_summary_out}"
    );

    let diff_json = run_veryn(&["diff", dir_s, dir_s, "--format", "json"]);
    assert_eq!(diff_json.status.code(), Some(3));
    let diff_json_out = String::from_utf8(diff_json.stdout).unwrap();
    let diff_doc: serde_json::Value = serde_json::from_str(&diff_json_out).unwrap();
    assert_eq!(diff_doc["complete"], false);
    assert_eq!(
        diff_doc["base"]["incomplete"],
        serde_json::json!(["skipped_files"])
    );
    assert_eq!(
        diff_doc["head"]["incomplete"],
        serde_json::json!(["skipped_files"])
    );
    fs::write(&diff_json_path, &diff_json_out).unwrap();

    // 2. comment
    let comment_out = run_ok(&["comment", diff_json_path.to_str().unwrap()]);
    assert!(
        comment_out.contains("## veryn. diff: incomplete comparison"),
        "comment: {comment_out}"
    );
    assert!(
        comment_out.contains("`skipped_files`"),
        "comment: {comment_out}"
    );

    // 3. review
    let review_out = run_ok(&["review", "--for-agent", diff_json_path.to_str().unwrap()]);
    assert!(
        review_out.contains("The comparison is incomplete."),
        "review: {review_out}"
    );
    assert!(
        review_out.contains("complete=false"),
        "review: {review_out}"
    );

    // 4. sarif
    let sarif_out = run_ok(&["analyze", dir_s, "--coverage", "--format", "sarif"]);
    let sarif_doc: serde_json::Value = serde_json::from_str(&sarif_out).unwrap();
    let results = sarif_doc["runs"][0]["results"].as_array().unwrap();
    assert!(
        results
            .iter()
            .any(|r| r["ruleId"] == "veryn.IncompleteCoverage"),
        "sarif missing IncompleteCoverage: {sarif_out}"
    );
    assert!(sarif_out.contains("skipped_files"), "sarif: {sarif_out}");

    // 5. gcc
    let gcc_out = run_ok(&["analyze", dir_s, "--coverage", "--format", "gcc"]);
    assert!(
        gcc_out.contains("veryn: note: deep coverage files=3 skipped=1 "),
        "gcc: {gcc_out}"
    );

    // 6. view
    let json_out = run_ok(&["analyze", dir_s, "--coverage", "--format", "json"]);
    fs::write(&report_path, &json_out).unwrap();
    run_ok(&[
        "view",
        report_path.to_str().unwrap(),
        "--3d",
        "--out",
        view_html_path.to_str().unwrap(),
    ]);
    let html = fs::read_to_string(&view_html_path).unwrap();
    assert!(
        html.contains("Coverage: partial |"),
        "view html did not report Coverage: partial"
    );

    // 7. summary
    let summary_out = run_ok(&["analyze", dir_s, "--coverage", "--format", "summary"]);
    assert!(
        summary_out.contains("coverage files=3 skipped=1 "),
        "summary: {summary_out}"
    );

    // 8. statusline
    let sl_out = run_ok(&[
        "statusline",
        dir_s,
        "--report",
        report_path.to_str().unwrap(),
    ]);
    assert!(
        sl_out.trim_end().ends_with(" \u{00b7} coverage incomplete"),
        "statusline: {sl_out}"
    );
}

#[test]
fn case_variants_and_extra_registry_suffixes_are_incomplete() {
    for (filename, content) in [
        ("W.GO", "package main\nfunc f() {}\n"),
        ("w.kts", "fun f() = 1\n"),
        ("w.phtml", "<?php function f() {} ?>\n"),
        ("extra.C", "int f() { return 1; }\n"),
        ("extra.H", "int f(void);\n"),
        ("A.TS", "export const x = 1;\n"),
    ] {
        let dir = TempDir::new("case-variant");
        copy_dir(&repo_root().join("fixtures/ts/loop_guard"), dir.path());
        fs::write(dir.path().join(filename), content).expect("write file");
        let dir_s = dir.path().to_str().unwrap();

        let diff = run_veryn(&["diff", dir_s, dir_s]);
        assert_eq!(diff.status.code(), Some(3), "{filename}");
        let stdout = String::from_utf8(diff.stdout).unwrap();
        assert!(
            stdout.contains("complete=false") && stdout.contains("skipped_files"),
            "{filename}: {stdout}"
        );

        let report_dir = TempDir::new("case-variant-rep");
        let rep = report_dir.path().join("r.json");
        let json_out = run_ok(&["analyze", dir_s, "--coverage", "--format", "json"]);
        fs::write(&rep, &json_out).unwrap();
        let sl = run_ok(&["statusline", dir_s, "--report", rep.to_str().unwrap()]);
        assert!(
            sl.contains("coverage incomplete"),
            "{filename} statusline: {sl}"
        );
    }
}

#[test]
fn shared_route_projects_without_ts_flag_added_c_file() {
    for fixture in [
        "fixtures/route-promote/join_py",
        "fixtures/route-promote/join_js",
        "fixtures/route-promote/join_tsx",
    ] {
        let dir = TempDir::new("shared-plus-c");
        let rep_dir = TempDir::new("shared-plus-c-rep");
        copy_dir(&repo_root().join(fixture), dir.path());
        fs::write(
            dir.path().join("extra.c"),
            "int helper(void) { return 1; }\n",
        )
        .unwrap();
        let dir_s = dir.path().to_str().unwrap();

        let json_out = run_ok(&["analyze", dir_s, "--coverage", "--format", "json"]);
        let doc: serde_json::Value = serde_json::from_str(&json_out).unwrap();
        let skipped = doc["analysis"]["coverage"]["skipped_files"]
            .as_array()
            .expect("skipped_files");
        assert!(
            skipped
                .iter()
                .any(|s| s["path"] == "extra.c" && s["reason"] == "unsupported_language"),
            "{fixture}: extra.c not listed in skipped_files: {skipped:?}"
        );

        let diff = run_veryn(&["diff", dir_s, dir_s]);
        assert_eq!(diff.status.code(), Some(3), "{fixture}");
        let diff_out = String::from_utf8(diff.stdout).unwrap();
        assert!(diff_out.contains("complete=false"), "{fixture}: {diff_out}");

        let rep = rep_dir.path().join("r.json");
        fs::write(&rep, &json_out).unwrap();
        let sl = run_ok(&["statusline", dir_s, "--report", rep.to_str().unwrap()]);
        assert!(
            sl.contains("coverage incomplete"),
            "{fixture} statusline: {sl}"
        );
    }

    // Also cover the shared-only branch in cold/project.rs: a policy with only
    // `lang = "python"` entries (no TypeScript analysis at all, at least one
    // shared report). Add in turn a .c, .go, .vue, and .ts file, and verify
    // each is named by path and reason, diff says complete=false with exit 3,
    // and statusline says coverage incomplete.
    let py_only_policy = "schema_version = 0\n\n[[sink]]\ncallee = { lang = \"python\", module = \"db\", name = \"run_sql\" }\naction = \"query\"\nresource = \"arg:0\"\n";
    let py_src = "import db\n\ndef handle(req):\n    db.run_sql(req)\n";
    for (filename, content, expected_status, expected_cause) in [
        (
            "extra.c",
            "int helper(void) { return 1; }\n",
            "partial",
            "UnsupportedLanguage",
        ),
        (
            "extra.go",
            "package main\nfunc helper() int { return 1 }\n",
            "partial",
            "UnsupportedLanguage",
        ),
        (
            "extra.vue",
            "<template><div/></template>\n",
            "skipped",
            "unsupported_language",
        ),
        (
            "extra.ts",
            "export function helper() { return 1; }\n",
            "partial",
            "IncompleteIndex",
        ),
    ] {
        let dir = TempDir::new("shared-only-plus-file");
        let rep_dir = TempDir::new("shared-only-plus-file-rep");
        fs::write(dir.path().join("policy.toml"), py_only_policy).unwrap();
        fs::write(dir.path().join("app.py"), py_src).unwrap();
        fs::write(dir.path().join(filename), content).unwrap();
        let dir_s = dir.path().to_str().unwrap();

        let json_out = run_ok(&["analyze", dir_s, "--coverage", "--format", "json"]);
        let doc: serde_json::Value = serde_json::from_str(&json_out).unwrap();
        assert!(
            doc["analysis"].is_null(),
            "{filename}: expected null TS analysis: {doc}"
        );
        assert!(
            doc["shared"]["app.py"]["report"].is_object(),
            "{filename}: expected shared report for app.py: {doc}"
        );
        let extra_row = doc["coverage"]["files"]
            .as_array()
            .expect("coverage.files")
            .iter()
            .find(|f| f["path"] == filename)
            .unwrap_or_else(|| panic!("{filename} missing from coverage.files"));
        assert_eq!(
            extra_row["status"], expected_status,
            "{filename}: {extra_row}"
        );
        assert_eq!(
            extra_row["enumeration_complete"], false,
            "{filename}: {extra_row}"
        );
        assert!(
            extra_row["causes"]
                .as_array()
                .expect("causes")
                .iter()
                .any(|c| c == expected_cause),
            "{filename} must record {expected_cause} cause: {extra_row}"
        );

        let diff = run_veryn(&["diff", dir_s, dir_s]);
        assert_eq!(diff.status.code(), Some(3), "{filename}");
        let diff_out = String::from_utf8(diff.stdout).unwrap();
        assert!(
            diff_out.contains("complete=false"),
            "{filename}: {diff_out}"
        );

        let rep = rep_dir.path().join("r.json");
        fs::write(&rep, &json_out).unwrap();
        let sl = run_ok(&["statusline", dir_s, "--report", rep.to_str().unwrap()]);
        assert!(
            sl.contains("coverage incomplete"),
            "{filename} shared-only statusline must be incomplete: {sl}"
        );
    }

    // Prove that an unpromoted file with a syntax sink (`sink_sites > 0`) on
    // the shared-only branch is always incomplete via `syntax_sinks` and
    // `unanalyzed_sink_sites` even without the `sink_sites == 0` branch.
    let dir = TempDir::new("shared-only-c-with-sink");
    let rep_dir = TempDir::new("shared-only-c-with-sink-rep");
    fs::write(
        dir.path().join("policy.toml"),
        "schema_version = 0\n\n[[sink]]\ncallee = { lang = \"python\", module = \"db\", name = \"run_sql\" }\naction = \"query\"\nresource = \"arg:0\"\n\n[[sink]]\ncallee = { lang = \"c\", module = \"db.h\", name = \"run_sql\" }\naction = \"query\"\nresource = \"arg:0\"\n",
    )
    .unwrap();
    fs::write(dir.path().join("app.py"), py_src).unwrap();
    fs::write(
        dir.path().join("extra.c"),
        "#include \"db.h\"\nvoid helper(int x) { run_sql(x); }\n",
    )
    .unwrap();
    let dir_s = dir.path().to_str().unwrap();
    let json_out = run_ok(&["analyze", dir_s, "--coverage", "--format", "json"]);
    let doc: serde_json::Value = serde_json::from_str(&json_out).unwrap();
    assert!(doc["analysis"].is_null(), "expected null TS analysis");
    let extra_row = doc["coverage"]["files"]
        .as_array()
        .expect("coverage.files")
        .iter()
        .find(|f| f["path"] == "extra.c")
        .expect("extra.c row");
    assert!(
        extra_row["sink_sites"].as_u64().unwrap_or(0) > 0,
        "expected sink_sites > 0: {extra_row}"
    );
    let diff = run_veryn(&["diff", dir_s, dir_s]);
    assert_eq!(diff.status.code(), Some(3));
    let diff_out = String::from_utf8(diff.stdout).unwrap();
    assert!(
        diff_out.contains("complete=false") && diff_out.contains("syntax_sinks"),
        "diff: {diff_out}"
    );
    let rep = rep_dir.path().join("r.json");
    fs::write(&rep, &json_out).unwrap();
    let sl = run_ok(&["statusline", dir_s, "--report", rep.to_str().unwrap()]);
    assert!(
        sl.contains("coverage incomplete"),
        "c-with-sink statusline must be incomplete: {sl}"
    );
}

#[test]
fn non_source_files_and_excluded_dirs_keep_complete_ts_project_clean() {
    let dir = TempDir::new("clean-controls");
    let work = TempDir::new("clean-controls-work");
    copy_dir(&repo_root().join("fixtures/ts/loop_guard"), dir.path());
    for rel in [
        "README.md",
        "package.json",
        "tsconfig.json",
        "pyproject.toml",
        "Cargo.toml",
        "src/README.md",
        "src/package.json",
        "src/tsconfig.json",
        "src/pyproject.toml",
        "src/Cargo.toml",
    ] {
        let p = dir.path().join(rel);
        fs::write(&p, "{}\n").unwrap();
    }
    fs::create_dir_all(dir.path().join(".git")).unwrap();
    fs::write(dir.path().join(".git/HEAD"), "ref: refs/heads/main\n").unwrap();
    fs::create_dir_all(dir.path().join("node_modules/pkg")).unwrap();
    fs::write(dir.path().join("node_modules/pkg/index.c"), "int x;\n").unwrap();

    let dir_s = dir.path().to_str().unwrap();
    let diff = run_veryn(&["diff", dir_s, dir_s]);
    assert_eq!(diff.status.code(), Some(0));
    let diff_out = String::from_utf8(diff.stdout).unwrap();
    assert!(
        diff_out.contains("comparable=true complete=true policy_changed=false"),
        "diff: {diff_out}"
    );
    assert!(
        diff_out
            .contains("no lost protections and no new unknowns between these two cold analyses"),
        "diff: {diff_out}"
    );

    let rep = work.path().join("r.json");
    let json_out = run_ok(&["analyze", dir_s, "--coverage", "--format", "json"]);
    fs::write(&rep, &json_out).unwrap();
    let sl = run_ok(&["statusline", dir_s, "--report", rep.to_str().unwrap()]);
    assert!(
        !sl.contains("coverage incomplete"),
        "clean control statusline should not be incomplete: {sl}"
    );

    let view_html = work.path().join("view.html");
    run_ok(&[
        "view",
        rep.to_str().unwrap(),
        "--3d",
        "--out",
        view_html.to_str().unwrap(),
    ]);
    let html = fs::read_to_string(&view_html).unwrap();
    assert!(
        html.contains("Coverage: complete |"),
        "clean control view should be complete"
    );

    let summary = run_ok(&["analyze", dir_s, "--coverage", "--format", "summary"]);
    assert!(summary.contains("excluded directory path=\".git\""));
    assert!(summary.contains("excluded directory path=\"node_modules\""));
}

#[test]
fn metadata_case_variants_and_config_files_are_unknown_language() {
    for rel in [
        "Package.json",
        "Tsconfig.json",
        "Pyproject.toml",
        "cargo.toml",
        "config.json",
        "config.toml",
        "src/Package.json",
        "src/config.json",
    ] {
        let dir = TempDir::new("meta-neg-control");
        copy_dir(&repo_root().join("fixtures/ts/loop_guard"), dir.path());
        fs::write(dir.path().join(rel), "{}\n").unwrap();
        let dir_s = dir.path().to_str().unwrap();

        let json_out = run_ok(&["analyze", dir_s, "--coverage", "--format", "json"]);
        let doc: serde_json::Value = serde_json::from_str(&json_out).unwrap();
        let row = doc["coverage"]["files"]
            .as_array()
            .expect("files")
            .iter()
            .find(|f| f["path"] == rel)
            .unwrap_or_else(|| panic!("{rel} missing from coverage.files"));
        assert_eq!(row["status"], "skipped", "{rel}: {row}");
        assert!(
            row["causes"]
                .as_array()
                .expect("causes")
                .iter()
                .any(|c| c == "unknown_language"),
            "{rel}: {row}"
        );

        let diff = run_veryn(&["diff", dir_s, dir_s]);
        assert_eq!(diff.status.code(), Some(3), "{rel}");
        let diff_out = String::from_utf8(diff.stdout).unwrap();
        assert!(diff_out.contains("complete=false"), "{rel}: {diff_out}");
    }
}

#[test]
fn statusline_catches_depth_cap_unknown_observation() {
    let dir = TempDir::new("depth-cap");
    let work = TempDir::new("depth-cap-work");
    copy_dir(&repo_root().join("fixtures/ts/loop_guard"), dir.path());
    let deep = format!(
        "export function deep() {{ {}return 1;{} }}\n",
        "if (true) { ".repeat(70),
        " }".repeat(70)
    );
    fs::write(dir.path().join("src/deep.ts"), deep).unwrap();

    let dir_s = dir.path().to_str().unwrap();
    let diff = run_veryn(&["diff", dir_s, dir_s]);
    assert_eq!(diff.status.code(), Some(3));
    let diff_out = String::from_utf8(diff.stdout).unwrap();
    assert!(diff_out.contains("complete=false"), "diff: {diff_out}");

    let rep = work.path().join("r.json");
    let json_out = run_ok(&["analyze", dir_s, "--coverage", "--format", "json"]);
    fs::write(&rep, &json_out).unwrap();
    let sl = run_ok(&["statusline", dir_s, "--report", rep.to_str().unwrap()]);
    assert!(
        sl.contains("coverage incomplete"),
        "depth-cap statusline must show coverage incomplete: {sl}"
    );
}

#[test]
fn statusline_matches_self_diff_on_every_fixture_folder() {
    let root = repo_root().join("fixtures");
    let mut stack = vec![root.clone()];
    let mut dirs = Vec::new();
    while let Some(d) = stack.pop() {
        if d.join("policy.toml").exists() || d.join("expected.json").exists() {
            dirs.push(d.clone());
        }
        for entry in fs::read_dir(&d).expect("read fixtures dir") {
            let entry = entry.expect("entry");
            if entry.file_type().expect("type").is_dir() {
                stack.push(entry.path());
            }
        }
    }
    dirs.sort();
    assert!(
        dirs.len() >= 80,
        "expected many fixture folders, found {}",
        dirs.len()
    );

    let work = TempDir::new("fixtures-parity");
    let rep = work.path().join("report.json");
    let mut checked = 0usize;
    let mut skipped = Vec::new();
    for dir in dirs {
        let rel = dir
            .strip_prefix(&root)
            .unwrap()
            .to_string_lossy()
            .into_owned();
        let dir_s = dir.to_str().unwrap();
        let analyze = run_veryn(&["analyze", dir_s, "--coverage", "--format", "json"]);
        if analyze.status.code() != Some(0) {
            skipped.push(rel);
            continue;
        }
        let json_out = String::from_utf8(analyze.stdout).unwrap();
        if !json_out.trim_start().starts_with('{') {
            skipped.push(rel);
            continue;
        }
        fs::write(&rep, &json_out).unwrap();
        let diff = run_veryn(&["diff", dir_s, dir_s]);
        let diff_out = String::from_utf8(diff.stdout).unwrap();
        let sl = run_ok(&["statusline", dir_s, "--report", rep.to_str().unwrap()]);

        let diff_incomplete = diff_out.contains("complete=false");
        let sl_incomplete = sl.contains("coverage incomplete");
        assert_eq!(
            diff.status.code(),
            Some(if diff_incomplete { 3 } else { 0 }),
            "unexpected diff exit code on {rel}: code={:?}\n  diff={diff_out}",
            diff.status.code()
        );
        assert_eq!(
            sl_incomplete, diff_incomplete,
            "mismatch on {rel}: diff_incomplete={diff_incomplete} sl_incomplete={sl_incomplete}\n  sl={sl}\n  diff={diff_out}",
        );
        checked += 1;
    }
    assert!(
        skipped.is_empty(),
        "skipped {} fixture folders: {skipped:?}",
        skipped.len()
    );
    assert!(
        checked >= 80,
        "expected >=80 checked folders, got {checked}"
    );
}

#[test]
fn adding_extra_c_preserves_obligations_on_loop_guard_and_join_py() {
    let extract_obligations = |doc: &serde_json::Value| -> Vec<serde_json::Value> {
        let strip_evidence_digests = |mut ob: serde_json::Value| -> serde_json::Value {
            if let Some(ev_arr) = ob.get_mut("evidence").and_then(|v| v.as_array_mut()) {
                for ev in ev_arr {
                    if let Some(obj) = ev.as_object_mut() {
                        obj.remove("inputs_digest");
                        obj.remove("id");
                    }
                }
            }
            ob
        };
        let mut out = Vec::new();
        if let Some(arr) = doc["analysis"]["obligations"].as_array() {
            out.extend(arr.iter().cloned().map(&strip_evidence_digests));
        }
        if let Some(shared) = doc["shared"].as_object() {
            for (_path, entry) in shared {
                if let Some(arr) = entry["report"]["obligations"].as_array() {
                    out.extend(arr.iter().cloned().map(&strip_evidence_digests));
                }
                if let Some(arr) = entry["unmatched"].as_array() {
                    out.extend(arr.iter().cloned());
                }
            }
        }
        out
    };

    for fixture in ["fixtures/ts/loop_guard", "fixtures/route-promote/join_py"] {
        let base_dir = TempDir::new("ob-eq-base");
        let with_c_dir = TempDir::new("ob-eq-with-c");
        copy_dir(&repo_root().join(fixture), base_dir.path());
        copy_dir(&repo_root().join(fixture), with_c_dir.path());
        fs::write(
            with_c_dir.path().join("extra.c"),
            "int helper(void) { return 1; }\n",
        )
        .unwrap();

        let base_json = run_ok(&[
            "analyze",
            base_dir.path().to_str().unwrap(),
            "--coverage",
            "--format",
            "json",
        ]);
        let with_c_json = run_ok(&[
            "analyze",
            with_c_dir.path().to_str().unwrap(),
            "--coverage",
            "--format",
            "json",
        ]);
        let base_doc: serde_json::Value = serde_json::from_str(&base_json).unwrap();
        let with_c_doc: serde_json::Value = serde_json::from_str(&with_c_json).unwrap();

        let base_obs = extract_obligations(&base_doc);
        let with_c_obs = extract_obligations(&with_c_doc);
        assert!(
            !base_obs.is_empty(),
            "{fixture}: expected non-empty obligations"
        );
        assert_eq!(
            base_obs, with_c_obs,
            "{fixture}: obligations (id, state, evidence, order) must be equal with and without extra.c"
        );

        assert_ne!(
            base_doc["coverage"], with_c_doc["coverage"],
            "{fixture}: coverage must differ when extra.c is added"
        );
        assert_ne!(
            base_doc["inputs"]["project_digest"], with_c_doc["inputs"]["project_digest"],
            "{fixture}: project_digest must differ when extra.c is added"
        );

        let diff_c = run_veryn(&[
            "diff",
            with_c_dir.path().to_str().unwrap(),
            with_c_dir.path().to_str().unwrap(),
        ]);
        assert_eq!(diff_c.status.code(), Some(3), "{fixture} with extra.c");
        let diff_c_out = String::from_utf8(diff_c.stdout).unwrap();
        assert!(
            diff_c_out.contains("complete=false"),
            "{fixture} with extra.c diff: {diff_c_out}"
        );
    }
}

#[test]
fn failed_python_index_on_shared_only_branch_keeps_its_own_cause() {
    let dir = TempDir::new("shared-only-py-failed");
    let rep_dir = TempDir::new("shared-only-py-failed-rep");
    let py_only_policy = "schema_version = 0\n\n[[sink]]\ncallee = { lang = \"python\", module = \"db\", name = \"run_sql\" }\naction = \"query\"\nresource = \"arg:0\"\n";
    let py_src = "import db\n\ndef handle(req):\n    db.run_sql(req)\n";
    let deep_py = format!(
        "def deep():\n    return {}1{}\n",
        "(".repeat(1030),
        ")".repeat(1030)
    );
    fs::write(dir.path().join("policy.toml"), py_only_policy).unwrap();
    fs::write(dir.path().join("app.py"), py_src).unwrap();
    fs::write(dir.path().join("deep.py"), deep_py).unwrap();

    let dir_s = dir.path().to_str().unwrap();
    let json_out = run_ok(&["analyze", dir_s, "--coverage", "--format", "json"]);
    let doc: serde_json::Value = serde_json::from_str(&json_out).unwrap();
    assert!(doc["analysis"].is_null(), "expected null TS analysis");
    assert!(
        doc["shared"]["app.py"]["report"].is_object(),
        "expected shared report for app.py"
    );
    assert!(
        doc["shared"].get("deep.py").is_none(),
        "failed index file must not have a shared report"
    );

    let deep_row = doc["coverage"]["files"]
        .as_array()
        .expect("coverage.files")
        .iter()
        .find(|f| f["path"] == "deep.py")
        .expect("deep.py row");
    assert_eq!(deep_row["status"], "failed", "deep.py row: {deep_row}");
    assert_eq!(
        deep_row["enumeration_complete"], false,
        "deep.py row: {deep_row}"
    );
    let causes = deep_row["causes"].as_array().expect("deep.py causes");
    assert!(
        !causes.is_empty(),
        "deep.py must keep its index failure cause: {deep_row}"
    );
    assert!(
        !causes.iter().any(|c| c == "UnsupportedLanguage"),
        "failed .py row must not get UnsupportedLanguage: {deep_row}"
    );

    let py_lang = doc["coverage"]["languages"]
        .as_array()
        .expect("coverage.languages")
        .iter()
        .find(|l| l["language"] == "python")
        .expect("python language row");
    assert_eq!(
        py_lang["enumeration_complete"], false,
        "python language row must stay incomplete: {py_lang}"
    );

    let diff = run_veryn(&["diff", dir_s, dir_s]);
    assert_eq!(diff.status.code(), Some(3));
    let diff_out = String::from_utf8(diff.stdout).unwrap();
    assert!(diff_out.contains("complete=false"), "diff: {diff_out}");

    let rep = rep_dir.path().join("r.json");
    fs::write(&rep, &json_out).unwrap();
    let sl = run_ok(&["statusline", dir_s, "--report", rep.to_str().unwrap()]);
    assert!(
        sl.contains("coverage incomplete"),
        "statusline must say coverage incomplete: {sl}"
    );
}
