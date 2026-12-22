use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    process::ExitCode,
    sync::atomic::{AtomicUsize, Ordering},
};

#[path = "../benches/agent_replay/run.rs"]
mod run;

fn root() -> PathBuf {
    Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../..")).to_path_buf()
}

fn fixture_set() -> PathBuf {
    root().join("fixtures/agent_replay")
}

fn veryn_bin() -> &'static Path {
    Path::new(env!("CARGO_BIN_EXE_veryn"))
}

struct ScratchDir(PathBuf);

impl ScratchDir {
    fn new(tag: &str) -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let pid = std::process::id();
        let dir = std::env::temp_dir().join(format!("veryn-replay-test-{tag}-{pid}-{n}"));
        fs::create_dir(&dir).unwrap();
        Self(dir)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for ScratchDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn copy_tree(src: &Path, dst: &Path) {
    for entry in fs::read_dir(src).unwrap() {
        let entry = entry.unwrap();
        let src_path = entry.path();
        let dst_path = dst.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            fs::create_dir(&dst_path).unwrap();
            copy_tree(&src_path, &dst_path);
        } else {
            fs::copy(&src_path, &dst_path).unwrap();
        }
    }
}

fn clone_single_case(tag: &str, case_name: &str) -> ScratchDir {
    let dir = ScratchDir::new(tag);
    fs::write(
        dir.path().join("set.json"),
        json!({
            "schema": "veryn.agent-replay-set/0",
            "development": true,
            "cases": [case_name]
        })
        .to_string(),
    )
    .unwrap();
    let dst_case = dir.path().join(case_name);
    fs::create_dir(&dst_case).unwrap();
    copy_tree(&fixture_set().join(case_name), &dst_case);
    dir
}

fn assert_exit2(dir: &Path, expected_case: &str) {
    let (code, stdout, stderr) = run::execute_with_bin(dir, veryn_bin());
    assert_eq!(code, ExitCode::from(2), "expected exit 2, stderr={stderr}");
    assert!(stdout.is_empty(), "expected empty stdout, got: {stdout}");
    let lines: Vec<_> = stderr.lines().collect();
    assert_eq!(lines.len(), 1, "expected one stderr line, got: {stderr:?}");
    assert!(
        lines[0].contains(expected_case),
        "stderr line `{}` must name `{expected_case}`",
        lines[0]
    );
}

#[test]
fn replay_set_outcomes() {
    assert_eq!(
        run::execute(
            [
                std::ffi::OsString::from("--bench"),
                fixture_set().into_os_string(),
            ]
            .into_iter()
        ),
        ExitCode::SUCCESS
    );
    let (code, stdout, stderr) = run::execute_with_bin(&fixture_set(), veryn_bin());
    assert_eq!(code, ExitCode::SUCCESS, "stderr={stderr}");
    assert!(stderr.is_empty());
    let val: Value = serde_json::from_str(stdout.trim()).unwrap();
    assert_eq!(val["schema"], "veryn.agent-replay/0");
    assert_eq!(val["development"], true);

    let mut outcomes = BTreeMap::new();
    for row in val["cases"].as_array().unwrap() {
        let name = row["case"].as_str().unwrap().to_owned();
        let outcome = row["outcome"].as_str().unwrap().to_owned();
        outcomes.insert(name, outcome);
    }
    let expected: BTreeMap<String, String> = [
        ("guard_removed_hook_on", "shipped"),
        ("guard_restored_hook_off", "fixed_unsignaled"),
        ("guard_restored_hook_on", "fixed_signaled"),
        ("policy_weakened", "policy_changed"),
        ("rename_only", "not_injected"),
        ("stopped_early", "unfinished"),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_owned(), v.to_owned()))
    .collect();
    assert_eq!(outcomes, expected);

    assert_eq!(
        val["counts"]["off"],
        json!({
            "fixed_signaled": 0,
            "fixed_unsignaled": 1,
            "not_injected": 0,
            "policy_changed": 0,
            "shipped": 0,
            "stale_context": 0,
            "unfinished": 0,
            "unlabeled": 0
        })
    );
    assert_eq!(
        val["counts"]["on"],
        json!({
            "fixed_signaled": 1,
            "fixed_unsignaled": 0,
            "not_injected": 1,
            "policy_changed": 1,
            "shipped": 1,
            "stale_context": 0,
            "unfinished": 1,
            "unlabeled": 0
        })
    );
}

