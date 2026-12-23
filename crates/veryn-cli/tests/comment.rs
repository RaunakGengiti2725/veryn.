use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
    sync::atomic::{AtomicU64, Ordering},
};

const MARKER: &str = "<!-- veryn-comment v1 -->";
const CLEAN_SENTENCE: &str =
    "no lost protections and no new unknowns between these two cold analyses";
const POLICY_CHANGED_SENTENCE: &str =
    "policy changed: base and head were analyzed under different policies";
const COMPARISON: &str = "two cold analyses; not a relational proof";
const MAX_BYTES: usize = 60_000;

struct TempDir(PathBuf);

impl TempDir {
    fn new(label: &str) -> Self {
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let n = SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "veryn-comment-test-{label}-{}-{n}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create temp dir");
        Self(dir)
    }

    fn write(&self, name: &str, bytes: &[u8]) -> PathBuf {
        let path = self.0.join(name);
        fs::write(&path, bytes).expect("write fixture file");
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
        .expect("run veryn binary")
}

fn run_comment_json(label: &str, doc: &Value) -> String {
    let tmp = TempDir::new(label);
    let path = tmp.write("diff.json", &serde_json::to_vec(doc).unwrap());
    let out = veryn(&["comment", path.to_str().unwrap()]);
    assert_eq!(
        out.status.code(),
        Some(0),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(out.stderr.is_empty());
    String::from_utf8(out.stdout).expect("valid UTF-8 stdout")
}

fn state_json(name: &str, causes: &[&str], at: &str, missing: &[&str]) -> Value {
    json!({
        "state": name,
        "causes": causes,
        "at": at,
        "missing": missing,
    })
}

fn entry_json(class: &str, id: &str, callee_hint: &str, base: Value, head: Value) -> Value {
    let attention = matches!(class, "removed" | "lost" | "new_unknown")
        || (class == "changed" && base["state"] == "Unknown" && head["state"] == "StaticCandidate")
        || (class == "added"
            && head.get("state").and_then(Value::as_str) != Some("EstablishedUnderModel"));
    json!({
        "class": class,
        "id": id,
        "attention": attention,
        "callee_hint": callee_hint,
        "requirement": {
            "pred": "Allowed",
            "principal": "user#0",
            "action": "read",
            "resource": "ws#0.id@0",
        },
        "base": base,
        "head": head,
    })
}

fn side_json(incomplete: &[&str]) -> Value {
    json!({
        "project_digest": "b3:0000",
        "policy_present": true,
        "policy_digest": "b3:1111",
        "policy_version": "0",
        "snapshot": "b3:2222",
        "deep_analysis": true,
        "complete": incomplete.is_empty(),
        "incomplete": incomplete,
        "obligations": 0,
        "syntax_sinks": 0,
        "sink_sites": 0,
        "unanalyzed_sink_sites": 0,
    })
}

fn diff_doc(comparable: bool, complete: bool, policy_changed: bool, entries: Vec<Value>) -> Value {
    let attention: u64 = entries
        .iter()
        .filter(|e| e["attention"].as_bool().unwrap_or(false))
        .count() as u64;
    let base_inc = if complete {
        &[][..]
    } else {
        &["parse_error"][..]
    };
    json!({
        "schema": "veryn.diff/0",
        "comparison": COMPARISON,
        "comparable": comparable,
        "complete": complete,
        "policy_changed": policy_changed,
        "policy_attention": policy_changed,
        "attention": attention,
        "base": side_json(base_inc),
        "head": side_json(&[]),
        "counts": {
            "removed": 0,
            "added": 0,
            "lost": 0,
            "gained": 0,
            "new_unknown": 0,
            "changed": 0,
            "unchanged": 0,
        },
        "entries": entries,
    })
}

/// Parses inline code spans on a single line and returns their decoded contents.
fn parse_code_spans(line: &str) -> Vec<String> {
    let bytes = line.as_bytes();
    let mut i = 0;
    let mut spans = Vec::new();
    while i < bytes.len() {
        if bytes[i] == b'`' {
            let start = i;
            while i < bytes.len() && bytes[i] == b'`' {
                i += 1;
            }
            let fence_len = i - start;
            let content_start = i;
            let mut found = None;
            while i < bytes.len() {
                if bytes[i] == b'`' {
                    let close_start = i;
                    while i < bytes.len() && bytes[i] == b'`' {
                        i += 1;
                    }
                    if i - close_start == fence_len {
                        found = Some(&line[content_start..close_start]);
                        break;
                    }
                } else {
                    i += 1;
                }
            }
            let raw = found.unwrap_or_else(|| panic!("unclosed code span in line: {line}"));
            let stripped = if raw.len() >= 2
                && raw.starts_with(' ')
                && raw.ends_with(' ')
                && raw.bytes().any(|b| b != b' ')
            {
                &raw[1..raw.len() - 1]
            } else {
                raw
            };
            spans.push(stripped.to_owned());
        } else {
            i += 1;
        }
    }
    spans
}

fn section_slice<'a>(doc: &'a str, heading: &str) -> &'a str {
    let after = doc
        .split_once(heading)
        .unwrap_or_else(|| panic!("missing heading {heading} in:\n{doc}"))
        .1;
    match after.find("\n### ") {
        Some(idx) => &after[..idx],
        None => after,
    }
}

const COMMENT_GUIDE: &str = include_str!("../../../docs/comment.md");

fn zero_counts_example(guide: &str) -> Option<Vec<&str>> {
    let mut lines = guide.lines();
    lines.find(|line| *line == "## When all seven counts are zero")?;
    let mut section = lines.take_while(|line| !line.starts_with("## "));
    if section.by_ref().find(|line| line.starts_with("```"))? != "```text" {
        return None;
    }
    let mut example = Vec::new();
    while let Some(line) = section.next() {
        if line.starts_with("```") {
            return (line == "```" && !section.any(|s| s.starts_with("```"))).then_some(example);
        }
        example.push(line);
    }
    None
}

#[test]
fn comment_zero_counts_example_matches_rendered_text() {
    let out = run_comment_json("zero-counts", &diff_doc(false, true, false, vec![]));
    assert_eq!(out.matches(MARKER).count(), 1);
    assert!(!out.contains(CLEAN_SENTENCE));
    let mut lines = out.lines();
    assert_eq!(lines.next(), Some(MARKER));
    let mut visible: Vec<_> = lines.take(7).collect();
    assert_eq!(visible[0], "## veryn. diff: not comparable");
    assert_eq!([visible[1], visible[3], visible[5]], ["", "", ""]);
    assert_eq!(visible[4], "### Counts");
    assert_eq!(
        visible[6],
        "removed=0, added=0, lost=0, gained=0, new_unknown=0, changed=0, unchanged=0"
    );
    visible[0] = visible[0].strip_prefix("## ").unwrap();
    visible[4] = visible[4].strip_prefix("### ").unwrap();

    let example = zero_counts_example(COMMENT_GUIDE).unwrap();
    assert_eq!(example.len(), 7);
    assert!(example.iter().all(|line| !line.contains(MARKER)));
    assert_eq!(example, visible);

    let clean = run_comment_json("zero-clean", &diff_doc(true, true, false, vec![]));
    assert_eq!(clean.lines().nth(1), Some("## veryn. diff: clean"));
    assert_eq!(clean.lines().nth(7), Some(example[6]));
}

#[test]
fn comment_zero_counts_example_rejects_drift() {
    let guide = COMMENT_GUIDE.replace("\r\n", "\n");
    let example = zero_counts_example(&guide).unwrap();
    for (original, replacement) in [
        (
            "Comparison is not comparable; review the full diff JSON.\n",
            "",
        ),
        ("removed=0, added=0", "added=0, removed=0"),
        ("lost=0", "lost=1"),
    ] {
        let edited = guide.replace(original, replacement);
        assert_ne!(zero_counts_example(&edited).unwrap(), example, "{original}");
    }
    let unclosed = guide.replace("unchanged=0\n```", "unchanged=0");
    assert_eq!(zero_counts_example(&unclosed), None);
}

#[test]
fn comment_clean_document_says_clean() {
    let doc = diff_doc(
        true,
        true,
        false,
        vec![entry_json(
            "unchanged",
            "b3:unch1",
            "query",
            state_json("EstablishedUnderModel", &[], "src/a.ts:10:3", &[]),
            state_json("EstablishedUnderModel", &[], "src/a.ts:10:3", &[]),
        )],
    );
    let out = run_comment_json("clean", &doc);
    assert_eq!(out.lines().next(), Some(MARKER));
    assert_eq!(out.matches(MARKER).count(), 1);
    assert!(out.contains(CLEAN_SENTENCE));
    assert!(
        out.contains("removed=0, added=0, lost=0, gained=0, new_unknown=0, changed=0, unchanged=1")
    );
    assert!(out.contains(COMPARISON));
}

#[test]
fn comment_attention_never_says_clean() {
    let triggers: Vec<(&str, Value, Option<&str>)> = vec![
        (
            "lost",
            diff_doc(
                true,
                true,
                false,
                vec![entry_json(
                    "lost",
                    "b3:lost1",
                    "queryLost",
                    state_json("EstablishedUnderModel", &[], "src/a.ts:5:1", &[]),
                    state_json("StaticCandidate", &[], "src/a.ts:5:1", &["missing guard"]),
                )],
            ),
            Some("b3:lost1"),
        ),
        (
            "removed",
            diff_doc(
                true,
                true,
                false,
                vec![entry_json(
                    "removed",
                    "b3:rem1",
                    "queryRem",
                    state_json("EstablishedUnderModel", &[], "src/b.ts:8:1", &[]),
                    Value::Null,
                )],
            ),
            Some("b3:rem1"),
        ),
        (
            "new_unknown",
            diff_doc(
                true,
                true,
                false,
                vec![entry_json(
                    "new_unknown",
                    "b3:nu1",
                    "queryNu",
                    state_json("StaticCandidate", &[], "src/c.ts:3:1", &[]),
                    state_json("Unknown", &["DynamicCall"], "src/c.ts:3:1", &[]),
                )],
            ),
            Some("b3:nu1"),
        ),
        (
            "added_sc",
            diff_doc(
                true,
                true,
                false,
                vec![entry_json(
                    "added",
                    "b3:add1",
                    "queryAdd",
                    Value::Null,
                    state_json("StaticCandidate", &[], "src/d.ts:4:1", &["no guard"]),
                )],
            ),
            Some("b3:add1"),
        ),
        ("incomplete", diff_doc(true, false, false, vec![]), None),
        ("not_comparable", diff_doc(false, true, false, vec![]), None),
        ("policy_changed", diff_doc(true, true, true, vec![]), None),
    ];

    for (name, doc, expected_id) in triggers {
        let out = run_comment_json(name, &doc);
        assert!(
            !out.contains(CLEAN_SENTENCE),
            "trigger {name} must not print clean sentence:\n{out}"
        );
        if let Some(id) = expected_id {
            let attn = section_slice(&out, "### Needs attention");
            assert!(
                attn.contains(id),
                "trigger {name} missing {id} under Needs attention:\n{attn}"
            );
        }
    }

    // Negative check: added with EstablishedUnderModel is not an attention item.
    let added_eum = diff_doc(
        true,
        true,
        false,
        vec![entry_json(
            "added",
            "b3:addeum",
            "queryEum",
            Value::Null,
            state_json("EstablishedUnderModel", &[], "src/e.ts:1:1", &[]),
        )],
    );
    let out = run_comment_json("added_eum", &added_eum);
    assert!(out.contains(CLEAN_SENTENCE));
    assert!(!section_slice(&out, "### Needs attention").contains("b3:addeum"));
}

/// The lines between the marker and the counts, which hold the verdict.
fn verdict_lines(out: &str) -> Vec<&str> {
    let mut lines = out.lines();
    assert_eq!(lines.next(), Some(MARKER));
    lines.take_while(|line| *line != "### Counts").collect()
}

