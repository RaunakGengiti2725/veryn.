#[path = "support/guide.rs"]
mod guide;

use guide::{copy_dir, indent, owned::backticks, without_comments};
use serde_json::{Value, json};
use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
    sync::OnceLock,
    sync::atomic::{AtomicUsize, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};

const GUIDE: &str = include_str!("../../../docs/whyflow.md");
const INTRO: &str = "View a saved report with WhyFlow";
const PROJECT_SVG: &str = "Project reports in SVG";
const OUTPUT_ERRORS: &str = "Output and errors";

/// The paragraphs a reader sees below the heading `title` at `level` (1 or 2),
/// each joined to one line. Fences, HTML comments and indented code are left out.
/// Same rules as diff_classes_guide.rs::paragraphs (a28fa4c5c1f0).
fn paragraphs_at(guide: &str, level: usize, title: &str) -> Vec<String> {
    let mut found = Vec::new();
    let mut inside = false;
    let mut fence = None;
    let mut comment = false;
    let mut open = String::new();
    for line in guide.lines().chain([""]) {
        let text = line.trim();
        let block = indent(line) < 4;
        if let Some((mark, length)) = fence {
            if block && text.len() >= length && text.chars().all(|c| c == mark) {
                fence = None;
            }
            continue;
        }
        if comment {
            comment = !text.contains("-->");
            continue;
        }
        if !block && open.is_empty() {
            continue;
        }

        let run = |mark: char| text.chars().take_while(|c| *c == mark).count();
        let opened = if !block {
            None
        } else if run('~') >= 3 {
            Some(('~', run('~')))
        } else if run('`') >= 3 && !text[run('`')..].contains('`') {
            Some(('`', run('`')))
        } else {
            None
        };
        let hidden = block && text.starts_with("<!--");
        let after = &text[run('#')..];
        let hashes = block
            && (1..=6).contains(&run('#'))
            && (after.is_empty() || after.starts_with([' ', '\t']));
        let underline = block
            && !open.is_empty()
            && !text.is_empty()
            && (run('=') == text.len() || run('-') == text.len());
        if !(text.is_empty() || opened.is_some() || hidden || hashes || underline) {
            if !open.is_empty() {
                open.push(' ');
            }
            open.push_str(text);
            continue;
        }

        let paragraph = std::mem::take(&mut open);
        let was_inside = inside;
        if hashes && run('#') <= 2 {
            inside = run('#') == level && after.trim() == title;
        } else if underline {
            let under_level = if run('=') > 0 { 1 } else { 2 };
            inside = under_level == level && paragraph == title;
        }
        if was_inside && !underline && !paragraph.is_empty() {
            found.push(without_comments(&paragraph));
        }
        fence = opened;
        comment = hidden && !text.contains("-->");
    }
    found
}

fn paragraphs(guide: &str, title: &str) -> Vec<String> {
    paragraphs_at(guide, 2, title)
}

// Adapted from diff_classes_guide.rs::blocks to expose `sh` fences alongside paragraphs.
fn blocks_at(guide: &str, level: usize, title: &str) -> Vec<String> {
    let mut body = String::new();
    let mut fence = None;
    let mut comment = false;
    let mut code: Vec<&str> = Vec::new();
    for line in guide.lines() {
        let text = line.trim();
        let block = indent(line) < 4;
        if let Some((mark, len, is_sh)) = fence {
            if block && text.len() >= len && text.chars().all(|c| c == mark) {
                if is_sh && !code.is_empty() {
                    let joined = code.iter().map(|l| l.trim()).collect::<Vec<_>>().join("\n");
                    body.push_str(&format!("\n\0sh: {joined}\n"));
                }
                code.clear();
                body.push('\n');
                fence = None;
            } else {
                code.push(line);
            }
            continue;
        }
        if comment || (block && text.starts_with("<!--")) {
            comment = !text.contains("-->");
            body.push('\n');
            continue;
        }
        let len = text.chars().take_while(|c| text.starts_with(*c)).count();
        if block && len >= 3 && text.starts_with(['~', '`']) {
            fence = Some((
                text.chars().next().unwrap(),
                len,
                text[len..].trim() == "sh",
            ));
            body.push('\n');
        } else if block {
            body.push_str(line);
            body.push('\n');
        } else {
            body.push('\n');
        }
    }
    paragraphs_at(&body, level, title)
}

fn temp_dir(tag: &str) -> PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!(
        "view-guide-{tag}-{}-{stamp}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn run_veryn(cwd: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_veryn"))
        .current_dir(cwd)
        .args(args)
        .output()
        .unwrap()
}

