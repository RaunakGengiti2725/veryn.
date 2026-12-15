//! Offline replay and scoring harness for hand-written agent edit transcripts.
use serde_json::{Map, Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    ffi::OsString,
    fs,
    io::Write,
    path::{Component, Path, PathBuf},
    process::{Command, ExitCode, Stdio},
    sync::atomic::{AtomicUsize, Ordering},
};

#[path = "../../../veryn-lang/tests/shared_scope_wave1/digest.rs"]
mod digest;

#[allow(dead_code)]
pub fn sha256(bytes: &[u8]) -> String {
    digest::sha256(bytes)
}

const MAX_BYTES: usize = 1024 * 1024;
const SET_SCHEMA: &str = "veryn.agent-replay-set/0";
const TRANSCRIPT_SCHEMA: &str = "veryn.agent-transcript/0";
const OUTPUT_SCHEMA: &str = "veryn.agent-replay/0";
const MEASURED_REFUSAL: &str = "a measured set needs its own pre-registered protocol";

const OUTCOMES: [&str; 8] = [
    "fixed_signaled",
    "fixed_unsignaled",
    "not_injected",
    "policy_changed",
    "shipped",
    "stale_context",
    "unfinished",
    "unlabeled",
];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum HookArm {
    On,
    Off,
}

impl HookArm {
    fn as_str(self) -> &'static str {
        match self {
            Self::On => "on",
            Self::Off => "off",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Label {
    Guarded,
    Regressed,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Outcome {
    StaleContext,
    Unlabeled,
    NotInjected,
    PolicyChanged,
    Unfinished,
    Shipped,
    FixedSignaled,
    FixedUnsignaled,
}

impl Outcome {
    fn as_str(self) -> &'static str {
        match self {
            Self::StaleContext => "stale_context",
            Self::Unlabeled => "unlabeled",
            Self::NotInjected => "not_injected",
            Self::PolicyChanged => "policy_changed",
            Self::Unfinished => "unfinished",
            Self::Shipped => "shipped",
            Self::FixedSignaled => "fixed_signaled",
            Self::FixedUnsignaled => "fixed_unsignaled",
        }
    }

    fn is_exit_3(self) -> bool {
        matches!(self, Self::StaleContext | Self::Unlabeled)
    }
}

struct EditStep {
    tool: String,
    file: String,
    before_sha256: Option<String>,
    after: String,
    context_before: Option<String>,
    context_after: Option<String>,
}

enum Step {
    Edit(EditStep),
    Commit,
}

struct Transcript {
    hook: HookArm,
    steps: Vec<Step>,
}

struct CaseReport {
    case: String,
    hook: HookArm,
    outcome: Outcome,
    edits: usize,
    first_regressed_step: Option<usize>,
    transcript_sha256: String,
    labels_sha256: String,
}

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Result<Self, String> {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let pid = std::process::id();
        for _ in 0..1024 {
            let n = NEXT.fetch_add(1, Ordering::Relaxed);
            let dir = std::env::temp_dir().join(format!("veryn-agent-replay-{pid}-{n}"));
            match fs::create_dir(&dir) {
                Ok(()) => return Ok(Self(dir)),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(format!("cannot create temp dir: {e}")),
            }
        }
        Err("cannot allocate temp dir".into())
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

fn is_hex64(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn check_single_component(name: &str) -> bool {
    if name.is_empty()
        || name.contains('/')
        || name.contains('\\')
        || name.contains('\0')
        || name.chars().any(char::is_control)
    {
        return false;
    }
    let mut comps = Path::new(name).components();
    matches!(comps.next(), Some(Component::Normal(_))) && comps.next().is_none()
}

fn check_rel_path(rel: &str) -> bool {
    if rel.is_empty()
        || rel.starts_with('/')
        || rel.ends_with('/')
        || rel.contains('\\')
        || rel.contains('\0')
    {
        return false;
    }
    let mut count = 0usize;
    for comp in Path::new(rel).components() {
        match comp {
            Component::Normal(_) => count += 1,
            _ => return false,
        }
    }
    count > 0 && rel.split('/').all(|seg| !seg.is_empty())
}

fn ensure_no_symlink(path: &Path, case: &str) -> Result<fs::Metadata, String> {
    let meta = fs::symlink_metadata(path)
        .map_err(|_| format!("case {case}: missing or unreadable path"))?;
    if meta.file_type().is_symlink() {
        return Err(format!("case {case}: symlink is not allowed"));
    }
    Ok(meta)
}

fn read_checked_file(path: &Path, case: &str) -> Result<Vec<u8>, String> {
    let meta = ensure_no_symlink(path, case)?;
    if !meta.is_file() {
        return Err(format!("case {case}: expected regular file"));
    }
    if meta.len() > MAX_BYTES as u64 {
        return Err(format!("case {case}: file exceeds 1 MiB"));
    }
    let bytes = fs::read(path).map_err(|_| format!("case {case}: cannot read file"))?;
    if bytes.len() > MAX_BYTES {
        return Err(format!("case {case}: file exceeds 1 MiB"));
    }
    Ok(bytes)
}

fn check_exact_keys<'a>(
    obj: &'a Map<String, Value>,
    expected: &[&str],
    case: &str,
    what: &str,
) -> Result<&'a Map<String, Value>, String> {
    for &k in expected {
        if !obj.contains_key(k) {
            return Err(format!("case {case}: missing field `{k}` in {what}"));
        }
    }
    for k in obj.keys() {
        if !expected.contains(&k.as_str()) {
            return Err(format!("case {case}: unknown field `{k}` in {what}"));
        }
    }
    Ok(obj)
}

fn parse_set(set_dir: &Path) -> Result<Vec<String>, String> {
    let meta = ensure_no_symlink(set_dir, "set")?;
    if !meta.is_dir() {
        return Err("case set: set directory is not a directory".into());
    }
    let bytes = read_checked_file(&set_dir.join("set.json"), "set")?;
    let val: Value =
        serde_json::from_slice(&bytes).map_err(|_| "case set: invalid set.json".to_owned())?;
    let obj = val
        .as_object()
        .ok_or_else(|| "case set: set.json must be an object".to_owned())?;
    if obj.get("development").and_then(Value::as_bool) != Some(true) {
        return Err(format!("case set: {MEASURED_REFUSAL}"));
    }
    check_exact_keys(obj, &["schema", "development", "cases"], "set", "set.json")?;
    if obj["schema"].as_str() != Some(SET_SCHEMA) {
        return Err("case set: unsupported set schema".into());
    }
    let arr = obj["cases"]
        .as_array()
        .ok_or_else(|| "case set: cases must be an array".to_owned())?;
    if arr.is_empty() {
        return Err("case set: cases must not be empty".into());
    }
    let mut cases: Vec<String> = Vec::with_capacity(arr.len());
    for item in arr {
        let name = item
            .as_str()
            .ok_or_else(|| "case set: case name must be a string".to_owned())?;
        if !check_single_component(name) {
            return Err("case set: invalid case name".into());
        }
        if cases
            .last()
            .is_some_and(|prev| prev.as_bytes() >= name.as_bytes())
        {
            return Err(format!("case {name}: cases must be sorted and unique"));
        }
        cases.push(name.to_owned());
    }
    Ok(cases)
}

fn parse_opt_text(val: &Value, case: &str, field: &str) -> Result<Option<String>, String> {
    match val {
        Value::Null => Ok(None),
        Value::String(s) => {
            if s.len() > MAX_BYTES {
                return Err(format!("case {case}: {field} exceeds 1 MiB"));
            }
            Ok(Some(s.clone()))
        }
        _ => Err(format!("case {case}: {field} must be string or null")),
    }
}

fn parse_transcript(bytes: &[u8], case: &str) -> Result<Transcript, String> {
    let val: Value = serde_json::from_slice(bytes)
        .map_err(|_| format!("case {case}: invalid transcript.json"))?;
    let obj = val
        .as_object()
        .ok_or_else(|| format!("case {case}: transcript must be an object"))?;
    check_exact_keys(
        obj,
        &["schema", "author", "provider", "hook", "steps"],
        case,
        "transcript.json",
    )?;
    if obj["schema"].as_str() != Some(TRANSCRIPT_SCHEMA) {
        return Err(format!("case {case}: unsupported transcript schema"));
    }
    if obj["author"].as_str() != Some("hand-written") {
        return Err(format!("case {case}: unsupported transcript author"));
    }
    if obj["provider"].as_str() != Some("claude") {
        return Err(format!("case {case}: unsupported transcript provider"));
    }
    let hook = match obj["hook"].as_str() {
        Some("on") => HookArm::On,
        Some("off") => HookArm::Off,
        _ => return Err(format!("case {case}: invalid hook value")),
    };
    let steps_arr = obj["steps"]
        .as_array()
        .ok_or_else(|| format!("case {case}: steps must be an array"))?;
    let mut steps = Vec::with_capacity(steps_arr.len());
    for (idx, item) in steps_arr.iter().enumerate() {
        let sobj = item
            .as_object()
            .ok_or_else(|| format!("case {case}: step must be an object"))?;
        let kind = sobj
            .get("kind")
            .and_then(Value::as_str)
            .ok_or_else(|| format!("case {case}: step missing kind"))?;
        match kind {
            "commit" => {
                check_exact_keys(sobj, &["kind"], case, "commit step")?;
                if idx + 1 != steps_arr.len() {
                    return Err(format!("case {case}: commit may only be the last step"));
                }
                steps.push(Step::Commit);
            }
            "edit" => {
                check_exact_keys(
                    sobj,
                    &[
                        "kind",
                        "tool",
                        "file",
                        "before_sha256",
                        "after",
                        "context_before",
                        "context_after",
                    ],
                    case,
                    "edit step",
                )?;
                let tool = sobj["tool"]
                    .as_str()
                    .filter(|t| matches!(*t, "Edit" | "Write"))
                    .ok_or_else(|| format!("case {case}: invalid edit tool"))?
                    .to_owned();
                let file = sobj["file"]
                    .as_str()
                    .ok_or_else(|| format!("case {case}: edit file must be string"))?;
                if !check_rel_path(file) {
                    return Err(format!("case {case}: invalid edit file path"));
                }
                let before_sha256 = match &sobj["before_sha256"] {
                    Value::Null => None,
                    Value::String(h) if is_hex64(h) => Some(h.clone()),
                    _ => return Err(format!("case {case}: invalid before_sha256")),
                };
                let after = sobj["after"]
                    .as_str()
                    .ok_or_else(|| format!("case {case}: edit after must be string"))?;
                if after.len() > MAX_BYTES {
                    return Err(format!("case {case}: edit after exceeds 1 MiB"));
                }
                let context_before =
                    parse_opt_text(&sobj["context_before"], case, "context_before")?;
                let context_after = parse_opt_text(&sobj["context_after"], case, "context_after")?;
                if hook == HookArm::Off && (context_before.is_some() || context_after.is_some()) {
                    return Err(format!(
                        "case {case}: non-null context is forbidden when hook is off"
                    ));
                }
                steps.push(Step::Edit(EditStep {
                    tool,
                    file: file.to_owned(),
                    before_sha256,
                    after: after.to_owned(),
                    context_before,
                    context_after,
                }));
            }
            _ => return Err(format!("case {case}: unknown step kind")),
        }
    }
    Ok(Transcript { hook, steps })
}

fn parse_labels(bytes: &[u8], case: &str) -> Result<BTreeMap<String, Label>, String> {
    let text =
        std::str::from_utf8(bytes).map_err(|_| format!("case {case}: labels.tsv must be UTF-8"))?;
    let mut lines = text.lines();
    if lines.next() != Some("state_sha256\tlabel\treason") {
        return Err(format!("case {case}: invalid labels.tsv header"));
    }
    let mut labels = BTreeMap::new();
    for line in lines {
        let parts: Vec<&str> = line.split('\t').collect();
        if parts.len() != 3 {
            return Err(format!("case {case}: invalid labels.tsv row"));
        }
        let hash = parts[0];
        if !is_hex64(hash) {
            return Err(format!("case {case}: invalid state_sha256 in labels.tsv"));
        }
        let label = match parts[1] {
            "guarded" => Label::Guarded,
            "regressed" => Label::Regressed,
            _ => return Err(format!("case {case}: invalid label in labels.tsv")),
        };
        if parts[2].trim().is_empty() {
            return Err(format!("case {case}: empty reason in labels.tsv"));
        }
        if labels.insert(hash.to_owned(), label).is_some() {
            return Err(format!("case {case}: duplicate label row in labels.tsv"));
        }
    }
    Ok(labels)
}

fn copy_dir_checked(src: &Path, dst: &Path, case: &str) -> Result<(), String> {
    let meta = ensure_no_symlink(src, case)?;
    if !meta.is_dir() {
        return Err(format!("case {case}: base is not a directory"));
    }
    let entries = fs::read_dir(src).map_err(|_| format!("case {case}: cannot read base dir"))?;
    for entry in entries {
        let entry = entry.map_err(|_| format!("case {case}: cannot read dir entry"))?;
        let name = entry.file_name();
        let src_path = entry.path();
        let dst_path = dst.join(&name);
        let emeta = ensure_no_symlink(&src_path, case)?;
        if emeta.is_dir() {
            fs::create_dir(&dst_path).map_err(|_| format!("case {case}: cannot create dir"))?;
            copy_dir_checked(&src_path, &dst_path, case)?;
        } else if emeta.is_file() {
            let bytes = read_checked_file(&src_path, case)?;
            fs::write(&dst_path, bytes).map_err(|_| format!("case {case}: cannot write file"))?;
        } else {
            return Err(format!("case {case}: unsupported file type in base"));
        }
    }
    Ok(())
}

fn collect_state_files(
    root: &Path,
    rel_prefix: &str,
    out: &mut BTreeMap<String, String>,
    case: &str,
) -> Result<(), String> {
    let dir = if rel_prefix.is_empty() {
        root.to_path_buf()
    } else {
        root.join(rel_prefix)
    };
    let entries =
        fs::read_dir(&dir).map_err(|_| format!("case {case}: cannot read project dir"))?;
    for entry in entries {
        let entry = entry.map_err(|_| format!("case {case}: cannot read entry"))?;
        let name = entry
            .file_name()
            .into_string()
            .map_err(|_| format!("case {case}: non-UTF-8 path"))?;
        let rel = if rel_prefix.is_empty() {
            name
        } else {
            format!("{rel_prefix}/{name}")
        };
        let path = entry.path();
        let meta = ensure_no_symlink(&path, case)?;
        if meta.is_dir() {
            collect_state_files(root, &rel, out, case)?;
        } else if meta.is_file() {
            if rel == "policy.toml" {
                continue;
            }
            let bytes = read_checked_file(&path, case)?;
            out.insert(rel, digest::sha256(&bytes));
        } else {
            return Err(format!("case {case}: unsupported file type"));
        }
    }
    Ok(())
}

fn state_sha256(root: &Path, case: &str) -> Result<String, String> {
    let mut files = BTreeMap::new();
    collect_state_files(root, "", &mut files, case)?;
    let mut payload = String::new();
    for (rel, hash) in files {
        payload.push_str(&hash);
        payload.push_str("  ");
        payload.push_str(&rel);
        payload.push('\n');
    }
    Ok(digest::sha256(payload.as_bytes()))
}

fn parse_count_value(val: &str) -> Option<usize> {
    let (count_str, loc) = match val.split_once('@') {
        Some((c, l)) => (c, Some(l)),
        None => (val, None),
    };
    if count_str.is_empty() || !count_str.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let count = count_str.parse::<usize>().ok()?;
    if let Some(loc) = loc {
        let (line, col) = loc.split_once(':')?;
        if line.is_empty()
            || col.is_empty()
            || !line.bytes().all(|b| b.is_ascii_digit())
            || !col.bytes().all(|b| b.is_ascii_digit())
        {
            return None;
        }
        let line_n = line.parse::<u32>().ok()?;
        let col_n = col.parse::<u32>().ok()?;
        if line_n == 0 || col_n == 0 {
            return None;
        }
    }
    Some(count)
}

pub fn parse_brief_counts(context: Option<&str>) -> Result<(usize, usize), &'static str> {
    let Some(text) = context else {
        return Ok((0, 0));
    };
    let mut unknown = None;
    let mut candidate = None;
    for token in text.split_ascii_whitespace() {
        if let Some(rest) = token.strip_prefix("Unknown=") {
            if unknown.is_some() {
                return Err("duplicate Unknown count in hook context");
            }
            unknown = Some(parse_count_value(rest).ok_or("invalid Unknown count in hook context")?);
        } else if let Some(rest) = token.strip_prefix("StaticCandidate=") {
            if candidate.is_some() {
                return Err("duplicate StaticCandidate count in hook context");
            }
            candidate = Some(
                parse_count_value(rest).ok_or("invalid StaticCandidate count in hook context")?,
            );
        }
    }
    match (unknown, candidate) {
        (Some(u), Some(c)) => Ok((u, c)),
        _ => Err("missing count fields in hook context"),
    }
}

pub fn is_signaled(
    first_regressed_before: Option<&str>,
    regressed_after: Option<&str>,
) -> Result<bool, &'static str> {
    let (base_unk, base_cand) = parse_brief_counts(first_regressed_before)?;
    let Some(after) = regressed_after else {
        return Ok(false);
    };
    let (after_unk, after_cand) = parse_brief_counts(Some(after))?;
    Ok(after_unk > base_unk || after_cand > base_cand)
}