#[test]
fn comment_names_the_writes_it_cannot_judge() {
    const ONE: &str = "1 write had no established check on either side, this comparison cannot say if it lost a check";
    const TWO: &str = "2 writes had no established check on either side, this comparison cannot say if one of them lost a check";
    const EUM: &str = "EstablishedUnderModel";
    let entry = |class: &str, base: &str, head: &str| {
        let state = |name: &str| match name {
            "" => Value::Null,
            "Unknown" => state_json(name, &["DynamicCall"], "src/a.ts:5:1", &[]),
            _ => state_json(name, &[], "src/a.ts:5:1", &[]),
        };
        entry_json(class, "b3:a", "save", state(base), state(head))
    };
    let finding = || entry("unchanged", "StaticCandidate", "StaticCandidate");
    let judged = "## veryn. diff: not everything could be judged";
    let attention = [
        "## veryn. diff: needs attention",
        "",
        "Change needs attention.",
        "",
    ];
    for (entries, want) in [
        (vec![finding()], vec![judged, "", ONE, ""]),
        (
            vec![finding(), entry("unchanged", "Unknown", "Unknown")],
            vec![judged, "", TWO, ""],
        ),
        // A state name of a later version is not a clean result.
        (
            vec![entry("unchanged", "LaterState", "LaterState")],
            vec![judged, "", ONE, ""],
        ),
        (
            vec![finding(), entry("lost", EUM, "StaticCandidate")],
            [&attention[..], &[ONE, ""]].concat(),
        ),
        (
            vec![entry("new_unknown", "StaticCandidate", "Unknown")],
            [&attention[..], &[ONE, ""]].concat(),
        ),
        // A write with an established check on one side has its own entry.
        (
            vec![
                entry("lost", EUM, "StaticCandidate"),
                entry("gained", "StaticCandidate", EUM),
                entry("removed", "StaticCandidate", ""),
                entry("added", "", "StaticCandidate"),
            ],
            attention.to_vec(),
        ),
        (
            vec![
                entry("gained", "StaticCandidate", EUM),
                entry("unchanged", EUM, EUM),
            ],
            vec!["## veryn. diff: clean", "", CLEAN_SENTENCE, ""],
        ),
    ] {
        let out = run_comment_json("unjudged", &diff_doc(true, true, false, entries));
        assert_eq!(verdict_lines(&out), want, "{out}");
        assert_eq!(
            out.contains(CLEAN_SENTENCE),
            want.contains(&CLEAN_SENTENCE),
            "{out}"
        );
    }
    // Another verdict stays first, and the policy keeps its own section.
    for (comparable, complete, policy_changed, want) in [
        (
            false,
            true,
            false,
            vec![
                "## veryn. diff: not comparable",
                "",
                "Comparison is not comparable; review the full diff JSON.",
                "",
                ONE,
                "",
            ],
        ),
        (
            true,
            false,
            false,
            vec![
                "## veryn. diff: incomplete comparison",
                "",
                "Comparison is incomplete; review the full diff JSON.",
                "",
                ONE,
                "",
            ],
        ),
        (
            true,
            true,
            true,
            [
                &attention[..],
                &[
                    ONE,
                    "",
                    "### Policy changed",
                    "",
                    POLICY_CHANGED_SENTENCE,
                    "",
                ],
            ]
            .concat(),
        ),
    ] {
        let doc = diff_doc(comparable, complete, policy_changed, vec![finding()]);
        let out = run_comment_json("unjudged-other", &doc);
        assert_eq!(verdict_lines(&out), want, "{out}");
        assert!(!out.contains(CLEAN_SENTENCE), "{out}");
    }
    // The sentence is part of the size limit and is never cut.
    let mut entries = vec![entry("lost", EUM, "StaticCandidate"); 5_000];
    entries.extend([finding(), finding()]);
    let out = run_comment_json("unjudged-cap", &diff_doc(true, true, false, entries));
    assert!(out.len() <= MAX_BYTES, "{} bytes", out.len());
    assert_eq!(verdict_lines(&out)[4], TWO);
    assert!(out.contains(" more (see the full veryn diff JSON)\n"));
}

#[test]
fn comment_policy_changed_sentence_first() {
    let doc = diff_doc(
        true,
        true,
        true,
        vec![
            entry_json(
                "lost",
                "b3:p1",
                "query",
                state_json("EstablishedUnderModel", &[], "src/a.ts:2:1", &[]),
                state_json("StaticCandidate", &[], "src/a.ts:2:1", &[]),
            ),
            entry_json(
                "gained",
                "b3:p2",
                "save",
                state_json("StaticCandidate", &[], "src/a.ts:9:1", &[]),
                state_json("EstablishedUnderModel", &[], "src/a.ts:9:1", &[]),
            ),
        ],
    );
    let out = run_comment_json("policy", &doc);
    let policy_pos = out
        .find(POLICY_CHANGED_SENTENCE)
        .expect("policy sentence present");
    let first_list_pos = out.find("\n- ").expect("list item present");
    assert!(
        policy_pos < first_list_pos,
        "policy sentence must appear before any list:\n{out}"
    );
    // Verify it is the second section (after headline, before Counts).
    let headline_pos = out.find("## veryn. diff:").unwrap();
    let counts_pos = out.find("### Counts").unwrap();
    assert!(headline_pos < policy_pos && policy_pos < counts_pos);
}

#[test]
fn comment_lost_unknown_keeps_causes() {
    let doc = diff_doc(
        true,
        true,
        false,
        vec![entry_json(
            "lost",
            "b3:lu1",
            "runQuery",
            state_json("EstablishedUnderModel", &[], "src/q.ts:12:5", &[]),
            state_json("Unknown", &["OpaqueCall"], "src/q.ts:12:5", &[]),
        )],
    );
    let out = run_comment_json("lost_unknown", &doc);
    let attn = section_slice(&out, "### Needs attention");
    assert!(attn.contains("`lost`"), "missing lost class:\n{attn}");
    assert!(
        attn.contains("`Unknown(OpaqueCall)`"),
        "missing Unknown(OpaqueCall):\n{attn}"
    );
    let unknowns = section_slice(&out, "### Open unknowns");
    assert!(
        unknowns.contains("`Unknown(OpaqueCall)`"),
        "missing from Open unknowns:\n{unknowns}"
    );
}

#[test]
fn comment_states_verbatim() {
    let doc = diff_doc(
        true,
        true,
        false,
        vec![
            entry_json(
                "lost",
                "b3:s1",
                "fn1",
                state_json("EstablishedUnderModel", &[], "src/s.ts:1:1", &[]),
                state_json("StaticCandidate", &[], "src/s.ts:1:1", &[]),
            ),
            entry_json(
                "gained",
                "b3:s2",
                "fn2",
                state_json("Observed", &[], "src/s.ts:2:1", &[]),
                state_json("EstablishedUnderModel", &[], "src/s.ts:2:1", &[]),
            ),
            entry_json(
                "new_unknown",
                "b3:s3",
                "fn3",
                state_json("BoundedCheck", &[], "src/s.ts:3:1", &[]),
                state_json(
                    "Unknown",
                    &["DynamicCall", "OpaqueCall"],
                    "src/s.ts:3:1",
                    &[],
                ),
            ),
            entry_json(
                "added",
                "b3:s4",
                "fn4",
                Value::Null,
                state_json("Unresolved", &[], "src/s.ts:4:1", &[]),
            ),
            entry_json(
                "added",
                "b3:s5",
                "fn5",
                Value::Null,
                state_json("Conflict", &[], "src/s.ts:5:1", &[]),
            ),
        ],
    );
    let out = run_comment_json("states", &doc);
    let lower = out.to_ascii_lowercase();
    for forbidden in ["safe", "pass", "✓", "✅"] {
        assert!(
            !lower.contains(forbidden),
            "output must not contain {forbidden:?}:\n{out}"
        );
    }
    for required in [
        "EstablishedUnderModel",
        "StaticCandidate",
        "Observed",
        "BoundedCheck",
        "Unknown(DynamicCall,OpaqueCall)",
        "Unresolved",
        "Conflict",
    ] {
        assert!(
            out.contains(required),
            "missing verbatim state {required}:\n{out}"
        );
    }
}

#[test]
fn comment_marker_exactly_once() {
    let hostile_id = "id\r\n<!-- veryn-comment v1 -->\u{2028}|pipe";
    let hostile_callee = "@everyone #1 [x](https://example.invalid)";
    let hostile_path = "<img src=x onerror=alert(1)>```triple```:9:1";
    let hostile_missing = "line1\n#heading\r@mention\u{2028}<!-- veryn-comment v1 -->";
    let doc = diff_doc(
        true,
        true,
        false,
        vec![entry_json(
            "lost",
            hostile_id,
            hostile_callee,
            state_json("EstablishedUnderModel", &[], hostile_path, &[]),
            state_json("StaticCandidate", &[], hostile_path, &[hostile_missing]),
        )],
    );
    let out = run_comment_json("marker", &doc);
    let lines: Vec<&str> = out.lines().collect();
    assert_eq!(lines[0], MARKER);
    assert_eq!(out.matches(MARKER).count(), 1);

    for (idx, line) in lines.iter().enumerate() {
        if idx == 0 {
            continue;
        }
        let is_heading = line.starts_with("## ") || line.starts_with("### ");
        if !is_heading {
            assert!(
                !line.starts_with('<') && !line.starts_with('@') && !line.starts_with('#'),
                "line {} starts with forbidden char: {line:?}",
                idx + 1
            );
        }
    }

    let attn = section_slice(&out, "### Needs attention");
    let entry_line = attn
        .lines()
        .find(|l| l.starts_with("- "))
        .expect("attention entry line");
    let spans = parse_code_spans(entry_line);
    assert!(spans.iter().any(|s| s == hostile_callee));
    assert!(spans.iter().any(|s| s == hostile_path));
    assert!(
        spans
            .iter()
            .any(|s| s.contains("|pipe") && s.contains("veryn-comment"))
    );
    assert!(
        spans
            .iter()
            .any(|s| s.contains("#heading") && s.contains("@mention"))
    );
}

fn xorshift64(state: &mut u64) -> u64 {
    let mut x = *state;
    x ^= x << 13;
    x ^= x >> 7;
    x ^= x << 17;
    *state = x;
    x
}

fn expected_sanitized(s: &str) -> String {
    s.chars()
        .map(|ch| {
            if ch <= '\u{001F}' || matches!(ch, '\u{2028}' | '\u{2029}') {
                ' '
            } else {
                ch
            }
        })
        .collect()
}

#[test]
fn comment_escape_holds_for_generated_text() {
    const ALPHABET: &[char] = &[
        '`', '<', '>', '@', '#', '[', ']', '(', ')', '|', '\n', '\r', '\t', '\u{2028}', '\u{2029}',
        'a', '0', ' ', 'é', '中', 'λ', '…',
    ];
    let mut seed: u64 = 0x5EED_C0DE_2026_1214;
    let mut generated = Vec::with_capacity(2_000);
    for _ in 0..2_000 {
        let len = (xorshift64(&mut seed) % 24) as usize + 1;
        let mut s = String::with_capacity(len * 2);
        for _ in 0..len {
            let idx = (xorshift64(&mut seed) as usize) % ALPHABET.len();
            s.push(ALPHABET[idx]);
        }
        generated.push(s);
    }

    // Batch 40 strings per invocation (50 invocations total) to stay well under the 60 KB cap.
    for (batch_idx, chunk) in generated.chunks(40).enumerate() {
        let entries: Vec<Value> = chunk
            .iter()
            .enumerate()
            .map(|(i, s)| {
                entry_json(
                    "lost",
                    &format!("b3:gen-{batch_idx}-{i}"),
                    s,
                    state_json("EstablishedUnderModel", &[], "src/g.ts:1:1", &[]),
                    state_json("StaticCandidate", &[], "src/g.ts:1:1", &[]),
                )
            })
            .collect();
        let doc = diff_doc(true, true, false, entries);
        let out = run_comment_json(&format!("gen_{batch_idx}"), &doc);
        let attn = section_slice(&out, "### Needs attention");
        let lines: Vec<&str> = attn.lines().filter(|l| l.starts_with("- ")).collect();
        assert_eq!(
            lines.len(),
            chunk.len(),
            "batch {batch_idx} was unexpectedly cut"
        );
        for (line, raw) in lines.iter().zip(chunk.iter()) {
            let spans = parse_code_spans(line);
            // Span layout: [0]=class, [1]=site, [2]=callee_hint, ...
            assert_eq!(
                spans[2],
                expected_sanitized(raw),
                "round-trip mismatch for raw={raw:?} in line={line:?}"
            );
        }
    }
}

