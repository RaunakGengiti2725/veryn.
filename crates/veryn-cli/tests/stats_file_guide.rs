#[path = "support/guide.rs"]
mod guide;

use guide::{copy_dir, indent, owned::backticks, paragraphs};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
    sync::OnceLock,
    sync::atomic::{AtomicUsize, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};

const GUIDE: &str = include_str!("../../../docs/diagnostics.md");
const SECTION: &str = "Statistics file";

// Adapted from diff_classes_guide.rs::blocks to expose `sh` fences alongside paragraphs.
fn blocks(guide: &str, title: &str) -> Vec<String> {
    let mut body = String::new();
    let mut fence = None;
    let mut comment = false;
    let mut code: Vec<&str> = Vec::new();
    for line in guide.lines() {
        let text = line.trim();
        let block = indent(line) < 4;
        if let Some((mark, len, is_sh)) = fence {
            if block && text.len() >= len && text.chars().all(|c| c == mark) {
                if is_sh && code.len() == 1 {
                    body.push_str(&format!("\n\0sh: {}\n", code[0].trim()));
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
    paragraphs(&body, title)
}

fn bullets(paragraph: &str) -> Vec<String> {
    let mut items = Vec::new();
    let Some(rest) = paragraph.strip_prefix("- ") else {
        return items;
    };
    for part in rest.split(" - ") {
        items.push(part.trim().to_owned());
    }
    items
}

fn temp_dir(tag: &str) -> PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!(
        "stats-file-guide-{tag}-{}-{stamp}-{}",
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
    mixed_report: Value,
    mixed_stats: Value,
    mixed_stats_bytes: Vec<u8>,
    mixed_stdout_with_stats: Vec<u8>,
    mixed_stdout_without_stats: Vec<u8>,
    f03_report: Value,
    f03_stats: Value,
    f03_stats_json_bytes: Vec<u8>,
    f03_stats_gcc_bytes: Vec<u8>,
    f03_stats_summary_bytes: Vec<u8>,
    f03_stats_cov_bytes: Vec<u8>,
    u_opaque_report: Value,
    u_opaque_stats: Value,
    no_policy_stats: Value,
    two_causes_stats: Value,
    option_before_format: Output,
    option_twice: Output,
    option_empty: Output,
    option_dash: Output,
    replace_ok: bool,
    replace_bytes: Vec<u8>,
    missing_source: Output,
    missing_source_created: bool,
    unwritable_stats: Output,
}

fn runs() -> &'static Runs {
    static RUNS: OnceLock<Runs> = OnceLock::new();
    RUNS.get_or_init(|| {
        let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let work = temp_dir("runs");

        // Copy fixtures into temp workspace at the same relative paths as the guide.
        let mixed_rel = Path::new("fixtures/universal/mixed");
        copy_dir(&repo.join(mixed_rel), &work.join(mixed_rel));
        let f03_rel = Path::new("fixtures/ts/f03_alt_branch_join");
        copy_dir(&repo.join(f03_rel), &work.join(f03_rel));
        let opaque_rel = Path::new("fixtures/ts/u_opaque_call");
        copy_dir(&repo.join(opaque_rel), &work.join(opaque_rel));

        // 1. Run quoted command and without --stats-out.
        let with_stats = run_veryn(
            &work,
            &[
                "analyze",
                "fixtures/universal/mixed",
                "--format",
                "json",
                "--stats-out",
                "mixed.stats.json",
            ],
        );
        assert!(with_stats.status.success(), "{with_stats:?}");
        let without_stats = run_veryn(
            &work,
            &["analyze", "fixtures/universal/mixed", "--format", "json"],
        );
        assert!(without_stats.status.success(), "{without_stats:?}");
        let mixed_stats_bytes = fs::read(work.join("mixed.stats.json")).unwrap();
        let mixed_report: Value = serde_json::from_slice(&with_stats.stdout).unwrap();
        let mixed_stats: Value = serde_json::from_slice(&mixed_stats_bytes).unwrap();

        // 2. Run f03 across json, gcc, summary and --coverage.
        let f03_cov_out = run_veryn(
            &work,
            &[
                "analyze",
                "fixtures/ts/f03_alt_branch_join",
                "--coverage",
                "--format",
                "json",
                "--stats-out",
                "f03.cov.stats.json",
            ],
        );
        assert!(f03_cov_out.status.success(), "{f03_cov_out:?}");
        let f03_stats_cov_bytes = fs::read(work.join("f03.cov.stats.json")).unwrap();
        let f03_report: Value = serde_json::from_slice(&f03_cov_out.stdout).unwrap();
        let f03_stats: Value = serde_json::from_slice(&f03_stats_cov_bytes).unwrap();

        let f03_json_out = run_veryn(
            &work,
            &[
                "analyze",
                "fixtures/ts/f03_alt_branch_join",
                "--format",
                "json",
                "--stats-out",
                "f03.json.stats.json",
            ],
        );
        assert!(f03_json_out.status.success(), "{f03_json_out:?}");
        let f03_stats_json_bytes = fs::read(work.join("f03.json.stats.json")).unwrap();

        let f03_gcc_out = run_veryn(
            &work,
            &[
                "analyze",
                "fixtures/ts/f03_alt_branch_join",
                "--format",
                "gcc",
                "--stats-out",
                "f03.gcc.stats.json",
            ],
        );
        assert!(f03_gcc_out.status.success(), "{f03_gcc_out:?}");
        let f03_stats_gcc_bytes = fs::read(work.join("f03.gcc.stats.json")).unwrap();

        let f03_summary_out = run_veryn(
            &work,
            &[
                "analyze",
                "fixtures/ts/f03_alt_branch_join",
                "--format",
                "summary",
                "--stats-out",
                "f03.summary.stats.json",
            ],
        );
        assert!(f03_summary_out.status.success(), "{f03_summary_out:?}");
        let f03_stats_summary_bytes = fs::read(work.join("f03.summary.stats.json")).unwrap();

        // 2b. Run u_opaque_call where unknown_obligation_causes != unknowns_by_cause.
        let opaque_out = run_veryn(
            &work,
            &[
                "analyze",
                "fixtures/ts/u_opaque_call",
                "--coverage",
                "--format",
                "json",
                "--stats-out",
                "u_opaque.stats.json",
            ],
        );
        assert!(opaque_out.status.success(), "{opaque_out:?}");
        let u_opaque_report: Value = serde_json::from_slice(&opaque_out.stdout).unwrap();
        let u_opaque_stats: Value =
            serde_json::from_slice(&fs::read(work.join("u_opaque.stats.json")).unwrap()).unwrap();

        // 3. No policy project -> deep is null.
        let no_policy_dir = work.join("no_policy");
        fs::create_dir_all(&no_policy_dir).unwrap();
        fs::write(no_policy_dir.join("a.ts"), "export function f() {}\n").unwrap();
        let no_policy_out = run_veryn(
            &work,
            &[
                "analyze",
                "no_policy",
                "--format",
                "json",
                "--stats-out",
                "no_policy.stats.json",
            ],
        );
        assert!(no_policy_out.status.success(), "{no_policy_out:?}");
        let no_policy_stats: Value =
            serde_json::from_slice(&fs::read(work.join("no_policy.stats.json")).unwrap()).unwrap();

        // 4. Single file with two distinct causes (two dynamic calls + two parse errors).
        let two_dir = work.join("two_causes");
        fs::create_dir_all(&two_dir).unwrap();
        fs::write(
            two_dir.join("bad.ts"),
            "export function ok(obj: any, k: string) {\n    obj[k]();\n    obj[k]();\n}\nexport function b1( {\nexport function b2( {\n",
        )
        .unwrap();
        let two_out = run_veryn(
            &work,
            &[
                "analyze",
                "two_causes",
                "--format",
                "json",
                "--stats-out",
                "two_causes.stats.json",
            ],
        );
        assert!(two_out.status.success(), "{two_out:?}");
        let two_causes_stats: Value =
            serde_json::from_slice(&fs::read(work.join("two_causes.stats.json")).unwrap()).unwrap();

        // 5. Option errors, replace existing, missing source, unwritable path.
        let option_before_format = run_veryn(
            &work,
            &[
                "analyze",
                "fixtures/ts/f03_alt_branch_join",
                "--stats-out",
                "before_fmt.json",
                "--format",
                "json",
            ],
        );
        let option_twice = run_veryn(
            &work,
            &[
                "analyze",
                "fixtures/ts/f03_alt_branch_join",
                "--format",
                "json",
                "--stats-out",
                "dup1.json",
                "--stats-out",
                "dup2.json",
            ],
        );
        let option_empty = run_veryn(
            &work,
            &[
                "analyze",
                "fixtures/ts/f03_alt_branch_join",
                "--format",
                "json",
                "--stats-out",
                "",
            ],
        );
        let option_dash = run_veryn(
            &work,
            &[
                "analyze",
                "fixtures/ts/f03_alt_branch_join",
                "--format",
                "json",
                "--stats-out",
                "-bad.json",
            ],
        );

        let replace_path = work.join("replace.stats.json");
        fs::write(&replace_path, b"stale-content").unwrap();
        let replace_out = run_veryn(
            &work,
            &[
                "analyze",
                "fixtures/ts/f03_alt_branch_join",
                "--format",
                "json",
                "--stats-out",
                "replace.stats.json",
            ],
        );
        let replace_bytes = fs::read(&replace_path).unwrap();

        let missing_stats_path = work.join("missing_src.stats.json");
        let missing_source = run_veryn(
            &work,
            &[
                "analyze",
                "does_not_exist",
                "--format",
                "json",
                "--stats-out",
                "missing_src.stats.json",
            ],
        );
        let missing_source_created = missing_stats_path.exists();

        let unwritable_stats = run_veryn(
            &work,
            &[
                "analyze",
                "fixtures/ts/f03_alt_branch_join",
                "--format",
                "json",
                "--stats-out",
                "no_such_dir/stats.json",
            ],
        );

        let _ = fs::remove_dir_all(&work);

        Runs {
            mixed_report,
            mixed_stats,
            mixed_stats_bytes,
            mixed_stdout_with_stats: with_stats.stdout,
            mixed_stdout_without_stats: without_stats.stdout,
            f03_report,
            f03_stats,
            f03_stats_json_bytes,
            f03_stats_gcc_bytes,
            f03_stats_summary_bytes,
            f03_stats_cov_bytes,
            u_opaque_report,
            u_opaque_stats,
            no_policy_stats,
            two_causes_stats,
            option_before_format,
            option_twice,
            option_empty,
            option_dash,
            replace_ok: replace_out.status.success(),
            replace_bytes,
            missing_source,
            missing_source_created,
            unwritable_stats,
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

fn parse_exit_code(text: &str, prefix: &str, label: &str) -> Result<i32, String> {
    let (_, after) = text
        .split_once(prefix)
        .ok_or_else(|| format!("missing exit code phrase for {label}"))?;
    let digits: String = after.chars().take_while(|c| c.is_ascii_digit()).collect();
    digits
        .parse::<i32>()
        .map_err(|_| format!("invalid exit code for {label}"))
}

fn check_set(
    label: &str,
    guide_set: &BTreeSet<String>,
    actual: &BTreeSet<String>,
) -> Result<(), String> {
    let missing_in_doc: Vec<_> = guide_set.difference(actual).cloned().collect();
    let missing_in_guide: Vec<_> = actual.difference(guide_set).cloned().collect();
    if !missing_in_doc.is_empty() || !missing_in_guide.is_empty() {
        return Err(format!(
            "{label} mismatch: extra_in_guide={missing_in_doc:?} missing_from_guide={missing_in_guide:?}"
        ));
    }
    Ok(())
}

fn check(guide: &str) -> Result<(), String> {
    let all = blocks(guide, SECTION);
    if all.is_empty() {
        return Err("missing Statistics file section".into());
    }
    let sh_cmds: Vec<String> = all
        .iter()
        .filter_map(|p| p.strip_prefix("\0sh: ").map(str::to_owned))
        .collect();
    let paras: Vec<String> = all
        .into_iter()
        .filter(|p| !p.starts_with("\0sh: "))
        .collect();

    let r = runs();

    // 1. Quoted command and intro paragraph (checks --stats-out and --format in BOTH places).
    let intro = find_para(&paras, "without changing the report on stdout", "intro")?;
    let intro_bt = backticks(intro);
    if !intro_bt.iter().any(|s| s == "--stats-out <path>") {
        return Err("intro missing --stats-out <path>".into());
    }
    if !intro_bt.iter().any(|s| s == "--format") {
        return Err("intro missing --format".into());
    }
    if !intro.contains("Use `--stats-out <path>` after `--format`") {
        return Err("intro missing 'after `--format`'".into());
    }
    if sh_cmds.len() != 1 {
        return Err(format!("expected 1 sh block, got {}", sh_cmds.len()));
    }
    let tokens: Vec<&str> = sh_cmds[0].split_whitespace().collect();
    if tokens.first().copied() != Some("veryn")
        || tokens.get(1).copied() != Some("analyze")
        || tokens.get(2).copied() != Some("fixtures/universal/mixed")
        || tokens.get(3).copied() != Some("--format")
        || tokens.get(4).copied() != Some("json")
        || tokens.get(5).copied() != Some("--stats-out")
        || tokens.get(6).copied() != Some("mixed.stats.json")
        || tokens.len() != 7
    {
        return Err(format!("unexpected sh command: {}", sh_cmds[0]));
    }
    if r.mixed_stdout_with_stats != r.mixed_stdout_without_stats {
        return Err("stdout changed when --stats-out was given".into());
    }
    if !r.mixed_stats_bytes.ends_with(b"\n")
        || r.mixed_stats_bytes[..r.mixed_stats_bytes.len() - 1]
            .iter()
            .any(|&b| b == b'\n' || b == b'\r')
    {
        return Err("stats file is not one line ending in LF".into());
    }

    // 2. Option rules paragraph (once, nonempty, does not start with `-`, replaces existing).
    let path_para = find_para(&paras, "replaces an existing file", "path rules")?;
    if !path_para.contains("Specify the option once") {
        return Err("path rules missing 'Specify the option once'".into());
    }
    if !path_para.contains("nonempty path") {
        return Err("path rules missing 'nonempty path'".into());
    }
    if !path_para.contains("does not start with `-`") {
        return Err("path rules missing 'does not start with `-`'".into());
    }

    // 3. Top-level fields paragraph (schema, policy, enumeration_complete, lower_bound x2).
    let meta_para = find_para(
        &paras,
        "canonical JSON ending in a newline",
        "schema/top-level",
    )?;
    let meta_bt = backticks(meta_para);
    let schema_pos = meta_bt
        .iter()
        .position(|s| s == "schema")
        .ok_or("missing `schema` field")?;
    let schema_val = meta_bt
        .get(schema_pos + 1)
        .ok_or("missing schema version value")?;
    if r.mixed_stats["schema"].as_str() != Some(schema_val.as_str())
        || r.f03_stats["schema"].as_str() != Some(schema_val.as_str())
    {
        return Err(format!("schema mismatch: guide={schema_val}"));
    }
    if !meta_para.contains(
        "The counts come from the full project report regardless of stdout format or `--coverage`.",
    ) {
        return Err("missing 'regardless of stdout format or `--coverage`'".into());
    }
    if r.f03_stats_json_bytes != r.f03_stats_gcc_bytes
        || r.f03_stats_json_bytes != r.f03_stats_summary_bytes
        || r.f03_stats_json_bytes != r.f03_stats_cov_bytes
    {
        return Err("stats bytes differed across stdout formats or --coverage".into());
    }
    if !meta_para.contains("`policy` copies `policy_status`") {
        return Err("missing `policy` copies `policy_status`".into());
    }
    if r.mixed_stats["policy"] != r.mixed_report["policy_status"]
        || r.f03_stats["policy"] != r.f03_report["policy_status"]
    {
        return Err("policy does not equal report policy_status".into());
    }
    if !meta_para
        .contains("`enumeration_complete` and `lower_bound` copy the project coverage flags.")
    {
        return Err("missing enumeration_complete/lower_bound copy statement".into());
    }
    if r.mixed_stats["enumeration_complete"] != r.mixed_report["coverage"]["enumeration_complete"]
        || r.f03_stats["enumeration_complete"] != r.f03_report["coverage"]["enumeration_complete"]
        || r.mixed_stats["lower_bound"] != r.mixed_report["coverage"]["lower_bound"]
        || r.f03_stats["lower_bound"] != r.f03_report["coverage"]["lower_bound"]
    {
        return Err("coverage flags do not match report".into());
    }
    // Second occurrence of `lower_bound` (bold sentence).
    if !meta_para.contains("**When `lower_bound` is true, treat every count as a lower bound.**") {
        return Err("missing bold lower_bound sentence".into());
    }

    // 4. Discovery section & bullets.
    let disc_intro = find_para(&paras, "describes the syntax inventory", "discovery intro")?;
    if !disc_intro.starts_with("`discovery` describes the syntax inventory") {
        return Err("discovery intro missing `discovery`".into());
    }
    let disc_bullets_para = find_para(&paras, "`files_by_status`", "discovery bullets")?;
    let disc_bullets = bullets(disc_bullets_para);
    if disc_bullets.len() != 4 {
        return Err(format!(
            "expected 4 discovery bullets, got {}",
            disc_bullets.len()
        ));
    }

    // Bullet 1: files, files_by_status (statuses), file_causes, diagnostics.
    let b1 = &disc_bullets[0];
    if !b1.contains("`files` counts file rows.") {
        return Err("missing '`files` counts file rows.'".into());
    }
    let mixed_file_rows = r.mixed_report["coverage"]["files"]
        .as_array()
        .ok_or("mixed coverage.files not array")?
        .len() as u64;
    if r.mixed_stats["discovery"]["files"].as_u64() != Some(mixed_file_rows)
        || r.mixed_stats["discovery"]["files"] == r.mixed_stats["discovery"]["functions"]
    {
        return Err("discovery.files does not match file rows or equals functions".into());
    }
    if !b1.contains("`file_causes` counts each file once per distinct cause.") {
        return Err("missing file_causes 'each file once' sentence".into());
    }
    if !b1.contains("A file with two causes counts under both.") {
        return Err("missing two-causes sentence".into());
    }
    if !b1.contains("`diagnostics` counts individual file diagnostics by cause.") {
        return Err("missing '`diagnostics` counts individual file diagnostics by cause.'".into());
    }
    let (_, after_groups) = b1
        .split_once("`files_by_status` groups them by ")
        .ok_or("missing files_by_status group list")?;
    let (status_part, _) = after_groups
        .split_once(", including zero counts.")
        .ok_or("missing files_by_status zero counts clause")?;
    let guide_statuses: BTreeSet<String> = backticks(status_part).into_iter().collect();
    for doc in [&r.mixed_stats, &r.f03_stats, &r.two_causes_stats] {
        let actual_statuses: BTreeSet<String> = doc["discovery"]["files_by_status"]
            .as_object()
            .ok_or("files_by_status not object")?
            .keys()
            .cloned()
            .collect();
        check_set("files_by_status", &guide_statuses, &actual_statuses)?;
    }
    // Check two causes on a single file and individual diagnostics > file_causes.
    if r.two_causes_stats["discovery"]["files"].as_u64() != Some(1)
        || r.two_causes_stats["discovery"]["file_causes"]["DynamicCall"].as_u64() != Some(1)
        || r.two_causes_stats["discovery"]["file_causes"]["ParseError"].as_u64() != Some(1)
        || r.two_causes_stats["discovery"]["diagnostics"]["ParseError"].as_u64() != Some(2)
    {
        return Err(format!(
            "two-causes/diagnostics check failed: {}",
            r.two_causes_stats["discovery"]
        ));
    }
    let mut disc_keys = BTreeSet::new();
    for k in backticks(b1) {
        if !guide_statuses.contains(&k) {
            disc_keys.insert(k);
        }
    }

    // Bullet 2: languages + its 5 row keys.
    let b2 = &disc_bullets[1];
    if !b2.contains("`languages` maps each language to its coverage row's") {
        return Err("languages bullet missing 'maps each language'".into());
    }
    let b2_bt = backticks(b2);
    if b2_bt.first().map(String::as_str) != Some("languages") {
        return Err("languages bullet does not start with `languages`".into());
    }
    disc_keys.insert("languages".into());
    let guide_lang_keys: BTreeSet<String> = b2_bt.into_iter().skip(1).collect();
    for doc in [&r.mixed_stats, &r.f03_stats] {
        let langs = doc["discovery"]["languages"]
            .as_object()
            .ok_or("languages not object")?;
        if langs.is_empty() {
            return Err("languages map unexpectedly empty".into());
        }
        for (lang, row) in langs {
            let actual_row_keys: BTreeSet<String> = row
                .as_object()
                .ok_or("language row not object")?
                .keys()
                .cloned()
                .collect();
            check_set(
                &format!("languages.{lang}"),
                &guide_lang_keys,
                &actual_row_keys,
            )?;
        }
    }

    // Bullet 3: coverage totals (numbers copied) vs coverage collections (entries counted).
    let b3 = &disc_bullets[2];
    let (copy_part, after_copy) = b3
        .split_once(" copy project coverage totals.")
        .ok_or("discovery bullet 3 missing 'copy project coverage totals.'")?;
    let (count_part, _) = after_copy
        .split_once(" count entries in the corresponding coverage collections.")
        .ok_or(
            "discovery bullet 3 missing 'count entries in the corresponding coverage collections.'",
        )?;
    let copy_keys = backticks(copy_part);
    let count_keys = backticks(count_part);
    for k in copy_keys.iter().chain(count_keys.iter()) {
        disc_keys.insert(k.clone());
    }

    // Bullet 4: syntax_sinks (with quoted state) and syntax_guards.
    let b4 = &disc_bullets[3];
    let (before_curr, after_curr) = b4
        .split_once(", currently ")
        .ok_or("syntax_sinks missing ', currently '")?;
    let (state_part, rest_b4) = after_curr
        .split_once('.')
        .ok_or("syntax_sinks missing period after state")?;
    let syntax_sink_state_vec = backticks(state_part);
    if syntax_sink_state_vec.len() != 1 {
        return Err("expected one quoted syntax_sinks state".into());
    }
    let syntax_sink_state = &syntax_sink_state_vec[0];
    let actual_syntax_sinks = r.mixed_stats["discovery"]["syntax_sinks"]
        .as_object()
        .ok_or("syntax_sinks not object")?;
    if actual_syntax_sinks.len() != 1
        || actual_syntax_sinks
            .get(syntax_sink_state)
            .and_then(Value::as_u64)
            .unwrap_or(0)
            == 0
    {
        return Err(format!(
            "syntax_sinks state mismatch: guide={syntax_sink_state} actual={actual_syntax_sinks:?}"
        ));
    }
    for k in backticks(before_curr).into_iter().chain(backticks(rest_b4)) {
        disc_keys.insert(k);
    }

    // Check discovery keys in both directions, then verify totals vs collections against the report.
    for doc in [&r.mixed_stats, &r.f03_stats] {
        let actual_disc_keys: BTreeSet<String> = doc["discovery"]
            .as_object()
            .ok_or("discovery not object")?
            .keys()
            .cloned()
            .collect();
        check_set("discovery", &disc_keys, &actual_disc_keys)?;
    }
    let mixed_cov = r.mixed_report["coverage"]
        .as_object()
        .ok_or("mixed coverage not object")?;
    for k in &copy_keys {
        let report_num = mixed_cov
            .get(k)
            .and_then(Value::as_u64)
            .ok_or_else(|| format!("coverage.{k} is not a numeric total in report"))?;
        if r.mixed_stats["discovery"][k].as_u64() != Some(report_num) {
            return Err(format!("discovery.{k} does not equal report coverage.{k}"));
        }
    }
    for k in &count_keys {
        let report_len = match mixed_cov.get(k) {
            Some(Value::Array(arr)) => arr.len() as u64,
            Some(Value::Object(obj)) => obj.len() as u64,
            _ => return Err(format!("coverage.{k} is not a collection in report")),
        };
        if r.mixed_stats["discovery"][k].as_u64() != Some(report_len) {
            return Err(format!(
                "discovery.{k} does not equal length of report coverage.{k}"
            ));
        }
    }

    // 5. Deep intro & bullets.
    let deep_intro = find_para(&paras, "when the report has", "deep intro")?;
    if !deep_intro.contains("`deep` is `null` when the report has no deep analysis.") {
        return Err("deep intro missing null/no deep analysis statement".into());
    }
    if !deep_intro.contains("Otherwise it contains only the deep analysis subtotal.") {
        return Err("deep intro missing 'only the deep analysis subtotal'".into());
    }
    if !deep_intro.contains("Do not add it to `discovery`.") {
        return Err("deep intro missing 'Do not add it to `discovery`.'".into());
    }
    if !r.mixed_stats["deep"].is_null() || !r.no_policy_stats["deep"].is_null() {
        return Err("deep should be null without deep analysis".into());
    }
    if !r.f03_stats["deep"].is_object() {
        return Err("deep should be object with deep analysis".into());
    }
    let f03_deep_fns = r.f03_stats["deep"]["functions"].as_u64().unwrap();
    let f03_disc_fns = r.f03_stats["discovery"]["functions"].as_u64().unwrap();
    if f03_deep_fns > f03_disc_fns {
        return Err("deep functions exceeded discovery functions".into());
    }

    let deep_bullets_para = find_para(&paras, "`obligations` counts obligations.", "deep bullets")?;
    let deep_bullets = bullets(deep_bullets_para);
    if deep_bullets.len() != 4 {
        return Err(format!(
            "expected 4 deep bullets, got {}",
            deep_bullets.len()
        ));
    }

    // Deep bullet 1: obligations, obligations_by_state, Unresolved (two occurrences!).
    let db1 = &deep_bullets[0];
    let (db1_first, db1_second) = db1
        .split_once("It includes zero counts for all classes and ")
        .ok_or("deep bullet 1 missing zero-counts sentence")?;
    let unresolved_1 = db1_first
        .split_once("with `")
        .and_then(|(_, s)| s.split_once("` for tasks without a class."))
        .map(|(w, _)| w)
        .ok_or("deep bullet 1 missing first Unresolved mention")?;
    let unresolved_2 = backticks(db1_second)
        .into_iter()
        .next()
        .ok_or("deep bullet 1 missing second Unresolved mention")?;
    let obs = r.f03_stats["deep"]["obligations_by_state"]
        .as_object()
        .ok_or("obligations_by_state not object")?;
    if !obs.contains_key(unresolved_1) || !obs.contains_key(&unresolved_2) {
        return Err(format!(
            "obligations_by_state missing Unresolved: {unresolved_1}/{unresolved_2}"
        ));
    }
    if obs.len() != 9 || !obs.values().any(|v| v.as_u64() == Some(0)) {
        return Err(format!("obligations_by_state missing zero counts: {obs:?}"));
    }

    // Deep bullet 2: unknown_obligation_causes vs unknowns_by_cause (computed from u_opaque_call).
    let db2 = &deep_bullets[1];
    let (uoc_part, after_uoc) = db2
        .split_once(" counts Unknown obligations once per listed cause.")
        .ok_or("deep bullet 2 missing unknown_obligation_causes sentence")?;
    let (ubc_part, _) = after_uoc
        .split_once(" instead groups entries in the analysis's `unknowns` collection by cause.")
        .ok_or("deep bullet 2 missing unknowns_by_cause sentence")?;
    let uoc_keys = backticks(uoc_part);
    let ubc_keys = backticks(ubc_part);
    if uoc_keys.len() != 1 || ubc_keys.len() != 1 {
        return Err("deep bullet 2 must name one key per cause map".into());
    }
    let uoc_key = &uoc_keys[0];
    let ubc_key = &ubc_keys[0];

    let mut expected_uoc: BTreeMap<String, u64> = BTreeMap::new();
    for obl in r.u_opaque_report["analysis"]["obligations"]
        .as_array()
        .ok_or("u_opaque obligations not array")?
    {
        if let Some(causes) = obl["state"].get("Unknown").and_then(Value::as_array) {
            for c in causes {
                let name = c.as_str().ok_or("cause not string")?;
                *expected_uoc.entry(name.to_owned()).or_default() += 1;
            }
        }
    }
    let mut expected_ubc: BTreeMap<String, u64> = BTreeMap::new();
    for unk in r.u_opaque_report["analysis"]["unknowns"]
        .as_array()
        .ok_or("u_opaque unknowns not array")?
    {
        let name = unk["cause"].as_str().ok_or("unknown cause not string")?;
        *expected_ubc.entry(name.to_owned()).or_default() += 1;
    }
    if expected_uoc == expected_ubc {
        return Err("u_opaque_call fixture must distinguish the two cause maps".into());
    }
    let read_map = |val: &Value, label: &str| -> Result<BTreeMap<String, u64>, String> {
        let obj = val
            .as_object()
            .ok_or_else(|| format!("{label} not object"))?;
        let mut out = BTreeMap::new();
        for (k, v) in obj {
            let n = v
                .as_u64()
                .ok_or_else(|| format!("{label}.{k} not integer"))?;
            out.insert(k.clone(), n);
        }
        Ok(out)
    };
    let actual_uoc = read_map(&r.u_opaque_stats["deep"][uoc_key], uoc_key)?;
    let actual_ubc = read_map(&r.u_opaque_stats["deep"][ubc_key], ubc_key)?;
    if actual_uoc != expected_uoc {
        return Err(format!(
            "deep.{uoc_key} does not match unknown obligation causes: actual={actual_uoc:?} expected={expected_uoc:?}"
        ));
    }
    if actual_ubc != expected_ubc {
        return Err(format!(
            "deep.{ubc_key} does not match unknowns collection causes: actual={actual_ubc:?} expected={expected_ubc:?}"
        ));
    }

    // Deep bullet 3: functions, functions_by_coverage (Complete, Partial, Unknown).
    let db3 = &deep_bullets[2];
    let (_, after_cov) = db3
        .split_once("`functions_by_coverage` groups them by ")
        .ok_or("deep bullet 3 missing functions_by_coverage list")?;
    let (cov_part, _) = after_cov
        .split_once(", including zero counts.")
        .ok_or("deep bullet 3 missing zero counts clause")?;
    let guide_cov: BTreeSet<String> = backticks(cov_part).into_iter().collect();
    let actual_cov: BTreeSet<String> = r.f03_stats["deep"]["functions_by_coverage"]
        .as_object()
        .ok_or("functions_by_coverage not object")?
        .keys()
        .cloned()
        .collect();
    check_set("functions_by_coverage", &guide_cov, &actual_cov)?;

    // Deep bullet 4: skipped_files_by_reason (map) vs unmodeled_sinks and unknown_functions (counts).
    let db4 = &deep_bullets[3];
    let (sfr_part, after_sfr) = db4
        .split_once(" groups skipped files in the deep coverage inventory by reason.")
        .ok_or("deep bullet 4 missing skipped_files_by_reason sentence")?;
    let (set_part, _) = after_sfr
        .split_once(" count entries in the inventory sets of those names.")
        .ok_or("deep bullet 4 missing inventory set counts sentence")?;
    let sfr_keys = backticks(sfr_part);
    let set_keys = backticks(set_part);
    if sfr_keys.len() != 1 || set_keys.is_empty() {
        return Err("deep bullet 4 unexpected key counts".into());
    }

    // Collect all deep keys from bullets 1..4 (excluding enum values Unresolved / Complete / Partial / Unknown).
    let mut deep_keys = BTreeSet::new();
    for k in backticks(db1_first) {
        if k != unresolved_1 {
            deep_keys.insert(k);
        }
    }
    deep_keys.insert(uoc_key.clone());
    deep_keys.insert(ubc_key.clone());
    for k in backticks(db3) {
        if !guide_cov.contains(&k) {
            deep_keys.insert(k);
        }
    }
    deep_keys.insert(sfr_keys[0].clone());
    for k in &set_keys {
        deep_keys.insert(k.clone());
    }
    let actual_deep_keys: BTreeSet<String> = r.f03_stats["deep"]
        .as_object()
        .ok_or("deep not object")?
        .keys()
        .cloned()
        .collect();
    check_set("deep", &deep_keys, &actual_deep_keys)?;
    if !r.f03_stats["deep"][&sfr_keys[0]].is_object() {
        return Err(format!("deep.{} is not a reason map", sfr_keys[0]));
    }
    for k in &set_keys {
        if r.f03_stats["deep"][k].as_u64().is_none() {
            return Err(format!("deep.{k} is not a numeric inventory count"));
        }
    }

    // 6. Top-level keys in both directions (no exception list).
    // `measurements` is expected in every document; `shared` and top-level
    // `obligations_by_state` are expected exactly in documents with shared results.
    let extra_para = find_para(&paras, "See [Statistics](stats.md).", "measurements/shared")?;
    let (meas_part, shared_part) = extra_para
        .split_once("If shared routes produced results,")
        .ok_or("measurements/shared paragraph missing shared-routes clause")?;
    if !meas_part.contains("holds parser measurements.") {
        return Err("missing 'holds parser measurements.'".into());
    }
    if !shared_part.contains("lists them by file")
        || !shared_part.contains("counts the obligations of the whole report.")
    {
        return Err("missing shared/obligations_by_state description".into());
    }

    let mut guide_always_top = BTreeSet::new();
    for k in ["schema", "policy", "enumeration_complete", "lower_bound"] {
        if meta_bt.iter().any(|s| s == k) {
            guide_always_top.insert(k.to_owned());
        }
    }
    for k in backticks(meta_para) {
        if !matches!(k.as_str(), "veryn-stats/1" | "--coverage" | "policy_status") {
            guide_always_top.insert(k);
        }
    }
    if backticks(disc_intro).iter().any(|s| s == "discovery") {
        guide_always_top.insert("discovery".into());
    }
    if backticks(deep_intro).iter().any(|s| s == "deep") {
        guide_always_top.insert("deep".into());
    }
    for k in backticks(meas_part) {
        guide_always_top.insert(k);
    }
    let mut guide_shared_top = guide_always_top.clone();
    for k in backticks(shared_part) {
        guide_shared_top.insert(k);
    }

    // Documents without shared results.
    for doc in [
        &r.f03_stats,
        &r.no_policy_stats,
        &r.two_causes_stats,
        &r.u_opaque_stats,
    ] {
        let actual_top: BTreeSet<String> = doc
            .as_object()
            .ok_or("stats root not object")?
            .keys()
            .cloned()
            .collect();
        check_set("top-level (without shared)", &guide_always_top, &actual_top)?;
    }
    // Document with shared results.
    let mixed_has_shared = r.mixed_report["shared"]
        .as_object()
        .is_some_and(|m| !m.is_empty());
    if !mixed_has_shared {
        return Err("mixed report unexpectedly had no shared results".into());
    }
    let actual_mixed_top: BTreeSet<String> = r
        .mixed_stats
        .as_object()
        .ok_or("mixed stats root not object")?
        .keys()
        .cloned()
        .collect();
    check_set(
        "top-level (with shared)",
        &guide_shared_top,
        &actual_mixed_top,
    )?;

    // 7. Exit codes and error behavior.
    let err_para = find_para(&paras, "Invalid options return ", "exit codes")?;
    let invalid_code = parse_exit_code(err_para, "Invalid options return ", "invalid options")?;
    let analysis_code = parse_exit_code(
        err_para,
        "Capture or analysis errors return ",
        "capture/analysis error",
    )?;
    if !err_para.contains(&format!(
        "Capture or analysis errors return {analysis_code} before the command writes statistics."
    )) {
        return Err("missing 'before the command writes statistics.'".into());
    }
    let write_code = parse_exit_code(err_para, "leaves stdout empty, and returns ", "write error")?;
    if r.option_before_format.status.code() != Some(invalid_code)
        || r.option_twice.status.code() != Some(invalid_code)
        || r.option_empty.status.code() != Some(invalid_code)
        || r.option_dash.status.code() != Some(invalid_code)
    {
        return Err(format!("invalid options did not exit {invalid_code}"));
    }
    if !r.replace_ok || r.replace_bytes == b"stale-content" {
        return Err("existing statistics file was not replaced".into());
    }
    let _: Value = serde_json::from_slice(&r.replace_bytes)
        .map_err(|_| "replaced statistics file is not valid JSON".to_owned())?;
    if r.missing_source.status.code() != Some(analysis_code) || r.missing_source_created {
        return Err(format!(
            "missing source did not exit {analysis_code} without writing stats"
        ));
    }
    if r.unwritable_stats.status.code() != Some(write_code)
        || !r.unwritable_stats.stdout.is_empty()
        || r.unwritable_stats.stderr.is_empty()
    {
        return Err(format!(
            "unwritable stats path did not exit {write_code} with empty stdout and stderr text"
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

fn replace_nth(text: &str, from: &str, to: &str, nth: usize) -> String {
    let mut positions = text.match_indices(from).map(|(i, _)| i);
    let idx = positions
        .nth(nth)
        .unwrap_or_else(|| panic!("missing occurrence {nth} of {from:?}"));
    let mut out = String::with_capacity(text.len() - from.len() + to.len());
    out.push_str(&text[..idx]);
    out.push_str(to);
    out.push_str(&text[idx + from.len()..]);
    out
}

fn section_only(guide: &str) -> String {
    let norm = lf(guide);
    let start = norm.find("## Statistics file\n").unwrap();
    let rest = &norm[start + "## Statistics file\n".len()..];
    let end = rest.find("\n## ").unwrap();
    rest[..end].to_owned()
}

fn hidden_variants(body: &str) -> Vec<(&'static str, String)> {
    let indented = body
        .lines()
        .map(|l| format!("    {l}"))
        .collect::<Vec<_>>()
        .join("\n");
    vec![
        (
            "html comment",
            format!("## Statistics file\n\n<!--\n{body}\n-->\n"),
        ),
        (
            "indented block",
            format!("## Statistics file\n\n{indented}\n"),
        ),
        (
            "4-backtick fence",
            format!("## Statistics file\n\n````\n```\n{body}\n````\n"),
        ),
        (
            "after new H1",
            format!("## Statistics file\n\n# Other\n\n{body}\n"),
        ),
        (
            "after new H2",
            format!("## Statistics file\n\n## Other\n\n{body}\n"),
        ),
        (
            "after underlined H1",
            format!("## Statistics file\n\nOther\n===\n\n{body}\n"),
        ),
        (
            "after underlined H2",
            format!("## Statistics file\n\nOther\n---\n\n{body}\n"),
        ),
    ]
}

#[test]
fn stats_file_guide_matches_program() {
    if let Err(err) = check(GUIDE) {
        panic!("real guide failed: {err}");
    }
}

#[test]
fn stats_file_guide_controls() {
    let norm = lf(GUIDE);

    // Mandatory control 1: CRLF copy of the whole guide passes.
    let crlf = norm.replace('\n', "\r\n");
    assert_eq!(check(&crlf), Ok(()), "CRLF copy must pass");

    // Mandatory controls 2-5: hidden section variants all fail.
    let body = section_only(GUIDE);
    for (label, doc) in hidden_variants(&body) {
        let err = check(&doc).expect_err(&format!("hidden variant {label} should fail"));
        assert!(
            err.contains("missing Statistics file section"),
            "hidden variant {label} wrong error: {err}"
        );
    }

    // Check the statistics examples, repeated values and sentence meanings.
    let cases: Vec<(&str, String, &str)> = vec![
        // Statistics fields and examples:
        (
            "status removed from files_by_status",
            replace_once(&norm, ", or `skipped`", ""),
            "files_by_status mismatch",
        ),
        (
            "extra status added to files_by_status",
            replace_once(&norm, "or `skipped`", "or `skipped`, `extra_status`"),
            "files_by_status mismatch",
        ),
        (
            "invented key added to discovery",
            replace_once(
                &norm,
                "`syntax_guards`",
                "`syntax_guards` and `invented_key`",
            ),
            "discovery mismatch",
        ),
        (
            "invented key added to deep",
            replace_once(
                &norm,
                "`unmodeled_sinks` and `unknown_functions`",
                "`unmodeled_sinks`, `unknown_functions`, and `invented_deep`",
            ),
            "deep mismatch",
        ),
        (
            "invented key added to top-level",
            replace_once(
                &norm,
                "`policy` copies `policy_status`.",
                "`policy` copies `policy_status`. `invented_top` is extra.",
            ),
            "top-level (without shared) mismatch",
        ),
        (
            "lower_bound reversed (place 2: bold sentence)",
            replace_once(
                &norm,
                "**When `lower_bound` is true, treat every count as a lower bound.**",
                "**When `lower_bound` is false, treat every count as a lower bound.**",
            ),
            "bold lower_bound",
        ),
        (
            "lower_bound mutated (place 1: copy statement)",
            replace_once(
                &norm,
                "`enumeration_complete` and `lower_bound` copy",
                "`enumeration_complete` and `upper_bound` copy",
            ),
            "enumeration_complete/lower_bound",
        ),
        (
            "64 and 1 swapped",
            replace_once(
                &replace_once(
                    &norm,
                    "Invalid options return 64.",
                    "Invalid options return 1.",
                ),
                "Capture or analysis errors return 1 ",
                "Capture or analysis errors return 64 ",
            ),
            "invalid options did not exit",
        ),
        (
            "null changed to empty object",
            replace_once(&norm, "`deep` is `null`", "`deep` is `{}`"),
            "null/no deep analysis",
        ),
        // Repeated values (each place tested separately):
        (
            "--stats-out mutated in prose (place 1)",
            replace_once(&norm, "`--stats-out <path>`", "`--stats-file <path>`"),
            "intro missing --stats-out",
        ),
        (
            "--stats-out mutated in sh block (place 2)",
            replace_once(
                &norm,
                "--stats-out mixed.stats.json",
                "--stats-file mixed.stats.json",
            ),
            "unexpected sh command",
        ),
        (
            "--format mutated in prose (place 1)",
            replace_once(&norm, "after `--format`", "after `--fmt`"),
            "intro missing --format",
        ),
        (
            "--format mutated in sh block (place 2)",
            replace_once(
                &norm,
                "fixtures/universal/mixed --format json",
                "fixtures/universal/mixed --fmt json",
            ),
            "unexpected sh command",
        ),
        (
            "discovery mutated in intro (place 1)",
            replace_once(&norm, "`discovery` describes", "`inventory` describes"),
            "discovery intro missing `discovery`",
        ),
        (
            "discovery mutated in Do not add sentence (place 2)",
            replace_once(
                &norm,
                "Do not add it to `discovery`.",
                "Do not add it to `inventory`.",
            ),
            "Do not add it to `discovery`",
        ),
        (
            "files mutated in discovery bullet (place 1)",
            replace_once(
                &norm,
                "- `files` counts file rows.",
                "- `file_count` counts file rows.",
            ),
            "`files` counts file rows.",
        ),
        (
            "files mutated in languages bullet (place 2)",
            replace_once(
                &norm,
                "coverage row's `files`,",
                "coverage row's `file_count`,",
            ),
            "languages.",
        ),
        (
            "functions mutated in languages bullet (place 1)",
            replace_once(&norm, "`files`, `functions`,", "`files`, `funcs`,"),
            "languages.",
        ),
        (
            "functions mutated in discovery bullet 3 (place 2)",
            replace_once(
                &norm,
                "- `functions`, `sink_sites`,",
                "- `funcs`, `sink_sites`,",
            ),
            "discovery mismatch",
        ),
        (
            "functions mutated in deep bullet 3 (place 3)",
            replace_once(&norm, "- `functions` counts deep", "- `funcs` counts deep"),
            "deep mismatch",
        ),
        (
            "sink_sites mutated in languages bullet (place 1)",
            replace_nth(&norm, "`sink_sites`", "`sinks`", 0),
            "languages.",
        ),
        (
            "sink_sites mutated in discovery bullet 3 (place 2)",
            replace_nth(&norm, "`sink_sites`", "`sinks`", 1),
            "discovery mismatch",
        ),
        (
            "unanalyzed_sink_sites mutated in languages bullet (place 1)",
            replace_nth(&norm, "`unanalyzed_sink_sites`", "`unseen_sinks`", 0),
            "languages.",
        ),
        (
            "unanalyzed_sink_sites mutated in discovery bullet 3 (place 2)",
            replace_nth(&norm, "`unanalyzed_sink_sites`", "`unseen_sinks`", 1),
            "discovery mismatch",
        ),
        (
            "enumeration_complete mutated at top level (place 1)",
            replace_nth(&norm, "`enumeration_complete`", "`enum_done`", 0),
            "enumeration_complete/lower_bound",
        ),
        (
            "enumeration_complete mutated in languages bullet (place 2)",
            replace_nth(&norm, "`enumeration_complete`", "`enum_done`", 1),
            "languages.",
        ),
        (
            "Unresolved mutated in deep bullet 1 (place 1)",
            replace_nth(&norm, "`Unresolved`", "`Pending`", 1),
            "obligations_by_state missing Unresolved",
        ),
        (
            "Unresolved mutated in deep bullet 1 (place 2)",
            replace_nth(&norm, "`Unresolved`", "`Pending`", 2),
            "obligations_by_state missing Unresolved",
        ),
        (
            "exit code 1 mutated for capture/analysis error (place 1)",
            replace_once(
                &norm,
                "Capture or analysis errors return 1 before",
                "Capture or analysis errors return 2 before",
            ),
            "missing source did not exit 2",
        ),
        (
            "exit code 1 mutated for write failure (place 2)",
            replace_once(
                &norm,
                "leaves stdout empty, and returns 1.",
                "leaves stdout empty, and returns 2.",
            ),
            "unwritable stats path did not exit 2",
        ),
        // Sentence reversals for not/only/no/each:
        (
            "reverse 'does not start with `-`'",
            replace_once(&norm, "does not start with `-`", "starts with `-`"),
            "does not start with `-`",
        ),
        (
            "reverse 'each file once'",
            replace_once(&norm, "counts each file once", "counts each file twice"),
            "file_causes 'each file once'",
        ),
        (
            "reverse 'maps each language'",
            replace_once(&norm, "maps each language", "maps no language"),
            "maps each language",
        ),
        (
            "reverse 'no deep analysis'",
            replace_once(
                &norm,
                "when the report has no deep analysis.",
                "when the report has deep analysis.",
            ),
            "null/no deep analysis",
        ),
        (
            "reverse 'only the deep analysis subtotal'",
            replace_once(
                &norm,
                "contains\nonly the deep analysis subtotal.",
                "contains\nboth discovery and deep.",
            ),
            "only the deep analysis subtotal",
        ),
        (
            "reverse 'Do not add it to `discovery`.'",
            replace_once(
                &norm,
                "Do not add it to `discovery`.",
                "Add it to `discovery`.",
            ),
            "Do not add it to `discovery`",
        ),
        // Additional value checks:
        (
            "schema version mutated",
            replace_once(&norm, "`veryn-stats/1`", "`veryn-stats/2`"),
            "schema mismatch",
        ),
        (
            "syntax_sinks state mutated",
            replace_once(
                &norm,
                "`Unknown(UnsupportedLanguage)`",
                "`Unknown(DynamicCall)`",
            ),
            "syntax_sinks state mismatch",
        ),
        (
            "functions_by_coverage word mutated",
            replace_once(
                &norm,
                "`Complete`, `Partial`, or `Unknown`",
                "`Complete`, `Partial`, or `Missing`",
            ),
            "functions_by_coverage mismatch",
        ),
        // Check field placement, counter meanings and command order:
        (
            "measurements removed from guide",
            replace_once(&norm, "`measurements` holds", "It holds"),
            "top-level (without shared) mismatch",
        ),
        (
            "shared removed from guide",
            replace_once(&norm, "`shared` lists them", "it lists them"),
            "top-level (with shared) mismatch",
        ),
        (
            "top-level obligations_by_state removed from guide",
            replace_once(
                &norm,
                "a top-level `obligations_by_state` counts",
                "a top-level summary counts",
            ),
            "top-level (with shared) mismatch",
        ),
        (
            "deep obligations_by_state mutated (place 1)",
            replace_once(
                &norm,
                "`obligations_by_state` groups them",
                "`obligations_map` groups them",
            ),
            "deep mismatch",
        ),
        (
            "regardless -> depending on",
            replace_once(
                &norm,
                "regardless\nof stdout format or `--coverage`",
                "depending on\nstdout format or `--coverage`",
            ),
            "regardless of stdout format",
        ),
        (
            "unknown_obligation_causes and unknowns_by_cause swapped",
            replace_once(
                &replace_once(
                    &replace_once(&norm, "`unknown_obligation_causes`", "`__SWAP_UOC__`"),
                    "`unknowns_by_cause`",
                    "`unknown_obligation_causes`",
                ),
                "`__SWAP_UOC__`",
                "`unknowns_by_cause`",
            ),
            "does not match unknown obligation causes",
        ),
        (
            "dynamic_calls and excluded_dirs swapped",
            replace_once(
                &replace_once(
                    &replace_once(
                        &norm,
                        "`dynamic_calls` copy project coverage totals.",
                        "`__SWAP_DC__` copy project coverage totals.",
                    ),
                    "`excluded_dirs` and\n  `non_source` count entries",
                    "`dynamic_calls` and\n  `non_source` count entries",
                ),
                "`__SWAP_DC__`",
                "`excluded_dirs`",
            ),
            "coverage.excluded_dirs is not a numeric total",
        ),
        (
            "file rows -> function rows",
            replace_once(
                &norm,
                "`files` counts file rows.",
                "`files` counts function rows.",
            ),
            "`files` counts file rows.",
        ),
        (
            "diagnostics counts files with diagnostics",
            replace_once(
                &norm,
                "`diagnostics` counts individual file diagnostics by cause.",
                "`diagnostics` counts files with diagnostics.",
            ),
            "`diagnostics` counts individual file diagnostics by cause.",
        ),
        (
            "skipped_files_by_reason and unknown_functions swapped",
            replace_once(
                &replace_once(
                    &replace_once(
                        &norm,
                        "`skipped_files_by_reason` groups skipped",
                        "`__SWAP_SFR__` groups skipped",
                    ),
                    "`unmodeled_sinks` and `unknown_functions` count",
                    "`unmodeled_sinks` and `skipped_files_by_reason` count",
                ),
                "`__SWAP_SFR__`",
                "`unknown_functions`",
            ),
            "deep.unknown_functions is not a reason map",
        ),
        (
            "after `--format` -> before `--format`",
            replace_once(&norm, "after `--format`", "before `--format`"),
            "after `--format`",
        ),
        (
            "before the command writes statistics -> after",
            replace_once(
                &norm,
                "before the\ncommand writes statistics.",
                "after the\ncommand writes statistics.",
            ),
            "before the command writes statistics.",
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