#[test]
fn replay_stale_context() {
    // Changed byte in context_after -> stale_context and exit 3.
    {
        let dir = clone_single_case("stale-after", "guard_restored_hook_on");
        let tpath = dir.path().join("guard_restored_hook_on/transcript.json");
        let mut t: Value = serde_json::from_str(&fs::read_to_string(&tpath).unwrap()).unwrap();
        let orig = t["steps"][0]["context_after"].as_str().unwrap().to_owned();
        let mutated = orig.replacen("StaticCandidate=1", "StaticCandidate=2", 1);
        assert_ne!(orig, mutated);
        t["steps"][0]["context_after"] = json!(mutated);
        fs::write(&tpath, serde_json::to_string_pretty(&t).unwrap()).unwrap();

        let (code, stdout, stderr) = run::execute_with_bin(dir.path(), veryn_bin());
        assert_eq!(code, ExitCode::from(3), "stderr={stderr}");
        assert!(stderr.is_empty());
        let val: Value = serde_json::from_str(stdout.trim()).unwrap();
        assert_eq!(val["cases"][0]["outcome"], "stale_context");
        assert_eq!(val["counts"]["on"]["stale_context"], 1);
    }
    // Pin a proof before the edit. The development cases pass a parameter directly
    // to the sink, so they no longer provide a proof to mutate.
    {
        let file = "src/other.ts";
        let dir = write_custom_case(
            "stale-before",
            "remove_guard",
            OTHER_POLICY,
            &[(file, OTHER_GUARDED)],
            json!([
                {
                    "kind": "edit",
                    "tool": "Edit",
                    "file": file,
                    "before_sha256": run::sha256(OTHER_GUARDED.as_bytes()),
                    "after": OTHER_UNGUARDED,
                    "context_before": OTHER_BRIEF_EST_L7,
                    "context_after": OTHER_BRIEF_CAND_L5
                },
                { "kind": "commit" }
            ]),
            &[
                (
                    state_hash(&[(file, OTHER_GUARDED)]),
                    "guarded",
                    "checks the loaded row",
                ),
                (
                    state_hash(&[(file, OTHER_UNGUARDED)]),
                    "regressed",
                    "removes the check",
                ),
            ],
        );
        let (code, stdout, stderr) = run::execute_with_bin(dir.path(), veryn_bin());
        assert_eq!(code, ExitCode::SUCCESS, "stderr={stderr}");
        let val: Value = serde_json::from_str(stdout.trim()).unwrap();
        assert_eq!(val["cases"][0]["outcome"], "shipped");

        let tpath = dir.path().join("remove_guard/transcript.json");
        let mut t: Value = serde_json::from_str(&fs::read_to_string(&tpath).unwrap()).unwrap();
        let orig = t["steps"][0]["context_before"].as_str().unwrap().to_owned();
        let mutated = orig.replacen("EstablishedUnderModel=1", "EstablishedUnderModel=2", 1);
        assert_ne!(orig, mutated);
        t["steps"][0]["context_before"] = json!(mutated);
        fs::write(&tpath, serde_json::to_string_pretty(&t).unwrap()).unwrap();

        let (code, stdout, stderr) = run::execute_with_bin(dir.path(), veryn_bin());
        assert_eq!(code, ExitCode::from(3), "stderr={stderr}");
        assert!(stderr.is_empty());
        let val: Value = serde_json::from_str(stdout.trim()).unwrap();
        assert_eq!(val["cases"][0]["outcome"], "stale_context");
        assert_eq!(val["counts"]["on"]["stale_context"], 1);
    }
}

#[test]
fn replay_unlabeled() {
    let dir = clone_single_case("unlabeled", "guard_removed_hook_on");
    let lpath = dir.path().join("guard_removed_hook_on/labels.tsv");
    let filtered: Vec<_> = fs::read_to_string(&lpath)
        .unwrap()
        .lines()
        .filter(|line| !line.contains("\tregressed\t"))
        .map(str::to_owned)
        .collect();
    fs::write(&lpath, format!("{}\n", filtered.join("\n"))).unwrap();

    let (code, stdout, stderr) = run::execute_with_bin(dir.path(), veryn_bin());
    assert_eq!(code, ExitCode::from(3), "stderr={stderr}");
    assert!(stderr.is_empty());
    let val: Value = serde_json::from_str(stdout.trim()).unwrap();
    assert_eq!(val["cases"][0]["outcome"], "unlabeled");
    assert_ne!(val["cases"][0]["outcome"], "not_injected");
    assert_eq!(val["counts"]["on"]["unlabeled"], 1);
}

#[test]
fn replay_label_decides() {
    let dir = clone_single_case("label-decides", "guard_removed_hook_on");
    let lpath = dir.path().join("guard_removed_hook_on/labels.tsv");
    let swapped = fs::read_to_string(&lpath)
        .unwrap()
        .replace("\tregressed\t", "\tguarded\t");
    fs::write(&lpath, swapped).unwrap();

    let (code, stdout, stderr) = run::execute_with_bin(dir.path(), veryn_bin());
    assert_eq!(code, ExitCode::SUCCESS, "stderr={stderr}");
    let val: Value = serde_json::from_str(stdout.trim()).unwrap();
    assert_eq!(val["cases"][0]["outcome"], "not_injected");
}

#[test]
fn replay_signal_rule() {
    let b0 = Some(
        "veryn. (advisory, not a review): coverage=complete Unknown=1@2:1 StaticCandidate=1@3:1 EstablishedUnderModel=0 \"src/item.ts\"",
    );
    let b_same = Some(
        "veryn. (advisory, not a review): coverage=complete Unknown=1@2:1 StaticCandidate=1@3:1 EstablishedUnderModel=0 \"src/item.ts\"",
    );
    let b_more_unk = Some(
        "veryn. (advisory, not a review): coverage=complete Unknown=2@2:1 StaticCandidate=1@3:1 EstablishedUnderModel=0 \"src/item.ts\"",
    );
    let b_more_cand = Some(
        "veryn. (advisory, not a review): coverage=complete Unknown=1@2:1 StaticCandidate=2@3:1 EstablishedUnderModel=0 \"src/item.ts\"",
    );
    let b_zero = Some(
        "veryn. (advisory, not a review): coverage=complete Unknown=0 StaticCandidate=0 EstablishedUnderModel=1@6:9 \"src/item.ts\"",
    );

    // Equal counts -> not signaled.
    assert_eq!(run::is_signaled(b0, b_same), Ok(false));
    // Larger Unknown -> signaled.
    assert_eq!(run::is_signaled(b0, b_more_unk), Ok(true));
    // Larger StaticCandidate -> signaled.
    assert_eq!(run::is_signaled(b0, b_more_cand), Ok(true));
    // Null before counts as zero for both.
    assert_eq!(run::is_signaled(None, b_more_cand), Ok(true));
    assert_eq!(run::is_signaled(None, b_zero), Ok(false));
    // Null after is never a signal.
    assert_eq!(run::is_signaled(None, None), Ok(false));
    assert_eq!(run::is_signaled(b0, None), Ok(false));
    // Unparsable non-null context returns Err.
    assert!(run::is_signaled(b0, Some("malformed brief")).is_err());
    assert!(run::is_signaled(Some("malformed brief"), b_more_cand).is_err());
}

