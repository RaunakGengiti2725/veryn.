//! Local advisory events over actual cold CLI output. No editor is involved.
#[path = "hook_contract/events.rs"]
mod events;
#[path = "hook_contract/opt_in.rs"]
mod opt_in;
#[path = "hook_contract/project.rs"]
mod project;
#[path = "hook_contract/report.rs"]
mod report;
#[path = "support/shared_fixture.rs"]
mod shared_fixture;

use events::{Event, Outcome, Reason, Simulator};
use serde_json::{Value, json};
use std::process::{Command, Output};

const BASIC: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data/basic");
const CP01: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../fixtures/ts/cp01_workspace_family"
);
const BASIC_COUNTS: &str =
    "coverage=partial Unknown=1@15:3 StaticCandidate=1@5:3 EstablishedUnderModel=1@10:3";

fn run(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_veryn"))
        .args(args)
        .output()
        .unwrap()
}

fn analyze(root: &str) -> Output {
    let out = run(&["analyze", root, "--format", "json"]);
    assert!(out.status.success(), "{:?}", out.stderr);
    out
}

fn wire(out: &Output) -> Value {
    serde_json::from_slice(&out.stdout).unwrap()
}

fn snapshot(out: &Output) -> String {
    wire(out)["inputs"]["snapshot"].as_str().unwrap().to_owned()
}

fn change(out: &Output, edit: impl FnOnce(&mut Value)) -> Output {
    let mut value = wire(out);
    edit(&mut value);
    Output {
        stdout: serde_json::to_vec(&value).unwrap(),
        ..out.clone()
    }
}

fn rename(out: &Output, path: &str) -> Output {
    let quoted = serde_json::to_string(path).unwrap();
    let text = std::str::from_utf8(&out.stdout).unwrap();
    Output {
        stdout: text
            .replace("a.ts", &quoted[1..quoted.len() - 1])
            .into_bytes(),
        ..out.clone()
    }
}

fn before(path: &str, out: &Output) -> Outcome {
    Simulator::default().respond(Event::new("one", "before_edit", path, &snapshot(out)), out)
}

fn expected(counts: &str, path: &str) -> Outcome {
    Outcome::Brief(format!("{counts} {}", serde_json::to_string(path).unwrap()).into_bytes())
}

#[test]
fn cold_event_matches_file() {
    let path = "src/workspace.ts";
    let out = analyze(CP01);
    let pretty = run(&["analyze", CP01, "--format", "json", "--pretty"]);
    assert_ne!(out.stdout, pretty.stdout);
    let counts =
        "coverage=partial Unknown=1@27:9 StaticCandidate=1@20:9 EstablishedUnderModel=1@12:9";
    for input in [&out, &pretty] {
        assert_eq!(before(path, input), expected(counts, path));
        for wrong in [
            "workspace.ts",
            "src/workspace",
            "src/workspace.ts/x",
            "src2/workspace.ts",
        ] {
            assert_eq!(before(wrong, input), Outcome::Unavailable(Reason::Unlisted));
        }
    }
    let escaped = "src/a:\"雪\n.ts";
    let edited = rename(&analyze(BASIC), escaped);
    assert_eq!(before(escaped, &edited), expected(BASIC_COUNTS, escaped));
    assert_eq!(
        before("a.ts", &edited),
        Outcome::Unavailable(Reason::Unlisted)
    );
}

#[test]
fn cold_event_once_per_session() {
    let out = analyze(BASIC);
    let id = snapshot(&out);
    let next = snapshot(&analyze(CP01));
    assert_ne!(id, next);
    let mut sim = Simulator::default();
    let event = || Event::new("one", "before_edit", "a.ts", &id);
    let brief = expected(BASIC_COUNTS, "a.ts");
    assert_eq!(
        sim.respond(Event::new("one", "after_edit", "a.ts", &id), &out),
        Outcome::Silent
    );
    assert_eq!(sim.respond(event(), &out), brief);
    assert_eq!(sim.respond(event(), &out), Outcome::Silent);
    let changed = change(&out, |r| r["inputs"]["snapshot"] = json!(next));
    assert_eq!(
        sim.respond(event(), &changed),
        Outcome::Unavailable(Reason::Stale)
    );
    assert_eq!(
        sim.respond(Event::new("one", "before_edit", "a.ts", &next), &changed),
        brief
    );
    assert_eq!(
        sim.respond(Event::new("two", "before_edit", "a.ts", &id), &out),
        brief
    );
    let other = rename(&out, "other.ts");
    assert_eq!(
        sim.respond(Event::new("one", "before_edit", "other.ts", &id), &other),
        expected(BASIC_COUNTS, "other.ts")
    );
}