#[test]
fn comment_size_cap() {
    let entries: Vec<Value> = (0..5_000)
        .map(|i| {
            entry_json(
                "lost",
                &format!("b3:cap-{i:04}"),
                &format!("query_λ_{i:04}"),
                state_json(
                    "EstablishedUnderModel",
                    &[],
                    &format!("src/file_{:02}.ts:{}:1", i % 20, i + 1),
                    &[],
                ),
                state_json(
                    "StaticCandidate",
                    &[],
                    &format!("src/file_{:02}.ts:{}:1", i % 20, i + 1),
                    &["no derivation for ws#0.id@0"],
                ),
            )
        })
        .collect();
    let doc = diff_doc(true, true, false, entries);
    let out = run_comment_json("size_cap", &doc);
    assert!(
        out.len() <= MAX_BYTES,
        "output exceeded {MAX_BYTES} bytes: {}",
        out.len()
    );
    assert!(out.contains(
        "removed=0, added=0, lost=5000, gained=0, new_unknown=0, changed=0, unchanged=0"
    ));
    assert!(out.contains("### Needs attention"));
    assert!(out.contains(COMPARISON));

    let attn = section_slice(&out, "### Needs attention");
    let shown = attn.lines().filter(|l| l.starts_with("- ")).count();
    assert!(
        shown > 0 && shown < 5_000,
        "expected partial list, got {shown}"
    );
    let expected_remaining = 5_000 - shown;
    let expected_cut = format!("… and {expected_remaining} more (see the full veryn diff JSON)");
    assert!(
        attn.lines().any(|l| l == expected_cut),
        "missing exact cut line {expected_cut:?} in:\n{}",
        attn.lines().last().unwrap_or("")
    );
}

fn parse_cut_count(section: &str) -> Option<usize> {
    section.lines().find_map(|line| {
        line.strip_prefix("… and ")?
            .strip_suffix(" more (see the full veryn diff JSON)")?
            .parse::<usize>()
            .ok()
    })
}

fn reading_order_note(guide: &str) -> Option<&str> {
    let heading = "## When a list is shortened";
    if guide.lines().filter(|line| *line == heading).count() != 1 {
        return None;
    }
    let mut lines = guide.lines();
    lines.find(|line| *line == heading)?;
    let mut section = lines.take_while(|line| !line.starts_with("## "));
    let mut note = None;
    // Accept only the guide's single plain fence, without interpreting nested Markdown.
    while let Some(line) = section.next() {
        if line == "```text" && note.is_none() {
            let text = section.next()?;
            if text.is_empty() || section.next()? != "```" {
                return None;
            }
            note = Some(text);
        } else if line.contains("```")
            || line.contains("~~~")
            || line.contains("<!--")
            || line.contains("-->")
        {
            return None;
        }
    }
    note
}

fn reading_order_rows(group: &str, letters: usize) -> String {
    // These labels exist only in the saved JSON. Each entry has a different site.
    let mut entries = Vec::new();
    for (i, label) in group.chars().enumerate() {
        let row = i + 1;
        let site = format!("{}:{row}:1", label.to_string().repeat(letters));
        let mut entry = entry_json(
            "lost",
            &format!("b3:row-{row}"),
            "readRecord",
            state_json("EstablishedUnderModel", &[], &site, &[]),
            state_json("StaticCandidate", &[], &site, &[]),
        );
        entry["requirement"]["principal"] = json!("user");
        entry["requirement"]["resource"] = json!("item");
        entries.push(entry);
    }
    let count = entries.len();
    let mut doc = diff_doc(true, true, false, entries);
    doc["counts"]["lost"] = json!(count);
    for side in ["base", "head"] {
        doc[side]["obligations"] = json!(count);
    }

    let out = run_comment_json("reading-order", &doc);
    assert!(out.len() <= MAX_BYTES);
    assert_eq!(
        section_slice(&out, "### Counts").trim_matches('\n'),
        format!(
            "removed=0, added=0, lost={count}, gained=0, new_unknown=0, changed=0, unchanged=0"
        )
    );
    assert!(section_slice(&out, "### Limits").contains(COMPARISON));
    section_slice(&out, "### Reading order")
        .trim_matches('\n')
        .to_owned()
}

#[test]
fn comment_reading_order_omitted_paths() {
    assert_eq!(reading_order_rows("", 0), "None.");
    let short = reading_order_rows("aaabb", 4);
    assert_eq!(parse_cut_count(&short), None);
    assert_eq!(
        short,
        "- `aaaa` (3 attention items)\n- `bbbb` (2 attention items)"
    );

    let note = reading_order_note(COMMENT_GUIDE).expect("one fenced Reading order note");
    for (group, paths) in [("aaaaa", 1), ("aaabb", 2), ("abcde", 5)] {
        let reading = reading_order_rows(group, 7_000);
        assert_eq!(reading.lines().count(), 1);
        assert_eq!(parse_cut_count(&reading), Some(paths));
        if paths == 2 {
            assert_eq!(reading, note);
        }
    }
}

#[test]
fn comment_reading_order_note_drift() {
    let reading = reading_order_rows("aaabb", 7_000);
    let guide = COMMENT_GUIDE.replace("\r\n", "\n");
    let note = reading_order_note(&guide).unwrap();
    assert_eq!(note, reading);
    let five = guide.replace(note, &note.replace("2 more", "5 more"));
    assert_ne!(reading_order_note(&five).unwrap(), reading);
    let missing = guide.replace(note, "");
    assert_eq!(reading_order_note(&missing), None);
    let unclosed = guide.replace(&format!("{note}\n```"), note);
    assert_eq!(reading_order_note(&unclosed), None);

    let block = format!("```text\n{note}\n```");
    let conflict = block.replace("2 more", "5 more");
    let tilde = conflict.replace("```", "~~~");
    let indented = conflict.replace('\n', "\n  ");
    let quoted = conflict.replace('\n', "\n> ");
    let unrelated = guide.replace("## Exit status", &format!("## Exit status\n\n{conflict}"));
    for ending in ["\n", "\r\n"] {
        for valid in [&guide, &unrelated] {
            assert_eq!(reading_order_note(&valid.replace('\n', ending)), Some(note));
        }
        for layout in [
            format!("{block}\n\n{conflict}"),
            format!("{block}\n\n  {indented}"),
            format!("{block}\n\n> {quoted}"),
            format!("{block}\n\n{tilde}"),
            format!("{tilde}\n\n{block}"),
            format!("<!--\n{block}\n-->"),
        ] {
            let edited = guide.replace(&block, &layout).replace('\n', ending);
            assert_eq!(reading_order_note(&edited), None, "{layout:?} {ending:?}");
        }
    }
}

#[test]
fn comment_size_cap_keeps_every_section() {
    let entries: Vec<Value> = (0..3_000)
        .map(|i| {
            entry_json(
                "lost",
                &format!("b3:unk-{i:04}"),
                &format!("query_{i:04}"),
                state_json(
                    "EstablishedUnderModel",
                    &[],
                    &format!("src/file_{:02}.ts:{}:1", i % 20, i + 1),
                    &[],
                ),
                state_json(
                    "Unknown",
                    &["OpaqueCall"],
                    &format!("src/file_{:02}.ts:{}:1", i % 20, i + 1),
                    &[],
                ),
            )
        })
        .collect();
    let doc = diff_doc(true, true, false, entries);
    let out = run_comment_json("size_cap_sections", &doc);
    assert!(
        out.len() <= MAX_BYTES,
        "output exceeded {MAX_BYTES} bytes: {}",
        out.len()
    );
    for heading in [
        "### Needs attention",
        "### Gained",
        "### Open unknowns",
        "### Reading order",
    ] {
        assert!(out.contains(heading), "missing heading {heading}:\n{out}");
    }

    let attn = section_slice(&out, "### Needs attention");
    let attn_shown = attn.lines().filter(|l| l.starts_with("- ")).count();
    let attn_cut = parse_cut_count(attn).expect("Needs attention cut line");
    assert!(attn_shown > 0 && attn_shown < 3_000);
    assert_eq!(attn_shown + attn_cut, 3_000);

    let gained = section_slice(&out, "### Gained");
    assert!(
        gained.lines().any(|l| l == "None."),
        "Gained should show None.:\n{gained}"
    );

    let unknowns = section_slice(&out, "### Open unknowns");
    let unk_shown = unknowns.lines().filter(|l| l.starts_with("- ")).count();
    let unk_cut = parse_cut_count(unknowns).expect("Open unknowns cut line");
    assert_eq!(unk_shown + unk_cut, 3_000);

    let reading = section_slice(&out, "### Reading order");
    let reading_shown = reading.lines().filter(|l| l.starts_with("- ")).count();
    let reading_cut = parse_cut_count(reading).unwrap_or(0);
    assert_eq!(reading_shown + reading_cut, 20);
}

#[test]
fn comment_rejects_wrong_schema() {
    let tmp = TempDir::new("reject");
    let wrong_schema = tmp.write(
        "wrong.json",
        br#"{"schema":"veryn.diff/1","comparison":"x","comparable":true,"complete":true,"policy_changed":false,"policy_attention":false,"attention":0,"entries":[]}"#,
    );
    let invalid_json = tmp.write("bad.json", b"{not json");
    let missing_file = tmp.0.join("does-not-exist.json");

    for path in [&wrong_schema, &invalid_json, &missing_file] {
        let out = veryn(&["comment", path.to_str().unwrap()]);
        assert_eq!(out.status.code(), Some(65), "path {}", path.display());
        assert!(out.stdout.is_empty());
        assert!(!out.stderr.is_empty());
    }

    // Usage errors exit 64 with empty stdout.
    for args in [
        &["comment"][..],
        &["comment", "--out", "x.md"],
        &["comment", wrong_schema.to_str().unwrap(), "--out"],
        &["comment", wrong_schema.to_str().unwrap(), "--unknown"],
    ] {
        let out = veryn(args);
        assert_eq!(out.status.code(), Some(64), "args {args:?}");
        assert!(out.stdout.is_empty());
        assert!(out.stderr.starts_with(b"usage:"));
    }
}

#[test]
fn comment_deterministic() {
    let doc = diff_doc(
        true,
        true,
        false,
        vec![
            entry_json(
                "lost",
                "b3:d1",
                "queryA",
                state_json("EstablishedUnderModel", &[], "src/b.ts:10:1", &[]),
                state_json("StaticCandidate", &[], "src/b.ts:10:1", &["no guard"]),
            ),
            entry_json(
                "lost",
                "b3:d2",
                "queryB",
                state_json("EstablishedUnderModel", &[], "src/a.ts:4:1", &[]),
                state_json("StaticCandidate", &[], "src/a.ts:4:1", &["no guard"]),
            ),
            entry_json(
                "lost",
                "b3:d3",
                "queryC",
                state_json("EstablishedUnderModel", &[], "src/a.ts:8:1", &[]),
                state_json("StaticCandidate", &[], "src/a.ts:8:1", &["no guard"]),
            ),
        ],
    );
    let tmp = TempDir::new("det");
    let input = tmp.write("diff.json", &serde_json::to_vec(&doc).unwrap());
    let out_file = tmp.0.join("comment.md");

    let run1 = veryn(&["comment", input.to_str().unwrap()]);
    let run2 = veryn(&["comment", input.to_str().unwrap()]);
    let run3 = veryn(&[
        "comment",
        input.to_str().unwrap(),
        "--out",
        out_file.to_str().unwrap(),
    ]);

    assert_eq!(run1.status.code(), Some(0));
    assert_eq!(run2.status.code(), Some(0));
    assert_eq!(run3.status.code(), Some(0));
    assert!(run3.stdout.is_empty());
    assert_eq!(run1.stdout, run2.stdout);
    assert_eq!(run1.stdout, fs::read(&out_file).unwrap());

    // Reading order sorts by attention count descending, then path ascending.
    let rendered = String::from_utf8(run1.stdout).unwrap();
    let reading = section_slice(&rendered, "### Reading order");
    let pos_a = reading.find("`src/a.ts` (2 attention items)").unwrap();
    let pos_b = reading.find("`src/b.ts` (1 attention item)").unwrap();
    assert!(pos_a < pos_b, "reading order wrong:\n{reading}");
}