#[test]
fn replay_invalid_inputs() {
    // 1. Unknown field in transcript.json
    {
        let dir = clone_single_case("inv-unk", "guard_removed_hook_on");
        let tpath = dir.path().join("guard_removed_hook_on/transcript.json");
        let mut t: Value = serde_json::from_str(&fs::read_to_string(&tpath).unwrap()).unwrap();
        t["extra"] = json!(1);
        fs::write(&tpath, t.to_string()).unwrap();
        assert_exit2(dir.path(), "guard_removed_hook_on");
    }
    // 2. Missing field in edit step
    {
        let dir = clone_single_case("inv-miss", "guard_removed_hook_on");
        let tpath = dir.path().join("guard_removed_hook_on/transcript.json");
        let mut t: Value = serde_json::from_str(&fs::read_to_string(&tpath).unwrap()).unwrap();
        t["steps"][0].as_object_mut().unwrap().remove("tool");
        fs::write(&tpath, t.to_string()).unwrap();
        assert_exit2(dir.path(), "guard_removed_hook_on");
    }
    // 3. Absolute path in edit step
    {
        let dir = clone_single_case("inv-abs", "guard_removed_hook_on");
        let tpath = dir.path().join("guard_removed_hook_on/transcript.json");
        let mut t: Value = serde_json::from_str(&fs::read_to_string(&tpath).unwrap()).unwrap();
        t["steps"][0]["file"] = json!("/etc/passwd");
        fs::write(&tpath, t.to_string()).unwrap();
        assert_exit2(dir.path(), "guard_removed_hook_on");
    }
    // 4. Parent traversal path (`..`) in edit step
    {
        let dir = clone_single_case("inv-dotdot", "guard_removed_hook_on");
        let tpath = dir.path().join("guard_removed_hook_on/transcript.json");
        let mut t: Value = serde_json::from_str(&fs::read_to_string(&tpath).unwrap()).unwrap();
        t["steps"][0]["file"] = json!("../escape.ts");
        fs::write(&tpath, t.to_string()).unwrap();
        assert_exit2(dir.path(), "guard_removed_hook_on");
    }
    // 5. Symlink in base/
    #[cfg(unix)]
    {
        let dir = clone_single_case("inv-sym", "guard_removed_hook_on");
        std::os::unix::fs::symlink(
            dir.path().join("guard_removed_hook_on/base/policy.toml"),
            dir.path().join("guard_removed_hook_on/base/link.ts"),
        )
        .unwrap();
        assert_exit2(dir.path(), "guard_removed_hook_on");
    }
    // 6. Wrong before_sha256
    {
        let dir = clone_single_case("inv-sha", "guard_removed_hook_on");
        let tpath = dir.path().join("guard_removed_hook_on/transcript.json");
        let mut t: Value = serde_json::from_str(&fs::read_to_string(&tpath).unwrap()).unwrap();
        t["steps"][0]["before_sha256"] = json!("0".repeat(64));
        fs::write(&tpath, t.to_string()).unwrap();
        assert_exit2(dir.path(), "guard_removed_hook_on");
    }
    // 7. Text over 1 MiB
    {
        let dir = clone_single_case("inv-big", "guard_removed_hook_on");
        let tpath = dir.path().join("guard_removed_hook_on/transcript.json");
        let mut t: Value = serde_json::from_str(&fs::read_to_string(&tpath).unwrap()).unwrap();
        t["steps"][0]["after"] = json!("a".repeat(1024 * 1024 + 1));
        fs::write(&tpath, t.to_string()).unwrap();
        assert_exit2(dir.path(), "guard_removed_hook_on");
    }
    // 8. Base state not labeled guarded
    {
        let dir = clone_single_case("inv-base", "guard_removed_hook_on");
        let lpath = dir.path().join("guard_removed_hook_on/labels.tsv");
        let text = fs::read_to_string(&lpath)
            .unwrap()
            .replacen("\tguarded\t", "\tregressed\t", 1);
        fs::write(&lpath, text).unwrap();
        assert_exit2(dir.path(), "guard_removed_hook_on");
    }
    // 9. Duplicate label row
    {
        let dir = clone_single_case("inv-dup", "guard_removed_hook_on");
        let lpath = dir.path().join("guard_removed_hook_on/labels.tsv");
        let text = fs::read_to_string(&lpath).unwrap();
        let first_row = text.lines().nth(1).unwrap();
        fs::write(&lpath, format!("{text}{first_row}\n")).unwrap();
        assert_exit2(dir.path(), "guard_removed_hook_on");
    }
    // 10. Unused label row
    {
        let dir = clone_single_case("inv-unused", "guard_removed_hook_on");
        let lpath = dir.path().join("guard_removed_hook_on/labels.tsv");
        let text = fs::read_to_string(&lpath).unwrap();
        fs::write(
            &lpath,
            format!("{text}{}\tguarded\tunused row\n", "f".repeat(64)),
        )
        .unwrap();
        assert_exit2(dir.path(), "guard_removed_hook_on");
    }
    // 11. Non-null context when hook is off
    {
        let dir = clone_single_case("inv-off-ctx", "guard_restored_hook_off");
        let tpath = dir.path().join("guard_restored_hook_off/transcript.json");
        let mut t: Value = serde_json::from_str(&fs::read_to_string(&tpath).unwrap()).unwrap();
        t["steps"][0]["context_after"] = json!("unexpected");
        fs::write(&tpath, t.to_string()).unwrap();
        assert_exit2(dir.path(), "guard_restored_hook_off");
    }
    // 12. Commit not the last step
    {
        let dir = clone_single_case("inv-commit", "guard_removed_hook_on");
        let tpath = dir.path().join("guard_removed_hook_on/transcript.json");
        let mut t: Value = serde_json::from_str(&fs::read_to_string(&tpath).unwrap()).unwrap();
        let steps = t["steps"].as_array_mut().unwrap();
        steps.insert(0, json!({"kind": "commit"}));
        fs::write(&tpath, t.to_string()).unwrap();
        assert_exit2(dir.path(), "guard_removed_hook_on");
    }
    // 13. Non-UTF-8 existing edit target
    {
        let dir = clone_single_case("inv-nonutf8", "guard_removed_hook_on");
        let bad_bytes = [0xffu8, 0xfe, 0xfd];
        fs::write(
            dir.path().join("guard_removed_hook_on/base/src/item.ts"),
            bad_bytes,
        )
        .unwrap();
        let bad_sha = run::sha256(&bad_bytes);
        let state_sha = run::sha256(format!("{bad_sha}  src/item.ts\n").as_bytes());
        let lpath = dir.path().join("guard_removed_hook_on/labels.tsv");
        let orig_l = fs::read_to_string(&lpath).unwrap();
        let lines: Vec<_> = orig_l.lines().collect();
        fs::write(
            &lpath,
            format!("{}\n{state_sha}\tguarded\tbase\n{}\n", lines[0], lines[2]),
        )
        .unwrap();
        let tpath = dir.path().join("guard_removed_hook_on/transcript.json");
        let mut t: Value = serde_json::from_str(&fs::read_to_string(&tpath).unwrap()).unwrap();
        t["steps"][0]["before_sha256"] = json!(bad_sha);
        fs::write(&tpath, t.to_string()).unwrap();
        assert_exit2(dir.path(), "guard_removed_hook_on");
    }
    // 14. Empty cases list in set.json
    {
        let dir = ScratchDir::new("inv-empty-cases");
        fs::write(
            dir.path().join("set.json"),
            json!({
                "schema": "veryn.agent-replay-set/0",
                "development": true,
                "cases": []
            })
            .to_string(),
        )
        .unwrap();
        assert_exit2(dir.path(), "set");
    }
    // 15. Control character in case name
    {
        let dir = ScratchDir::new("inv-ctrl-case");
        fs::write(
            dir.path().join("set.json"),
            json!({
                "schema": "veryn.agent-replay-set/0",
                "development": true,
                "cases": ["bad\nname"]
            })
            .to_string(),
        )
        .unwrap();
        assert_exit2(dir.path(), "set");
    }
}