#[test]
fn cold_event_low_risk_silent() {
    let out = analyze(BASIC);
    assert_eq!(before("b.ts", &out), Outcome::Silent);
    let after = Event::new("one", "after_edit", "b.ts", &snapshot(&out));
    assert_eq!(Simulator::default().respond(after, &out), Outcome::Silent);
    let absent = change(&out, |r| r["coverage"]["files"] = json!(["a.ts"]));
    assert_eq!(
        before("b.ts", &absent),
        Outcome::Unavailable(Reason::Unlisted)
    );
    let skipped = change(&absent, |r| {
        r["coverage"]["skipped_files"] = json!([{"path":"b.ts","reason":"TooLarge"}]);
    });
    assert_eq!(
        before("b.ts", &skipped),
        Outcome::Unavailable(Reason::Skipped)
    );
    let canonical = change(&skipped, |r| {
        r["coverage"]["skipped_files"][0]["reason"] = json!("too_large");
    });
    assert_eq!(
        before("b.ts", &canonical),
        Outcome::Unavailable(Reason::Skipped)
    );
}

fn reject_then_retry(out: &Output, bad: Output) {
    let id = snapshot(out);
    let mut sim = Simulator::default();
    for (path, first) in [
        ("a.ts", expected(BASIC_COUNTS, "a.ts")),
        ("b.ts", Outcome::Silent),
    ] {
        let event = || Event::new("retry", "before_edit", path, &id);
        let result = sim.respond(event(), &bad);
        assert!(
            matches!(result, Outcome::Unavailable(_)),
            "{path}: {result:?}"
        );
        assert_eq!(sim.respond(event(), out), first);
        assert_eq!(sim.respond(event(), &bad), result);
        assert_eq!(sim.respond(event(), out), Outcome::Silent);
    }
}

#[test]
fn cold_event_rejects_positional_records() {
    let out = change(&analyze(BASIC), |r| {
        let key = r["functions"][0]["key"].clone();
        r["coverage"]["unknown_functions"] = json!([key]);
        r["coverage"]["skipped_files"] = json!([{"path":"large.ts","reason":"too_large"}]);
        r["coverage"]["unmodeled_sinks"] = json!([{"site":{"function":key},"at":"a.ts:1:1"}]);
        r["inputs"]["extra"] = json!([["ignored"]]);
    });
    assert_eq!(before("a.ts", &out), expected(BASIC_COUNTS, "a.ts"));
    assert_eq!(before("b.ts", &out), Outcome::Silent);
    for (pointer, fields) in [
        (
            "",
            "schema analyzer inputs obligations functions coverage unknowns",
        ),
        ("/analyzer", "name ir_version"),
        ("/inputs", "snapshot parser_ir_version"),
        (
            "/coverage",
            "files skipped_files excluded_dirs unknown_functions unmodeled_sinks",
        ),
        ("/coverage/skipped_files/0", "path reason"),
        (
            "/coverage/unknown_functions/0",
            "repo_path qualified_symbol disambiguator",
        ),
        ("/coverage/unmodeled_sinks/0", "site at"),
        ("/coverage/unmodeled_sinks/0/site", "function"),
        (
            "/coverage/unmodeled_sinks/0/site/function",
            "repo_path qualified_symbol disambiguator",
        ),
        ("/functions/3", "key coverage"),
        (
            "/functions/3/key",
            "repo_path qualified_symbol disambiguator",
        ),
        ("/obligations/2", "slice_root site state"),
        ("/obligations/2/site", "at"),
        (
            "/obligations/2/slice_root",
            "repo_path qualified_symbol disambiguator",
        ),
        ("/unknowns/0", "path cause function at"),
        (
            "/unknowns/0/function",
            "repo_path qualified_symbol disambiguator",
        ),
    ] {
        let bad = change(&out, |r| {
            let record = r.pointer_mut(pointer).unwrap();
            *record = Value::Array(
                fields
                    .split_whitespace()
                    .map(|field| record[field].clone())
                    .collect(),
            );
        });
        reject_then_retry(&out, bad);
    }
    let mut duplicate = out.clone();
    let text = std::str::from_utf8(&out.stdout).unwrap();
    duplicate.stdout = text
        .replacen("\"snapshot\":", "\"snapshot\":null,\"snapshot\":", 1)
        .into_bytes();
    assert_ne!(duplicate.stdout, out.stdout);
    assert_eq!(wire(&duplicate), wire(&out));
    reject_then_retry(&out, duplicate);
}