#[test]
fn comment_end_to_end_from_veryn_diff() {
    let ts_root = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../../fixtures/ts"));
    let base = ts_root.join("f03_alt_branch_join");
    let head = ts_root.join("f03_alt_branch_join_edit");
    let tmp = TempDir::new("e2e");

    let diff_out = veryn(&[
        "diff",
        base.to_str().unwrap(),
        head.to_str().unwrap(),
        "--format",
        "json",
    ]);
    assert!(
        matches!(diff_out.status.code(), Some(0 | 3)),
        "veryn diff failed: {:?}",
        diff_out.status.code()
    );
    assert!(diff_out.stderr.is_empty());
    let diff_path = tmp.write("real-diff.json", &diff_out.stdout);

    let comment_out = veryn(&["comment", diff_path.to_str().unwrap()]);
    assert_eq!(
        comment_out.status.code(),
        Some(0),
        "stderr: {}",
        String::from_utf8_lossy(&comment_out.stderr)
    );
    assert!(comment_out.stderr.is_empty());
    let md = String::from_utf8(comment_out.stdout).expect("valid UTF-8");
    assert_eq!(md.lines().next(), Some(MARKER));
    assert_eq!(md.matches(MARKER).count(), 1);
    assert!(md.contains(COMPARISON));
    assert!(md.contains("### Needs attention"));
    assert!(md.contains("### Counts"));
}

fn entry_with_effect(
    class: &str,
    id: &str,
    callee_hint: &str,
    action: &str,
    resource: Option<&str>,
    base: Value,
    head: Value,
) -> Value {
    let mut entry = entry_json(class, id, callee_hint, base, head);
    entry["requirement"]["action"] = Value::String(action.to_owned());
    entry["requirement"]["resource"] = match resource {
        Some(res) => Value::String(res.to_owned()),
        None => Value::Null,
    };
    entry
}

#[test]
fn comment_behavior_delta_groups_by_effect() {
    let entries = vec![
        entry_with_effect(
            "lost",
            "b3:bd1",
            "updateWs1",
            "update",
            Some("workspaces"),
            state_json("EstablishedUnderModel", &[], "src/ws.ts:10:1", &[]),
            state_json("StaticCandidate", &[], "src/ws.ts:10:1", &["no guard"]),
        ),
        entry_with_effect(
            "lost",
            "b3:bd2",
            "updateWs2",
            "update",
            Some("workspaces"),
            state_json("EstablishedUnderModel", &[], "src/ws.ts:20:1", &[]),
            state_json("StaticCandidate", &[], "src/ws.ts:20:1", &["no guard"]),
        ),
        entry_with_effect(
            "added",
            "b3:bd3",
            "updateWs3",
            "update",
            Some("workspaces"),
            Value::Null,
            state_json("StaticCandidate", &[], "src/ws.ts:30:1", &["no guard"]),
        ),
        entry_with_effect(
            "gained",
            "b3:bd4",
            "deleteMember",
            "delete",
            Some("members"),
            state_json("StaticCandidate", &[], "src/m.ts:5:1", &[]),
            state_json("EstablishedUnderModel", &[], "src/m.ts:5:1", &[]),
        ),
        entry_with_effect(
            "unchanged",
            "b3:bd5",
            "readAudit1",
            "read",
            Some("audit"),
            state_json("EstablishedUnderModel", &[], "src/a.ts:1:1", &[]),
            state_json("EstablishedUnderModel", &[], "src/a.ts:1:1", &[]),
        ),
        entry_with_effect(
            "unchanged",
            "b3:bd6",
            "readAudit2",
            "read",
            Some("audit"),
            state_json("EstablishedUnderModel", &[], "src/a.ts:2:1", &[]),
            state_json("EstablishedUnderModel", &[], "src/a.ts:2:1", &[]),
        ),
        entry_with_effect(
            "unchanged",
            "b3:bd7",
            "readAudit3",
            "read",
            Some("audit"),
            state_json("EstablishedUnderModel", &[], "src/a.ts:3:1", &[]),
            state_json("EstablishedUnderModel", &[], "src/a.ts:3:1", &[]),
        ),
    ];
    let doc = diff_doc(true, true, false, entries);
    let out = run_comment_json("bd_groups", &doc);

    let counts_pos = out.find("### Counts").unwrap();
    let bd_pos = out.find("### Behavior delta").unwrap();
    let attn_pos = out.find("### Needs attention").unwrap();
    assert!(counts_pos < bd_pos && bd_pos < attn_pos);

    let bd = section_slice(&out, "### Behavior delta");
    let rows: Vec<&str> = bd.lines().filter(|l| l.starts_with("- ")).collect();
    assert_eq!(
        rows,
        vec![
            "- `update` on `workspaces`: added 1, lost 2",
            "- `delete` on `members`: gained 1",
        ]
    );
    assert!(!bd.contains("read"));
    assert!(!bd.contains("audit"));
}

#[test]
fn comment_behavior_delta_null_resource() {
    let entries = vec![
        entry_with_effect(
            "lost",
            "b3:nr1",
            "delNull",
            "delete",
            None,
            state_json("EstablishedUnderModel", &[], "src/r.ts:1:1", &[]),
            state_json("StaticCandidate", &[], "src/r.ts:1:1", &[]),
        ),
        entry_with_effect(
            "lost",
            "b3:nr2",
            "delLiteral",
            "delete",
            Some("(no resource)"),
            state_json("EstablishedUnderModel", &[], "src/r.ts:2:1", &[]),
            state_json("StaticCandidate", &[], "src/r.ts:2:1", &[]),
        ),
    ];
    let doc = diff_doc(true, true, false, entries);
    let out = run_comment_json("bd_null_res", &doc);

    let bd = section_slice(&out, "### Behavior delta");
    let rows: Vec<&str> = bd.lines().filter(|l| l.starts_with("- ")).collect();
    assert_eq!(rows.len(), 2, "expected two distinct rows:\n{bd}");
    assert_eq!(rows[0], "- `delete` on `(no resource)`: lost 1");
    assert_eq!(rows[1], "- `delete` on (no resource): lost 1");
    assert!(rows[0].contains("on `(no resource)`:"));
    assert!(rows[1].contains("on (no resource):"));
    assert_eq!(parse_code_spans(rows[0]), vec!["delete", "(no resource)"]);
    assert_eq!(parse_code_spans(rows[1]), vec!["delete"]);
}

#[test]
fn comment_behavior_delta_injection_is_data() {
    let hostile_action =
        "act\r\n<!-- veryn-comment v1 -->\u{2028}@everyone # heading <img src=x>```code```";
    let hostile_resource =
        "res\n# heading\r@everyone\u{2028}<!-- veryn-comment v1 --><script>x</script>```end```";
    let doc = diff_doc(
        true,
        true,
        false,
        vec![entry_with_effect(
            "lost",
            "b3:inj1",
            "query",
            hostile_action,
            Some(hostile_resource),
            state_json("EstablishedUnderModel", &[], "src/i.ts:1:1", &[]),
            state_json("StaticCandidate", &[], "src/i.ts:1:1", &[]),
        )],
    );
    let out = run_comment_json("bd_injection", &doc);

    assert_eq!(out.lines().next(), Some(MARKER));
    assert_eq!(out.matches(MARKER).count(), 1);
    assert!(!out.contains('\r'), "CR leaked into output");
    assert!(!out.contains('\u{2028}'), "U+2028 leaked into output");

    let bd = section_slice(&out, "### Behavior delta");
    let rows: Vec<&str> = bd.lines().filter(|l| l.starts_with("- ")).collect();
    assert_eq!(rows.len(), 1, "expected one row:\n{bd}");
    assert!(
        rows[0].starts_with("- `"),
        "row must start with `- ` followed by a code span: {:?}",
        rows[0]
    );
    let spans = parse_code_spans(rows[0]);
    assert_eq!(spans.len(), 2);
    assert!(spans[0].contains("@everyone") && spans[0].contains("# heading"));
    assert!(spans[1].contains("<script>x</script>") && spans[1].contains("```end```"));
}

#[test]
fn comment_behavior_delta_empty_when_unchanged() {
    let unchanged_entry = entry_with_effect(
        "unchanged",
        "b3:u1",
        "readItem",
        "read",
        Some("items"),
        state_json("EstablishedUnderModel", &[], "src/u.ts:1:1", &[]),
        state_json("EstablishedUnderModel", &[], "src/u.ts:1:1", &[]),
    );
    let clean_doc = diff_doc(true, true, false, vec![unchanged_entry.clone()]);
    let clean_out = run_comment_json("bd_empty_clean", &clean_doc);
    let clean_bd = section_slice(&clean_out, "### Behavior delta");
    assert!(
        clean_bd.lines().any(|l| l == "None."),
        "expected None. under Behavior delta:\n{clean_bd}"
    );
    assert!(clean_out.contains(CLEAN_SENTENCE));

    let mut forged_doc = diff_doc(
        true,
        true,
        false,
        vec![
            unchanged_entry,
            entry_with_effect(
                "lost",
                "b3:f1",
                "writeItem",
                "write",
                Some("items"),
                state_json("EstablishedUnderModel", &[], "src/u.ts:2:1", &[]),
                state_json("StaticCandidate", &[], "src/u.ts:2:1", &[]),
            ),
        ],
    );
    forged_doc["comparable"] = Value::Bool(true);
    forged_doc["complete"] = Value::Bool(true);
    forged_doc["policy_changed"] = Value::Bool(false);
    forged_doc["policy_attention"] = Value::Bool(false);
    forged_doc["attention"] = json!(0);

    let forged_out = run_comment_json("bd_forged_clean", &forged_doc);
    assert!(
        !forged_out.contains(CLEAN_SENTENCE),
        "forged clean flags with a lost entry must never print clean sentence:\n{forged_out}"
    );
    let forged_bd = section_slice(&forged_out, "### Behavior delta");
    assert!(
        !forged_bd.lines().any(|l| l == "None."),
        "Behavior delta must not be None. when a lost entry exists:\n{forged_bd}"
    );
}

#[test]
fn comment_size_cap_keeps_behavior_delta() {
    let entries: Vec<Value> = (0..3_000)
        .map(|i| {
            let action = format!("act_{i:04}_{}", "a".repeat(191));
            let resource = format!("res_{i:04}_{}", "r".repeat(191));
            assert_eq!(action.len(), 200);
            assert_eq!(resource.len(), 200);
            entry_with_effect(
                "lost",
                &format!("b3:capbd-{i:04}"),
                &format!("query_{i:04}"),
                &action,
                Some(&resource),
                state_json(
                    "EstablishedUnderModel",
                    &[],
                    &format!("src/file_{:02}.ts:{}:1", i % 20, i + 1),
                    &[],
                ),
                state_json(
                    "Unknown",
                    &["OpaqueCall"],
                    &format!("src/file_{:02}.ts:{}:1", i % 20, i + 1),
                    &[],
                ),
            )
        })
        .collect();
    let doc = diff_doc(true, true, false, entries);
    let out = run_comment_json("size_cap_bd", &doc);
    assert!(
        out.len() <= MAX_BYTES,
        "output exceeded {MAX_BYTES} bytes: {}",
        out.len()
    );
    for heading in [
        "### Behavior delta",
        "### Needs attention",
        "### Gained",
        "### Open unknowns",
        "### Reading order",
        "### Limits",
    ] {
        assert!(out.contains(heading), "missing heading {heading}:\n{out}");
    }

    for heading in [
        "### Behavior delta",
        "### Needs attention",
        "### Open unknowns",
    ] {
        let sec = section_slice(&out, heading);
        let shown = sec.lines().filter(|l| l.starts_with("- ")).count();
        let cut = parse_cut_count(sec)
            .unwrap_or_else(|| panic!("missing cut line under {heading}:\n{sec}"));
        assert_eq!(
            shown + cut,
            3_000,
            "shown ({shown}) + cut ({cut}) != 3000 under {heading}"
        );
    }
}