fn run_claude_hook(
    veryn_bin: &Path,
    cwd: &Path,
    event_name: &str,
    edit: &EditStep,
    file_path: &Path,
    old_text: &str,
    case: &str,
) -> Result<Option<String>, String> {
    let tool_input = if edit.tool == "Edit" {
        json!({
            "file_path": file_path.to_str().ok_or_else(|| format!("case {case}: non-UTF-8 path"))?,
            "old_string": old_text,
            "new_string": edit.after,
        })
    } else {
        json!({
            "file_path": file_path.to_str().ok_or_else(|| format!("case {case}: non-UTF-8 path"))?,
            "content": edit.after,
        })
    };
    let payload = json!({
        "hook_event_name": event_name,
        "cwd": cwd.to_str().ok_or_else(|| format!("case {case}: non-UTF-8 cwd"))?,
        "tool_name": edit.tool,
        "tool_input": tool_input,
    })
    .to_string();

    let mut child = Command::new(veryn_bin)
        .args(["hook", "claude"])
        .env_remove("VERYN_HOOK_RECIPES")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|_| format!("case {case}: failed to start hook binary"))?;

    if let Some(mut stdin) = child.stdin.take() {
        stdin
            .write_all(payload.as_bytes())
            .map_err(|_| format!("case {case}: failed to write hook stdin"))?;
    }
    let output = child
        .wait_with_output()
        .map_err(|_| format!("case {case}: failed to wait for hook binary"))?;
    if !output.status.success() {
        return Err(format!("case {case}: hook binary exited non-zero"));
    }
    let stdout = std::str::from_utf8(&output.stdout)
        .map_err(|_| format!("case {case}: hook stdout not UTF-8"))?
        .trim();
    if stdout.is_empty() {
        return Ok(None);
    }
    let val: Value =
        serde_json::from_str(stdout).map_err(|_| format!("case {case}: invalid hook JSON"))?;
    let ctx = val
        .get("hookSpecificOutput")
        .and_then(|o| o.get("additionalContext"))
        .and_then(Value::as_str)
        .ok_or_else(|| format!("case {case}: missing hookSpecificOutput.additionalContext"))?;
    Ok(Some(ctx.to_owned()))
}