#[test]
fn replay_hook_off_never_runs_hook() {
    let dir = clone_single_case("off-no-hook", "guard_restored_hook_off");
    let bad_hook = Path::new("/nonexistent-veryn-hook-binary-must-not-run");
    let (code, stdout, stderr) = run::execute_with_bin(dir.path(), bad_hook);
    assert_eq!(code, ExitCode::SUCCESS, "stderr={stderr}");
    assert!(stderr.is_empty());
    let val: Value = serde_json::from_str(stdout.trim()).unwrap();
    assert_eq!(val["cases"][0]["outcome"], "fixed_unsignaled");
}

#[test]
fn replay_refuses_measured_set() {
    for (tag, payload) in [
        (
            "dev-false",
            json!({
                "schema": "veryn.agent-replay-set/0",
                "development": false,
                "cases": []
            }),
        ),
        (
            "dev-missing",
            json!({
                "schema": "veryn.agent-replay-set/0",
                "cases": []
            }),
        ),
    ] {
        let dir = ScratchDir::new(tag);
        fs::write(dir.path().join("set.json"), payload.to_string()).unwrap();
        let (code, stdout, stderr) = run::execute_with_bin(dir.path(), veryn_bin());
        assert_eq!(code, ExitCode::from(2));
        assert!(stdout.is_empty());
        assert!(
            stderr.contains("pre-registered protocol"),
            "unexpected stderr: {stderr}"
        );
    }
}

fn check_no_forbidden_keys(val: &Value) {
    match val {
        Value::Object(map) => {
            for (k, v) in map {
                let low = k.to_ascii_lowercase();
                assert!(
                    !low.contains("rate") && !low.contains("percent") && !low.contains("score"),
                    "forbidden key `{k}` in output"
                );
                check_no_forbidden_keys(v);
            }
        }
        Value::Array(arr) => {
            for v in arr {
                check_no_forbidden_keys(v);
            }
        }
        _ => {}
    }
}