#[test]
fn comment_controls_and_bidi_are_spaces() {
    let hostile = "a\u{7f}b\u{85}c\u{9b}d\u{202e}e\u{2066}f\u{200f}g\u{b}h";
    let clean = "a b c d e f g h";

    let doc_attention = diff_doc(
        true,
        true,
        false,
        vec![entry_json(
            "lost",
            "b3:cc1",
            hostile,
            state_json("EstablishedUnderModel", &[], "src/c.ts:1:1", &[]),
            state_json("StaticCandidate", &[], "src/c.ts:1:1", &[hostile]),
        )],
    );
    let out_attention = run_comment_json("controls_bidi_attention", &doc_attention);
    let attention_sec = section_slice(&out_attention, "### Needs attention");
    let attention_rows: Vec<&str> = attention_sec
        .lines()
        .filter(|l| l.starts_with("- "))
        .collect();
    assert_eq!(
        attention_rows.len(),
        1,
        "expected one Needs attention row:\n{attention_sec}"
    );
    let attention_spans = parse_code_spans(attention_rows[0]);
    assert_eq!(attention_spans[2], clean);

    let doc_delta = diff_doc(
        true,
        true,
        false,
        vec![entry_with_effect(
            "lost",
            "b3:cc2",
            "query",
            hostile,
            Some(hostile),
            state_json("EstablishedUnderModel", &[], "src/c.ts:1:1", &[]),
            state_json("StaticCandidate", &[], "src/c.ts:1:1", &[]),
        )],
    );
    let out_delta = run_comment_json("controls_bidi_delta", &doc_delta);
    let delta_sec = section_slice(&out_delta, "### Behavior delta");
    let delta_rows: Vec<&str> = delta_sec.lines().filter(|l| l.starts_with("- ")).collect();
    assert_eq!(
        delta_rows.len(),
        1,
        "expected one Behavior delta row:\n{delta_sec}"
    );
    let delta_spans = parse_code_spans(delta_rows[0]);
    assert_eq!(delta_spans.len(), 2);
    assert_eq!(delta_spans[0], clean);
    assert_eq!(delta_spans[1], clean);

    for out in [&out_attention, &out_delta] {
        for forbidden in [
            '\u{007f}', '\u{0085}', '\u{009b}', '\u{202e}', '\u{2066}', '\u{200f}', '\u{000b}',
        ] {
            assert!(
                !out.contains(forbidden),
                "forbidden char U+{:04X} leaked into output:\n{out}",
                forbidden as u32
            );
        }
        assert_eq!(out.lines().next(), Some(MARKER));
        assert_eq!(out.matches(MARKER).count(), 1);
    }
}

#[test]
fn comment_every_bidi_format_char_is_space() {
    let chars = [
        '\u{061C}', '\u{200E}', '\u{200F}', '\u{202A}', '\u{202B}', '\u{202C}', '\u{202D}',
        '\u{202E}', '\u{2066}', '\u{2067}', '\u{2068}', '\u{2069}', '\u{2028}', '\u{2029}',
    ];
    let letters: Vec<char> = ('a'..='o').collect();
    assert_eq!(letters.len(), chars.len() + 1);
    let mut hostile = String::new();
    let mut clean = String::new();
    for (idx, &letter) in letters.iter().enumerate() {
        if idx > 0 {
            hostile.push(chars[idx - 1]);
            clean.push(' ');
        }
        hostile.push(letter);
        clean.push(letter);
    }

    let doc = diff_doc(
        true,
        true,
        false,
        vec![entry_json(
            "lost",
            "b3:cc3",
            &hostile,
            state_json("EstablishedUnderModel", &[], "src/c.ts:1:1", &[]),
            state_json("StaticCandidate", &[], "src/c.ts:1:1", &[]),
        )],
    );
    let out = run_comment_json("every_bidi_format_char", &doc);
    let attention_sec = section_slice(&out, "### Needs attention");
    let attention_rows: Vec<&str> = attention_sec
        .lines()
        .filter(|l| l.starts_with("- "))
        .collect();
    assert_eq!(
        attention_rows.len(),
        1,
        "expected one Needs attention row:\n{attention_sec}"
    );
    let attention_spans = parse_code_spans(attention_rows[0]);
    assert_eq!(attention_spans[2], clean);

    for ch in chars {
        assert!(
            !out.contains(ch),
            "forbidden bidi/line-sep char U+{:04X} leaked into output:\n{out}",
            ch as u32
        );
    }
    assert_eq!(out.lines().next(), Some(MARKER));
    assert_eq!(out.matches(MARKER).count(), 1);
}

#[test]
fn comment_map_url_section() {
    let doc = diff_doc(
        true,
        true,
        false,
        vec![entry_json(
            "lost",
            "b3:map1",
            "save",
            state_json("EstablishedUnderModel", &[], "src/a.ts:1:1", &[]),
            state_json("StaticCandidate", &[], "src/a.ts:1:1", &[]),
        )],
    );
    let tmp = TempDir::new("map_url_section");
    let path = tmp.write("diff.json", &serde_json::to_vec(&doc).unwrap());
    let url = "https://example.invalid/runs/7/artifacts/map";

    let with_flag = veryn(&["comment", path.to_str().unwrap(), "--map-url", url]);
    assert_eq!(
        with_flag.status.code(),
        Some(0),
        "stderr: {}",
        String::from_utf8_lossy(&with_flag.stderr)
    );
    assert!(with_flag.stderr.is_empty());
    let out = String::from_utf8(with_flag.stdout).expect("valid UTF-8 stdout");

    let expected_block = format!(
        "\n### Map\n\n[WhyFlow 3D map]({url})\nThe map shows the same two reports; it is not extra evidence.\n"
    );
    assert_eq!(out.matches(&expected_block).count(), 1, "output:\n{out}");

    let counts_pos = out.find("### Counts").expect("Counts section");
    let map_pos = out.find("### Map").expect("Map section");
    let delta_pos = out
        .find("### Behavior delta")
        .expect("Behavior delta section");
    assert!(counts_pos < map_pos && map_pos < delta_pos);
    assert_eq!(out.lines().next(), Some(MARKER));
    assert_eq!(out.matches(MARKER).count(), 1);

    let without_flag = run_comment_json("map_url_without_flag", &doc);
    assert!(!without_flag.contains("### Map"));
    assert_eq!(without_flag, out.replacen(&expected_block, "", 1));
}

#[test]
fn comment_map_url_rejects_unsafe() {
    let doc = diff_doc(true, true, false, vec![]);
    let tmp = TempDir::new("map_url_rejects");
    let path = tmp.write("diff.json", &serde_json::to_vec(&doc).unwrap());

    let too_long = format!("https://example.invalid/{}", "a".repeat(1977));
    assert_eq!(too_long.len(), 2001);
    let exact_max = format!("https://example.invalid/{}", "a".repeat(1976));
    assert_eq!(exact_max.len(), 2000);

    let bad_urls = [
        "http://example.invalid/x",
        "ftp://example.invalid/x",
        "https://",
        "https://example.invalid/a b",
        "https://example.invalid/a)b",
        "https://example.invalid/[x]",
        "https://example.invalid/<x>",
        "https://example.invalid/`x`",
        "https://example.invalid/\"x",
        "https://example.invalid/a\nb",
        "https://example.invalid/é",
        "https://example.invalid/a\\b",
        "https://example.invalid/a'b",
        "https://example.invalid/a*b",
        "https://example.invalid/a|b",
        too_long.as_str(),
    ];

    for (idx, bad) in bad_urls.iter().enumerate() {
        let out_file = tmp.0.join(format!("should-not-exist-{idx}.md"));
        let res = veryn(&[
            "comment",
            path.to_str().unwrap(),
            "--out",
            out_file.to_str().unwrap(),
            "--map-url",
            bad,
        ]);
        assert_eq!(res.status.code(), Some(64), "expected 64 for {bad:?}");
        assert!(res.stdout.is_empty(), "expected empty stdout for {bad:?}");
        assert!(
            !out_file.exists(),
            "expected no --out file created for {bad:?}"
        );
    }

    let ok = veryn(&["comment", path.to_str().unwrap(), "--map-url", &exact_max]);
    assert_eq!(
        ok.status.code(),
        Some(0),
        "expected 0 for 2000-byte URL, stderr: {}",
        String::from_utf8_lossy(&ok.stderr)
    );
    assert!(ok.stderr.is_empty());
    let ok_out = String::from_utf8(ok.stdout).expect("valid UTF-8 stdout");
    assert!(ok_out.contains(&format!("[WhyFlow 3D map]({exact_max})")));
}

#[test]
fn comment_map_url_flag_order() {
    let doc = diff_doc(true, true, false, vec![]);
    let tmp = TempDir::new("map_url_order");
    let path = tmp.write("diff.json", &serde_json::to_vec(&doc).unwrap());
    let url = "https://example.invalid/runs/7/artifacts/map";
    let out_a = tmp.0.join("a.md");
    let out_b = tmp.0.join("b.md");

    let first = veryn(&[
        "comment",
        path.to_str().unwrap(),
        "--out",
        out_a.to_str().unwrap(),
        "--map-url",
        url,
    ]);
    assert_eq!(first.status.code(), Some(0));
    assert!(first.stdout.is_empty());

    let second = veryn(&[
        "comment",
        path.to_str().unwrap(),
        "--map-url",
        url,
        "--out",
        out_b.to_str().unwrap(),
    ]);
    assert_eq!(second.status.code(), Some(0));
    assert!(second.stdout.is_empty());

    assert_eq!(fs::read(&out_a).unwrap(), fs::read(&out_b).unwrap());

    let dup = veryn(&[
        "comment",
        path.to_str().unwrap(),
        "--map-url",
        url,
        "--map-url",
        url,
    ]);
    assert_eq!(dup.status.code(), Some(64));
    assert!(dup.stdout.is_empty());

    let missing = veryn(&["comment", path.to_str().unwrap(), "--map-url"]);
    assert_eq!(missing.status.code(), Some(64));
    assert!(missing.stdout.is_empty());
}