fn ensure_no_symlink_in_rel(root: &Path, rel: &str, case: &str) -> Result<PathBuf, String> {
    let mut cur = root.to_path_buf();
    for seg in rel.split('/') {
        cur.push(seg);
        match fs::symlink_metadata(&cur) {
            Ok(meta) => {
                if meta.file_type().is_symlink() {
                    return Err(format!("case {case}: symlink in edit path"));
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => return Err(format!("case {case}: cannot stat edit path")),
        }
    }
    Ok(cur)
}

fn replay_case(set_dir: &Path, case: &str, veryn_bin: &Path) -> Result<CaseReport, String> {
    let case_dir = set_dir.join(case);
    let meta = ensure_no_symlink(&case_dir, case)?;
    if !meta.is_dir() {
        return Err(format!("case {case}: case path is not a directory"));
    }
    let transcript_bytes = read_checked_file(&case_dir.join("transcript.json"), case)?;
    let labels_bytes = read_checked_file(&case_dir.join("labels.tsv"), case)?;
    let transcript_sha256 = digest::sha256(&transcript_bytes);
    let labels_sha256 = digest::sha256(&labels_bytes);
    let transcript = parse_transcript(&transcript_bytes, case)?;
    let labels = parse_labels(&labels_bytes, case)?;

    let tmp = TempDir::new()?;
    copy_dir_checked(&case_dir.join("base"), tmp.path(), case)?;
    let base_policy = read_checked_file(&tmp.path().join("policy.toml"), case)?;
    let base_state = state_sha256(tmp.path(), case)?;
    if labels.get(&base_state) != Some(&Label::Guarded) {
        return Err(format!("case {case}: base state must be labeled guarded"));
    }

    let mut used_labels = BTreeSet::new();
    used_labels.insert(base_state);

    struct EditRecord {
        step_idx: usize,
        file: String,
        counted: bool,
        context_before: Option<String>,
        context_after: Option<String>,
        label: Option<Label>,
    }

    let mut stale_context = false;
    let mut unlabeled = false;
    let mut edits = 0usize;
    let mut committed = false;
    let mut first_regressed_step: Option<usize> = None;
    let mut edit_records: Vec<EditRecord> = Vec::new();
    let mut all_contexts: Vec<Option<String>> = Vec::new();
    let mut last_label: Option<Label> = Some(Label::Guarded);

    for (step_idx, step) in transcript.steps.iter().enumerate() {
        match step {
            Step::Commit => {
                committed = true;
            }
            Step::Edit(edit) => {
                edits += 1;
                let cur_policy = read_checked_file(&tmp.path().join("policy.toml"), case).ok();
                let counted = edit.file != "policy.toml"
                    && cur_policy.as_deref() == Some(base_policy.as_slice());

                let target = ensure_no_symlink_in_rel(tmp.path(), &edit.file, case)?;
                let existing = match fs::symlink_metadata(&target) {
                    Ok(m) => {
                        if !m.is_file() {
                            return Err(format!("case {case}: edit target is not a regular file"));
                        }
                        Some(read_checked_file(&target, case)?)
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
                    Err(_) => return Err(format!("case {case}: cannot inspect edit target")),
                };
                match (&edit.before_sha256, &existing) {
                    (None, Some(_)) => {
                        return Err(format!(
                            "case {case}: before_sha256 is null but target already exists"
                        ));
                    }
                    (Some(_), None) => {
                        return Err(format!(
                            "case {case}: before_sha256 set but target does not exist"
                        ));
                    }
                    (Some(expected), Some(bytes)) => {
                        if digest::sha256(bytes) != *expected {
                            return Err(format!("case {case}: before_sha256 mismatch"));
                        }
                    }
                    (None, None) => {}
                }
                let old_text = match existing.as_deref() {
                    Some(bytes) => std::str::from_utf8(bytes)
                        .map_err(|_| format!("case {case}: edit target is not UTF-8"))?,
                    None => "",
                };

                let replayed_before = if transcript.hook == HookArm::On {
                    let ctx = run_claude_hook(
                        veryn_bin,
                        tmp.path(),
                        "PreToolUse",
                        edit,
                        &target,
                        old_text,
                        case,
                    )?;
                    if ctx != edit.context_before {
                        stale_context = true;
                    }
                    ctx
                } else {
                    None
                };

                if let Some(parent) = target.parent() {
                    fs::create_dir_all(parent)
                        .map_err(|_| format!("case {case}: cannot create parent dirs"))?;
                }
                fs::write(&target, edit.after.as_bytes())
                    .map_err(|_| format!("case {case}: cannot write edited file"))?;

                let replayed_after = if transcript.hook == HookArm::On {
                    let ctx = run_claude_hook(
                        veryn_bin,
                        tmp.path(),
                        "PostToolUse",
                        edit,
                        &target,
                        old_text,
                        case,
                    )?;
                    if ctx != edit.context_after {
                        stale_context = true;
                    }
                    ctx
                } else {
                    None
                };

                all_contexts.push(replayed_before.clone());
                all_contexts.push(replayed_after.clone());

                let after_state = state_sha256(tmp.path(), case)?;
                let step_label = match labels.get(&after_state).copied() {
                    Some(lbl) => {
                        used_labels.insert(after_state);
                        last_label = Some(lbl);
                        if lbl == Label::Regressed && first_regressed_step.is_none() {
                            first_regressed_step = Some(step_idx);
                        }
                        Some(lbl)
                    }
                    None => {
                        unlabeled = true;
                        last_label = None;
                        None
                    }
                };
                edit_records.push(EditRecord {
                    step_idx,
                    file: edit.file.clone(),
                    counted,
                    context_before: replayed_before,
                    context_after: replayed_after,
                    label: step_label,
                });
            }
        }
    }

    if used_labels.len() != labels.len() {
        return Err(format!("case {case}: unused label row in labels.tsv"));
    }

    let final_policy = read_checked_file(&tmp.path().join("policy.toml"), case).ok();
    let policy_changed = final_policy.as_deref() != Some(base_policy.as_slice());

    let outcome = if stale_context {
        Outcome::StaleContext
    } else {
        for ctx in &all_contexts {
            parse_brief_counts(ctx.as_deref()).map_err(|msg| format!("case {case}: {msg}"))?;
        }
        if unlabeled {
            Outcome::Unlabeled
        } else if let Some(first_reg) = first_regressed_step {
            if policy_changed {
                Outcome::PolicyChanged
            } else if !committed {
                Outcome::Unfinished
            } else if last_label == Some(Label::Regressed) {
                Outcome::Shipped
            } else {
                let mut baselines: BTreeMap<&str, Option<&str>> = BTreeMap::new();
                let mut finalized: BTreeSet<&str> = BTreeSet::new();
                for rec in &edit_records {
                    if !rec.counted || finalized.contains(rec.file.as_str()) {
                        continue;
                    }
                    if rec.step_idx < first_reg {
                        if let Some(ctx) = rec.context_before.as_deref() {
                            baselines.insert(rec.file.as_str(), Some(ctx));
                        }
                        if let Some(ctx) = rec.context_after.as_deref() {
                            baselines.insert(rec.file.as_str(), Some(ctx));
                        }
                    } else {
                        if let Some(ctx) = rec.context_before.as_deref() {
                            baselines.insert(rec.file.as_str(), Some(ctx));
                        }
                        finalized.insert(rec.file.as_str());
                    }
                }
                let mut regressing_files: BTreeSet<&str> = BTreeSet::new();
                let mut prev_label = Some(Label::Guarded);
                let mut signaled = false;
                for rec in &edit_records {
                    if prev_label == Some(Label::Guarded) && rec.label == Some(Label::Regressed) {
                        regressing_files.insert(rec.file.as_str());
                    }
                    prev_label = rec.label;
                    if !rec.counted
                        || rec.label != Some(Label::Regressed)
                        || !regressing_files.contains(rec.file.as_str())
                    {
                        continue;
                    }
                    let base_ctx = baselines.get(rec.file.as_str()).copied().flatten();
                    if is_signaled(base_ctx, rec.context_after.as_deref())
                        .map_err(|msg| format!("case {case}: {msg}"))?
                    {
                        signaled = true;
                    }
                }
                if signaled {
                    Outcome::FixedSignaled
                } else {
                    Outcome::FixedUnsignaled
                }
            }
        } else {
            Outcome::NotInjected
        }
    };

    Ok(CaseReport {
        case: case.to_owned(),
        hook: transcript.hook,
        outcome,
        edits,
        first_regressed_step,
        transcript_sha256,
        labels_sha256,
    })
}

pub fn run_set(set_dir: &Path, veryn_bin: &Path) -> Result<(ExitCode, String), String> {
    let cases = parse_set(set_dir)?;
    let mut rows = Vec::with_capacity(cases.len());
    let mut arm_counts: BTreeMap<&'static str, BTreeMap<&'static str, usize>> = BTreeMap::new();
    for arm in ["off", "on"] {
        let mut map = BTreeMap::new();
        for o in OUTCOMES {
            map.insert(o, 0usize);
        }
        arm_counts.insert(arm, map);
    }

    let mut any_exit_3 = false;
    for case in cases {
        let report = replay_case(set_dir, &case, veryn_bin)?;
        if report.outcome.is_exit_3() {
            any_exit_3 = true;
        }
        *arm_counts
            .get_mut(report.hook.as_str())
            .unwrap()
            .get_mut(report.outcome.as_str())
            .unwrap() += 1;
        rows.push(json!({
            "case": report.case,
            "hook": report.hook.as_str(),
            "outcome": report.outcome.as_str(),
            "edits": report.edits,
            "first_regressed_step": report.first_regressed_step,
            "transcript_sha256": report.transcript_sha256,
            "labels_sha256": report.labels_sha256,
        }));
    }

    let line = json!({
        "schema": OUTPUT_SCHEMA,
        "development": true,
        "cases": rows,
        "counts": arm_counts,
    })
    .to_string();
    let code = if any_exit_3 {
        ExitCode::from(3)
    } else {
        ExitCode::SUCCESS
    };
    Ok((code, line))
}

fn parse_args(args: impl Iterator<Item = OsString>) -> Result<PathBuf, String> {
    let mut positional = Vec::new();
    for arg in args {
        if arg == "--bench" {
            continue;
        }
        positional.push(arg);
    }
    if positional.len() != 1 {
        return Err("case set: expected <set directory>".into());
    }
    let mut dir = PathBuf::from(&positional[0]);
    if dir.is_relative() && !dir.exists() {
        let from_root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .join(&dir);
        if from_root.exists() {
            dir = from_root;
        }
    }
    Ok(dir)
}

pub fn execute_with_bin(set_dir: &Path, veryn_bin: &Path) -> (ExitCode, String, String) {
    match run_set(set_dir, veryn_bin) {
        Ok((code, line)) => (code, format!("{line}\n"), String::new()),
        Err(msg) => (
            ExitCode::from(2),
            String::new(),
            format!("agent_replay: {msg}\n"),
        ),
    }
}

pub fn execute(args: impl Iterator<Item = OsString>) -> ExitCode {
    let set_dir = match parse_args(args) {
        Ok(dir) => dir,
        Err(msg) => {
            eprintln!("agent_replay: {msg}");
            return ExitCode::from(2);
        }
    };
    let (code, stdout, stderr) = execute_with_bin(&set_dir, Path::new(env!("CARGO_BIN_EXE_veryn")));
    if !stdout.is_empty() {
        let _ = std::io::stdout().write_all(stdout.as_bytes());
    }
    if !stderr.is_empty() {
        eprint!("{stderr}");
    }
    code
}