#[test]
fn cold_event_validates_states_before_filtering() {
    let out = analyze(BASIC);
    reject_then_retry(
        &out,
        change(&out, |r| {
            let row = &mut r["obligations"][2];
            row["slice_root"]["repo_path"] = json!("absent.ts");
            row["site"]["at"] = json!("absent.ts:15:3");
        }),
    );
    for state in [
        json!({"Unknown":[]}),
        json!({"Unknown":[""]}),
        json!({"Unknown":["DynamicCall"," \t"]}),
        json!({"Resolved":{"StaticCandidate":null}}),
    ] {
        reject_then_retry(&out, change(&out, |r| r["obligations"][2]["state"] = state));
    }
    reject_then_retry(
        &out,
        change(&out, |r| {
            r["obligations"][2]["slice_root"]["disambiguator"] = json!(7);
        }),
    );
}

#[test]
fn cold_event_checks_inventory_and_owners() {
    let out = analyze(BASIC);
    let key = wire(&out)["functions"][3]["key"].clone();
    for path in ["./b.ts", "missing.ts"] {
        reject_then_retry(
            &out,
            change(&out, |r| {
                r["functions"][3]["coverage"] = json!("Partial");
                r["functions"][3]["key"]["repo_path"] = json!(path);
            }),
        );
    }
    for bad in [
        change(&out, |r| {
            r["coverage"]["files"] = json!(["a.ts", "b.ts", "b.ts"])
        }),
        change(&out, |r| {
            r["coverage"]["files"] = json!(["a.ts", "b.ts", "./other.ts"])
        }),
        change(&out, |r| {
            r["functions"][3]["coverage"] = json!({"Complete":null})
        }),
        change(&out, |r| r["functions"][4]["key"] = key.clone()),
        change(&out, |r| {
            r["functions"][3]["key"]["qualified_symbol"] = json!("")
        }),
        change(&out, |r| {
            r["coverage"]["unknown_functions"] = json!([key]);
            r["coverage"]["unknown_functions"][0]["repo_path"] = json!("./b.ts");
        }),
        change(&out, |r| {
            r["coverage"]["unknown_functions"] = json!([key]);
            r["coverage"]["unknown_functions"][0]["disambiguator"] = json!(7);
        }),
        change(&out, |r| {
            r["coverage"]["unmodeled_sinks"] = json!([{"site":{"function":key},"at":"b.ts:1:1"}]);
            r["coverage"]["unmodeled_sinks"][0]["site"]["function"]["disambiguator"] = json!(7);
        }),
        change(&out, |r| {
            r["unknowns"][0]["function"]["disambiguator"] = json!(7)
        }),
        change(&out, |r| r["unknowns"][0]["cause"] = json!(" ")),
    ] {
        reject_then_retry(&out, bad);
    }
    let observation = |path: &str| {
        change(&out, |r| {
            r["unknowns"].as_array_mut().unwrap().push(json!({
                "path":path,"at":format!("{path}:1:1"),"function":null,"cause":"DynamicCall"
            }));
        })
    };
    reject_then_retry(&out, observation("./b.ts"));
    let local = observation("b.ts");
    assert_eq!(
        before("b.ts", &local),
        Outcome::Unavailable(Reason::InsufficientCoverage)
    );
    assert_eq!(before("a.ts", &local), expected(BASIC_COUNTS, "a.ts"));
}

#[test]
fn cold_event_unknown_is_visible() {
    let out = analyze(BASIC);
    assert_eq!(before("a.ts", &out), expected(BASIC_COUNTS, "a.ts"));
    let more = change(&out, |r| {
        let rows = r["obligations"].as_array_mut().unwrap();
        for (index, at) in [(1, "a.ts:3:1"), (2, "a.ts:9:2")] {
            let mut extra = rows[index].clone();
            extra["site"]["at"] = json!(at);
            extra["site"]["callee_hint"] = json!("not for display");
            rows.push(extra);
        }
        rows.reverse();
    });
    assert_eq!(
        before("a.ts", &more),
        expected(
            "coverage=partial Unknown=2@9:2 StaticCandidate=2@3:1 EstablishedUnderModel=1@10:3",
            "a.ts"
        )
    );
}