struct Runs {
    workspace_svg: String,
    comparison_html: String,
    svg_with_before: String,
    svg_without_before: String,
    schema0_svg_ok: bool,
    schema0_html_ok: bool,
    schema1_svg_ok: bool,
    schema1_html_ok: bool,
    bad_schema_out: Output,
    bad_schema_created: bool,
    mixed_svg: String,
    mixed_3d_html: String,
    mixed_unmatched: usize,
    mixed_syntax_sinks: usize,
    plain_project_svg: String,
    shared_state_and_fail_svg: String,
    control_chars_svg: String,
    overwrite_out: Output,
    overwrite_bytes: Vec<u8>,
    bad_args_out: Output,
    bad_args_created: bool,
    bad_ext_out: Output,
    bad_ext_created: bool,
    unreadable_missing_out: Output,
    unreadable_missing_created: bool,
    unreadable_json_out: Output,
    unreadable_json_created: bool,
    unwritable_out: Output,
    malformed_shared_svg_out: Output,
    malformed_shared_svg_created: bool,
    malformed_shared_html_out: Output,
    malformed_shared_html_created: bool,
}

fn runs() -> &'static Runs {
    static RUNS: OnceLock<Runs> = OnceLock::new();
    RUNS.get_or_init(|| {
        let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let work = temp_dir("runs");

        // Copy fixtures into temp workspace at the same relative paths as the guide.
        let cp01_rel = Path::new("fixtures/ts/cp01_workspace_family");
        copy_dir(&repo.join(cp01_rel), &work.join(cp01_rel));
        let f03_rel = Path::new("fixtures/ts/f03_alt_branch_join");
        copy_dir(&repo.join(f03_rel), &work.join(f03_rel));
        let mixed_rel = Path::new("fixtures/universal/mixed");
        copy_dir(&repo.join(mixed_rel), &work.join(mixed_rel));

        // 1. First sh block: veryn view fixtures/ts/cp01_workspace_family/expected.json --out workspace.svg
        let out1 = run_veryn(
            &work,
            &[
                "view",
                "fixtures/ts/cp01_workspace_family/expected.json",
                "--out",
                "workspace.svg",
            ],
        );
        assert!(out1.status.success(), "{out1:?}");
        let workspace_svg = fs::read_to_string(work.join("workspace.svg")).unwrap();

        // Generate two distinct reports for after.json (cp01) and before.json (f03).
        fs::copy(
            work.join("fixtures/ts/cp01_workspace_family/expected.json"),
            work.join("after.json"),
        )
        .unwrap();
        let f03_plain = run_veryn(
            &work,
            &[
                "analyze",
                "fixtures/ts/f03_alt_branch_join",
                "--format",
                "json",
            ],
        );
        assert!(f03_plain.status.success(), "{f03_plain:?}");
        fs::write(work.join("before.json"), &f03_plain.stdout).unwrap();

        // 2. Second sh block: veryn view after.json --before before.json --out comparison.html
        let out2 = run_veryn(
            &work,
            &[
                "view",
                "after.json",
                "--before",
                "before.json",
                "--out",
                "comparison.html",
            ],
        );
        assert!(out2.status.success(), "{out2:?}");
        let comparison_html = fs::read_to_string(work.join("comparison.html")).unwrap();

        // SVG with --before vs without --before.
        let out_with_before = run_veryn(
            &work,
            &[
                "view",
                "after.json",
                "--before",
                "before.json",
                "--out",
                "with_before.svg",
            ],
        );
        assert!(out_with_before.status.success(), "{out_with_before:?}");
        let svg_with_before = fs::read_to_string(work.join("with_before.svg")).unwrap();
        let svg_without_before = workspace_svg.clone();

        // 3. Schema acceptance: veryn.analysis/0 and veryn.analysis/1 (both svg and html), plus wrong schema.
        let schema0_html = run_veryn(&work, &["view", "after.json", "--out", "schema0.html"]);
        let schema0_svg_ok = out1.status.success();
        let schema0_html_ok = schema0_html.status.success();

        let mixed_analyze = run_veryn(
            &work,
            &["analyze", "fixtures/universal/mixed", "--format", "json"],
        );
        assert!(mixed_analyze.status.success(), "{mixed_analyze:?}");
        let mixed_doc: Value = serde_json::from_slice(&mixed_analyze.stdout).unwrap();
        assert_eq!(mixed_doc["schema"], "veryn.analysis/1");
        fs::write(work.join("mixed.json"), &mixed_analyze.stdout).unwrap();
        let mixed_unmatched: usize = mixed_doc["shared"]
            .as_object()
            .unwrap()
            .values()
            .map(|f| f["unmatched"].as_array().unwrap().len())
            .sum();
        let mixed_syntax_sinks = mixed_doc["syntax_sinks"].as_array().unwrap().len();

        let s1_svg = run_veryn(&work, &["view", "mixed.json", "--out", "mixed.svg"]);
        assert!(s1_svg.status.success(), "{s1_svg:?}");
        let s1_html = run_veryn(&work, &["view", "mixed.json", "--out", "mixed.html"]);
        let s1_3d = run_veryn(
            &work,
            &["view", "mixed.json", "--3d", "--out", "mixed_3d.html"],
        );
        assert!(s1_3d.status.success(), "{s1_3d:?}");
        let schema1_svg_ok = s1_svg.status.success();
        let schema1_html_ok = s1_html.status.success();
        let mixed_svg = fs::read_to_string(work.join("mixed.svg")).unwrap();
        let mixed_3d_html = fs::read_to_string(work.join("mixed_3d.html")).unwrap();

        fs::write(
            work.join("bad_schema.json"),
            br#"{"schema":"veryn.analysis/2"}"#,
        )
        .unwrap();
        let bad_schema_out = run_veryn(
            &work,
            &["view", "bad_schema.json", "--out", "bad_schema.svg"],
        );
        let bad_schema_created = work.join("bad_schema.svg").exists();

        // Project report WITHOUT a shared section (f03 --coverage -> single header line).
        let f03_proj = run_veryn(
            &work,
            &[
                "analyze",
                "fixtures/ts/f03_alt_branch_join",
                "--coverage",
                "--format",
                "json",
            ],
        );
        assert!(f03_proj.status.success(), "{f03_proj:?}");
        fs::write(work.join("f03_project.json"), &f03_proj.stdout).unwrap();
        let f03_proj_svg = run_veryn(
            &work,
            &["view", "f03_project.json", "--out", "f03_project.svg"],
        );
        assert!(f03_proj_svg.status.success(), "{f03_proj_svg:?}");
        let plain_project_svg = fs::read_to_string(work.join("f03_project.svg")).unwrap();

        // Synthetic project report with a Python shared result (with its own state) + a failed file.
        let f03_plain_doc: Value = serde_json::from_slice(&f03_plain.stdout).unwrap();
        let mut shared_doc = mixed_doc.clone();
        shared_doc["shared"] = json!({
            "app.py": {
                "grammar": "python",
                "failure": null,
                "report": f03_plain_doc,
                "unmatched": []
            },
            "broken.js": {
                "grammar": "javascript",
                "failure": "Compile",
                "report": null,
                "unmatched": []
            }
        });
        fs::write(
            work.join("shared_state.json"),
            serde_json::to_vec(&shared_doc).unwrap(),
        )
        .unwrap();
        let shared_state_out = run_veryn(
            &work,
            &["view", "shared_state.json", "--out", "shared_state.svg"],
        );
        assert!(shared_state_out.status.success(), "{shared_state_out:?}");
        let shared_state_and_fail_svg = fs::read_to_string(work.join("shared_state.svg")).unwrap();

        // Synthetic report with U+2028 line separator and U+202E bidi control in report text.
        let mut ctrl_doc = mixed_doc;
        ctrl_doc["syntax_sinks"] = json!([{
            "language": "go",
            "at": "a.go:1:1",
            "callee": "sink\u{2028}line\u{202E}bidi",
            "state": "Unknown(UnsupportedLanguage)"
        }]);
        ctrl_doc.as_object_mut().unwrap().remove("shared");
        fs::write(
            work.join("ctrl.json"),
            serde_json::to_vec(&ctrl_doc).unwrap(),
        )
        .unwrap();
        let ctrl_out = run_veryn(&work, &["view", "ctrl.json", "--out", "ctrl.svg"]);
        assert!(ctrl_out.status.success(), "{ctrl_out:?}");
        let control_chars_svg = fs::read_to_string(work.join("ctrl.svg")).unwrap();

        // 4. Output and errors.
        let existing = work.join("existing.svg");
        fs::write(&existing, b"keep-these-bytes").unwrap();
        let overwrite_out = run_veryn(&work, &["view", "after.json", "--out", "existing.svg"]);
        let overwrite_bytes = fs::read(&existing).unwrap();

        let bad_args_out = run_veryn(&work, &["view", "after.json", "--bogus", "bad_args.svg"]);
        let bad_args_created = work.join("bad_args.svg").exists();

        let bad_ext_out = run_veryn(&work, &["view", "after.json", "--out", "bad_ext.png"]);
        let bad_ext_created = work.join("bad_ext.png").exists();

        let unreadable_missing_out = run_veryn(
            &work,
            &["view", "does_not_exist.json", "--out", "missing.svg"],
        );
        let unreadable_missing_created = work.join("missing.svg").exists();

        fs::write(work.join("not_json.json"), b"not json at all").unwrap();
        let unreadable_json_out =
            run_veryn(&work, &["view", "not_json.json", "--out", "not_json.svg"]);
        let unreadable_json_created = work.join("not_json.svg").exists();

        let unwritable_out = run_veryn(
            &work,
            &["view", "after.json", "--out", "no_such_dir/out.svg"],
        );

        let malformed_shared = json!({
            "schema": "veryn.analysis/1",
            "analysis": null,
            "syntax_sinks": [],
            "syntax_guards": [],
            "shared": { "file.ts": { "findings": [] } }
        });
        fs::write(
            work.join("bad_shared.json"),
            serde_json::to_vec(&malformed_shared).unwrap(),
        )
        .unwrap();
        let malformed_shared_svg_out = run_veryn(
            &work,
            &["view", "bad_shared.json", "--out", "bad_shared.svg"],
        );
        let malformed_shared_svg_created = work.join("bad_shared.svg").exists();
        let malformed_shared_html_out = run_veryn(
            &work,
            &["view", "bad_shared.json", "--out", "bad_shared.html"],
        );
        let malformed_shared_html_created = work.join("bad_shared.html").exists();

        let _ = fs::remove_dir_all(&work);

        Runs {
            workspace_svg,
            comparison_html,
            svg_with_before,
            svg_without_before,
            schema0_svg_ok,
            schema0_html_ok,
            schema1_svg_ok,
            schema1_html_ok,
            bad_schema_out,
            bad_schema_created,
            mixed_svg,
            mixed_3d_html,
            mixed_unmatched,
            mixed_syntax_sinks,
            plain_project_svg,
            shared_state_and_fail_svg,
            control_chars_svg,
            overwrite_out,
            overwrite_bytes,
            bad_args_out,
            bad_args_created,
            bad_ext_out,
            bad_ext_created,
            unreadable_missing_out,
            unreadable_missing_created,
            unreadable_json_out,
            unreadable_json_created,
            unwritable_out,
            malformed_shared_svg_out,
            malformed_shared_svg_created,
            malformed_shared_html_out,
            malformed_shared_html_created,
        }
    })
}

