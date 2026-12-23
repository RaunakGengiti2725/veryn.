#[path = "support/schema.rs"]
mod schema;

use schema::Schema;
use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
    sync::atomic::{AtomicUsize, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};
use veryn_core::evidence::UnknownCause;

const ROOT: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");
const GOOD: &str = "fixtures/ts/f03_alt_branch_join";
const TWIN: &str = "fixtures/ts/f03_twin";
const PARSE: &str = "fixtures/ts/u_parse_error_fatal";

fn temp() -> PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!(
        "output-{}-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir(&dir).unwrap();
    dir
}

fn output(args: &[&str]) -> Value {
    let out = Command::new(env!("CARGO_BIN_EXE_veryn"))
        .current_dir(ROOT)
        .args(args)
        .args(["--format", "json"])
        .output()
        .unwrap();
    assert!(
        out.status.success() || (args[0] == "diff" && out.status.code() == Some(3)),
        "{args:?}: {out:?}"
    );
    serde_json::from_slice(&out.stdout).unwrap()
}

fn review(dir: &Path, diff: &Value, zero: bool) -> Value {
    let path = dir.join("diff.json");
    fs::write(&path, diff.to_string()).unwrap();
    let mut args = vec!["review", "--for-agent", path.to_str().unwrap()];
    if zero {
        args.extend(["--max-entries", "0"]);
    }
    output(&args)
}

fn controls(schema: &Schema, doc: &Value) {
    assert!(schema.accepts(doc));
    let mut changed = doc.clone();
    changed["schema"] = json!("veryn.other/0");
    assert!(!schema.accepts(&changed));
    let mut changed = doc.clone();
    changed.as_object_mut().unwrap().remove("schema");
    assert!(!schema.accepts(&changed));
    let mut altered = Schema::load(doc["schema"].as_str().unwrap());
    altered.root["required"] = json!([]);
    assert!(altered.accepts(&changed));
    altered.root["additionalProperties"] = json!(true);
    assert!(!altered.accepts(doc));
    let mut narrowed = Schema::load(doc["schema"].as_str().unwrap());
    narrowed.root["$defs"]["Class"]["enum"]
        .as_array_mut()
        .unwrap()
        .retain(|c| c != "lost");
    assert!(!narrowed.accepts(doc));
}