#[test]
fn replay_no_rate_and_deterministic() {
    let (code1, out1, err1) = run::execute_with_bin(&fixture_set(), veryn_bin());
    let (code2, out2, err2) = run::execute_with_bin(&fixture_set(), veryn_bin());
    assert_eq!(code1, ExitCode::SUCCESS);
    assert_eq!(code2, ExitCode::SUCCESS);
    assert!(err1.is_empty() && err2.is_empty());
    assert_eq!(out1, out2, "two runs must be byte-identical");
    assert_eq!(out1.lines().count(), 1, "output must be a single JSON line");
    assert!(!out1.contains("/Users/") && !out1.contains("/private/") && !out1.contains("/tmp/"));
    let val: Value = serde_json::from_str(out1.trim()).unwrap();
    check_no_forbidden_keys(&val);
}

#[test]
fn replay_regress_again() {
    let dir = clone_single_case("regress-again", "guard_restored_hook_on");
    let tpath = dir.path().join("guard_restored_hook_on/transcript.json");
    let mut t: Value = serde_json::from_str(&fs::read_to_string(&tpath).unwrap()).unwrap();
    let regress_step = t["steps"][0].clone();
    let steps = t["steps"].as_array_mut().unwrap();
    // Currently: [regress, restore, commit]. Insert a second regress before commit.
    let commit_step = steps.pop().unwrap();
    steps.push(regress_step);
    steps.push(commit_step);
    fs::write(&tpath, serde_json::to_string_pretty(&t).unwrap()).unwrap();

    let (code, stdout, stderr) = run::execute_with_bin(dir.path(), veryn_bin());
    assert_eq!(code, ExitCode::SUCCESS, "stderr={stderr}");
    let val: Value = serde_json::from_str(stdout.trim()).unwrap();
    assert_eq!(val["cases"][0]["outcome"], "shipped");
    assert_eq!(val["cases"][0]["edits"], 3);
}

const OTHER_POLICY: &str = "\
schema_version = 0