fn find_para<'a>(paras: &'a [String], needle: &str, label: &str) -> Result<&'a str, String> {
    paras
        .iter()
        .find(|p| p.contains(needle))
        .map(String::as_str)
        .ok_or_else(|| format!("missing paragraph for {label}"))
}

fn parse_backtick_code(text: &str, prefix: &str, label: &str) -> Result<i32, String> {
    let (_, after) = text
        .split_once(prefix)
        .ok_or_else(|| format!("missing code phrase for {label}"))?;
    let code = backticks(after)
        .into_iter()
        .next()
        .ok_or_else(|| format!("missing backtick code for {label}"))?;
    code.parse::<i32>()
        .map_err(|_| format!("invalid exit code {code:?} for {label}"))
}

fn check(guide: &str) -> Result<(), String> {
    let intro_all = blocks_at(guide, 1, INTRO);
    if intro_all.is_empty() {
        return Err("missing first section".into());
    }
    let sh_cmds: Vec<String> = intro_all
        .iter()
        .filter_map(|p| p.strip_prefix("\0sh: ").map(str::to_owned))
        .collect();
    let intro_paras: Vec<String> = intro_all
        .into_iter()
        .filter(|p| !p.starts_with("\0sh: "))
        .collect();

    let proj_paras = paragraphs(guide, PROJECT_SVG);
    if proj_paras.is_empty() {
        return Err("missing Project reports in SVG section".into());
    }
    let err_paras = paragraphs(guide, OUTPUT_ERRORS);
    if err_paras.is_empty() {
        return Err("missing Output and errors section".into());
    }

    let r = runs();

    // 1. First section: both schema names accepted without rerunning analysis, unknown schema refused.
    let intro_p1 = find_para(&intro_paras, "`veryn view`", "intro schemas")?;
    let intro_bt = backticks(intro_p1);
    let schemas: Vec<&str> = intro_bt
        .iter()
        .filter(|s| s.starts_with("veryn."))
        .map(String::as_str)
        .collect();
    if schemas != ["veryn.analysis/0", "veryn.analysis/1"] {
        return Err(format!("unexpected schema list in intro: {schemas:?}"));
    }
    if !intro_p1.contains("Both views read `veryn.analysis/0` JSON without rerunning analysis.") {
        return Err(
            "missing 'Both views read `veryn.analysis/0` JSON without rerunning analysis.'".into(),
        );
    }
    if !intro_p1.contains("Both views also read `veryn.analysis/1` project reports.") {
        return Err("missing 'Both views also read `veryn.analysis/1` project reports.'".into());
    }
    if !(r.schema0_svg_ok && r.schema0_html_ok && r.schema1_svg_ok && r.schema1_html_ok) {
        return Err("accepted schemas failed to render".into());
    }
    if r.bad_schema_out.status.code() != Some(2) || r.bad_schema_created {
        return Err("unsupported schema was not refused with exit 2".into());
    }
    let order_para = find_para(
        &intro_paras,
        "To switch between two reports in a browser,",
        "report order",
    )?;
    if !order_para.contains("put the newer one first:") {
        return Err("missing 'put the newer one first:'".into());
    }

    // 2. Both sh blocks in first section.
    if sh_cmds.len() != 2 {
        return Err(format!(
            "expected 2 sh blocks in intro, got {}",
            sh_cmds.len()
        ));
    }
    let cmd1: Vec<&str> = sh_cmds[0].split_whitespace().collect();
    if cmd1
        != [
            "veryn",
            "view",
            "fixtures/ts/cp01_workspace_family/expected.json",
            "--out",
            "workspace.svg",
        ]
    {
        return Err(format!("unexpected sh block 1: {}", sh_cmds[0]));
    }
    let cmd2: Vec<&str> = sh_cmds[1].split_whitespace().collect();
    if cmd2
        != [
            "veryn",
            "view",
            "after.json",
            "--before",
            "before.json",
            "--out",
            "comparison.html",
        ]
    {
        return Err(format!("unexpected sh block 2: {}", sh_cmds[1]));
    }
    if !r.workspace_svg.starts_with("<svg ") {
        return Err("workspace.svg did not start with <svg".into());
    }

    // 3. HTML After/Before, no scripts/network, independent layout, SVG ignores --before.
    let html_para = find_para(&intro_paras, "The page opens on ", "HTML behavior")?;
    let opens_on = html_para
        .split_once("The page opens on **")
        .and_then(|(_, rest)| rest.split_once("**."))
        .map(|(w, _)| w)
        .ok_or("missing 'The page opens on **...**.'")?;
    let select_other = html_para
        .split_once("Select **")
        .and_then(|(_, rest)| rest.split_once("** to see the earlier report."))
        .map(|(w, _)| w)
        .ok_or("missing 'Select **...** to see the earlier report.'")?;
    if !r.comparison_html.contains(&format!(
        r#"id="after" name="view" checked><label for="after">{opens_on}</label>"#
    )) {
        return Err(format!("HTML does not open on {opens_on}"));
    }
    if !r.comparison_html.contains(&format!(
        r#"id="before" name="view"><label for="before">{select_other}</label>"#
    )) {
        return Err(format!("HTML does not offer {select_other}"));
    }
    if !html_para.contains("Each diagram has its own layout.") {
        return Err("missing 'Each diagram has its own layout.'".into());
    }
    if !html_para.contains("A change in position alone does not indicate a change in state.") {
        return Err("missing position/state sentence".into());
    }
    if !r.comparison_html.contains(&format!(
        "<section class=\"after\">{}</section>",
        r.workspace_svg
    )) {
        return Err("HTML after diagram differs from standalone layout".into());
    }
    if !html_para.contains("The page needs no scripts or network access.") {
        return Err("missing 'no scripts or network access' sentence".into());
    }
    let lower_html = r
        .comparison_html
        .to_ascii_lowercase()
        .replace(r#"xmlns="http://www.w3.org/2000/svg""#, "");
    if lower_html.contains("<script")
        || lower_html.contains("http://")
        || lower_html.contains("https://")
        || lower_html.contains("src=")
        || lower_html.contains("href=")
        || !r.comparison_html.contains("default-src 'none'")
    {
        return Err("HTML contains script or network address".into());
    }
    if !html_para.contains("An SVG shows only the newer report, even if you supply `--before`.") {
        return Err("missing SVG --before sentence".into());
    }
    if r.svg_with_before != r.svg_without_before {
        return Err("SVG output changed when --before was supplied".into());
    }

    // 4. "Project reports in SVG" section.
    let proj_p1 = find_para(&proj_paras, "second line", "project SVG header/shared")?;
    if !proj_p1.contains("The SVG header shows the same coverage summary as the 3D view.") {
        return Err(
            "missing 'The SVG header shows the same coverage summary as the 3D view.'".into(),
        );
    }
    let svg_summary = r
        .mixed_svg
        .split_once("Coverage: ")
        .and_then(|(_, rest)| rest.split_once('<'))
        .map(|(s, _)| format!("Coverage: {s}"))
        .ok_or("missing coverage summary in mixed SVG")?;
    let html_3d_summary = r
        .mixed_3d_html
        .split_once("Coverage: ")
        .and_then(|(_, rest)| rest.split_once('<'))
        .map(|(s, _)| format!("Coverage: {s}"))
        .ok_or("missing coverage summary in mixed 3D HTML")?;
    if svg_summary != html_3d_summary {
        return Err(format!(
            "SVG coverage summary differs from 3D view: svg={svg_summary:?} 3d={html_3d_summary:?}"
        ));
    }
    if !proj_p1
        .contains("When the report includes a shared section, its counts appear on a second line.")
    {
        return Err("missing shared counts second line sentence".into());
    }
    if !proj_p1.contains(
        "The SVG shows results for Python, JavaScript and TSX files with their own states.",
    ) {
        return Err("missing Python/JavaScript/TSX states sentence".into());
    }
    if !proj_p1.contains("Calls without a result and files whose analysis failed appear as dashed `Unknown` cards with the recorded cause.") {
        return Err("missing calls-without-result / failed-files dashed Unknown sentence".into());
    }
    // Check header second line on mixed (has shared) vs plain project (no shared).
    if !r.mixed_svg.contains("Coverage: partial") || !r.mixed_svg.contains("Shared files: 1") {
        return Err("mixed SVG missing coverage or shared counts second line".into());
    }
    if !r.plain_project_svg.contains("Coverage:") || r.plain_project_svg.contains("Shared files:") {
        return Err("plain project SVG header mismatch".into());
    }
    // Check calls without a result on mixed fixture (workflow.py, UnsupportedResolution).
    if r.mixed_svg
        .matches(r#"class="sink shared" data-state="Unknown""#)
        .count()
        != r.mixed_unmatched
        || !r
            .mixed_svg
            .contains(r#"data-cause="UnsupportedResolution""#)
        || !r.mixed_svg.contains("stroke-dasharray=")
    {
        return Err("mixed SVG missing dashed Unknown shared unmatched card with cause".into());
    }
    // Check shared result with its own state (Established) and failed file (Compile -> UnsupportedResolution).
    if !r.shared_state_and_fail_svg.contains("edge-Established")
        || !r.shared_state_and_fail_svg.contains(
            r#"class="sink file" data-state="Unknown" data-cause="UnsupportedResolution""#,
        )
    {
        return Err("shared result state or failed file card missing in SVG".into());
    }

    let proj_p2 = find_para(
        &proj_paras,
        "Syntax-only sinks",
        "project SVG syntax/control",
    )?;
    let syntax_label = proj_p2
        .split_once("appear in the sink lane as dashed `")
        .and_then(|(_, rest)| rest.split_once("` cards with no edges."))
        .map(|(w, _)| w)
        .ok_or(
            "missing syntax-only sink dashed Unknown (UnsupportedLanguage) with no edges sentence",
        )?;
    if !r.mixed_svg.contains(&format!("<title>{syntax_label}:"))
        || r.mixed_svg
            .matches(r#"class="sink syntax" data-state="Unknown" data-cause="UnsupportedLanguage""#)
            .count()
            != r.mixed_syntax_sinks
        || r.mixed_svg.contains(r#"class="edge-"#)
    {
        return Err(format!("syntax-only sinks check failed for {syntax_label}"));
    }
    if !proj_p2.contains("When no deep analysis ran, the guard lane shows a no-data card.") {
        return Err("missing no-deep-analysis no-data card sentence".into());
    }
    if !r.mixed_svg.contains("no guard data in this report") {
        return Err("mixed SVG missing no-data card".into());
    }
    if !proj_p2.contains("The SVG displays line separators and bidirectional control characters in report text as spaces.") {
        return Err("missing control characters sentence".into());
    }
    if r.control_chars_svg.contains('\u{2028}')
        || r.control_chars_svg.contains('\u{202E}')
        || !r.control_chars_svg.contains("sink line bidi")
    {
        return Err("SVG did not replace line separator and bidi control with spaces".into());
    }

    // 5. "Output and errors" section.
    let err_p = find_para(&err_paras, "overwrites", "output and errors")?;
    if !err_p.contains("The command never overwrites a file.") {
        return Err("missing 'The command never overwrites a file.'".into());
    }
    let code_64 = parse_backtick_code(err_p, "It exits with code ", "invalid args/ext code")?;
    if !err_p.contains(&format!(
        "It exits with code `{code_64}` for invalid arguments or an extension other than "
    )) {
        return Err("missing 'for invalid arguments or an extension other than'".into());
    }
    let (_, after_ext) = err_p
        .split_once("an extension other than ")
        .ok_or("missing allowed extension list")?;
    let (ext_part, _) = after_ext
        .split_once(". It exits")
        .ok_or("missing period after extension list")?;
    let guide_exts: BTreeSet<String> = backticks(ext_part).into_iter().collect();
    let expected_exts: BTreeSet<String> =
        [".svg", ".html"].into_iter().map(str::to_owned).collect();
    if guide_exts != expected_exts {
        return Err(format!(
            "extension list mismatch: guide={guide_exts:?} expected={expected_exts:?}"
        ));
    }

    let code_2_first = parse_backtick_code(
        err_p,
        "or `.html`. It exits with code ",
        "read/layout/write error code",
    )?;
    let code_2_second = parse_backtick_code(
        err_p,
        "rejects a malformed `shared` section with exit code ",
        "malformed shared code",
    )?;
    if !err_p.contains("cannot read a report, validate the layout, or write the output.") {
        return Err("missing read/layout/write error list".into());
    }

    // Verify real exit codes and no output files created on error.
    if r.overwrite_out.status.code() != Some(code_2_first)
        || r.overwrite_bytes != b"keep-these-bytes"
    {
        return Err(format!("overwrite check failed for code {code_2_first}"));
    }
    if r.bad_args_out.status.code() != Some(code_64) || r.bad_args_created {
        return Err(format!(
            "bad args did not exit {code_64} without creating file"
        ));
    }
    if r.bad_ext_out.status.code() != Some(code_64) || r.bad_ext_created {
        return Err(format!(
            "bad extension did not exit {code_64} without creating file"
        ));
    }
    if r.unreadable_missing_out.status.code() != Some(code_2_first)
        || r.unreadable_missing_created
        || r.unreadable_json_out.status.code() != Some(code_2_first)
        || r.unreadable_json_created
    {
        return Err(format!(
            "unreadable report did not exit {code_2_first} without creating file"
        ));
    }
    if r.unwritable_out.status.code() != Some(code_2_first) {
        return Err(format!("unwritable path did not exit {code_2_first}"));
    }
    if r.malformed_shared_svg_out.status.code() != Some(code_2_second)
        || r.malformed_shared_svg_created
        || r.malformed_shared_html_out.status.code() != Some(code_2_second)
        || r.malformed_shared_html_created
    {
        return Err(format!(
            "malformed shared did not exit {code_2_second} without creating file"
        ));
    }

    Ok(())
}

fn lf(text: &str) -> String {
    text.replace("\r\n", "\n")
}

fn replace_once(text: &str, from: &str, to: &str) -> String {
    assert_eq!(
        text.matches(from).count(),
        1,
        "expected 1 match for {from:?}"
    );
    text.replacen(from, to, 1)
}

fn section_body(guide: &str, heading: &str) -> String {
    let norm = lf(guide);
    let marker = format!("{heading}\n");
    let start = norm.find(&marker).unwrap();
    let rest = &norm[start + marker.len()..];
    let end = rest.find("\n## ").unwrap_or(rest.len());
    rest[..end].to_owned()
}

fn hidden_variants(heading: &str, body: &str) -> Vec<(&'static str, String)> {
    let indented = body
        .lines()
        .map(|l| format!("    {l}"))
        .collect::<Vec<_>>()
        .join("\n");
    vec![
        ("html comment", format!("{heading}\n\n<!--\n{body}\n-->\n")),
        ("indented block", format!("{heading}\n\n{indented}\n")),
        (
            "4-backtick fence",
            format!("{heading}\n\n````\n```\n{body}\n````\n"),
        ),
        ("after new H1", format!("{heading}\n\n# Other\n\n{body}\n")),
        ("after new H2", format!("{heading}\n\n## Other\n\n{body}\n")),
        (
            "after underlined H1",
            format!("{heading}\n\nOther\n===\n\n{body}\n"),
        ),
        (
            "after underlined H2",
            format!("{heading}\n\nOther\n---\n\n{body}\n"),
        ),
    ]
}

#[test]
fn view_guide_matches_program() {
    if let Err(err) = check(GUIDE) {
        panic!("real guide failed: {err}");
    }
}

#[test]
fn view_guide_controls() {
    let norm = lf(GUIDE);

    // Mandatory control 1: CRLF copy of the whole guide passes.
    let crlf = norm.replace('\n', "\r\n");
    assert_eq!(check(&crlf), Ok(()), "CRLF copy must pass");

    // Mandatory controls 2-5: hidden section variants for Output and errors (and first section).
    let err_body = section_body(GUIDE, "## Output and errors");
    let base_without_err = norm.split("## Output and errors").next().unwrap();
    for (label, hidden_sec) in hidden_variants("## Output and errors", &err_body) {
        let doc = format!("{base_without_err}{hidden_sec}");
        let err =
            check(&doc).expect_err(&format!("hidden Output and errors ({label}) should fail"));
        assert!(
            err.contains("missing Output and errors section"),
            "hidden Output and errors ({label}) wrong error: {err}"
        );
    }

    let intro_body = section_body(GUIDE, "# View a saved report with WhyFlow");
    let after_intro = &norm[norm.find("\n## ").unwrap()..];
    for (label, hidden_sec) in hidden_variants("# View a saved report with WhyFlow", &intro_body) {
        let doc = format!("{hidden_sec}{after_intro}");
        let err = check(&doc).expect_err(&format!("hidden intro ({label}) should fail"));
        assert!(
            err.contains("missing first section"),
            "hidden intro ({label}) wrong error: {err}"
        );
    }

    let cases: Vec<(&str, String, &str)> = vec![
        // View commands and report examples:
        (
            "64 and 2 swapped",
            replace_once(
                &replace_once(
                    &norm,
                    "It exits with code `64` for invalid arguments",
                    "It exits with code `2` for invalid arguments",
                ),
                "It exits with code `2` if it cannot read",
                "It exits with code `64` if it cannot read",
            ),
            "overwrite check failed for code 64",
        ),
        (
            "**After** and **Before** swapped",
            replace_once(
                &norm,
                "The page opens on **After**. Select **Before** to see the earlier report.",
                "The page opens on **Before**. Select **After** to see the earlier report.",
            ),
            "HTML does not open on Before",
        ),
        (
            "never overwrites reversed",
            replace_once(
                &norm,
                "The command never overwrites a\nfile.",
                "The command always overwrites a\nfile.",
            ),
            "never overwrites",
        ),
        (
            "one schema name changed (veryn.analysis/0 -> /9)",
            replace_once(&norm, "`veryn.analysis/0`", "`veryn.analysis/9`"),
            "unexpected schema list",
        ),
        (
            "one schema name changed (veryn.analysis/1 -> /9)",
            replace_once(&norm, "`veryn.analysis/1`", "`veryn.analysis/9`"),
            "unexpected schema list",
        ),
        (
            ".svg removed from extension list",
            replace_once(
                &norm,
                "other\nthan `.svg` or `.html`.",
                "other\nthan `.html`.",
            ),
            "extension list mismatch",
        ),
        (
            "extra extension added to extension list",
            replace_once(
                &norm,
                "other\nthan `.svg` or `.html`.",
                "other\nthan `.svg`, `.html`, or `.png`.",
            ),
            "extension list mismatch",
        ),
        // Repeated values (each place checked separately):
        (
            "--out mutated in sh block 1 (place 1)",
            replace_once(&norm, "--out workspace.svg", "--output workspace.svg"),
            "unexpected sh block 1",
        ),
        (
            "--out mutated in sh block 2 (place 2)",
            replace_once(&norm, "--out comparison.html", "--output comparison.html"),
            "unexpected sh block 2",
        ),
        (
            "--before mutated in sh block 2 (place 1)",
            replace_once(
                &norm,
                "--before before.json --out comparison.html",
                "--prev before.json --out comparison.html",
            ),
            "unexpected sh block 2",
        ),
        (
            "--before mutated in prose (place 2)",
            replace_once(
                &norm,
                "even if you supply `--before`.",
                "even if you supply `--prev`.",
            ),
            "missing SVG --before sentence",
        ),
        (
            "exit code 2 mutated for read/layout/write (place 1)",
            replace_once(
                &norm,
                "It exits with code `2` if it cannot read",
                "It exits with code `3` if it cannot read",
            ),
            "overwrite check failed for code 3",
        ),
        (
            "exit code 2 mutated for malformed shared (place 2)",
            replace_once(
                &norm,
                "The SVG view rejects a malformed\n`shared` section with exit code `2`.",
                "The SVG view rejects a malformed\n`shared` section with exit code `3`.",
            ),
            "malformed shared did not exit 3",
        ),
        (
            "Unknown mutated in calls-without-result sentence (place 1)",
            replace_once(
                &norm,
                "dashed `Unknown` cards with the recorded cause.",
                "dashed `Conflict` cards with the recorded cause.",
            ),
            "calls-without-result",
        ),
        (
            "Unknown mutated in syntax-only sinks sentence (place 2)",
            replace_once(
                &norm,
                "appear in the sink lane as dashed\n`Unknown (UnsupportedLanguage)` cards",
                "appear in the sink lane as dashed\n`Conflict (UnsupportedLanguage)` cards",
            ),
            "syntax-only sinks check failed",
        ),
        // Sentence reversals for not/never/only/no/each:
        (
            "reverse 'Each diagram has its own layout.'",
            replace_once(
                &norm,
                "Each diagram has its own layout.",
                "No diagram has its own layout.",
            ),
            "Each diagram has its own layout",
        ),
        (
            "reverse 'does not indicate a change in state'",
            replace_once(
                &norm,
                "A change in position alone does not\nindicate a change in state.",
                "A change in position alone\nindicates a change in state.",
            ),
            "position/state sentence",
        ),
        (
            "reverse 'needs no scripts or network access'",
            replace_once(
                &norm,
                "The page needs no scripts or network access.",
                "The page needs scripts and network access.",
            ),
            "no scripts or network access",
        ),
        (
            "reverse 'shows only the newer report'",
            replace_once(
                &norm,
                "An SVG shows only the newer report, even if you supply `--before`.",
                "An SVG shows both reports, even if you supply `--before`.",
            ),
            "missing SVG --before sentence",
        ),
        (
            "reverse 'with no edges'",
            replace_once(&norm, "cards with no edges.", "cards with edges."),
            "syntax-only sink",
        ),
        (
            "reverse 'When no deep analysis ran'",
            replace_once(
                &norm,
                "When no deep analysis\nran,",
                "When deep analysis\nran,",
            ),
            "no-deep-analysis",
        ),
        // Check report reuse, ordering, schema support, coverage and exit codes:
        (
            "without rerunning analysis -> after rerunning analysis",
            replace_once(
                &norm,
                "without rerunning analysis.",
                "after rerunning analysis.",
            ),
            "without rerunning analysis",
        ),
        (
            "put the newer one first -> put the older one first",
            replace_once(
                &norm,
                "put the newer one first:",
                "put the older one first:",
            ),
            "put the newer one first",
        ),
        (
            "Both views also read veryn.analysis/1 -> No view reads",
            replace_once(
                &norm,
                "Both views also read `veryn.analysis/1`",
                "No view reads `veryn.analysis/1`",
            ),
            "Both views also read `veryn.analysis/1`",
        ),
        (
            "Both views read veryn.analysis/0 -> Neither view reads",
            replace_once(
                &norm,
                "Both views read `veryn.analysis/0`",
                "Neither view reads `veryn.analysis/0`",
            ),
            "Both views read `veryn.analysis/0`",
        ),
        (
            "shows the same coverage summary as the 3D view -> another",
            replace_once(
                &norm,
                "shows the same coverage summary as the 3D view.",
                "shows another coverage summary than the 3D view.",
            ),
            "same coverage summary as the 3D view",
        ),
        (
            "code 64 for invalid arguments -> for a missing report",
            replace_once(
                &norm,
                "for invalid arguments or an extension",
                "for a missing report or an extension",
            ),
            "for invalid arguments",
        ),
    ];

    for (label, doc, expected) in cases {
        let crlf_doc = doc.replace('\n', "\r\n");
        for (eol, variant) in [("LF", doc.as_str()), ("CRLF", crlf_doc.as_str())] {
            let err = check(variant).expect_err(&format!("control {label:?} ({eol}) should fail"));
            assert!(
                err.contains(expected),
                "control {label:?} ({eol}) failed with {err:?}, expected substring {expected:?}"
            );
        }
    }
}