#[test]
fn diff_and_brief_outputs() {
    let mut diff = Schema::load("veryn.diff/0");
    let mut brief = Schema::load("veryn.agent-brief/0");
    let mut causes: Vec<_> = UnknownCause::ALL.iter().map(|c| c.as_str()).collect();
    assert_eq!(diff.root["$defs"]["UnknownCause"]["enum"], json!(causes));
    // The saved review fixture also carries syntax-only unknowns.
    causes.push("UnsupportedLanguage");
    assert_eq!(brief.root["$defs"]["UnknownCause"]["enum"], json!(causes));
    let dir = temp();
    let no_policy = dir.join("without-policy");
    fs::create_dir(&no_policy).unwrap();
    for item in fs::read_dir(Path::new(ROOT).join(GOOD).join("src")).unwrap() {
        let item = item.unwrap();
        fs::copy(item.path(), no_policy.join(item.file_name())).unwrap();
    }
    let no_policy = no_policy.to_str().unwrap();
    for (base, head, class) in [
        (GOOD, TWIN, "lost"),
        (TWIN, GOOD, "gained"),
        (GOOD, PARSE, "removed"),
        (PARSE, GOOD, "added"),
        (
            "fixtures/ts/f06_rebind_cold_v2",
            "fixtures/ts/u_dynamic_call",
            "new_unknown",
        ),
        (
            "fixtures/ts/u_dynamic_call",
            "fixtures/ts/f06_rebind_cold_v2",
            "changed",
        ),
        (no_policy, no_policy, ""),
        (GOOD, GOOD, "unchanged"),
    ] {
        let doc = output(&["diff", base, head]);
        diff.check(&doc);
        let report = review(&dir, &doc, false);
        brief.check(&report);
        if class.is_empty() {
            assert_eq!(doc["comparable"], false);
            continue;
        }
        let entry = doc["entries"]
            .as_array()
            .unwrap()
            .iter()
            .find(|e| e["class"] == class)
            .unwrap();
        match class {
            "removed" => assert_eq!(entry.get("head"), Some(&Value::Null)),
            "added" => assert_eq!(entry.get("base"), Some(&Value::Null)),
            "lost" => {
                controls(&diff, &doc);
                controls(&brief, &report);
                let mut mixed = doc.clone();
                assert_eq!(
                    mixed["entries"][0]["base"]["state"],
                    "EstablishedUnderModel"
                );
                mixed["entries"][0]["base"]["causes"] = json!(["DynamicCall"]);
                assert!(!diff.accepts(&mixed));
                let mut mixed = report.clone();
                mixed["data"]["needs_attention"]["entries"][0]["base"]["causes"] =
                    json!(["DynamicCall"]);
                assert!(!brief.accepts(&mixed));
                let limited = review(&dir, &doc, true);
                brief.check(&limited);
                assert_eq!(limited["data"]["needs_attention"]["entries"], json!([]));
                assert_eq!(limited["data"]["needs_attention"]["omitted"], 1);
            }
            "changed" => {
                assert_eq!(entry["base"]["state"], "Unknown");
                assert_eq!(entry["head"]["state"], "StaticCandidate");
                assert_eq!(entry["attention"], true);
                assert_eq!(
                    report["data"]["needs_attention"]["entries"][0]["id"],
                    entry["id"]
                );
            }
            "new_unknown" => {
                assert_eq!(doc["policy_changed"], true);
                // Like review_agent's risky-slice fixture, keep a real head but omit its root.
                let mut without_root = doc.clone();
                without_root["entries"][0]["head"]["slice"] = Value::Null;
                assert!(diff.accepts(&without_root));
                let no_slice = review(&dir, &without_root, false);
                brief.check(&no_slice);
                assert_eq!(
                    no_slice["data"]["risky_slices"]["entries"][0].get("slice"),
                    Some(&Value::Null)
                );
            }
            _ => (),
        }
    }
    // The pairs above never reach the verdicts of a comparison with exit 0.
    for (project, verdict) in [
        (
            "fixtures/ts/label_exit",
            "no lost protections and no new unknowns between these two cold analyses",
        ),
        (
            "fixtures/ts/label_exit_twin",
            "some writes had no established check on either side, this comparison cannot say if one of them lost a check",
        ),
    ] {
        let report = review(&dir, &output(&["diff", project, project]), false);
        assert_eq!(report["verdict"], verdict);
        brief.check(&report);
    }
    // The tagged Python case in the mixed fixture has an observed sink without a task.
    let python = dir.join("python");
    fs::create_dir(&python).unwrap();
    for file in ["policy.toml", "workflow.py"] {
        fs::copy(
            Path::new(ROOT).join("fixtures/universal/mixed").join(file),
            python.join(file),
        )
        .unwrap();
    }
    let path = python.to_str().unwrap();
    let mut shadow = Schema::load("veryn.shadow/0");
    let reviews = dir.join("reviews");
    let pr = reviews.join("example");
    fs::create_dir_all(&pr).unwrap();
    fs::write(pr.join("bot-comments.json"), "[]").unwrap();
    for (base, head, class, list) in [
        (path, path, "unchanged", "open_unknowns"),
        (GOOD, path, "added", "open_unknowns"),
        (path, GOOD, "removed", "needs_attention"),
    ] {
        let shared = output(&["diff", base, head]);
        diff.check(&shared);
        let report = review(&dir, &shared, false);
        brief.check(&report);
        let index = |entries: &Value| {
            entries
                .as_array()
                .unwrap()
                .iter()
                .position(|e| e.get("requirement") == Some(&Value::Null))
                .unwrap()
        };
        let i = index(&shared["entries"]);
        let j = index(&report["data"][list]["entries"]);
        let entry = &shared["entries"][i];
        if class != "removed" {
            assert_eq!(entry["head"].get("slice"), Some(&Value::Null));
        }
        assert_eq!(entry["class"], class);
        assert_eq!(entry["id"], report["data"][list]["entries"][j]["id"]);
        for (schema, doc, key) in [
            (&diff, &shared, format!("/entries/{i}")),
            (&brief, &report, format!("/data/{list}/entries/{j}")),
        ] {
            unmatched_controls(schema, doc, &key);
        }
        if class != "unchanged" {
            let groups = &report["data"]["behavior_delta"]["entries"];
            let group = groups
                .as_array()
                .unwrap()
                .iter()
                .position(|g| g["action"].is_null())
                .unwrap();
            assert_eq!(groups[group].get("resource"), Some(&Value::Null));
            let mut changed = report.clone();
            changed["data"]["behavior_delta"]["entries"][group]["resource"] = json!("item");
            assert!(!brief.accepts(&changed));
        }
        fs::write(pr.join("veryn-diff.json"), shared.to_string()).unwrap();
        let tally = output(&["shadow", reviews.to_str().unwrap(), "--bot", "review-bot"]);
        shadow.check(&tally);
        if class == "added" {
            assert!(
                tally["prs"][0]["entries"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|e| e["id"] == entry["id"])
            );
        }
    }
    shadow.summary();
    diff.summary();
    brief.summary();
}

#[test]
fn shadow_output() {
    let mut schema = Schema::load("veryn.shadow/0");
    let doc = output(&["shadow", "fixtures/shadow/basic", "--bot", "review-bot"]);
    schema.check(&doc);
    controls(&schema, &doc);
    assert_eq!(doc["total"]["prs"], 2);
    schema.summary();
}

fn unmatched_controls(schema: &Schema, doc: &Value, key: &str) {
    let mut changed = doc.clone();
    let entry = changed.pointer_mut(key).unwrap();
    entry["class"] = Value::Null;
    assert!(!schema.accepts(&changed));
    for side in ["base", "head"] {
        let original = &doc.pointer(key).unwrap()[side];
        if original.is_null() {
            continue;
        }
        assert_eq!(original["state"], "Unknown");
        for state in [Value::Null, json!("EstablishedUnderModel")] {
            let mut altered = doc.clone();
            let item = &mut altered.pointer_mut(key).unwrap()[side];
            item["state"] = state;
            item["causes"] = json!([]);
            assert!(!schema.accepts(&altered));
        }
        if original.get("slice").is_some() {
            assert!(original["slice"].is_null());
            let mut altered = doc.clone();
            altered.pointer_mut(key).unwrap()[side]["slice"] =
                json!({"repo_path":"example.ts","qualified_symbol":"example","disambiguator":0});
            assert!(!schema.accepts(&altered));
        }
    }
    let mut recorded = doc.clone();
    recorded.pointer_mut(key).unwrap()["requirement"] =
        json!({"pred":"Allowed","principal":"user","action":"read","resource":"item"});
    assert!(schema.accepts(&recorded));
    for field in ["pred", "action"] {
        let mut altered = recorded.clone();
        altered.pointer_mut(key).unwrap()["requirement"][field] = Value::Null;
        assert!(!schema.accepts(&altered));
    }
}
