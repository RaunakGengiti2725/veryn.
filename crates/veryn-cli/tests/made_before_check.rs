//! A function that a handler makes before the check, by command line. It can change nothing
//! between the check and the write, so the proof stays on TypeScript, TSX and Python. The same
//! handler without the check, or with the check of another row, never proves.

use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
    sync::atomic::{AtomicU64, Ordering},
};

use serde_json::Value;

static COUNTER: AtomicU64 = AtomicU64::new(0);

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        let id = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "veryn-made-before-check-{}-{id}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create temp dir");
        Self(dir)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Lane {
    Ts,
    Tsx,
    Python,
}
use Lane::{Python, Ts, Tsx};

const LANES: [Lane; 3] = [Ts, Tsx, Python];

/// A step of the handler. `Load` waits for the row, `LoadPlain` does not.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step {
    Load,
    LoadPlain,
    LoadOther,
    MakeEmpty,
    MakeUser,
    MakeRow,
    Check,
    CheckOther,
    Write,
}
use Step::{Check, CheckOther, Load, LoadOther, LoadPlain, MakeEmpty, MakeRow, MakeUser, Write};

const PROOF: &str = "EstablishedUnderModel";
const FINDING: &str = "StaticCandidate";

fn line(lane: Lane, step: Step) -> &'static str {
    let (js, py) = match step {
        Load => (
            "const doc = await loadDoc(key);",
            "doc = await load_doc(key)",
        ),
        LoadPlain => ("const doc = loadDoc(key);", "doc = load_doc(key)"),
        LoadOther => (
            "const other = await loadDoc(second);",
            "other = await load_doc(second)",
        ),
        MakeEmpty => ("const f = () => 1;", "f = lambda: 1"),
        MakeUser => ("const f = () => user;", "f = lambda: user"),
        MakeRow => ("const f = () => doc;", "f = lambda: doc"),
        Check => (
            "requirePublisher(user, doc);",
            "require_publisher(user, doc)",
        ),
        CheckOther => (
            "requirePublisher(user, other);",
            "require_publisher(user, other)",
        ),
        Write => ("publish(doc);", "publish(doc)"),
    };
    if lane == Python { py } else { js }
}

fn source(lane: Lane, steps: &[Step]) -> String {
    let (head, indent, end) = if lane == Python {
        (
            "from docflow.auth import require_publisher\nfrom docflow.store import load_doc, publish\n\nasync def run(user, key, second):\n",
            "    ",
            "",
        )
    } else {
        (
            "import { requirePublisher } from \"./auth\";\nimport { loadDoc, publish } from \"./store\";\nexport async function run(user, key, second) {\n",
            "  ",
            "}\n",
        )
    };
    let body = steps
        .iter()
        .map(|step| format!("{indent}{}\n", line(lane, *step)))
        .collect::<String>();
    format!("{head}{body}{end}")
}