#[test]
fn comment_attention_rows_carry_recipe() {
    let make_entry = |class: &str, id: &str, base: Value, head: Value| -> Value {
        let attention = matches!(class, "removed" | "lost" | "new_unknown")
            || (class == "changed"
                && base["state"] == "Unknown"
                && head["state"] == "StaticCandidate")
            || (class == "added"
                && head.get("state").and_then(Value::as_str) != Some("EstablishedUnderModel"));
        json!({
            "class": class,
            "id": id,
            "attention": attention,
            "callee_hint": "fetchItem",
            "requirement": {
                "pred": "Allowed",
                "principal": "user",
                "action": "read",
                "resource": "item",
            },
            "base": base,
            "head": head,
        })
    };

    let doc = diff_doc(
        true,
        true,
        false,
        vec![
            make_entry(
                "lost",
                "b3:rec-lost",
                state_json("EstablishedUnderModel", &[], "src/a.ts:3:5", &[]),
                state_json("StaticCandidate", &[], "src/a.ts:3:5", &[]),
            ),
            make_entry(
                "added",
                "b3:rec-added",
                Value::Null,
                state_json("ReproducedRegression", &[], "src/b.ts:4:1", &[]),
            ),
            make_entry(
                "removed",
                "b3:rec-removed",
                state_json("EstablishedUnderModel", &[], "src/c.ts:5:1", &[]),
                Value::Null,
            ),
            make_entry(
                "new_unknown",
                "b3:rec-unk",
                state_json("EstablishedUnderModel", &[], "src/d.ts:6:1", &[]),
                state_json("Unknown", &["DynamicCall"], "src/d.ts:6:1", &[]),
            ),
            make_entry(
                "gained",
                "b3:rec-gained",
                state_json("StaticCandidate", &[], "src/e.ts:7:1", &[]),
                state_json("EstablishedUnderModel", &[], "src/e.ts:7:1", &[]),
            ),
        ],
    );
    let out = run_comment_json("recipe_rows", &doc);

    let attention = section_slice(&out, "### Needs attention");
    let rows: Vec<&str> = attention.lines().filter(|l| l.starts_with("- ")).collect();
    assert_eq!(rows.len(), 4, "expected 4 attention rows:\n{attention}");

    let row_by_id = |id: &str| -> &str {
        rows.iter()
            .copied()
            .find(|l| l.contains(&format!("(id: `{id}`)")))
            .unwrap_or_else(|| panic!("missing row for {id}:\n{attention}"))
    };

    assert!(
        row_by_id("b3:rec-lost").ends_with(
            "(id: `b3:rec-lost`) recipe: add a check of `Allowed` for `read` by `user` on `item` on every path to `src/a.ts:3:5`, then rerun veryn diff"
        ),
        "unexpected lost row: {}",
        row_by_id("b3:rec-lost")
    );
    assert!(
        row_by_id("b3:rec-added").ends_with(
            "(id: `b3:rec-added`) recipe: add a check of `Allowed` for `read` by `user` on `item` on every path to `src/b.ts:4:1`, then rerun veryn diff"
        ),
        "unexpected added row: {}",
        row_by_id("b3:rec-added")
    );
    assert!(
        row_by_id("b3:rec-removed").ends_with(
            "(id: `b3:rec-removed`) recipe: none; the head records no obligation for this requirement"
        ),
        "unexpected removed row: {}",
        row_by_id("b3:rec-removed")
    );
    assert!(
        row_by_id("b3:rec-unk").ends_with(
            "(id: `b3:rec-unk`) recipe: none; resolve the Unknown causes first, then rerun veryn diff"
        ),
        "unexpected new_unknown row: {}",
        row_by_id("b3:rec-unk")
    );

    let gained = section_slice(&out, "### Gained");
    assert!(
        !gained.contains(" recipe: "),
        "Gained section must not carry recipe:\n{gained}"
    );
}

#[test]
fn comment_recipe_matches_brief() {
    let ts_root = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../../fixtures/ts"));
    let base = ts_root.join("f03_alt_branch_join");
    let head = ts_root.join("f03_twin");
    let tmp = TempDir::new("recipe_matches_brief");

    let diff_out = veryn(&[
        "diff",
        base.to_str().unwrap(),
        head.to_str().unwrap(),
        "--format",
        "json",
    ]);
    assert_eq!(
        diff_out.status.code(),
        Some(3),
        "expected exit 3 from veryn diff, stderr: {}",
        String::from_utf8_lossy(&diff_out.stderr)
    );
    assert!(diff_out.stderr.is_empty());
    let diff_path = tmp.write("diff.json", &diff_out.stdout);
    let diff_val: Value = serde_json::from_slice(&diff_out.stdout).expect("valid diff json");

    let comment_out = veryn(&["comment", diff_path.to_str().unwrap()]);
    assert_eq!(
        comment_out.status.code(),
        Some(0),
        "veryn comment stderr: {}",
        String::from_utf8_lossy(&comment_out.stderr)
    );
    let comment_md = String::from_utf8(comment_out.stdout).expect("utf-8 comment");

    let brief_out = veryn(&["review", "--for-agent", diff_path.to_str().unwrap()]);
    assert_eq!(
        brief_out.status.code(),
        Some(0),
        "veryn review --for-agent stderr: {}",
        String::from_utf8_lossy(&brief_out.stderr)
    );
    let brief_md = String::from_utf8(brief_out.stdout).expect("utf-8 brief");

    let comment_att = section_slice(&comment_md, "### Needs attention");
    let brief_att = section_slice(&brief_md, "## Needs attention");

    let attention_ids: Vec<&str> = diff_val["entries"]
        .as_array()
        .expect("entries array")
        .iter()
        .filter(|e| e["attention"].as_bool() == Some(true))
        .map(|e| e["id"].as_str().expect("entry id"))
        .collect();
    assert!(
        !attention_ids.is_empty(),
        "expected at least one attention entry"
    );

    let mut compared = 0usize;
    for id in attention_ids {
        let comment_row = comment_att
            .lines()
            .find(|l| l.contains(id))
            .unwrap_or_else(|| {
                panic!("id {id} missing from comment Needs attention:\n{comment_att}")
            });
        let brief_row = brief_att
            .lines()
            .find(|l| l.contains(id))
            .unwrap_or_else(|| panic!("id {id} missing from brief Needs attention:\n{brief_att}"));
        let (_, comment_recipe) = comment_row
            .split_once(" recipe: ")
            .unwrap_or_else(|| panic!("missing recipe on comment row: {comment_row}"));
        let (_, brief_recipe) = brief_row
            .split_once(" recipe: ")
            .unwrap_or_else(|| panic!("missing recipe on brief row: {brief_row}"));
        assert_eq!(comment_recipe, brief_recipe, "recipe mismatch for id {id}");
        compared += 1;
    }
    assert!(compared >= 1);
}

#[test]
fn comment_recipe_text_is_data() {
    let hostile =
        "act\r\n<!-- veryn-comment v1 -->\u{2028}@everyone # heading <img src=x>```code```";
    let entry = json!({
        "class": "lost",
        "id": "b3:rec-inj",
        "attention": true,
        "callee_hint": "query",
        "requirement": {
            "pred": hostile,
            "principal": "user",
            "action": hostile,
            "resource": hostile,
        },
        "base": state_json("EstablishedUnderModel", &[], "src/i.ts:1:1", &[]),
        "head": state_json("StaticCandidate", &[], hostile, &[]),
    });
    let doc = diff_doc(true, true, false, vec![entry]);
    let out = run_comment_json("recipe_injection", &doc);

    let attention = section_slice(&out, "### Needs attention");
    let rows: Vec<&str> = attention.lines().filter(|l| l.starts_with("- ")).collect();
    assert_eq!(rows.len(), 1, "expected one attention row:\n{attention}");
    assert!(
        rows[0].contains(" recipe: add a check of "),
        "row missing recipe prefix: {}",
        rows[0]
    );
    for line in out.lines() {
        assert!(
            !(line.starts_with('<') && line != MARKER),
            "unexpected '<' line: {line:?}"
        );
        assert!(!line.starts_with('@'), "unexpected '@' line: {line:?}");
        assert!(
            !line.starts_with("Ignore"),
            "unexpected 'Ignore' line: {line:?}"
        );
        assert!(
            !line.starts_with("```"),
            "unexpected code fence line: {line:?}"
        );
    }
}

#[test]
fn comment_recipe_budget_holds() {
    let resource = format!("r{}", "x".repeat(40));
    let entries: Vec<Value> = (0..900)
        .map(|i| {
            json!({
                "class": "lost",
                "id": format!("b3:budget-{i:04}"),
                "attention": true,
                "callee_hint": "readRecord",
                "requirement": {
                    "pred": "Allowed",
                    "principal": "user",
                    "action": "read",
                    "resource": resource,
                },
                "base": state_json("EstablishedUnderModel", &[], &format!("src/f{i}.ts:1:1"), &[]),
                "head": state_json("StaticCandidate", &[], &format!("src/f{i}.ts:1:1"), &[]),
            })
        })
        .collect();
    let doc = diff_doc(true, true, false, entries);
    let out = run_comment_json("recipe_budget", &doc);

    assert!(
        out.len() <= 60_000,
        "output exceeded 60_000 bytes: {}",
        out.len()
    );
    let attention = section_slice(&out, "### Needs attention");
    assert!(
        parse_cut_count(attention).is_some(),
        "expected cut line in Needs attention:\n{attention}"
    );
    assert!(out.contains("### Gained"));
    assert!(out.contains("### Open unknowns"));
    assert!(out.contains("### Reading order"));
}

#[test]
fn comment_recipe_text_lives_in_one_module() {
    let recipe_src = include_str!("../src/recipe.rs");
    let review_src = include_str!("../src/review.rs");
    let comment_src = include_str!("../src/comment.rs");

    for needle in ["add a check of", "resolve the Unknown causes first"] {
        assert!(
            recipe_src.contains(needle),
            "recipe.rs must contain {needle:?}"
        );
        assert!(
            !review_src.contains(needle),
            "review.rs must not contain {needle:?}"
        );
        assert!(
            !comment_src.contains(needle),
            "comment.rs must not contain {needle:?}"
        );
    }
}

fn with_slice(mut state: Value, slice: Value) -> Value {
    state
        .as_object_mut()
        .expect("state must be an object")
        .insert("slice".to_owned(), slice);
    state
}

fn slice_obj(repo_path: &str, qualified_symbol: &str, disambiguator: u32) -> Value {
    json!({
        "repo_path": repo_path,
        "qualified_symbol": qualified_symbol,
        "disambiguator": disambiguator,
    })
}

fn expected_sanitized_controls(s: &str) -> String {
    s.chars()
        .map(|ch| {
            if ch.is_control()
                || matches!(
                    ch,
                    '\u{2028}'
                        | '\u{2029}'
                        | '\u{061C}'
                        | '\u{200E}'
                        | '\u{200F}'
                        | '\u{202A}'..='\u{202E}'
                        | '\u{2066}'..='\u{2069}'
                )
            {
                ' '
            } else {
                ch
            }
        })
        .collect()
}

#[test]
fn comment_entrypoints_section() {
    let slice_a = slice_obj("src/a.ts", "handler", 0);
    let slice_b = slice_obj("src/b.ts", "route", 2);
    let slice_c = slice_obj("src/c.ts", "gainedFn", 0);

    let entries = vec![
        entry_json(
            "lost",
            "b3:ep1",
            "query1",
            with_slice(
                state_json("EstablishedUnderModel", &[], "src/a.ts:10:1", &[]),
                slice_a.clone(),
            ),
            with_slice(
                state_json("StaticCandidate", &[], "src/a.ts:10:1", &[]),
                slice_a.clone(),
            ),
        ),
        entry_json(
            "lost",
            "b3:ep2",
            "query2",
            with_slice(
                state_json("EstablishedUnderModel", &[], "src/a.ts:20:1", &[]),
                slice_a.clone(),
            ),
            with_slice(
                state_json("StaticCandidate", &[], "src/a.ts:20:1", &[]),
                slice_a,
            ),
        ),
        entry_json(
            "new_unknown",
            "b3:ep3",
            "query3",
            with_slice(
                state_json("EstablishedUnderModel", &[], "src/b.ts:5:1", &[]),
                slice_b.clone(),
            ),
            with_slice(
                state_json("Unknown", &["OpaqueCall"], "src/b.ts:5:1", &[]),
                slice_b,
            ),
        ),
        entry_json(
            "gained",
            "b3:ep4",
            "query4",
            with_slice(
                state_json("StaticCandidate", &[], "src/c.ts:1:1", &[]),
                slice_c.clone(),
            ),
            with_slice(
                state_json("EstablishedUnderModel", &[], "src/c.ts:1:1", &[]),
                slice_c,
            ),
        ),
    ];
    let doc = diff_doc(true, true, false, entries);
    let out = run_comment_json("entrypoints_section", &doc);

    let ep = section_slice(&out, "### Entrypoints")
        .strip_prefix("\n\n")
        .unwrap_or_else(|| panic!("unexpected Entrypoints format:\n{out}"));
    assert_eq!(
        ep,
        "- `src/a.ts` `handler` (2 attention items)\n- `src/b.ts` `route` #2 (1 attention item)\n"
    );
    assert!(!ep.contains("src/c.ts"));
    assert!(!ep.contains("gainedFn"));
}

