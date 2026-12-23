//! `veryn diff` on real fixture pairs. Expected classes come from each fixture's
//! committed expected.json through an independent classification, never from
//! the diff code.
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
    sync::atomic::{AtomicUsize, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};

const TS: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../fixtures/ts");
const MIXED: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../fixtures/universal/mixed"
);
const ID: &str = "b3:272884bc6eb0701f2f730078e8b73c8b6639506ff3d8b86285a64e67cbfa6a0f";
const TITLE: &str = "veryn. diff v0: comparison of two cold analyses, not a relational proof\n";
const CLEAN: &str = "no lost protections and no new unknowns between these two cold analyses\n";
const POLICY_LINE: &str =
    "\npolicy changed: base and head were analyzed under different policies\n";
const ONE_UNJUDGED: &str = "1 write had no established check on either side, this comparison cannot say if it lost a check";
const CLASSES: [&str; 7] = [
    "removed",
    "added",
    "lost",
    "gained",
    "new_unknown",
    "changed",
    "unchanged",
];

fn fixture(name: &str) -> String {
    format!("{TS}/{name}")
}

fn veryn(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_veryn"))
        .args(args)
        .output()
        .unwrap()
}

fn code(out: &Output) -> i32 {
    out.status.code().unwrap()
}

/// The JSON document and exit code for one comparison.
fn json(base: &str, head: &str) -> (Value, i32) {
    let out = veryn(&["diff", base, head, "--format", "json"]);
    assert!(
        out.stderr.is_empty(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    (serde_json::from_slice(&out.stdout).unwrap(), code(&out))
}

/// The default summary and exit code for one comparison.
fn text(base: &str, head: &str) -> (String, i32) {
    let out = veryn(&["diff", base, head]);
    assert!(
        out.stderr.is_empty(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let exit = code(&out);
    (String::from_utf8(out.stdout).unwrap(), exit)
}

/// One obligation as the fixture oracle records it.
#[derive(Clone, Debug, PartialEq)]
struct Oracle {
    state: String,
    causes: Vec<String>,
    at: String,
    missing: Vec<String>,
}

fn expected(name: &str) -> (BTreeMap<String, Oracle>, String) {
    let path = format!("{}/expected.json", fixture(name));
    let doc: Value = serde_json::from_str(&fs::read_to_string(path).unwrap()).unwrap();
    let mut out = BTreeMap::new();
    for o in doc["obligations"].as_array().unwrap() {
        let (state, causes) = match &o["state"] {
            Value::String(s) => (s.clone(), Vec::new()),
            Value::Object(m) => {
                let (k, v) = m.iter().next().unwrap();
                match k.as_str() {
                    "Resolved" => (v.as_str().unwrap().to_owned(), Vec::new()),
                    "Unknown" => (
                        "Unknown".to_owned(),
                        v.as_array()
                            .unwrap()
                            .iter()
                            .map(|c| c.as_str().unwrap().to_owned())
                            .collect(),
                    ),
                    other => (other.to_owned(), Vec::new()),
                }
            }
            other => panic!("{other}"),
        };
        let at = o["site"]["at"].as_str().unwrap().to_owned();
        // A StaticCandidate names what is missing: the witness notes that are
        // not branch decisions, then near misses in source order.
        let mut missing = Vec::new();
        if state == "StaticCandidate" {
            let mut misses = Vec::new();
            for e in o["evidence"].as_array().unwrap() {
                for step in e["path_witness"]["steps"].as_array().into_iter().flatten() {
                    let note = step["note"].as_str().unwrap();
                    if note.starts_with("branch ") || note.starts_with("completion ") {
                        continue;
                    }
                    let step_at = step["at"].as_str().unwrap();
                    missing.push(if step_at == at {
                        note.to_owned()
                    } else {
                        format!("{note} at={step_at}")
                    });
                }
                for miss in e["near_misses"].as_array().unwrap() {
                    let miss_at = miss["at"].as_str().unwrap();
                    let key: Vec<u64> = miss_at
                        .rsplitn(3, ':')
                        .take(2)
                        .map(|n| n.parse().unwrap())
                        .collect();
                    misses.push((
                        (key[1], key[0]),
                        format!(
                            "{}#{} at={miss_at} covers {}",
                            miss["guard"]["callee_hint"].as_str().unwrap(),
                            miss["guard"]["ordinal"],
                            miss["covers"].as_str().unwrap()
                        ),
                    ));
                }
            }
            misses.sort();
            missing.extend(misses.into_iter().map(|(_, text)| text));
        }
        let id = o["id"].as_str().unwrap().to_owned();
        let prior = out.insert(
            id,
            Oracle {
                state,
                causes,
                at,
                missing,
            },
        );
        assert!(prior.is_none(), "oracle ids are unique");
    }
    let policy = doc["inputs"]["policy_version"].as_str().unwrap().to_owned();
    (out, policy)
}

/// The class rules, written independently of the product.
fn oracle_class(base: Option<&Oracle>, head: Option<&Oracle>) -> &'static str {
    const EUM: &str = "EstablishedUnderModel";
    match (base, head) {
        (Some(_), None) => "removed",
        (None, Some(_)) => "added",
        (Some(b), Some(h)) if b.state == EUM && h.state != EUM => "lost",
        (Some(b), Some(h)) if h.state == EUM && b.state != EUM => "gained",
        (Some(b), Some(h)) if h.state == "Unknown" && b.state != "Unknown" && b.state != EUM => {
            "new_unknown"
        }
        (Some(b), Some(h)) if (&b.state, &b.causes) != (&h.state, &h.causes) => "changed",
        (Some(_), Some(_)) => "unchanged",
        (None, None) => unreachable!(),
    }
}

fn side(entry: &Value) -> Option<Oracle> {
    if entry.is_null() {
        return None;
    }
    let strings = |v: &Value| -> Vec<String> {
        v.as_array()
            .unwrap()
            .iter()
            .map(|s| s.as_str().unwrap().to_owned())
            .collect()
    };
    Some(Oracle {
        state: entry["state"].as_str().unwrap().to_owned(),
        causes: strings(&entry["causes"]),
        at: entry["at"].as_str().unwrap().to_owned(),
        missing: strings(&entry["missing"]),
    })
}

/// Checks every entry, class, count and the ordering against both oracles.
/// Returns the class of each id.
fn check_oracle(doc: &Value, base: &str, head: &str) -> BTreeMap<String, String> {
    let (b, bp) = expected(base);
    let (h, hp) = expected(head);
    assert_eq!(doc["schema"], "veryn.diff/0");
    assert_eq!(
        doc["comparison"],
        "two cold analyses; not a relational proof"
    );
    assert_eq!(doc["base"]["policy_version"], bp.as_str());
    assert_eq!(doc["head"]["policy_version"], hp.as_str());
    let ids: BTreeSet<&String> = b.keys().chain(h.keys()).collect();
    let mut want: Vec<(usize, String, &'static str)> = ids
        .iter()
        .map(|id| {
            let class = oracle_class(b.get(*id), h.get(*id));
            let rank = CLASSES.iter().position(|c| *c == class).unwrap();
            ((rank), (*id).clone(), class)
        })
        .collect();
    want.sort();
    let entries = doc["entries"].as_array().unwrap();
    assert_eq!(entries.len(), want.len(), "{doc:#}");
    let mut classes = BTreeMap::new();
    let mut attention = 0u64;
    for (entry, (_, id, class)) in entries.iter().zip(&want) {
        assert_eq!(entry["id"], id.as_str());
        assert_eq!(entry["class"], *class, "{entry:#}");
        assert_eq!(side(&entry["base"]).as_ref(), b.get(id), "{entry:#}");
        assert_eq!(side(&entry["head"]).as_ref(), h.get(id), "{entry:#}");
        let needs_review = match *class {
            "removed" | "lost" | "new_unknown" => true,
            "added" => h[id].state != "EstablishedUnderModel",
            "changed" => b[id].state == "Unknown" && h[id].state == "StaticCandidate",
            _ => false,
        };
        assert_eq!(entry["attention"], needs_review, "{entry:#}");
        attention += u64::from(needs_review);
        classes.insert(id.clone(), (*class).to_owned());
    }
    assert_eq!(doc["attention"], attention);
    for class in CLASSES {
        let n = want.iter().filter(|(_, _, c)| *c == class).count();
        assert_eq!(doc["counts"][class], n as u64, "{class}");
    }
    classes
}

fn incomplete(doc: &Value, side: &str) -> Vec<String> {
    doc[side]["incomplete"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s.as_str().unwrap().to_owned())
        .collect()
}

fn only(doc: &Value, class: &str) -> Value {
    for c in CLASSES {
        let n = if c == class { 1 } else { 0 };
        assert_eq!(doc["counts"][c], n, "{c}: {doc:#}");
    }
    doc["entries"][0].clone()
}

/// Every TS fixture below keeps src/db.ts as a partial file (a definition span
/// gap), so the project enumeration is a lower bound on both sides.
fn assert_f03_family_incomplete(doc: &Value) {
    assert_eq!(doc["complete"], false);
    for s in ["base", "head"] {
        let reasons = incomplete(doc, s);
        assert!(
            reasons.contains(&"enumeration_incomplete".to_owned())
                && reasons.contains(&"lower_bound".to_owned()),
            "{s}: {reasons:?}"
        );
    }
}

fn no_success_words(summary: &str) {
    let lower = summary.to_lowercase();
    for word in ["safe", "no issues", "verified", "no changes"] {
        assert!(!lower.contains(word), "{word}: {summary}");
    }
    assert!(!summary.contains(CLEAN), "{summary}");
}

fn temp_dir(tag: &str) -> PathBuf {
    // Parallel tests can read the same clock tick.
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "veryn-diff-{tag}-{}-{id}-{stamp}",
        std::process::id()
    ));
    fs::create_dir(&dir).unwrap();
    dir
}

/// Copies a fixture into a fresh directory, with or without its policy.
fn copy_fixture(name: &str, policy: bool) -> PathBuf {
    copy_project(Path::new(&fixture(name)), name, policy)
}

fn copy_project(source: &Path, name: &str, policy: bool) -> PathBuf {
    fn copy(from: &Path, to: &Path, policy: bool) {
        for entry in fs::read_dir(from).unwrap() {
            let entry = entry.unwrap();
            let target = to.join(entry.file_name());
            if entry.file_type().unwrap().is_dir() {
                fs::create_dir(&target).unwrap();
                copy(&entry.path(), &target, policy);
            } else if policy || entry.file_name() != "policy.toml" {
                fs::copy(entry.path(), target).unwrap();
            }
        }
    }
    let dir = temp_dir(name);
    copy(source, &dir, policy);
    assert_eq!(dir.join("policy.toml").exists(), policy);
    dir
}

fn copy_without_policy(name: &str) -> PathBuf {
    copy_fixture(name, false)
}

#[test]
fn diff_lost_protection() {
    let (base, head) = (fixture("f03_alt_branch_join"), fixture("f03_twin"));
    let (doc, exit) = json(&base, &head);
    assert_eq!(exit, 3);
    let classes = check_oracle(&doc, "f03_alt_branch_join", "f03_twin");
    assert_eq!(classes.get(ID).map(String::as_str), Some("lost"));
    let entry = only(&doc, "lost");
    assert_eq!(entry["id"], ID);
    assert_eq!(entry["attention"], true);
    assert_eq!(entry["callee_hint"], "query");
    assert_eq!(entry["requirement"]["pred"], "Allowed");
    assert_eq!(entry["requirement"]["action"], "update");
    assert_eq!(entry["base"]["state"], "EstablishedUnderModel");
    assert_eq!(entry["base"]["at"], "src/workspace.ts:9:9");
    assert_eq!(entry["head"]["state"], "StaticCandidate");
    assert_eq!(entry["head"]["at"], "src/workspace.ts:9:9");
    assert_eq!(entry["head"]["missing"][0], "no derivation for ws#0.id@0");
    assert_eq!(doc["policy_changed"], false);
    assert_eq!(doc["comparable"], true);
    assert_f03_family_incomplete(&doc);

    let (summary, exit) = text(&base, &head);
    assert_eq!(exit, 3);
    assert!(summary.starts_with(TITLE), "{summary}");
    assert!(
        summary.contains("\nlost src/workspace.ts:9:9 query EstablishedUnderModel -> StaticCandidate missing: no derivation for ws#0.id@0\n"),
        "{summary}"
    );
    assert!(
        summary
            .contains("\nremoved=0 added=0 lost=1 gained=0 new_unknown=0 changed=0 unchanged=0\n")
    );
    no_success_words(&summary);

    // Both sides complete still exit 3 for a lost protection.
    let (doc, exit) = json(&fixture("label_exit"), &fixture("label_exit_twin"));
    assert_eq!((exit, &doc["complete"]), (3, &Value::Bool(true)), "{doc:#}");
    check_oracle(&doc, "label_exit", "label_exit_twin");
    assert_eq!(only(&doc, "lost")["head"]["at"], "src/workspace.ts:12:9");
}

#[test]
fn diff_gained() {
    // The f03 pair is incomplete (src/db.ts definition span gap), so no exit 0.
    let (base, head) = (fixture("f03_twin"), fixture("f03_alt_branch_join"));
    let (doc, exit) = json(&base, &head);
    check_oracle(&doc, "f03_twin", "f03_alt_branch_join");
    let entry = only(&doc, "gained");
    assert_eq!(entry["attention"], false);
    assert_eq!(doc["attention"], 0);
    assert_f03_family_incomplete(&doc);
    assert_eq!(exit, 3);
    let (summary, exit) = text(&base, &head);
    assert_eq!(exit, 3);
    assert!(summary.contains("\nincomplete base: "), "{summary}");
    no_success_words(&summary);

    // A complete pair: exit 0 with the one allowed success sentence.
    let (base, head) = (fixture("label_exit_twin"), fixture("label_exit"));
    let (doc, exit) = json(&base, &head);
    check_oracle(&doc, "label_exit_twin", "label_exit");
    only(&doc, "gained");
    assert_eq!(doc["complete"], true);
    assert_eq!(incomplete(&doc, "base"), Vec::<String>::new());
    assert_eq!(incomplete(&doc, "head"), Vec::<String>::new());
    assert_eq!(doc["policy_attention"], false);
    assert_eq!(exit, 0);
    let (summary, exit) = text(&base, &head);
    assert_eq!(exit, 0);
    assert!(
        summary.starts_with(TITLE) && summary.ends_with(CLEAN),
        "{summary}"
    );
    assert_eq!(
        summary,
        format!(
            "{TITLE}comparable=true complete=true policy_changed=false\nremoved=0 added=0 lost=0 gained=1 new_unknown=0 changed=0 unchanged=0\n{CLEAN}"
        )
    );
}

#[test]
fn diff_unrelated_edit() {
    let (doc, exit) = json(
        &fixture("f03_alt_branch_join"),
        &fixture("f03_alt_branch_join_edit"),
    );
    check_oracle(&doc, "f03_alt_branch_join", "f03_alt_branch_join_edit");
    let entry = only(&doc, "unchanged");
    assert_eq!(entry["id"], ID);
    // The same id at a moved site.
    assert_eq!(entry["base"]["at"], "src/workspace.ts:9:9");
    assert_eq!(entry["head"]["at"], "src/workspace.ts:10:9");
    assert_eq!(doc["attention"], 0);
    assert_eq!(doc["policy_changed"], false);
    assert_f03_family_incomplete(&doc);
    assert_eq!(exit, 3);

    // A comment in the policy changes its file digest but not its version.
    let edited = copy_fixture("f03_alt_branch_join", true);
    let mut policy = fs::read_to_string(edited.join("policy.toml")).unwrap();
    policy.push_str("\n# comment only\n");
    fs::write(edited.join("policy.toml"), policy).unwrap();
    let (doc, exit) = json(&fixture("f03_alt_branch_join"), edited.to_str().unwrap());
    assert_eq!(doc["base"]["policy_version"], doc["head"]["policy_version"]);
    assert_ne!(doc["base"]["policy_digest"], doc["head"]["policy_digest"]);
    assert_eq!(doc["policy_changed"], true);
    assert_eq!(doc["policy_attention"], true);
    only(&doc, "unchanged");
    assert_eq!(exit, 3);
    let (summary, exit) = text(&fixture("f03_alt_branch_join"), edited.to_str().unwrap());
    assert_eq!(exit, 3);
    assert!(summary.contains(POLICY_LINE), "{summary}");
    no_success_words(&summary);
}

/// Writes `text` over the file, after checking that `old` occurs exactly once.
fn replace_once(path: &Path, old: &str, new: &str) {
    let text = fs::read_to_string(path).unwrap();
    assert_eq!(text.matches(old).count(), 1, "{}: {old}", path.display());
    fs::write(path, text.replacen(old, new, 1)).unwrap();
}

#[test]
fn diff_policy_changed() {
    // Each side is judged under its own policy. A head that relabels a logging
    // call as a guard turns a lost protection into a gain on paper, so a
    // changed policy must never exit 0, and the gain is listed for review.
    let base = fixture("label_exit_twin");
    let head = copy_fixture("label_exit_twin", true);
    replace_once(
        &head.join("src/auth.ts"),
        "export async function requireWorkspaceAdmin(user, ws) {}\n",
        "export async function requireWorkspaceAdmin(user, ws) {}\n\nexport async function logAccess(user, ws) {}\n",
    );
    replace_once(
        &head.join("src/workspace.ts"),
        "import { requireWorkspaceAdmin } from \"./auth\";",
        "import { requireWorkspaceAdmin, logAccess } from \"./auth\";",
    );
    replace_once(
        &head.join("src/workspace.ts"),
        "  await saveWorkspace(ws, {});",
        "  await logAccess(user, ws);\n  await saveWorkspace(ws, {});",
    );
    replace_once(
        &head.join("policy.toml"),
        "\n[[implies]]",
        "\n[[guard]]\ncallee = { import = \"./auth\", name = \"logAccess\" }\nkind = \"async_throws\"\nestablishes = { pred = \"WorkspaceAdmin\", args = [\"arg:0\", \"arg:1\"] }\n\n[[implies]]",
    );
    let head = head.to_str().unwrap();
    let (doc, exit) = json(&base, head);
    let entry = only(&doc, "gained");
    assert_eq!(entry["base"]["state"], "StaticCandidate");
    assert_eq!(entry["head"]["state"], "EstablishedUnderModel");
    assert_eq!(entry["attention"], false);
    assert_eq!(doc["attention"], 0);
    assert_eq!(doc["comparable"], true);
    assert_eq!(doc["complete"], true);
    assert_eq!(doc["policy_changed"], true);
    assert_eq!(doc["policy_attention"], true);
    assert_ne!(doc["base"]["policy_digest"], doc["head"]["policy_digest"]);
    assert_eq!(exit, 3);
    let (summary, exit) = text(&base, head);
    assert_eq!(exit, 3);
    assert!(
        summary.starts_with(&format!(
            "{TITLE}comparable=true complete=true policy_changed=true{POLICY_LINE}gained "
        )),
        "{summary}"
    );
    let gained: Vec<_> = summary
        .lines()
        .filter(|l| l.starts_with("gained "))
        .collect();
    assert_eq!(gained.len(), 1, "{summary}");
    assert_eq!(
        gained[0],
        "gained src/workspace.ts:13:9 saveWorkspace StaticCandidate -> EstablishedUnderModel"
    );
    assert!(
        summary
            .contains("\nremoved=0 added=0 lost=0 gained=1 new_unknown=0 changed=0 unchanged=0\n"),
        "{summary}"
    );
    assert!(
        summary.ends_with(
            "needs attention: attention_items=0 complete=true comparable=true policy_changed=true\n"
        ),
        "{summary}"
    );
    no_success_words(&summary);

    // A comment-only policy edit on a complete pair changes only the digest.
    let edited = copy_fixture("label_exit_twin", true);
    let mut policy = fs::read_to_string(edited.join("policy.toml")).unwrap();
    policy.push_str("\n# comment only\n");
    fs::write(edited.join("policy.toml"), policy).unwrap();
    let edited = edited.to_str().unwrap();
    let (doc, exit) = json(&base, edited);
    only(&doc, "unchanged");
    assert_eq!(doc["complete"], true);
    assert_eq!(doc["base"]["policy_version"], doc["head"]["policy_version"]);
    assert_eq!(doc["policy_attention"], true);
    assert_eq!(exit, 3);
    let (summary, exit) = text(&base, edited);
    assert_eq!(exit, 3);
    assert!(summary.contains(POLICY_LINE), "{summary}");
    assert!(!summary.contains("\ngained "), "{summary}");
    no_success_words(&summary);

    // The same tree on both sides: one policy, exit 0, no policy line. Its write has
    // no established check, so the summary does not say that nothing was lost.
    let (doc, exit) = json(&base, &base);
    assert_eq!(doc["policy_attention"], false);
    assert_eq!(exit, 0);
    let (summary, exit) = text(&base, &base);
    assert_eq!(exit, 0);
    assert!(!summary.contains(POLICY_LINE), "{summary}");
    assert!(!summary.contains(CLEAN), "{summary}");
    assert!(
        summary.ends_with(&format!("\n{ONE_UNJUDGED}\n")),
        "{summary}"
    );
}

#[test]
fn diff_rebind() {
    let (doc, exit) = json(
        &fixture("f06_rebind_cold_v1"),
        &fixture("f06_rebind_cold_v2"),
    );
    check_oracle(&doc, "f06_rebind_cold_v1", "f06_rebind_cold_v2");
    let entry = only(&doc, "lost");
    assert_eq!(entry["id"], ID);
    assert_eq!(entry["head"]["at"], "src/workspace.ts:6:9");
    assert_eq!(entry["head"]["state"], "StaticCandidate");
    assert_eq!(exit, 3);
}

#[test]
fn diff_new_unknown() {
    let (base, head) = (fixture("f06_rebind_cold_v2"), fixture("u_dynamic_call"));
    let (doc, exit) = json(&base, &head);
    check_oracle(&doc, "f06_rebind_cold_v2", "u_dynamic_call");
    let entry = only(&doc, "new_unknown");
    assert_eq!(entry["id"], ID);
    assert_eq!(entry["base"]["state"], "StaticCandidate");
    assert_eq!(entry["head"]["state"], "Unknown");
    assert_eq!(entry["head"]["causes"], serde_json::json!(["DynamicCall"]));
    assert_eq!(doc["policy_changed"], true);
    assert!(
        doc["base"]["policy_version"]
            .as_str()
            .unwrap()
            .starts_with("b3:f172474a")
    );
    assert!(
        doc["head"]["policy_version"]
            .as_str()
            .unwrap()
            .starts_with("b3:f16dd686")
    );
    assert_ne!(doc["base"]["policy_digest"], doc["head"]["policy_digest"]);
    assert_eq!(exit, 3);
    let (summary, _) = text(&base, &head);
    assert!(summary.contains("policy_changed=true"), "{summary}");
    assert!(
        summary.contains(
            "\nnew_unknown src/workspace.ts:5:9 query StaticCandidate -> Unknown [DynamicCall]\n"
        ),
        "{summary}"
    );

    // A lost protection whose head is Unknown stays lost and keeps its causes.
    let (base, head) = (fixture("f06_rebind_cold_v1"), fixture("u_dynamic_call"));
    let (doc, exit) = json(&base, &head);
    check_oracle(&doc, "f06_rebind_cold_v1", "u_dynamic_call");
    let entry = only(&doc, "lost");
    assert_eq!(entry["id"], ID);
    assert_eq!(entry["head"]["causes"], serde_json::json!(["DynamicCall"]));
    assert_eq!(exit, 3);
    let (summary, _) = text(&base, &head);
    assert!(
        summary.contains(
            "\nlost src/workspace.ts:5:9 query EstablishedUnderModel -> Unknown [DynamicCall]\n"
        ),
        "{summary}"
    );
}

#[test]
fn diff_removed_and_incomplete() {
    let (base, head) = (
        fixture("f03_alt_branch_join"),
        fixture("u_parse_error_fatal"),
    );
    let (doc, exit) = json(&base, &head);
    check_oracle(&doc, "f03_alt_branch_join", "u_parse_error_fatal");
    let entry = only(&doc, "removed");
    assert_eq!(entry["id"], ID);
    assert_eq!(entry["attention"], true);
    assert!(entry["head"].is_null());
    assert_eq!(doc["complete"], false);
    assert!(incomplete(&doc, "head").contains(&"parse_error".to_owned()));
    assert_eq!(exit, 3);
    let (summary, exit) = text(&base, &head);
    assert_eq!(exit, 3);
    assert!(
        summary.contains("\nremoved src/workspace.ts:9:9 query EstablishedUnderModel -> absent\n"),
        "{summary}"
    );
    no_success_words(&summary);

    // Same callee hint, different ids: an id key gives removed plus added.
    // Keying by callee hint would have reported one lost obligation instead.
    let head = fixture("u_unresolved_sql_template");
    let (doc, exit) = json(&base, &head);
    let classes = check_oracle(&doc, "f03_alt_branch_join", "u_unresolved_sql_template");
    assert_eq!(classes.len(), 2);
    assert_eq!(doc["counts"]["removed"], 1);
    assert_eq!(doc["counts"]["added"], 1);
    assert_eq!(doc["counts"]["lost"], 0);
    let entries = doc["entries"].as_array().unwrap();
    assert_eq!(entries[0]["class"], "removed");
    assert_eq!(entries[0]["id"], ID);
    assert_eq!(entries[1]["class"], "added");
    assert_eq!(entries[1]["callee_hint"], entries[0]["callee_hint"]);
    assert_eq!(entries[1]["head"]["state"], "Unknown");
    assert_eq!(entries[1]["attention"], true);
    assert_eq!(doc["attention"], 2);
    assert_eq!(exit, 3);

    // Reversed, class order and id order disagree: removed still comes first.
    let (doc, _) = json(&head, &base);
    check_oracle(&doc, "u_unresolved_sql_template", "f03_alt_branch_join");
    let entries = doc["entries"].as_array().unwrap();
    assert_eq!(entries[0]["class"], "removed");
    assert_eq!(entries[1]["class"], "added");
    assert_eq!(entries[1]["id"], ID);
    assert!(entries[0]["id"].as_str().unwrap() > ID);
}

fn language_project(file: &str) -> PathBuf {
    let dir = temp_dir("languages");
    for name in ["policy.toml", "workflow.ts", file] {
        fs::copy(Path::new(MIXED).join(name), dir.join(name)).unwrap();
    }
    dir
}

#[test]
fn diff_language_equal_totals_keep_both_names_and_json_bytes() {
    let go = language_project("workflow.go");
    let java = language_project("Workflow.java");
    let (go, java) = (go.to_str().unwrap(), java.to_str().unwrap());
    let out = veryn(&["diff", go, java, "--format", "json"]);
    assert_eq!(code(&out), 3);
    let mut raw = String::from_utf8(out.stdout).unwrap();
    let doc: Value = serde_json::from_str(&raw).unwrap();
    for side in ["base", "head"] {
        for key in ["project_digest", "policy_digest", "policy_version"] {
            let digest = doc[side][key].as_str().unwrap();
            digest.parse::<veryn_core::id::ContentDigest>().unwrap();
            raw = raw.replacen(
                &format!("\"{key}\":\"{digest}\""),
                &format!("\"{key}\":\"digest\""),
                1,
            );
        }
    }
    let side = concat!(
        r#"{"project_digest":"digest","policy_present":true,"policy_digest":"digest","policy_version":"digest","#,
        // The policy has sinks for seven languages, each project has two of them.
        r#""snapshot":null,"deep_analysis":false,"complete":false,"incomplete":["enumeration_incomplete","lower_bound","no_deep_analysis","syntax_sinks","unanalyzed_sink_sites","unmatched_policy_entries"],"#,
        r#""obligations":0,"syntax_sinks":2,"sink_sites":2,"unanalyzed_sink_sites":2}"#
    );
    assert_eq!(
        raw,
        format!(
            r#"{{"schema":"veryn.diff/0","comparison":"two cold analyses; not a relational proof","comparable":false,"complete":false,"policy_changed":false,"policy_attention":false,"attention":0,"base":{side},"head":{side},"counts":{{"added":0,"changed":0,"gained":0,"lost":0,"new_unknown":0,"removed":0,"unchanged":0}},"entries":[]}}
"#
        )
    );
    let counts = "files=1 unanalyzed_sink_sites=1 syntax_sinks=1 enumeration_complete=true";
    for (a, b, left, right) in [(go, java, counts, "missing"), (java, go, "missing", counts)] {
        let (summary, exit) = text(a, b);
        assert_eq!(exit, 3);
        assert_eq!(
            summary
                .lines()
                .filter(|s| s.starts_with("language="))
                .collect::<Vec<_>>(),
            [
                format!("language=\"go\" counted, not compared: base: {left}; head: {right}"),
                format!("language=\"java\" counted, not compared: base: {right}; head: {left}"),
                format!(
                    "language=\"typescript\" counted, not compared: base: {counts}; head: {counts}"
                ),
            ]
        );
    }
}

#[test]
fn diff_language_mixed_deep_and_partial() {
    let dir = copy_fixture("label_exit", true);
    let policy = dir.join("policy.toml");
    let mut rules = fs::read_to_string(&policy).unwrap();
    rules.push_str("\n[[sink]]\ncallee = { lang = \"go\", name = \"publishDraft\" }\naction = \"publish\"\nresource = \"arg:0\"\n");
    fs::write(policy, rules).unwrap();
    let go = dir.join("workflow.go");
    fs::copy(Path::new(MIXED).join("workflow.go"), &go).unwrap();
    let path = dir.to_str().unwrap();
    for counts in [
        "files=1 unanalyzed_sink_sites=1 syntax_sinks=1 enumeration_complete=true",
        "files=1 unanalyzed_sink_sites=0 syntax_sinks=0 enumeration_complete=false",
    ] {
        let (summary, exit) = text(path, path);
        assert_eq!(exit, 3);
        assert!(summary.contains("comparable=true complete=false"));
        assert!(
            summary.contains(&format!(
                "\nlanguage=\"go\" counted, not compared: base: {counts}; head: {counts}\n"
            )),
            "{summary}"
        );
        assert!(!summary.contains("language=\"typescript\""));
        fs::write(&go, "package workflow\nfunc broken(\n").unwrap();
    }
}

fn mixed_copy(python_only: bool) -> PathBuf {
    let dir = temp_dir("mixed");
    for entry in fs::read_dir(MIXED).unwrap() {
        let entry = entry.unwrap();
        let name = entry.file_name();
        if name == "policy.toml" || (name == "workflow.py") == python_only {
            fs::copy(entry.path(), dir.join(name)).unwrap();
        }
    }
    dir
}

fn promoted_copy(name: &str) -> PathBuf {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/route-promote");
    copy_project(&root.join(name), name, true)
}

#[test]
fn diff_tagged_rules_shared_project_is_comparable() {
    let dir = mixed_copy(true);
    let path = dir.to_str().unwrap();
    let (doc, exit) = json(path, path);
    assert_eq!(exit, 3);
    assert_eq!(doc["comparable"], true);
    assert_eq!(doc["complete"], false);
    for side in ["base", "head"] {
        assert_eq!(doc[side]["deep_analysis"], true);
        assert_eq!(doc[side].get("snapshot"), Some(&Value::Null));
        // Only the Python sink of the seven has a call here.
        assert_eq!(
            incomplete(&doc, side),
            [
                "enumeration_incomplete",
                "lower_bound",
                "unanalyzed_sink_sites",
                "unmatched_policy_entries"
            ]
        );
    }
    only(&doc, "unchanged");
}

#[test]
fn diff_shared_only_project_is_comparable() {
    // These policies already produced an empty strict report before shared reports counted.
    for name in ["join_py", "join_js"] {
        let base = promoted_copy(name);
        let head = promoted_copy(name);
        let (doc, exit) = json(base.to_str().unwrap(), head.to_str().unwrap());
        assert_eq!(exit, 3, "{name}");
        assert_eq!(doc["comparable"], true, "{name}");
        assert_eq!(doc["complete"], false, "{name}");
        for side in ["base", "head"] {
            assert_eq!(doc[side]["deep_analysis"], true, "{name}");
            assert!(
                !incomplete(&doc, side)
                    .iter()
                    .any(|r| r == "no_deep_analysis")
            );
        }
        only(&doc, "unchanged");
    }
}

/// The handler gets the row from its caller and writes by the id of that row.
fn take_row_from_caller(path: &Path) {
    let mut code = fs::read_to_string(path).unwrap();
    for (from, to, n) in [
        ("(user, id", "(user, ws", 3),
        ("name, id]", "name, ws.id]", 1),
    ] {
        assert_eq!(code.matches(from).count(), n, "{from}");
        code = code.replace(from, to);
    }
    fs::write(path, code).unwrap();
}

/// A proof is lost when the check goes. A write by a row from the caller is Unknown with
/// the check already, so it is only changed, but it must be named all the same.
#[test]
fn diff_shared_only_lost_guard_needs_attention() {
    let js = "await requireWorkspaceAdmin(user, id);";
    for (name, file, guard, replacement) in [
        (
            "join_py",
            "workspace.py",
            "await require_workspace_admin(user, id)",
            "pass",
        ),
        ("join_js", "workspace.js", js, ""),
        ("join_ts", "workspace.ts", js, ""),
        ("join_tsx", "workspace.tsx", js, ""),
    ] {
        for (class, from) in [
            ("lost", "EstablishedUnderModel"),
            ("changed", "Unknown(MayMutation)"),
        ] {
            let base = promoted_copy(name);
            let head = promoted_copy(name);
            let mut guard = guard.to_owned();
            if class == "changed" {
                for side in [&base, &head] {
                    take_row_from_caller(&side.join("src").join(file));
                }
                guard = guard.replace("id)", "ws)");
            }
            replace_once(&head.join("src").join(file), &guard, replacement);
            let (base, head) = (base.to_str().unwrap(), head.to_str().unwrap());
            let (doc, exit) = json(base, head);
            assert_eq!(exit, 3, "{name} {class}");
            assert_eq!(doc["attention"], 1, "{name} {class}");
            let entry = only(&doc, class);
            assert_eq!(entry["attention"], true, "{name} {class}");
            assert_eq!(entry["head"]["state"], "StaticCandidate", "{name} {class}");
            let at = entry["head"]["at"].as_str().unwrap();
            let id = entry["id"].as_str().unwrap();
            let (summary, exit) = text(base, head);
            assert_eq!(exit, 3, "{name} {class}");
            let line = format!("{class} {at} query {from} -> StaticCandidate missing: ");
            assert!(summary.contains(&line), "{name}\n{summary}");
            let dir = temp_dir("lost-guard");
            let (comment, brief) = saved_reviews(dir.join("diff.json").to_str().unwrap(), &doc);
            let needs = attention_section(&comment);
            assert!(needs.contains(at) && needs.contains(id), "{name}\n{needs}");
            let listed = brief["data"]["needs_attention"]["entries"]
                .as_array()
                .unwrap();
            assert_eq!(listed.len(), 1, "{name} {class}");
            assert_eq!(listed[0]["id"], id, "{name} {class}");
            assert_eq!(listed[0]["class"], class, "{name}");
        }
    }
}

#[test]
fn diff_shared_failure_stays_incomplete() {
    let base = promoted_copy("native_py");
    let head = promoted_copy("native_py");
    let (doc, exit) = json(base.to_str().unwrap(), head.to_str().unwrap());
    assert_eq!(exit, 3);
    assert_eq!(doc["comparable"], true);
    assert_eq!(doc["complete"], false);
    for side in ["base", "head"] {
        assert!(incomplete(&doc, side).contains(&"shared_route_failure".to_owned()));
    }
}

#[test]
fn diff_no_policy() {
    let (base, head) = (
        copy_without_policy("f03_alt_branch_join"),
        copy_without_policy("f03_alt_branch_join"),
    );
    let (base, head) = (base.to_str().unwrap(), head.to_str().unwrap());
    let (doc, exit) = json(base, head);
    assert_eq!(exit, 3);
    assert_eq!(doc["comparable"], false);
    assert_eq!(doc["complete"], false);
    for s in ["base", "head"] {
        assert_eq!(doc[s]["deep_analysis"], false);
        assert_eq!(doc[s]["policy_present"], false);
        let reasons = incomplete(&doc, s);
        assert!(reasons.contains(&"no_policy".to_owned()), "{reasons:?}");
        assert!(
            reasons.contains(&"no_deep_analysis".to_owned()),
            "{reasons:?}"
        );
    }
    let (summary, exit) = text(base, head);
    assert_eq!(exit, 3);
    assert!(summary.contains("comparable=false"), "{summary}");
    assert!(
        summary.contains("\nbase: no deep analysis (no policy); syntax_sinks=0 sink_sites=0 Unknown(UnsupportedLanguage)\n"),
        "{summary}"
    );
    assert!(!summary.contains("unchanged="), "{summary}");
    no_success_words(&summary);

    // Policy on one side only: the deep obligation is removed, not unchanged.
    let (doc, exit) = json(&fixture("f03_alt_branch_join"), head);
    assert_eq!((exit, &doc["comparable"]), (3, &Value::Bool(false)));
    assert_eq!(doc["policy_changed"], true);
    assert_eq!(only(&doc, "removed")["id"], ID);

    // A policy but no frontend for the languages: real syntax sinks, all Unknown.
    let dir = mixed_copy(false);
    let syntax = dir.to_str().unwrap();
    let (doc, exit) = json(syntax, syntax);
    assert_eq!((exit, &doc["comparable"]), (3, &Value::Bool(false)));
    let sinks = doc["base"]["syntax_sinks"].as_u64().unwrap();
    assert!(sinks > 0);
    assert!(incomplete(&doc, "base").contains(&"syntax_sinks".to_owned()));
    let (summary, _) = text(syntax, syntax);
    assert!(
        summary.contains(&format!(
            "\nhead: no deep analysis; syntax_sinks={sinks} sink_sites="
        )),
        "{summary}"
    );
    no_success_words(&summary);

    let (doc, exit) = json(MIXED, MIXED);
    assert_eq!((exit, &doc["comparable"]), (3, &Value::Bool(true)));
    for side in ["base", "head"] {
        let reasons = incomplete(&doc, side);
        assert!(!reasons.iter().any(|r| r == "no_deep_analysis"));
        assert!(reasons.contains(&"syntax_sinks".to_owned()));
    }
    let (summary, exit) = text(MIXED, MIXED);
    assert_eq!(exit, 3);
    no_success_words(&summary);
}

#[test]
fn diff_same_dir() {
    // Incomplete enumeration on both sides keeps exit 3.
    let dir = fixture("f03_alt_branch_join");
    let (doc, exit) = json(&dir, &dir);
    check_oracle(&doc, "f03_alt_branch_join", "f03_alt_branch_join");
    only(&doc, "unchanged");
    assert_f03_family_incomplete(&doc);
    assert_eq!(exit, 3);

    let dir = fixture("label_exit");
    let (doc, exit) = json(&dir, &dir);
    check_oracle(&doc, "label_exit", "label_exit");
    only(&doc, "unchanged");
    assert_eq!((exit, &doc["complete"]), (0, &Value::Bool(true)));
    let (summary, exit) = text(&dir, &dir);
    assert_eq!(exit, 0);
    assert!(summary.ends_with(CLEAN), "{summary}");

    // Several obligations under one callee hint stay distinct.
    let dir = fixture("cp01_workspace_family");
    let (doc, _) = json(&dir, &dir);
    let classes = check_oracle(&doc, "cp01_workspace_family", "cp01_workspace_family");
    assert_eq!(classes.len(), 3);
    assert_eq!(doc["counts"]["unchanged"], 3);
    // Its dynamic call makes the side incomplete. The policy names its loader,
    // so no call is left without a rule.
    let reasons = incomplete(&doc, "base");
    assert!(reasons.contains(&"dynamic_calls".to_owned()), "{reasons:?}");
    assert!(
        !reasons.contains(&"unmatched_calls".to_owned()),
        "{reasons:?}"
    );
    assert_eq!(doc["complete"], false);

    // A call without a rule makes the side incomplete on its own.
    let dir = fixture("f02_variant_non_guard");
    let (doc, exit) = json(&dir, &dir);
    check_oracle(&doc, "f02_variant_non_guard", "f02_variant_non_guard");
    only(&doc, "unchanged");
    assert_eq!(incomplete(&doc, "base"), ["unmatched_calls"]);
    assert_eq!((exit, &doc["complete"]), (3, &Value::Bool(false)));
}

#[test]
fn diff_determinism() {
    let pairs = [
        ("f03_alt_branch_join", "f03_twin"),
        ("f03_alt_branch_join", "u_unresolved_sql_template"),
        ("f06_rebind_cold_v1", "u_dynamic_call"),
        ("cp01_workspace_family", "cp01_workspace_family"),
    ];
    for (base, head) in pairs {
        let (base, head) = (fixture(base), fixture(head));
        let run = |extra: &[&str]| {
            let mut args = vec!["diff", base.as_str(), head.as_str()];
            args.extend(extra);
            let out = veryn(&args);
            assert_eq!(code(&out), 3);
            out.stdout
        };
        let one = run(&["--format", "json", "--threads", "1"]);
        assert_eq!(one, run(&["--format", "json", "--threads", "1"]));
        assert_eq!(one, run(&["--threads", "4", "--format", "json"]));
        assert_eq!(one, run(&["--format=json"]));
        let pretty = run(&["--format", "json", "--pretty", "--threads", "4"]);
        assert_ne!(one, pretty);
        let (a, b): (Value, Value) = (
            serde_json::from_slice(&one).unwrap(),
            serde_json::from_slice(&pretty).unwrap(),
        );
        assert_eq!(a, b);
        let summary = run(&["--threads", "1"]);
        assert_eq!(summary, run(&["--format", "summary", "--threads", "4"]));
    }
}

#[test]
fn diff_usage() {
    let dir = fixture("f03_alt_branch_join");
    let d = dir.as_str();
    for args in [
        &["diff"][..],
        &["diff", d],
        &["diff", d, d, "--pretty"],
        &["diff", d, d, "--format", "summary", "--pretty"],
        &["diff", d, d, "--format", "xml"],
        &["diff", d, d, "--format", "gcc"],
        &["diff", d, d, "--format"],
        &["diff", d, d, "--threads"],
        &["diff", d, d, "--threads", "x"],
        &["diff", d, d, "--format", "json", "--format", "json"],
        &["diff", d, d, "--extra"],
        &["diff", d, d, d],
        &["diff", "--format", "json", d, d],
        &["diff", "", d],
    ] {
        let out = veryn(args);
        assert_eq!(code(&out), 64, "{args:?}");
        assert!(out.stdout.is_empty(), "{args:?}");
        assert!(out.stderr.starts_with(b"usage: veryn diff "), "{args:?}");
    }
    let missing = format!("{d}/does-not-exist");
    for args in [["diff", missing.as_str(), d], ["diff", d, missing.as_str()]] {
        let out = veryn(&args);
        assert_eq!(code(&out), 1, "{args:?}");
        assert!(out.stdout.is_empty(), "{args:?}");
        assert!(out.stderr.starts_with(b"veryn: "), "{args:?}");
    }
    // A missing directory belongs to analyze, not diff.
    let out = veryn(&["analyze"]);
    assert_eq!(code(&out), 64);
    let usage = String::from_utf8(out.stderr).unwrap();
    let help = veryn(&["analyze", "--help"]);
    assert_eq!(code(&help), 0);
    let synopsis = String::from_utf8(help.stdout).unwrap();
    assert!(synopsis.starts_with("usage: veryn analyze "));
    assert_eq!(usage, format!("{synopsis}veryn: missing <dir>\n"));
}

fn expected_slices(name: &str) -> BTreeMap<String, Value> {
    let bytes = fs::read(format!("{}/expected.json", fixture(name))).unwrap();
    let report: Value = serde_json::from_slice(&bytes).unwrap();
    report["obligations"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| {
            (
                item["id"].as_str().unwrap().to_owned(),
                item["slice_root"].clone(),
            )
        })
        .collect()
}

#[test]
fn diff_side_slice_matches_report() {
    for (base, head) in [
        ("f03_alt_branch_join", "f03_twin"),
        ("f06_rebind_cold_v1", "f06_rebind_cold_v2"),
    ] {
        let (doc, _) = json(&fixture(base), &fixture(head));
        for (side, name) in [("base", base), ("head", head)] {
            let expected = expected_slices(name);
            let mut checked = 0;
            for entry in doc["entries"].as_array().unwrap() {
                if !entry[side].is_null() {
                    let id = entry["id"].as_str().unwrap();
                    assert_eq!(entry[side]["slice"], expected[id], "{name}: {id}");
                    checked += 1;
                }
            }
            assert!(checked > 0, "{name}");
        }
        if head == "f03_twin" {
            let lost = only(&doc, "lost");
            assert_eq!(lost["id"], ID);
            assert_eq!(lost["head"]["slice"]["qualified_symbol"], "updateWorkspace");
        }
    }
}

#[test]
fn diff_side_slice_null_side() {
    let base = fixture("f03_alt_branch_join");
    let head = fixture("u_parse_error_fatal");
    for (from, to, class, absent, present) in [
        (&base, &head, "removed", "head", "base"),
        (&head, &base, "added", "base", "head"),
    ] {
        let (doc, _) = json(from, to);
        assert_eq!(only(&doc, class)["id"], ID);
        for entry in doc["entries"].as_array().unwrap() {
            assert_eq!(entry.get(absent), Some(&Value::Null));
            let slice = entry[present]["slice"].as_object().unwrap();
            assert_eq!(slice.len(), 3);
            for key in ["repo_path", "qualified_symbol", "disambiguator"] {
                assert!(slice.contains_key(key), "{key}");
            }
        }
    }
}

#[test]
fn diff_side_slice_deterministic() {
    let base = fixture("f03_alt_branch_join");
    let head = fixture("f03_twin");
    let run = |threads: &str| {
        let out = veryn(&[
            "diff",
            &base,
            &head,
            "--format",
            "json",
            "--threads",
            threads,
        ]);
        assert_eq!(code(&out), 3);
        assert!(!out.stdout.is_empty());
        out.stdout
    };
    assert_eq!(run("1"), run("4"));
}

fn report_pair() -> (String, String) {
    (
        fixture("f03_alt_branch_join"),
        fixture("f03_alt_branch_join_edit"),
    )
}

fn check_reports(base: &str, head: &str, schema: &str, pretty: bool) {
    let dir = temp_dir("reports");
    let before = dir.join("before.json");
    let after = dir.join("after.json");
    let mut args = vec!["diff", base, head, "--format", "json"];
    if pretty {
        args.push("--pretty");
    }
    let plain = veryn(&args);
    args.extend([
        "--before-out",
        before.to_str().unwrap(),
        "--after-out",
        after.to_str().unwrap(),
    ]);
    let out = veryn(&args);
    assert_eq!(code(&out), code(&plain));
    assert_eq!(out.stdout, plain.stdout);
    assert!(!out.stdout.is_empty());
    for (path, root) in [(before, base), (after, head)] {
        let bytes = fs::read(path).unwrap();
        assert!(bytes.starts_with(format!("{{\"schema\":\"{schema}\"").as_bytes()));
        assert_eq!(bytes, veryn(&["analyze", root, "--format", "json"]).stdout);
    }
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn diff_report_outs_match_analyze() {
    let (base, head) = report_pair();
    for pretty in [false, true] {
        check_reports(&base, &head, "veryn.analysis/0", pretty);
    }
}

#[test]
fn diff_report_outs_project_report() {
    check_reports(MIXED, MIXED, "veryn.analysis/1", false);
}

#[test]
fn diff_report_outs_feed_view() {
    let (base, head) = report_pair();
    let dir = temp_dir("view");
    let paths = ["before.json", "after.json", "diff.json", "view.html"].map(|name| dir.join(name));
    let [before, after, diff, view] = paths.each_ref().map(|path| path.to_str().unwrap());
    let out = veryn(&[
        "diff",
        &base,
        &head,
        "--format",
        "json",
        "--before-out",
        before,
        "--after-out",
        after,
    ]);
    assert_eq!(code(&out), 3); // The f03 pair is incomplete, as in diff_unrelated_edit.
    fs::write(diff, out.stdout).unwrap();
    let out = veryn(&[
        "view", after, "--before", before, "--diff", diff, "--3d", "--out", view,
    ]);
    assert_eq!(code(&out), 0, "{}", String::from_utf8_lossy(&out.stderr));
    assert!(fs::metadata(view).unwrap().len() > 0);
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn diff_report_outs_usage() {
    let dir = temp_dir("usage");
    let paths = ["x", "y"].map(|name| dir.join(name));
    let [x, y] = paths.each_ref().map(|path| path.to_str().unwrap());
    for flags in [
        &["--before-out"][..],
        &["--after-out"],
        &["--before-out", "--pretty"],
        &["--after-out", x, "--after-out", y],
        &["--before-out", x, "--before-out", y],
        &["--before-out", x, "--after-out", x],
        &[&format!("--after-out={x}")],
    ] {
        let mut args = vec!["diff", MIXED, MIXED];
        args.extend_from_slice(flags);
        let out = veryn(&args);
        assert_eq!(code(&out), 64, "{flags:?}");
        assert!(out.stdout.is_empty());
        assert!(out.stderr.starts_with(b"usage: veryn diff "));
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 0);
    }
    fs::remove_dir(dir).unwrap();
}

#[test]
fn diff_report_outs_write_failure() {
    let dir = temp_dir("failure");
    let missing = dir.join("missing-dir/a.json");
    let out = veryn(&[
        "diff",
        MIXED,
        MIXED,
        "--after-out",
        missing.to_str().unwrap(),
    ]);
    assert_eq!(code(&out), 1);
    assert!(out.stdout.is_empty());
    assert!(out.stderr.starts_with(b"veryn: "));
    fs::remove_dir(dir).unwrap();
}

#[test]
fn diff_report_outs_one_side() {
    let (base, head) = report_pair();
    let dir = temp_dir("one-side");
    let after = dir.join("after.json");
    let mut args = vec!["diff", &base, &head, "--format", "summary"];
    let plain = veryn(&args);
    args.extend(["--after-out", after.to_str().unwrap()]);
    let out = veryn(&args);
    assert_eq!(code(&out), code(&plain));
    assert_eq!(out.stdout, plain.stdout);
    assert_eq!(
        fs::read(after).unwrap(),
        veryn(&["analyze", &head, "--format", "json"]).stdout
    );
    assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn diff_report_outs_deep_project_report() {
    let dir = temp_dir("deep-project");
    fs::write(dir.join("policy.toml"), "schema_version = 0\n").unwrap();
    fs::write(dir.join("a.ts"), "f()").unwrap();
    fs::write(dir.join("a.py"), "f()").unwrap();
    let p = dir.to_str().unwrap();
    let out = veryn(&["analyze", p, "--format", "json"]);
    let json = String::from_utf8(out.stdout).unwrap();
    assert!(json.contains(r#""analysis":{"schema":"veryn.analysis/0""#));
    check_reports(p, p, "veryn.analysis/1", false);
    fs::remove_dir_all(dir).unwrap();
}

/// Keep the opaque call inside the removed check. When it also supplies the
/// write argument, both analyses can remain Unknown.
#[test]
fn diff_changed_candidate_names_the_write_for_review() {
    const POLICY: &str = r#"schema_version = 0
[[entrypoint]]
match = { file = "src/a.ts", export = "run" }
principal = "param:0"
[[guard]]
callee = { import = "authlib", name = "GUARD" }
kind = "KIND"
establishes = { pred = "Editor", args = ["arg:0", "arg:1"] }
[[implies]]
from = "Editor(p,r)"
to = "Allowed(p,'update',r)"
[[loader]]
callee = { import = "dblib", name = "getP" }
returns_row = { table = "projects", key_arg = 0 }
[[sink]]
callee = { import = "dblib", name = "save" }
action = "update"
resource = "arg:0"
[[sink]]
callee = { import = "dblib", name = "query" }
sql_arg = 0
params_arg = 1
dialect = "postgres"
[sink.tables.projects]
key = "id"
action_for = { UPDATE = "update" }
"#;
    let save = "await save(k, { c: c });";
    let query = r#"await query("UPDATE projects SET c = $1 WHERE id = $2", [c, k]);"#;
    let loaded = r#"strange(1);
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id]);"#;
    for (before, check, write, candidate) in [
        ("", "may(user, String(k));", save, true),
        ("", "await may(user, String(k));", save, true),
        (
            "",
            "may(user, String(row));",
            "await save(row, { c: c });",
            true,
        ),
        (
            "const p = await getP(k);",
            "may(user, String(p));",
            loaded,
            true,
        ),
        ("", "act(user, String(k), c.UPDATE);", query, true),
        (
            "const id = String(k);",
            "may(user, id);",
            "await save(id, { c: c });",
            false,
        ),
    ] {
        let dir = temp_dir("candidate");
        let policy = POLICY
            .replace(
                "GUARD",
                if check.starts_with("act") {
                    "act"
                } else {
                    "may"
                },
            )
            .replace(
                "KIND",
                if check.starts_with("await") {
                    "async_throws"
                } else {
                    "throws"
                },
            );
        let project = |name: &str, guard: &str| {
            let path = dir.join(name);
            fs::create_dir_all(path.join("src")).unwrap();
            fs::write(path.join("policy.toml"), &policy).unwrap();
            fs::write(
                path.join("src/a.ts"),
                format!(
                    r#"import {{ act, may }} from "authlib";
import {{ query, getP, save }} from "dblib";
import {{ strange }} from "lib";
export async function run(user, k, c, row) {{
{before}
{guard}
{write}
}}
"#
                ),
            )
            .unwrap();
            path.to_str().unwrap().to_owned()
        };
        let base = project("base", check);
        let head = project("head", "");
        let (mut doc, exit) = json(&base, &head);
        assert_eq!(exit, 3);
        assert_eq!(doc["policy_changed"], false);
        assert_eq!(doc["complete"], false);
        let entry = only(&doc, "changed");
        assert_eq!(entry["base"]["state"], "Unknown", "{check}");
        assert_eq!(
            entry["head"]["state"],
            if candidate {
                "StaticCandidate"
            } else {
                "Unknown"
            },
            "{check}"
        );
        assert_eq!(entry["attention"], candidate);
        assert_eq!(doc["attention"], u64::from(candidate));
        let (summary, exit) = text(&base, &head);
        assert_eq!(exit, 3);
        no_success_words(&summary);
        let saved = dir.join("diff.json");
        let file = saved.to_str().unwrap();
        let (comment, brief) = saved_reviews(file, &doc);
        let needs = attention_section(&comment);
        let entries = brief["data"]["needs_attention"]["entries"]
            .as_array()
            .unwrap();
        let at = entry["head"]["at"].as_str().unwrap();
        let id = entry["id"].as_str().unwrap();
        let callee = if write.contains("query(") {
            "query"
        } else {
            "save"
        };
        assert_eq!(entries.len(), usize::from(candidate));
        if candidate {
            assert!(summary.contains("attention_items=1"));
            assert!(
                summary.contains(&format!("changed {at} {callee} Unknown(")),
                "{summary}"
            );
            assert!(summary.contains(" -> StaticCandidate missing: "));
            for word in ["`changed`", at, callee, "Unknown(", "StaticCandidate", id] {
                assert!(needs.contains(word), "{needs}");
            }
            assert_eq!(entries[0]["id"], id);
            assert_eq!(entries[0]["head"]["at"], at);
            assert_eq!(entries[0]["class"], "changed");
            // Keep the total correct first, so a stale flag alone must be rejected.
            doc["entries"][0]["attention"] = false.into();
            for count in [1, 0] {
                doc["attention"] = count.into();
                fs::write(&saved, doc.to_string()).unwrap();
                for args in [vec!["comment", file], vec!["review", "--for-agent", file]] {
                    let rejected = veryn(&args);
                    assert_eq!(code(&rejected), 65);
                    assert!(rejected.stdout.is_empty());
                }
            }
        } else {
            assert_ne!(entry["base"]["causes"], entry["head"]["causes"]);
            assert!(summary.contains("attention_items=0"));
            assert!(summary.contains("changed=1"));
            assert!(summary.contains("complete=false"));
            assert_eq!(needs.trim(), "None.");
            assert!(comment.contains("Comparison is incomplete"));
            let open = comment.split_once("### Open unknowns").unwrap().1;
            assert!(open.contains(id) && open.contains("Unknown("));
            assert_eq!(brief["data"]["open_unknowns"]["entries"][0]["id"], id);
        }
        for side in [&base, &head] {
            let (same, _) = json(side, side);
            assert_eq!(only(&same, "unchanged")["attention"], false);
            assert_eq!(same["attention"], 0);
        }
        fs::remove_dir_all(dir).unwrap();
    }
}

fn saved_reviews(file: &str, doc: &Value) -> (String, Value) {
    fs::write(file, doc.to_string()).unwrap();
    let comment = veryn(&["comment", file]);
    assert_eq!(code(&comment), 0);
    let review = veryn(&["review", "--for-agent", file, "--format", "json"]);
    assert_eq!(code(&review), 0);
    (
        String::from_utf8(comment.stdout).unwrap(),
        serde_json::from_slice(&review.stdout).unwrap(),
    )
}

/// A write without an established check can lose its last check, and its entry stays
/// the same. The three commands say so in place of the clean sentence.
#[test]
fn diff_never_calls_an_unjudged_write_clean() {
    const TWO: &str = "2 writes had no established check on either side, this comparison cannot say if one of them lost a check";
    const SOME: &str = "some writes had no established check on either side, this comparison cannot say if one of them lost a check";
    const SURE: &str = "  await requireWorkspaceAdmin(user, ws);\n";
    const WEAK: &str = "  if (mode) {\n    await requireWorkspaceAdmin(user, ws);\n  }\n";
    const SAME: (&str, &str, &str) = ("README.md", "a\n", "a\n");
    let dir = temp_dir("unjudged");
    // Two handlers, each with one write. The rows give the check of each handler.
    let project = |name: String, checks: [&str; 2], (file, text): (&str, &str)| {
        let path = copy_fixture("label_exit", true);
        let policy = path.join("policy.toml");
        let mut rules = fs::read_to_string(&policy).unwrap();
        for (handler, check) in ["first", "second"].into_iter().zip(checks) {
            rules.push_str(&format!(
                "\n[[entrypoint]]\nmatch = {{ file = \"src/{handler}.ts\", export = \"{handler}\" }}\nprincipal = \"param:0\"\n"
            ));
            fs::write(
                path.join(format!("src/{handler}.ts")),
                format!(
                    r#"import {{ requireWorkspaceAdmin }} from "./auth";
import {{ loadWorkspace, saveWorkspace }} from "./db";

export async function {handler}(user, wsId, mode) {{
  const ws = await loadWorkspace(wsId);
{check}  await saveWorkspace(ws, {{}});
}}
"#
                ),
            )
            .unwrap();
        }
        fs::write(policy, rules).unwrap();
        fs::write(path.join(file), text).unwrap();
        let project = dir.join(name);
        fs::rename(path, &project).unwrap();
        project.to_str().unwrap().to_owned()
    };
    for (row, (name, before, after, (file, old, new), headline, sentence)) in [
        (
            "the last check of an open write goes",
            [WEAK, SURE],
            ["", SURE],
            SAME,
            "not everything could be judged",
            ONE_UNJUDGED,
        ),
        (
            "two open writes, one loses its last check",
            [WEAK, WEAK],
            [WEAK, ""],
            SAME,
            "not everything could be judged",
            TWO,
        ),
        (
            "equal folders",
            ["", SURE],
            ["", SURE],
            SAME,
            "not everything could be judged",
            ONE_UNJUDGED,
        ),
        // This file can lead an import to other code, and no entry shows it.
        (
            "tsconfig.json alone",
            [WEAK, SURE],
            [WEAK, SURE],
            (
                "tsconfig.json",
                "{}\n",
                "{\"compilerOptions\":{\"strict\":true}}\n",
            ),
            "not everything could be judged",
            ONE_UNJUDGED,
        ),
        (
            "firestore.rules alone",
            [WEAK, SURE],
            [WEAK, SURE],
            ("firestore.rules", "// a\n", "// b\n"),
            "incomplete comparison",
            ONE_UNJUDGED,
        ),
        (
            "an open write beside a lost check",
            [WEAK, SURE],
            [WEAK, ""],
            SAME,
            "needs attention",
            ONE_UNJUDGED,
        ),
        (
            "a lost check alone",
            [SURE, SURE],
            [SURE, ""],
            SAME,
            "needs attention",
            "",
        ),
        (
            "the only open write is repaired",
            [WEAK, SURE],
            [SURE, SURE],
            SAME,
            "clean",
            "",
        ),
        (
            "all writes stay established",
            [SURE, SURE],
            [SURE, SURE],
            ("README.md", "a\n", "b\n"),
            "clean",
            "",
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let base = project(format!("{row}-base"), before, (file, old));
        let head = project(format!("{row}-head"), after, (file, new));
        let (verdict, exit) = match headline {
            "clean" => (CLEAN.trim_end(), 0),
            "not everything could be judged" => (SOME, 0),
            "needs attention" => ("The change needs attention.", 3),
            "incomplete comparison" => ("The comparison is incomplete.", 3),
            other => panic!("{other}"),
        };
        let (doc, status) = json(&base, &head);
        assert_eq!(status, exit, "{name}: {doc:#}");
        let (summary, status) = text(&base, &head);
        assert_eq!(status, exit, "{name}: {summary}");
        let saved = dir.join(format!("{row}.json"));
        let saved = saved.to_str().unwrap();
        let (comment, brief) = saved_reviews(saved, &doc);
        let review = veryn(&["review", "--for-agent", saved]);
        assert_eq!(code(&review), 0, "{name}");
        let review = String::from_utf8(review.stdout).unwrap();
        for out in [&summary, &comment, &review] {
            assert_eq!(
                out.matches("no established check on either side").count(),
                usize::from(!sentence.is_empty()),
                "{name}: {out}"
            );
            assert!(out.contains(sentence), "{name}: {out}");
            assert_eq!(
                out.contains(CLEAN.trim_end()),
                headline == "clean",
                "{name}: {out}"
            );
        }
        assert_eq!(
            comment.lines().nth(1),
            Some(format!("## veryn. diff: {headline}").as_str()),
            "{name}"
        );
        assert_eq!(brief["verdict"], verdict, "{name}");
        // An older result comes first, and the new sentence is the last line.
        assert_eq!(
            summary.contains("\nneeds attention: attention_items="),
            exit == 3,
            "{name}: {summary}"
        );
        if !sentence.is_empty() {
            assert!(
                summary.ends_with(&format!("\n{sentence}\n")),
                "{name}: {summary}"
            );
        }
        if headline == "needs attention" {
            let first = &brief["data"]["needs_attention"]["entries"][0];
            assert_eq!(first["class"], "lost", "{name}");
            assert_eq!(first["head"]["at"], "src/second.ts:6:9", "{name}");
        }
    }
    fs::remove_dir_all(dir).unwrap();
}

fn attention_section(comment: &str) -> &str {
    comment
        .split_once("### Needs attention")
        .unwrap()
        .1
        .split_once("### Gained")
        .unwrap()
        .0
}

/// The handler writes the timezone directly and the locale through a helper.
/// The helper's Unknown base must not hide its candidate behind the direct write.
#[test]
fn diff_names_save_locale_after_the_handler_check_is_removed() {
    const POLICY: &str = r#"schema_version = 0
[[entrypoint]]
match = { file = "src/a.ts", export = "update" }
principal = "param:0.user"
[[guard]]
callee = { import = "./permissions", name = "requireEditor" }
kind = "throws"
establishes = { pred = "Editor", args = ["arg:0", "arg:1"] }
[[implies]]
from = "Editor(p,r)"
to = "Allowed(p,'update',r)"
[[loader]]
callee = { import = "./store", name = "getWorkspace" }
returns_row = { table = "workspaces", key_arg = 0 }
[[sink]]
callee = { import = "./store", name = "query" }
sql_arg = 0
params_arg = 1
dialect = "postgres"
[sink.tables.workspaces]
key = "id"
action_for = { UPDATE = "update" }
"#;
    const SOURCE: &str = r#"import { getWorkspace, query } from "./store";
import { requireEditor } from "./permissions";

async function saveLocale(ws: any, locale: string) {
  await query("UPDATE workspaces SET locale = $1 WHERE id = $2", [locale, ws.id]);
}

export async function update(request: any, reply: any) {
  const ws = await getWorkspace(request.params.id);
  if (!ws) return reply.code(404).send();
  requireEditor(request.user, ws);
  await query("UPDATE workspaces SET timezone = $1 WHERE id = $2", [request.body.timezone, ws.id]);
  await saveLocale(ws, request.body.locale);
  return reply.code(204).send();
}
"#;
    let dir = temp_dir("locale");
    let project = |name: &str, source: &str| {
        let path = dir.join(name);
        fs::create_dir_all(path.join("src")).unwrap();
        fs::write(path.join("policy.toml"), POLICY).unwrap();
        fs::write(path.join("src/a.ts"), source).unwrap();
        path.to_str().unwrap().to_owned()
    };
    let base = project("base", SOURCE);
    let head = project(
        "head",
        &SOURCE.replace("  requireEditor(request.user, ws);", ""),
    );
    let (doc, exit) = json(&base, &head);
    assert_eq!(exit, 3);
    assert_eq!(doc["attention"], 2);
    let rows = doc["entries"].as_array().unwrap();
    assert_eq!(rows.len(), 2);
    let locale = rows
        .iter()
        .find(|e| e["head"]["at"] == "src/a.ts:5:9")
        .unwrap();
    assert_eq!(locale["base"]["state"], "Unknown");
    assert_eq!(locale["head"]["state"], "StaticCandidate");
    assert_eq!(locale["class"], "changed");
    assert_eq!(locale["attention"], true);
    let (summary, exit) = text(&base, &head);
    assert_eq!(exit, 3);
    assert!(
        summary.contains("changed src/a.ts:5:9 query Unknown("),
        "{summary}"
    );
    let (comment, brief) = saved_reviews(dir.join("diff.json").to_str().unwrap(), &doc);
    let needs = attention_section(&comment);
    let entries = brief["data"]["needs_attention"]["entries"]
        .as_array()
        .unwrap();
    assert_eq!(entries.len(), 2);
    for row in rows {
        let id = row["id"].as_str().unwrap();
        let at = row["head"]["at"].as_str().unwrap();
        assert!(
            needs
                .lines()
                .any(|line| line.contains(id) && line.contains(at)),
            "{needs}"
        );
        assert!(
            entries
                .iter()
                .any(|e| e["id"] == id && e["head"]["at"] == at)
        );
    }
    fs::remove_dir_all(dir).unwrap();
}