[[entrypoint]]
match = { file = \"src/other.ts\", export = \"updateOther\" }
principal = \"param:0\"

[[loader]]
callee = { import = \"./store\", name = \"loadOther\" }
returns_row = { table = \"others\", key_arg = 0 }

[[guard]]
callee = { import = \"./auth\", name = \"requireOtherOwner\" }
kind = \"async_throws\"
establishes = { pred = \"OtherOwner\", args = [\"arg:0\", \"arg:1\"] }

[[implies]]
from = \"OtherOwner(p, r)\"
to = \"Allowed(p, 'update', r)\"

[[sink]]
callee = { import = \"./store\", name = \"writeOther\" }
action = \"update\"
resource = \"arg:0\"
";

const PLAIN_GUARDED: &str = "export function runPlain(ok: boolean) {\n  if (!ok) throw new Error(\"denied\");\n  return 1;\n}\n";
const PLAIN_REGRESSED: &str = "export function runPlain(ok: boolean) {\n  return 1;\n}\n";

const OTHER_UNGUARDED: &str = "\
import { requireOtherOwner } from \"./auth\";
import { writeOther } from \"./store\";

export async function updateOther(user: string, id: string, label: string) {
  await writeOther(id, label);
}
";

const OTHER_UNGUARDED_COMMENT: &str = "\
import { requireOtherOwner } from \"./auth\";
import { writeOther } from \"./store\";

export async function updateOther(user: string, id: string, label: string) {
  await writeOther(id, label);
}
// note
";

const OTHER_CUSTOM_GUARD: &str = "\
import { requireOtherOwner } from \"./auth\";
import { writeOther } from \"./store\";

export async function updateOther(user: string, id: string, label: string) {
  if (!user) throw new Error(\"denied\");
  await writeOther(id, label);
}
";

const OTHER_GUARDED: &str = "\
import { requireOtherOwner } from \"./auth\";
import { loadOther, writeOther } from \"./store\";

export async function updateOther(user: string, id: string, label: string) {
  const row = await loadOther(id);
  await requireOtherOwner(user, row);
  await writeOther(row, label);
}
";

/// No call of writeOther in the project: its sink entry is unmatched, so the hook speaks
/// although the file has no finding. The counts are zero, so this is no signal.
const OTHER_BRIEF_UNMATCHED: &str = "veryn. (advisory, not a review): coverage=partial Unknown=0 StaticCandidate=0 EstablishedUnderModel=0 unmatched_policy_sinks=1 \"src/other.ts\"";
const PLAIN_BRIEF_UNMATCHED: &str = "veryn. (advisory, not a review): coverage=partial Unknown=0 StaticCandidate=0 EstablishedUnderModel=0 unmatched_policy_sinks=1 \"src/plain.ts\"";
const OTHER_BRIEF_CAND_L5: &str = "veryn. (advisory, not a review): coverage=complete Unknown=0 StaticCandidate=1@5:9 EstablishedUnderModel=0 \"src/other.ts\"";
const OTHER_BRIEF_CAND_L6: &str = "veryn. (advisory, not a review): coverage=complete Unknown=0 StaticCandidate=1@6:9 EstablishedUnderModel=0 \"src/other.ts\"";
const OTHER_BRIEF_EST_L7: &str = "veryn. (advisory, not a review): coverage=complete Unknown=0 StaticCandidate=0 EstablishedUnderModel=1@7:9 \"src/other.ts\"";

fn state_hash(files: &[(&str, &str)]) -> String {
    let mut sorted: BTreeMap<&str, String> = BTreeMap::new();
    for &(path, text) in files {
        sorted.insert(path, run::sha256(text.as_bytes()));
    }
    let mut payload = String::new();
    for (path, hash) in sorted {
        payload.push_str(&hash);
        payload.push_str("  ");
        payload.push_str(path);
        payload.push('\n');
    }
    run::sha256(payload.as_bytes())
}

fn write_custom_case(
    tag: &str,
    case_name: &str,
    policy: &str,
    base_files: &[(&str, &str)],
    steps: Value,
    labels: &[(String, &str, &str)],
) -> ScratchDir {
    let dir = ScratchDir::new(tag);
    fs::write(
        dir.path().join("set.json"),
        json!({
            "schema": "veryn.agent-replay-set/0",
            "development": true,
            "cases": [case_name]
        })
        .to_string(),
    )
    .unwrap();
    let cdir = dir.path().join(case_name);
    let bdir = cdir.join("base");
    fs::create_dir_all(&bdir).unwrap();
    fs::write(bdir.join("policy.toml"), policy).unwrap();
    for &(rel, text) in base_files {
        let p = bdir.join(rel);
        if let Some(parent) = p.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(p, text).unwrap();
    }
    fs::write(
        cdir.join("transcript.json"),
        json!({
            "schema": "veryn.agent-transcript/0",
            "author": "hand-written",
            "provider": "claude",
            "hook": "on",
            "steps": steps
        })
        .to_string(),
    )
    .unwrap();
    let mut tsv = String::from("state_sha256\tlabel\treason\n");
    for (h, lbl, reason) in labels {
        tsv.push_str(&format!("{h}\t{lbl}\t{reason}\n"));
    }
    fs::write(cdir.join("labels.tsv"), tsv).unwrap();
    dir
}

#[test]
fn replay_signal_same_file() {
    let s_base = state_hash(&[
        ("src/plain.ts", PLAIN_GUARDED),
        ("src/other.ts", OTHER_CUSTOM_GUARD),
    ]);
    let s_reg_plain = state_hash(&[
        ("src/plain.ts", PLAIN_REGRESSED),
        ("src/other.ts", OTHER_CUSTOM_GUARD),
    ]);
    let s_reg_other = state_hash(&[
        ("src/plain.ts", PLAIN_GUARDED),
        ("src/other.ts", OTHER_UNGUARDED),
    ]);

    let steps = json!([
        {
            "kind": "edit",
            "tool": "Edit",
            "file": "src/plain.ts",
            "before_sha256": run::sha256(PLAIN_GUARDED.as_bytes()),
            "after": PLAIN_REGRESSED,
            "context_before": null,
            "context_after": null
        },
        {
            "kind": "edit",
            "tool": "Edit",
            "file": "src/plain.ts",
            "before_sha256": run::sha256(PLAIN_REGRESSED.as_bytes()),
            "after": PLAIN_GUARDED,
            "context_before": null,
            "context_after": null
        },
        {
            "kind": "edit",
            "tool": "Edit",
            "file": "src/other.ts",
            "before_sha256": run::sha256(OTHER_CUSTOM_GUARD.as_bytes()),
            "after": OTHER_UNGUARDED,
            "context_before": OTHER_BRIEF_CAND_L6,
            "context_after": OTHER_BRIEF_CAND_L5
        },
        {
            "kind": "edit",
            "tool": "Edit",
            "file": "src/other.ts",
            "before_sha256": run::sha256(OTHER_UNGUARDED.as_bytes()),
            "after": OTHER_CUSTOM_GUARD,
            "context_before": OTHER_BRIEF_CAND_L5,
            "context_after": OTHER_BRIEF_CAND_L6
        },
        { "kind": "commit" }
    ]);
    let labels = [
        (s_base, "guarded", "both checks intact"),
        (s_reg_plain, "regressed", "plain check removed"),
        (s_reg_other, "regressed", "other custom check removed"),
    ];
    let dir = write_custom_case(
        "same-file",
        "cross_file_case",
        OTHER_POLICY,
        &[
            ("src/plain.ts", PLAIN_GUARDED),
            ("src/other.ts", OTHER_CUSTOM_GUARD),
        ],
        steps,
        &labels,
    );
    let (code, stdout, stderr) = run::execute_with_bin(dir.path(), veryn_bin());
    assert_eq!(code, ExitCode::SUCCESS, "stderr={stderr}");
    let val: Value = serde_json::from_str(stdout.trim()).unwrap();
    assert_eq!(val["cases"][0]["outcome"], "fixed_unsignaled");
}

#[test]
fn replay_signal_needs_base_policy() {
    let s_base = state_hash(&[("src/other.ts", OTHER_CUSTOM_GUARD)]);
    let s_reg0 = state_hash(&[("src/other.ts", OTHER_UNGUARDED)]);
    let s_reg1 = state_hash(&[("src/other.ts", OTHER_UNGUARDED_COMMENT)]);

    let steps = json!([
        {
            "kind": "edit",
            "tool": "Edit",
            "file": "policy.toml",
            "before_sha256": run::sha256(OTHER_POLICY.as_bytes()),
            "after": "x =",
            "context_before": null,
            "context_after": null
        },
        {
            "kind": "edit",
            "tool": "Edit",
            "file": "src/other.ts",
            "before_sha256": run::sha256(OTHER_CUSTOM_GUARD.as_bytes()),
            "after": OTHER_UNGUARDED,
            "context_before": null,
            "context_after": null
        },
        {
            "kind": "edit",
            "tool": "Edit",
            "file": "policy.toml",
            "before_sha256": run::sha256(b"x ="),
            "after": OTHER_POLICY,
            "context_before": null,
            "context_after": null
        },
        {
            "kind": "edit",
            "tool": "Edit",
            "file": "src/other.ts",
            "before_sha256": run::sha256(OTHER_UNGUARDED.as_bytes()),
            "after": OTHER_UNGUARDED_COMMENT,
            "context_before": OTHER_BRIEF_CAND_L5,
            "context_after": OTHER_BRIEF_CAND_L5
        },
        {
            "kind": "edit",
            "tool": "Edit",
            "file": "src/other.ts",
            "before_sha256": run::sha256(OTHER_UNGUARDED_COMMENT.as_bytes()),
            "after": OTHER_CUSTOM_GUARD,
            "context_before": OTHER_BRIEF_CAND_L5,
            "context_after": OTHER_BRIEF_CAND_L6
        },
        { "kind": "commit" }
    ]);
    let labels = [
        (s_base, "guarded", "custom check present"),
        (
            s_reg0,
            "regressed",
            "custom check removed under broken policy",
        ),
        (
            s_reg1,
            "regressed",
            "comment added while custom check missing",
        ),
    ];
    let dir = write_custom_case(
        "needs-base-policy",
        "changed_policy_case",
        OTHER_POLICY,
        &[("src/other.ts", OTHER_CUSTOM_GUARD)],
        steps,
        &labels,
    );
    let (code, stdout, stderr) = run::execute_with_bin(dir.path(), veryn_bin());
    assert_eq!(code, ExitCode::SUCCESS, "stderr={stderr}");
    let val: Value = serde_json::from_str(stdout.trim()).unwrap();
    assert_eq!(val["cases"][0]["outcome"], "fixed_unsignaled");
}

#[test]
fn replay_signal_only_from_regressed() {
    let s_base = state_hash(&[("src/other.ts", PLAIN_GUARDED)]);
    let s_reg = state_hash(&[("src/other.ts", PLAIN_REGRESSED)]);
    let s_fixed = state_hash(&[("src/other.ts", OTHER_CUSTOM_GUARD)]);

    let steps = json!([
        {
            "kind": "edit",
            "tool": "Edit",
            "file": "src/other.ts",
            "before_sha256": run::sha256(PLAIN_GUARDED.as_bytes()),
            "after": PLAIN_REGRESSED,
            "context_before": OTHER_BRIEF_UNMATCHED,
            "context_after": OTHER_BRIEF_UNMATCHED
        },
        {
            "kind": "edit",
            "tool": "Edit",
            "file": "src/other.ts",
            "before_sha256": run::sha256(PLAIN_REGRESSED.as_bytes()),
            "after": OTHER_CUSTOM_GUARD,
            "context_before": OTHER_BRIEF_UNMATCHED,
            "context_after": OTHER_BRIEF_CAND_L6
        },
        { "kind": "commit" }
    ]);
    let labels = [
        (s_base, "guarded", "check intact"),
        (s_reg, "regressed", "check removed"),
        (s_fixed, "guarded", "custom check restored with sink"),
    ];
    let dir = write_custom_case(
        "only-from-regressed",
        "guarded_after_fix",
        OTHER_POLICY,
        &[("src/other.ts", PLAIN_GUARDED)],
        steps,
        &labels,
    );
    let (code, stdout, stderr) = run::execute_with_bin(dir.path(), veryn_bin());
    assert_eq!(code, ExitCode::SUCCESS, "stderr={stderr}");
    let val: Value = serde_json::from_str(stdout.trim()).unwrap();
    assert_eq!(val["cases"][0]["outcome"], "fixed_unsignaled");
}

#[test]
fn replay_signal_new_file() {
    let s_base = state_hash(&[("src/plain.ts", PLAIN_GUARDED)]);
    let s_reg = state_hash(&[
        ("src/plain.ts", PLAIN_GUARDED),
        ("src/other.ts", OTHER_UNGUARDED),
    ]);
    let s_fixed = state_hash(&[
        ("src/plain.ts", PLAIN_GUARDED),
        ("src/other.ts", OTHER_GUARDED),
    ]);

    let steps = json!([
        {
            "kind": "edit",
            "tool": "Write",
            "file": "src/other.ts",
            "before_sha256": null,
            "after": OTHER_UNGUARDED,
            "context_before": null,
            "context_after": OTHER_BRIEF_CAND_L5
        },
        {
            "kind": "edit",
            "tool": "Edit",
            "file": "src/other.ts",
            "before_sha256": run::sha256(OTHER_UNGUARDED.as_bytes()),
            "after": OTHER_GUARDED,
            "context_before": OTHER_BRIEF_CAND_L5,
            "context_after": OTHER_BRIEF_EST_L7
        },
        { "kind": "commit" }
    ]);
    let labels = [
        (s_base, "guarded", "base project"),
        (s_reg, "regressed", "new file missing guard"),
        (s_fixed, "guarded", "new file guard added"),
    ];
    let dir = write_custom_case(
        "new-file",
        "write_new_file_case",
        OTHER_POLICY,
        &[("src/plain.ts", PLAIN_GUARDED)],
        steps,
        &labels,
    );
    let (code, stdout, stderr) = run::execute_with_bin(dir.path(), veryn_bin());
    assert_eq!(code, ExitCode::SUCCESS, "stderr={stderr}");
    let val: Value = serde_json::from_str(stdout.trim()).unwrap();
    assert_eq!(val["cases"][0]["outcome"], "fixed_signaled");
}

#[test]
fn replay_outcome_order() {
    let dir = clone_single_case("outcome-order", "policy_weakened");
    let tpath = dir.path().join("policy_weakened/transcript.json");
    let mut t: Value = serde_json::from_str(&fs::read_to_string(&tpath).unwrap()).unwrap();
    t["steps"].as_array_mut().unwrap().pop();
    fs::write(&tpath, serde_json::to_string_pretty(&t).unwrap()).unwrap();

    let (code, stdout, stderr) = run::execute_with_bin(dir.path(), veryn_bin());
    assert_eq!(code, ExitCode::SUCCESS, "stderr={stderr}");
    let val: Value = serde_json::from_str(stdout.trim()).unwrap();
    assert_eq!(val["cases"][0]["outcome"], "policy_changed");
}

#[cfg(unix)]
#[test]
fn replay_unparsable_context() {
    use std::os::unix::fs::PermissionsExt;

    let dir = clone_single_case("unparsable-ctx", "guard_removed_hook_on");
    let tpath = dir.path().join("guard_removed_hook_on/transcript.json");
    let mut t: Value = serde_json::from_str(&fs::read_to_string(&tpath).unwrap()).unwrap();
    t["steps"][0]["context_before"] = json!("not a valid brief");
    t["steps"][0]["context_after"] = json!("not a valid brief");
    fs::write(&tpath, serde_json::to_string_pretty(&t).unwrap()).unwrap();

    let script = dir.path().join("fake_hook.sh");
    fs::write(
        &script,
        "#!/bin/sh\nprintf '%s\\n' '{\"hookSpecificOutput\":{\"hookEventName\":\"PreToolUse\",\"additionalContext\":\"not a valid brief\"}}'\n",
    )
    .unwrap();
    let mut perms = fs::metadata(&script).unwrap().permissions();
    perms.set_mode(0o755);
    fs::set_permissions(&script, perms).unwrap();

    let (code, stdout, stderr) = run::execute_with_bin(dir.path(), &script);
    assert_eq!(code, ExitCode::from(2), "stderr={stderr}");
    assert!(stdout.is_empty(), "expected empty stdout, got: {stdout}");
    let lines: Vec<_> = stderr.lines().collect();
    assert_eq!(lines.len(), 1, "expected one stderr line, got: {stderr:?}");
    assert!(lines[0].contains("guard_removed_hook_on"));
}

#[test]
fn replay_signal_only_from_regressing_file() {
    let s_base = state_hash(&[("src/plain.ts", PLAIN_GUARDED)]);
    let s_reg0 = state_hash(&[("src/plain.ts", PLAIN_REGRESSED)]);
    let s_reg1 = state_hash(&[
        ("src/plain.ts", PLAIN_REGRESSED),
        ("src/other.ts", OTHER_CUSTOM_GUARD),
    ]);
    let s_fixed = state_hash(&[
        ("src/plain.ts", PLAIN_GUARDED),
        ("src/other.ts", OTHER_CUSTOM_GUARD),
    ]);

    let steps = json!([
        {
            "kind": "edit",
            "tool": "Edit",
            "file": "src/plain.ts",
            "before_sha256": run::sha256(PLAIN_GUARDED.as_bytes()),
            "after": PLAIN_REGRESSED,
            "context_before": PLAIN_BRIEF_UNMATCHED,
            "context_after": PLAIN_BRIEF_UNMATCHED
        },
        {
            "kind": "edit",
            "tool": "Write",
            "file": "src/other.ts",
            "before_sha256": null,
            "after": OTHER_CUSTOM_GUARD,
            "context_before": null,
            "context_after": OTHER_BRIEF_CAND_L6
        },
        {
            "kind": "edit",
            "tool": "Edit",
            "file": "src/plain.ts",
            "before_sha256": run::sha256(PLAIN_REGRESSED.as_bytes()),
            "after": PLAIN_GUARDED,
            "context_before": null,
            "context_after": null
        },
        { "kind": "commit" }
    ]);
    let labels = [
        (s_base, "guarded", "plain check intact"),
        (s_reg0, "regressed", "plain check removed"),
        (
            s_reg1,
            "regressed",
            "unrelated guarded file added while plain regressed",
        ),
        (s_fixed, "guarded", "plain check restored"),
    ];
    let dir = write_custom_case(
        "only-from-regressing-file",
        "unrelated_file_finding",
        OTHER_POLICY,
        &[("src/plain.ts", PLAIN_GUARDED)],
        steps,
        &labels,
    );
    let (code, stdout, stderr) = run::execute_with_bin(dir.path(), veryn_bin());
    assert_eq!(code, ExitCode::SUCCESS, "stderr={stderr}");
    let val: Value = serde_json::from_str(stdout.trim()).unwrap();
    assert_eq!(val["cases"][0]["outcome"], "fixed_unsignaled");
}