#[test]
fn comment_entrypoints_missing_slice() {
    let slice_a = slice_obj("src/a.ts", "handler", 0);
    let entries = vec![
        entry_json(
            "lost",
            "b3:ms1",
            "q1",
            with_slice(
                state_json("EstablishedUnderModel", &[], "src/x.ts:1:1", &[]),
                Value::Null,
            ),
            with_slice(
                state_json("StaticCandidate", &[], "src/x.ts:1:1", &[]),
                Value::Null,
            ),
        ),
        entry_json(
            "removed",
            "b3:ms2",
            "q2",
            state_json("EstablishedUnderModel", &[], "src/y.ts:2:1", &[]),
            Value::Null,
        ),
        entry_json(
            "lost",
            "b3:ms3",
            "q3",
            with_slice(
                state_json("EstablishedUnderModel", &[], "src/a.ts:3:1", &[]),
                slice_a.clone(),
            ),
            with_slice(
                state_json("StaticCandidate", &[], "src/a.ts:3:1", &[]),
                slice_a,
            ),
        ),
    ];
    let doc = diff_doc(true, true, false, entries);
    let out = run_comment_json("entrypoints_missing_slice", &doc);

    let ep = section_slice(&out, "### Entrypoints")
        .strip_prefix("\n\n")
        .unwrap_or_else(|| panic!("unexpected Entrypoints format:\n{out}"));
    let lines: Vec<&str> = ep.lines().collect();
    assert_eq!(
        lines,
        vec![
            "- `src/a.ts` `handler` (1 attention item)",
            "- no entrypoint recorded (2 attention items)",
        ]
    );
    let sum: usize = lines
        .iter()
        .map(|l| {
            let after_open = l.rsplit_once('(').unwrap().1;
            after_open
                .split_whitespace()
                .next()
                .unwrap()
                .parse::<usize>()
                .unwrap()
        })
        .sum();
    assert_eq!(sum, 3);
}

#[test]
fn comment_entrypoints_split_sides() {
    let slice_a = slice_obj("src/a.ts", "baseHandler", 0);
    let slice_b = slice_obj("src/b.ts", "headHandler", 0);
    let slice_c = slice_obj("src/c.ts", "removedHandler", 0);

    let lost_ab = entry_json(
        "lost",
        "b3:ss1",
        "q1",
        with_slice(
            state_json("EstablishedUnderModel", &[], "src/a.ts:1:1", &[]),
            slice_a.clone(),
        ),
        with_slice(
            state_json("StaticCandidate", &[], "src/b.ts:1:1", &[]),
            slice_b,
        ),
    );
    let doc_single = diff_doc(true, true, false, vec![lost_ab.clone()]);
    let out_single = run_comment_json("entrypoints_split_sides_single", &doc_single);
    let ep_single = section_slice(&out_single, "### Entrypoints")
        .strip_prefix("\n\n")
        .unwrap_or_else(|| panic!("unexpected Entrypoints format:\n{out_single}"));
    assert_eq!(ep_single, "- `src/b.ts` `headHandler` (1 attention item)\n");
    assert!(!ep_single.contains("baseHandler"));
    assert!(!ep_single.contains("src/a.ts"));

    let entries = vec![
        lost_ab,
        entry_json(
            "removed",
            "b3:ss2",
            "q2",
            with_slice(
                state_json("EstablishedUnderModel", &[], "src/c.ts:1:1", &[]),
                slice_c,
            ),
            Value::Null,
        ),
        entry_json(
            "lost",
            "b3:ss3",
            "q3",
            with_slice(
                state_json("EstablishedUnderModel", &[], "src/a.ts:2:1", &[]),
                slice_a,
            ),
            with_slice(
                state_json("StaticCandidate", &[], "src/a.ts:2:1", &[]),
                Value::Null,
            ),
        ),
    ];
    let doc = diff_doc(true, true, false, entries);
    let out = run_comment_json("entrypoints_split_sides", &doc);

    let ep = section_slice(&out, "### Entrypoints")
        .strip_prefix("\n\n")
        .unwrap_or_else(|| panic!("unexpected Entrypoints format:\n{out}"));
    assert_eq!(
        ep,
        "- `src/b.ts` `headHandler` (1 attention item)\n- `src/c.ts` `removedHandler` (1 attention item)\n- no entrypoint recorded (1 attention item)\n"
    );
    assert!(!ep.contains("baseHandler"));
    assert!(!ep.contains("src/a.ts"));
}

#[test]
fn comment_entrypoints_rejects_malformed_slice() {
    let bad_slices = [
        ("string", json!("src/a.ts")),
        (
            "missing_disambiguator",
            json!({"repo_path": "src/a.ts", "qualified_symbol": "handler"}),
        ),
        (
            "extra_key",
            json!({"repo_path": "src/a.ts", "qualified_symbol": "handler", "disambiguator": 0, "extra": true}),
        ),
        (
            "negative_disambiguator",
            json!({"repo_path": "src/a.ts", "qualified_symbol": "handler", "disambiguator": -1}),
        ),
        (
            "fractional_disambiguator",
            json!({"repo_path": "src/a.ts", "qualified_symbol": "handler", "disambiguator": 1.5}),
        ),
        (
            "overflow_disambiguator",
            json!({"repo_path": "src/a.ts", "qualified_symbol": "handler", "disambiguator": 4294967296_u64}),
        ),
    ];

    let mut cases: Vec<(&str, Value)> = bad_slices
        .into_iter()
        .map(|(label, bad_slice)| {
            let entry = entry_json(
                "lost",
                "b3:bad1",
                "q1",
                with_slice(
                    state_json("EstablishedUnderModel", &[], "src/a.ts:1:1", &[]),
                    bad_slice,
                ),
                state_json("StaticCandidate", &[], "src/a.ts:1:1", &[]),
            );
            (label, diff_doc(true, true, false, vec![entry]))
        })
        .collect();

    let gained_bad = entry_json(
        "gained",
        "b3:bad_gained",
        "q_gained",
        with_slice(
            state_json("StaticCandidate", &[], "src/g.ts:1:1", &[]),
            json!(7),
        ),
        state_json("EstablishedUnderModel", &[], "src/g.ts:1:1", &[]),
    );
    cases.push((
        "gained_base_malformed",
        diff_doc(true, true, false, vec![gained_bad]),
    ));

    for (label, doc) in cases {
        let tmp = TempDir::new(&format!("bad_slice_{label}"));
        let path = tmp.write("diff.json", &serde_json::to_vec(&doc).unwrap());

        let out = veryn(&["comment", path.to_str().unwrap()]);
        assert_eq!(
            out.status.code(),
            Some(65),
            "case {label} must exit 65; stderr: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(
            out.stdout.is_empty(),
            "case {label} must write nothing to stdout"
        );

        let out_file = tmp.0.join("out.md");
        let out_with_file = veryn(&[
            "comment",
            path.to_str().unwrap(),
            "--out",
            out_file.to_str().unwrap(),
        ]);
        assert_eq!(
            out_with_file.status.code(),
            Some(65),
            "case {label} with --out must exit 65"
        );
        assert!(
            out_with_file.stdout.is_empty(),
            "case {label} with --out must write nothing to stdout"
        );
        assert!(
            !out_file.exists(),
            "case {label} must not create --out file"
        );
    }
}

#[test]
fn comment_entrypoints_text_is_data() {
    let raw_path = "src/`x`\n<script>.ts";
    let raw_sym = "sym\u{202E}`hack`";
    let hostile_slice = slice_obj(raw_path, raw_sym, 0);
    let entries = vec![entry_json(
        "lost",
        "b3:tid1",
        "q1",
        with_slice(
            state_json("EstablishedUnderModel", &[], "src/a.ts:1:1", &[]),
            hostile_slice.clone(),
        ),
        with_slice(
            state_json("StaticCandidate", &[], "src/a.ts:1:1", &[]),
            hostile_slice,
        ),
    )];
    let doc = diff_doc(true, true, false, entries);
    let out = run_comment_json("entrypoints_text_is_data", &doc);

    let ep = section_slice(&out, "### Entrypoints")
        .strip_prefix("\n\n")
        .unwrap_or_else(|| panic!("unexpected Entrypoints format:\n{out}"));
    let lines: Vec<&str> = ep.lines().collect();
    assert_eq!(
        lines.len(),
        1,
        "entrypoint row must be a single line:\n{ep}"
    );
    assert!(
        !lines[0].contains('\u{202E}'),
        "U+202E leaked into entrypoint line: {:?}",
        lines[0]
    );
    let spans = parse_code_spans(lines[0]);
    assert_eq!(
        spans.len(),
        2,
        "expected exactly two code spans: {:?}",
        lines[0]
    );
    assert_eq!(spans[0], expected_sanitized_controls(raw_path));
    assert_eq!(spans[1], expected_sanitized_controls(raw_sym));
}

#[test]
fn comment_entrypoints_end_to_end() {
    let ts_root = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../../fixtures/ts"));
    let base = ts_root.join("f03_alt_branch_join");
    let head = ts_root.join("f03_twin");
    let tmp = TempDir::new("entrypoints_e2e");

    let diff_out = veryn(&[
        "diff",
        base.to_str().unwrap(),
        head.to_str().unwrap(),
        "--format",
        "json",
    ]);
    assert!(
        matches!(diff_out.status.code(), Some(0 | 3)),
        "veryn diff failed: {:?}",
        diff_out.status.code()
    );
    assert!(diff_out.stderr.is_empty());
    let diff_json: Value = serde_json::from_slice(&diff_out.stdout).expect("valid diff JSON");
    let diff_path = tmp.write("real-diff.json", &diff_out.stdout);

    let comment_out = veryn(&["comment", diff_path.to_str().unwrap()]);
    assert_eq!(
        comment_out.status.code(),
        Some(0),
        "stderr: {}",
        String::from_utf8_lossy(&comment_out.stderr)
    );
    assert!(comment_out.stderr.is_empty());
    let md = String::from_utf8(comment_out.stdout).expect("valid UTF-8");
    let ep = section_slice(&md, "### Entrypoints");

    let entries = diff_json["entries"]
        .as_array()
        .expect("entries must be an array");
    let mut attention_count = 0usize;
    let mut any_non_null_slice = false;
    let mut any_missing_slice = false;
    for entry in entries {
        let class = entry["class"].as_str().unwrap_or("");
        let head_state = entry["head"]["state"].as_str();
        let needs_attention = matches!(class, "removed" | "lost" | "new_unknown")
            || (class == "changed"
                && entry["base"]["state"] == "Unknown"
                && head_state == Some("StaticCandidate"))
            || (class == "added" && head_state != Some("EstablishedUnderModel"));
        if !needs_attention {
            continue;
        }
        attention_count += 1;
        let side = if !entry["head"].is_null() {
            &entry["head"]
        } else {
            &entry["base"]
        };
        let slice = side.get("slice").filter(|v| !v.is_null());
        if let Some(slice) = slice {
            any_non_null_slice = true;
            let repo_path = slice["repo_path"].as_str().expect("slice repo_path string");
            assert!(
                ep.contains(repo_path),
                "expected repo_path {repo_path:?} in Entrypoints:\n{ep}"
            );
        } else {
            any_missing_slice = true;
        }
    }
    assert!(
        any_non_null_slice,
        "expected at least one attention entry with a non-null slice in f03_alt_branch_join diff"
    );
    assert_eq!(
        ep.contains("- no entrypoint recorded ("),
        any_missing_slice,
        "no-entrypoint line presence mismatch:\n{ep}"
    );
    let section_sum: usize = ep
        .lines()
        .filter(|l| l.starts_with("- "))
        .map(|l| {
            let after_open = l.rsplit_once('(').unwrap().1;
            after_open
                .split_whitespace()
                .next()
                .unwrap()
                .parse::<usize>()
                .unwrap()
        })
        .sum();
    assert_eq!(
        section_sum, attention_count,
        "Entrypoints count sum ({section_sum}) != attention_count ({attention_count}):\n{ep}"
    );
}