#[test]
fn cold_event_rejects_stale_or_partial() {
    let out = analyze(BASIC);
    let id = snapshot(&out);
    let mut sim = Simulator::default();
    let event = || Event::new("one", "before_edit", "a.ts", &id);
    for (bad, reason) in [
        (run(&["analyze"]), Reason::Exit(Some(64))),
        (
            run(&["analyze", &format!("{BASIC}/absent"), "--format", "json"]),
            Reason::Exit(Some(1)),
        ),
        (
            Output {
                stdout: b"!".to_vec(),
                ..out.clone()
            },
            Reason::Malformed,
        ),
        (
            Output {
                stdout: out.stdout[..80].to_vec(),
                ..out.clone()
            },
            Reason::Incomplete,
        ),
        (
            change(&out, |r| r["schema"] = json!("future")),
            Reason::Schema,
        ),
        (
            change(&out, |r| {
                r["inputs"].as_object_mut().unwrap().remove("snapshot");
            }),
            Reason::MissingIdentity,
        ),
        (
            change(&out, |r| {
                r["obligations"][0]["site"]["at"] = json!("b.ts:10:3")
            }),
            Reason::Malformed,
        ),
        (
            change(&out, |r| r["obligations"][2]["state"] = json!("future")),
            Reason::Incomplete,
        ),
    ] {
        assert_eq!(sim.respond(event(), &bad), Outcome::Unavailable(reason));
    }
    for field in [
        "analyzer",
        "inputs",
        "functions",
        "coverage",
        "obligations",
        "unknowns",
    ] {
        let bad = change(&out, |r| {
            r.as_object_mut().unwrap().remove(field);
        });
        assert_eq!(
            sim.respond(event(), &bad),
            Outcome::Unavailable(Reason::Incomplete)
        );
    }
    for (bad, reason) in [
        (
            Event::new("one", "before_edit", "../a.ts", &id),
            Reason::InvalidPath,
        ),
        (
            Event::new("one", "before_edit", "a.ts", ""),
            Reason::MissingIdentity,
        ),
        (
            Event::new("", "before_edit", "a.ts", &id),
            Reason::MissingIdentity,
        ),
        (
            Event::new("one", "other", "a.ts", &id),
            Reason::UnsupportedEvent,
        ),
    ] {
        assert_eq!(sim.respond(bad, &out), Outcome::Unavailable(reason));
    }
    assert_eq!(sim.respond(event(), &out), expected(BASIC_COUNTS, "a.ts"));
}

#[test]
fn cold_event_byte_budget() {
    let out = analyze(BASIC);
    let room = 400 - BASIC_COUNTS.len() - 3;
    let exact = format!("{}雪", "x".repeat(room - 3));
    let edited = rename(&out, &exact);
    let Outcome::Brief(bytes) = before(&exact, &edited) else {
        panic!("missing brief")
    };
    assert_eq!(bytes.len(), 400);
    assert_eq!(Outcome::Brief(bytes), expected(BASIC_COUNTS, &exact));
    for long in [format!("x{exact}"), "雪".repeat(400)] {
        assert_eq!(
            before(&long, &rename(&out, &long)),
            Outcome::Brief(BASIC_COUNTS.as_bytes().to_vec())
        );
    }
}

#[test]
fn cold_event_coverage_is_local() {
    let out = analyze(BASIC);
    let r = wire(&out);
    assert_eq!(r["coverage"]["files"], json!(["a.ts", "b.ts"]));
    let declarations: Vec<_> = r["functions"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|f| f["key"]["repo_path"] == "b.ts")
        .map(|f| (&f["key"]["qualified_symbol"], &f["coverage"]))
        .collect();
    assert_eq!(
        declarations,
        [
            (&json!("check"), &json!("Complete")),
            (&json!("load"), &json!("Complete")),
            (&json!("save"), &json!("Complete"))
        ]
    );
    assert_eq!(r["obligations"].as_array().unwrap().len(), 3);
    assert_eq!(before("a.ts", &out), expected(BASIC_COUNTS, "a.ts"));
    assert_eq!(before("b.ts", &out), Outcome::Silent);
    for field in [
        "files",
        "skipped_files",
        "excluded_dirs",
        "unknown_functions",
        "unmodeled_sinks",
    ] {
        let missing = change(&out, |r| {
            r["coverage"].as_object_mut().unwrap().remove(field);
        });
        assert_eq!(
            before("b.ts", &missing),
            Outcome::Unavailable(Reason::Incomplete)
        );
    }
    let key = &r["functions"][3]["key"];
    for partial in [
        change(&out, |r| {
            r["unknowns"]
                .as_array_mut()
                .unwrap()
                .push(json!({"path":"b.ts","function":key,"cause":"DynamicCall","at":"b.ts:1:1"}))
        }),
        change(&out, |r| r["functions"][3]["coverage"] = json!("Partial")),
        change(&out, |r| r["functions"][3]["coverage"] = json!("Unknown")),
        change(&out, |r| r["functions"].as_array_mut().unwrap().truncate(3)),
        change(&out, |r| r["coverage"]["unknown_functions"] = json!([key])),
        change(&out, |r| {
            r["coverage"]["unmodeled_sinks"] = json!([{
                "site":{"function":key,"kind":"sink","callee_hint":"save","ordinal":0},"at":"b.ts:1:1"
            }])
        }),
    ] {
        assert_eq!(
            before("b.ts", &partial),
            Outcome::Unavailable(Reason::InsufficientCoverage)
        );
        assert_eq!(before("a.ts", &partial), expected(BASIC_COUNTS, "a.ts"));
    }
}