fn policy(lane: Lane) -> String {
    let (file, auth, check, store, load, lang) = match lane {
        Ts => (
            "run.ts",
            "./auth",
            "requirePublisher",
            "./store",
            "loadDoc",
            "",
        ),
        Tsx => (
            "run.tsx",
            "./auth",
            "requirePublisher",
            "./store",
            "loadDoc",
            "tsx",
        ),
        Python => (
            "run.py",
            "docflow.auth",
            "require_publisher",
            "docflow.store",
            "load_doc",
            "python",
        ),
    };
    let mut text = format!(
        r#"schema_version = 0
[[entrypoint]]
match = {{ file = "{file}", export = "run" }}
principal = "param:0"
[[implies]]
from = "Publisher(p,r)"
to = "Allowed(p,'publish',r)"
[[loader]]
callee = {{ import = "{store}", name = "{load}" }}
returns_row = {{ table = "documents", key_arg = 0 }}
"#
    );
    let mut callees = vec![(
        format!(r#"import = "{auth}", name = "{check}""#),
        format!(r#"import = "{store}", name = "publish""#),
    )];
    if !lang.is_empty() {
        callees.push((
            format!(r#"lang = "{lang}", module = "{auth}", name = "{check}""#),
            format!(r#"lang = "{lang}", module = "{store}", name = "publish""#),
        ));
    }
    for (guard, sink) in callees {
        text.push_str(&format!(
            r#"[[guard]]
callee = {{ {guard} }}
kind = "throws"
establishes = {{ pred = "Publisher", args = ["arg:0", "arg:1"] }}
[[sink]]
callee = {{ {sink} }}
action = "publish"
resource = "arg:0"
"#
        ));
    }
    text
}

fn obligations<'a>(value: &'a Value, out: &mut Vec<&'a Value>) {
    match value {
        Value::Object(map) => {
            if let Some(Value::Array(list)) = map.get("obligations") {
                out.extend(list);
            } else {
                map.values().for_each(|v| obligations(v, out));
            }
        }
        Value::Array(list) => list.iter().for_each(|v| obligations(v, out)),
        _ => {}
    }
}

/// The class of the one write, or its Unknown causes joined with `+`.
fn answer(lane: Lane, steps: &[Step]) -> String {
    let dir = TempDir::new();
    let file = match lane {
        Ts => "run.ts",
        Tsx => "run.tsx",
        Python => "run.py",
    };
    let write = |path: &Path, text: String| fs::write(path, text).expect("write file");
    write(&dir.0.join(file), source(lane, steps));
    write(&dir.0.join("policy.toml"), policy(lane));
    let out = Command::new(env!("CARGO_BIN_EXE_veryn"))
        .arg("analyze")
        .arg(&dir.0)
        .args(["--format", "json"])
        .output()
        .expect("run veryn");
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    let json: Value = serde_json::from_slice(&out.stdout).expect("a JSON report");
    let mut found = Vec::new();
    obligations(&json, &mut found);
    assert_eq!(found.len(), 1, "{lane:?} {steps:?}: one write");
    let state = &found[0]["state"];
    if let Some(class) = state["Resolved"].as_str() {
        return class.to_owned();
    }
    let causes = state["Unknown"].as_array().expect("Unknown causes");
    let causes = causes.iter().map(|c| c.as_str().expect("a cause"));
    causes.collect::<Vec<_>>().join("+")
}

/// Asks every row on every lane and names every wrong answer at once.
fn check(rows: &[(&[Step], [&str; 3])]) {
    let mut wrong = Vec::new();
    for (steps, want) in rows {
        for (lane, want) in LANES.into_iter().zip(want) {
            let got = answer(lane, steps);
            if got != *want {
                wrong.push(format!("{lane:?} {steps:?}: {got}, expected {want}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn a_function_made_before_the_check_keeps_the_proof() {
    check(&[
        (&[Load, Check, Write], [PROOF; 3]),
        (&[Load, MakeEmpty, Check, Write], [PROOF; 3]),
        (&[Load, MakeUser, Check, Write], [PROOF; 3]),
        (&[MakeEmpty, Load, Check, Write], [PROOF; 3]),
        (&[MakeUser, Load, Check, Write], [PROOF; 3]),
        (&[LoadPlain, MakeEmpty, Check, Write], [PROOF; 3]),
        (&[LoadPlain, MakeRow, Check, Write], [PROOF; 3]),
    ]);
}

/// The same handlers with the harm. TSX and Python have no finding here: without the check the
/// load is a call that they do not read, and the answer is Unknown.
#[test]
fn without_its_check_it_never_proves() {
    let missing = [FINDING, "OpaqueCall", "OpaqueCall"];
    check(&[
        (&[Load, Write], missing),
        (&[Load, MakeEmpty, Write], missing),
        (&[Load, MakeUser, Write], missing),
        (&[MakeEmpty, Load, Write], missing),
        (&[MakeUser, Load, Write], missing),
        (&[LoadPlain, MakeEmpty, Write], missing),
        (&[LoadPlain, MakeRow, Write], missing),
        (&[Load, LoadOther, MakeEmpty, CheckOther, Write], missing),
        (&[Load, LoadOther, MakeUser, CheckOther, Write], missing),
    ]);
}

/// Where the proof ends: a function made between the check and the write, on every lane, and on
/// TSX and Python a function that captures a row that was loaded with `await`.
#[test]
fn the_place_and_the_capture_decide() {
    let between = ["MayMutation"; 3];
    check(&[
        (&[Load, Check, MakeEmpty, Write], between),
        (&[Load, Check, MakeUser, Write], between),
        (&[LoadPlain, Check, MakeRow, Write], between),
        (
            &[Load, MakeRow, Check, Write],
            [PROOF, "UnboundResource", "UnboundResource"],
        ),
    ]);
}