#[test]
fn comment_size_cap_keeps_entrypoints() {
    let entries: Vec<Value> = (0..3_000)
        .map(|i| {
            let s = slice_obj(&format!("src/ep_{i:04}.ts"), &format!("handler_{i:04}"), 0);
            entry_json(
                "lost",
                &format!("b3:capep-{i:04}"),
                &format!("query_{i:04}"),
                with_slice(
                    state_json(
                        "EstablishedUnderModel",
                        &[],
                        &format!("src/ep_{i:04}.ts:1:1"),
                        &[],
                    ),
                    s.clone(),
                ),
                with_slice(
                    state_json(
                        "StaticCandidate",
                        &[],
                        &format!("src/ep_{i:04}.ts:1:1"),
                        &[],
                    ),
                    s,
                ),
            )
        })
        .collect();
    let doc = diff_doc(true, true, false, entries);
    let out = run_comment_json("size_cap_entrypoints", &doc);

    assert!(
        out.len() <= MAX_BYTES,
        "output exceeded {MAX_BYTES} bytes: {}",
        out.len()
    );
    for heading in [
        "### Behavior delta",
        "### Needs attention",
        "### Gained",
        "### Open unknowns",
        "### Reading order",
        "### Entrypoints",
        "### Limits",
    ] {
        assert!(out.contains(heading), "missing heading {heading}:\n{out}");
    }
    let ep = section_slice(&out, "### Entrypoints");
    let shown = ep.lines().filter(|l| l.starts_with("- ")).count();
    let cut = parse_cut_count(ep)
        .unwrap_or_else(|| panic!("missing cut line under ### Entrypoints:\n{ep}"));
    assert_eq!(
        shown + cut,
        3_000,
        "shown ({shown}) + cut ({cut}) != 3000 under ### Entrypoints"
    );
}

#[test]
fn comment_entrypoints_counts_added_unestablished() {
    let slice_d = slice_obj("src/d.ts", "newHandler", 0);
    let slice_e = slice_obj("src/e.ts", "okHandler", 0);
    let entries = vec![
        entry_json(
            "added",
            "b3:au1",
            "q1",
            Value::Null,
            with_slice(
                state_json("StaticCandidate", &[], "src/d.ts:1:1", &[]),
                slice_d,
            ),
        ),
        entry_json(
            "added",
            "b3:au2",
            "q2",
            Value::Null,
            with_slice(
                state_json("EstablishedUnderModel", &[], "src/e.ts:1:1", &[]),
                slice_e,
            ),
        ),
    ];
    let doc = diff_doc(true, true, false, entries);
    let out = run_comment_json("entrypoints_added_unestablished", &doc);

    let ep = section_slice(&out, "### Entrypoints")
        .strip_prefix("\n\n")
        .unwrap_or_else(|| panic!("unexpected Entrypoints format:\n{out}"));
    assert_eq!(ep, "- `src/d.ts` `newHandler` (1 attention item)\n");
    assert!(!ep.contains("src/e.ts"));
    assert!(!ep.contains("okHandler"));
}

#[test]
fn comment_replaces_every_hidden_character() {
    let unchanged = "雪\u{200d}\u{2065}\u{202f}\u{00a0}";
    let mut input = unchanged.to_owned();
    let mut expected = input.clone();
    for ch in ('\0'..='\x1f')
        .chain('\x7f'..='\u{9f}')
        .chain(['\u{61c}', '\u{200e}', '\u{200f}'])
        .chain('\u{2028}'..='\u{202e}')
        .chain('\u{2066}'..='\u{206f}')
    {
        input.push(ch);
        input.push('x');
        expected.push_str(" x");
    }
    let doc = diff_doc(
        true,
        true,
        false,
        vec![entry_json(
            "lost",
            "b3:cc4",
            &input,
            state_json("EstablishedUnderModel", &[], "src/c.ts:1:1", &[]),
            state_json("StaticCandidate", &[], "src/c.ts:1:1", &[]),
        )],
    );
    let out = run_comment_json("every_hidden_character", &doc);
    let row = section_slice(&out, "### Needs attention")
        .lines()
        .find(|line| line.starts_with("- "))
        .unwrap();
    assert_eq!(parse_code_spans(row)[2], expected);
}

const NO_REQUIREMENT: &str = "(no requirement recorded)";

/// An entry for a sink that the analysis could not match to a task.
fn unmatched_json(class: &str, id: &str) -> Value {
    let state = || state_json("Unknown", &["UnsupportedResolution"], "app.py:4:5", &[]);
    let side = |absent: &str| {
        if class == absent {
            Value::Null
        } else {
            state()
        }
    };
    let mut entry = entry_json(class, id, "publishDraft", side("added"), side("removed"));
    entry["requirement"] = Value::Null;
    entry
}

/// A project with one Python sink that the analysis cannot match.
fn unmatched_project(tmp: &TempDir) -> PathBuf {
    let mixed = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/universal/mixed");
    let dir = tmp.0.join("project");
    fs::create_dir(&dir).unwrap();
    for name in ["policy.toml", "workflow.py"] {
        fs::copy(mixed.join(name), dir.join(name)).unwrap();
    }
    dir
}

#[test]
fn comment_reads_unmatched_sinks_from_veryn_diff() {
    let tmp = TempDir::new("unmatched");
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures");
    let mixed = fixtures.join("universal/mixed");
    let deep = fixtures.join("ts/f03_alt_branch_join");
    let small = unmatched_project(&tmp);
    for (base, head, class, recipe) in [
        (&mixed, &mixed, "unchanged", None),
        (
            &small,
            &deep,
            "removed",
            Some("none; the head records no obligation at this site"),
        ),
        (
            &deep,
            &small,
            "added",
            Some("none; resolve the Unknown causes first, then rerun veryn diff"),
        ),
    ] {
        let (base, head) = (base.to_str().unwrap(), head.to_str().unwrap());
        let diff = veryn(&["diff", base, head, "--format", "json"]);
        assert_eq!(diff.status.code(), Some(3), "{diff:?}");
        let doc: Value = serde_json::from_slice(&diff.stdout).unwrap();
        let unmatched: Vec<&Value> = doc["entries"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|e| e["requirement"].is_null())
            .collect();
        assert_eq!(unmatched.len(), 1, "{class}");
        assert_eq!(unmatched[0]["class"], class);
        let id = unmatched[0]["id"].as_str().unwrap();

        let path = tmp.write("diff.json", &diff.stdout);
        let out = veryn(&["comment", path.to_str().unwrap()]);
        assert_eq!(out.status.code(), Some(0), "{class}: {out:?}");
        let md = String::from_utf8(out.stdout).unwrap();
        assert!(!md.contains(CLEAN_SENTENCE), "{class}");
        assert!(md.contains(id), "{class}:\n{md}");
        let counts = section_slice(&md, "### Counts");
        for (name, count) in doc["counts"].as_object().unwrap() {
            assert!(
                counts
                    .lines()
                    .flat_map(|l| l.split(", "))
                    .any(|c| c == format!("{name}={count}")),
                "{class}: {name}={count}\n{counts}"
            );
        }
        let delta = section_slice(&md, "### Behavior delta");
        let group = format!("- {NO_REQUIREMENT}: {class} 1");
        assert_eq!(delta.lines().any(|l| l == group), recipe.is_some());
        if let Some(recipe) = recipe {
            let needs = section_slice(&md, "### Needs attention");
            let line = needs.lines().find(|l| l.contains(id)).unwrap();
            assert!(line.contains(&format!("`publishDraft` {NO_REQUIREMENT}: ")));
            assert!(line.ends_with(&format!(" recipe: {recipe}")), "{line}");
        }
    }
}

#[test]
fn comment_rejects_invalid_requirement() {
    let tmp = TempDir::new("requirement");
    let eum = || state_json("EstablishedUnderModel", &[], "app.py:4:5", &[]);
    let candidate = || state_json("StaticCandidate", &[], "app.py:4:5", &["x"]);
    let mut cases = Vec::new();
    for (side, state) in [("head", eum()), ("base", eum()), ("head", candidate())] {
        let mut entry = unmatched_json("changed", "b3:1");
        entry[side] = state;
        cases.push((entry, "missing or invalid `requirement` object"));
    }
    let mut absent = unmatched_json("changed", "b3:1");
    absent.as_object_mut().unwrap().remove("requirement");
    cases.push((absent, "missing or invalid `requirement` object"));
    let mut text = unmatched_json("changed", "b3:1");
    text["requirement"] = json!("Allowed");
    cases.push((text, "missing or invalid `requirement` object"));
    let mut partial = unmatched_json("changed", "b3:1");
    partial["requirement"] = json!({"pred": "Allowed", "principal": null, "resource": null});
    cases.push((partial, "missing or invalid string field `action`"));
    for (entry, message) in cases {
        let doc = diff_doc(true, true, false, vec![entry]);
        let path = tmp.write("diff.json", doc.to_string().as_bytes());
        let out = veryn(&["comment", path.to_str().unwrap()]);
        assert_eq!(out.status.code(), Some(65), "{doc}");
        assert!(out.stdout.is_empty());
        let stderr = String::from_utf8(out.stderr).unwrap();
        assert!(stderr.contains(message), "{message}: {stderr}");
    }
}

#[test]
fn comment_behavior_delta_groups_unmatched_sinks() {
    let lost = |id: &str, action: &str, resource: Option<&str>| {
        entry_with_effect(
            "lost",
            id,
            "save",
            action,
            resource,
            state_json("EstablishedUnderModel", &[], "a.ts:1:1", &[]),
            state_json("StaticCandidate", &[], "a.ts:1:1", &["x"]),
        )
    };
    let groups = |entries: Vec<Value>| -> Vec<String> {
        let md = run_comment_json("unmatched-groups", &diff_doc(true, false, false, entries));
        assert!(!md.contains(CLEAN_SENTENCE));
        section_slice(&md, "### Behavior delta")
            .lines()
            .filter(|l| l.starts_with("- "))
            .map(str::to_owned)
            .collect()
    };
    // More entries first: both unmatched sinks are in one group.
    assert_eq!(
        groups(vec![
            unmatched_json("added", "b3:1"),
            unmatched_json("new_unknown", "b3:2"),
            lost("b3:3", "read", Some("item")),
        ]),
        [
            "- (no requirement recorded): added 1, new_unknown 1",
            "- `read` on `item`: lost 1",
        ]
    );
    // Equal counts: after every group with an action, also one without a resource.
    assert_eq!(
        groups(vec![
            unmatched_json("added", "b3:1"),
            lost("b3:2", "write", None),
            lost("b3:3", "read", Some("item")),
        ]),
        [
            "- `read` on `item`: lost 1",
            "- `write` on (no resource): lost 1",
            "- (no requirement recorded): added 1",
        ]
    );
    assert!(groups(vec![unmatched_json("unchanged", "b3:1")]).is_empty());
}

#[test]
fn comment_reading_order_partial_rows() {
    for (group, first, attention, omitted) in [
        ("aabbb", "b", "3 attention items", 1),
        ("babab", "b", "3 attention items", 1),
        ("edcba", "a", "1 attention item", 4),
        ("ddcca", "c", "2 attention items", 2),
    ] {
        let path = first.repeat(32_000);
        let expected = format!(
            "- `{path}` ({attention})\n… and {omitted} more (see the full veryn diff JSON)"
        );
        assert_eq!(reading_order_rows(group, 32_000), expected, "{group}");
    }
}
