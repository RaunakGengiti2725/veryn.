#[expect(
    dead_code,
    reason = "The report-only summary cannot describe a policy."
)]
#[path = "support/schema.rs"]
mod schema;

use schema::Schema;
use serde_json::{Value, json};
use std::{
    collections::BTreeSet,
    fs,
    panic::{AssertUnwindSafe, catch_unwind},
    path::Path,
    process::{Command, Output},
    sync::atomic::{AtomicUsize, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};
use veryn_lang::universal::REGISTRY;
use veryn_verify::policy::{Dialect, GuardKind, Section, StatementKind};

fn policy_schema() -> Schema {
    // The shared loader requires a report identifier. Bootstrap its private state
    // with a report schema, then replace the entire root before checking policies.
    let mut schema = Schema::load("veryn.analysis/0");
    schema.root = serde_json::from_str(include_str!(
        "../../../docs/schemas/veryn-policy-0.schema.json"
    ))
    .unwrap();
    assert_eq!(
        schema.root["$schema"],
        "https://json-schema.org/draft/2020-12/schema"
    );
    schema
}

// The examples need only inline tables, arrays and JSON-compatible scalars.
fn toml(v: &Value) -> String {
    match v {
        Value::Object(fields) => format!(
            "{{{}}}",
            fields
                .iter()
                .map(|(k, v)| format!("{k} = {}", toml(v)))
                .collect::<Vec<_>>()
                .join(", ")
        ),
        Value::Array(items) => format!(
            "[{}]",
            items.iter().map(toml).collect::<Vec<_>>().join(", ")
        ),
        Value::Null => panic!("TOML has no null"),
        _ => v.to_string(),
    }
}
fn analyze(dir: &Path) -> Output {
    Command::new(env!("CARGO_BIN_EXE_veryn"))
        .arg("analyze")
        .arg(dir)
        .args(["--format", "json"])
        .output()
        .unwrap()
}
fn run(dir: &Path, doc: &Value) -> Output {
    let text = doc
        .as_object()
        .unwrap()
        .iter()
        .map(|(k, v)| format!("{k} = {}\n", toml(v)))
        .collect::<String>();
    fs::write(dir.join("policy.toml"), text).unwrap();
    analyze(dir)
}
fn project() -> std::path::PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!(
        "policy-schema-{}-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir(&dir).unwrap();
    fs::write(
        dir.join("example.ts"),
        "export function example(value: string) { return value; }\n",
    )
    .unwrap();
    dir
}
fn examples() -> Vec<Value> {
    let callee = json!({"import":"./sample","name":"store","method":"read"});
    let syntax = json!({"lang":"python","module":"sample","name":"read"});
    let mut docs = vec![json!({"schema_version":0})];
    for target in [
        json!({"file":"example.ts","export":"example"}),
        json!({"file":"example.ts","symbol":"example","disambiguator":0}),
    ] {
        docs.push(json!({"schema_version":0,"entrypoint":[{"match":target,"principal":"param:0","context":["demo"]}]}));
    }
    for c in [&callee, &syntax] {
        docs.push(json!({"schema_version":0,"guard":[{"callee":c,"kind":"throws","establishes":{"pred":"Authenticated","args":["arg:0"]},"arity":1,"context":["demo"]}]}));
        docs.push(json!({"schema_version":0,"sink":[{"callee":c,"action":"read","resource":"arg:0","arity":1,"context":["demo"]}]}));
    }
    docs.push(json!({"schema_version":0,"implies":[{"from":"MemberOf(p, g)","to":"Authenticated(p)","context":["demo"]}],"predicate":[{"name":"Authenticated","invalidated_by":["await"],"context":["demo"]}],"loader":[{"callee":callee,"returns_row":{"table":"items","key_arg":0},"arity":1,"context":["demo"]}],"non_guard":[{"callee":{"import":"./sample","name":"other","method":"print"},"pure":true,"context":["demo"]}]}));
    let mut sql = json!({"schema_version":0,"sink":[{"callee":callee,"sql_arg":0,"params_arg":1,"arity":2,"dialect":"postgres","context":["demo"],"tables":{"items":{"key":"id","action_for":{"SELECT":"read","INSERT":"create","UPDATE":"update","DELETE":"delete"},"parent_key":"parent_id","alternate_keys":["code"],"reference":{"kinds":["SELECT"],"reason":"Shared labels"}}}}]});
    docs.push(sql.clone());
    let sink = sql["sink"][0].as_object_mut().unwrap();
    sink.remove("arity");
    sink.remove("params_arg");
    sink.insert("params_from_arg".into(), json!(1));
    docs.push(sql);
    docs
}

#[test]
fn valid_policies() {
    let schema = policy_schema();
    let dir = project();
    for doc in examples() {
        let out = run(&dir, &doc);
        assert!(
            out.status.success(),
            "{doc}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(schema.accepts(&doc), "{doc}");
    }
}

#[test]
fn vocabulary() {
    let schema = policy_schema();
    let root = &schema.root;
    let defs = &root["$defs"];
    let keys = |record: &Value| {
        record["properties"]
            .as_object()
            .unwrap()
            .keys()
            .cloned()
            .collect::<BTreeSet<_>>()
    };
    assert_eq!(
        keys(root),
        Section::ALL
            .iter()
            .map(|x| x.as_str())
            .chain(["schema_version"])
            .map(String::from)
            .collect()
    );
    assert_eq!(
        defs["Guard"]["properties"]["kind"]["enum"],
        json!(
            GuardKind::ALL
                .iter()
                .map(|k| k.as_str())
                .collect::<Vec<_>>()
        )
    );
    for form in ["Sql", "VariadicSql"] {
        assert_eq!(
            defs[form]["properties"]["dialect"]["enum"],
            json!(Dialect::ALL.iter().map(|d| d.as_str()).collect::<Vec<_>>())
        );
    }
    assert_eq!(
        keys(&defs["Actions"]),
        StatementKind::ALL
            .iter()
            .map(|k| k.as_str().to_string())
            .collect()
    );
    assert_eq!(
        defs["SyntaxCallee"]["properties"]["lang"]["enum"],
        json!(REGISTRY.iter().map(|g| g.id()).collect::<Vec<_>>())
    );
}

fn cli_path(pointer: &str) -> String {
    if pointer.is_empty() {
        "<root>".into()
    } else {
        pointer[1..].replace("/0", "[0]").replace('/', ".")
    }
}

// check exposes the validator's path through its assertion, whereas accepts
// returns only a boolean. Require both to reject the same document.
fn refused(schema: &mut Schema, dir: &Path, doc: &Value, pointer: &str, expected: &str) {
    let out = run(dir, doc);
    let error = String::from_utf8(out.stderr).unwrap();
    assert_eq!(out.status.code(), Some(1), "{pointer}: {doc}: {error}");
    let message = error.trim().strip_prefix("veryn: policy.toml: ").unwrap();
    if expected.ends_with(": expected ") {
        assert!(
            message.starts_with(expected),
            "{pointer}: {message} instead of {expected}"
        );
    } else {
        assert_eq!(message, expected, "{pointer}: {doc}");
    }
    assert!(!schema.accepts(doc), "schema accepted {pointer}: {doc}");
    let failure = catch_unwind(AssertUnwindSafe(|| schema.check(doc))).unwrap_err();
    let text = failure.downcast_ref::<String>().unwrap();
    let mut tokens =
        text.split(|c: char| !c.is_ascii_alphanumeric() && c != '_' && c != '[' && c != ']');
    for part in pointer[1..].split('/') {
        let token = if part == "0" { "[0]" } else { part };
        assert!(
            tokens.any(|t| t == token),
            "missing {token} in schema error for {pointer}: {text}"
        );
    }
}

fn exercise(schema: &mut Schema, dir: &Path, doc: &Value, at: &str) {
    let node = doc.pointer(at).unwrap();
    let path = cli_path(at);
    if !at.ends_with("/tables") {
        let mut extra = doc.clone();
        extra.pointer_mut(at).unwrap()["invented"] = json!(true);
        let reason = if at.ends_with("/action_for") {
            format!("{path}.invented: unknown value `invented`")
        } else {
            format!("{path}: unknown key `invented`")
        };
        refused(schema, dir, &extra, &format!("{at}/invented"), &reason);
    }
    for (k, v) in node.as_object().unwrap() {
        let ptr = format!("{at}/{k}");
        let mut wrong = doc.clone();
        *wrong.pointer_mut(&ptr).unwrap() = if v.is_boolean() {
            json!(1)
        } else {
            json!(false)
        };
        refused(
            schema,
            dir,
            &wrong,
            &ptr,
            &format!("{}: expected ", cli_path(&ptr)),
        );
        let optional = if at.is_empty() {
            k != "schema_version"
        } else {
            matches!(
                k.as_str(),
                "context"
                    | "arity"
                    | "method"
                    | "module"
                    | "pure"
                    | "disambiguator"
                    | "alternate_keys"
                    | "parent_key"
                    | "reference"
            ) || at.ends_with("/action_for")
                || at.ends_with("/tables")
        };
        if !at.ends_with("/tables") && !at.ends_with("/action_for") {
            let mut missing = doc.clone();
            missing
                .pointer_mut(at)
                .unwrap()
                .as_object_mut()
                .unwrap()
                .remove(k);
            if optional {
                assert!(schema.accepts(&missing), "optional {ptr}");
                let out = run(dir, &missing);
                assert!(out.status.success(), "optional {ptr}: {out:?}");
            } else {
                let reason = match k.as_str() {
                    "export" | "symbol" => {
                        format!("{path}: needs exactly one of `export` and `symbol`")
                    }
                    "lang" => format!("{path}: unknown key `module`"),
                    "params_from_arg" => format!("{path}: missing key `params_arg`"),
                    _ => format!("{path}: missing key `{k}`"),
                };
                refused(schema, dir, &missing, &ptr, &reason);
            }
        }
        if v.is_object() {
            exercise(schema, dir, doc, &ptr);
        } else if v[0].is_object() {
            exercise(schema, dir, doc, &format!("{ptr}/0"));
        }
    }
}

#[test]
fn field_errors() {
    let mut schema = policy_schema();
    let dir = project();
    for doc in examples() {
        exercise(&mut schema, &dir, &doc, "");
    }
}

#[test]
fn incompatible_forms() {
    let dir = project();
    let mut schema = policy_schema();
    let mut doc = json!({"schema_version":0,"entrypoint":[{"match":{"file":"example.ts","export":"example","symbol":"example"},"principal":"param:0"}]});
    refused(
        &mut schema,
        &dir,
        &doc,
        "/entrypoint/0/match/export",
        "entrypoint[0].match: needs exactly one of `export` and `symbol`",
    );
    doc["entrypoint"][0]["match"]
        .as_object_mut()
        .unwrap()
        .remove("symbol");
    doc["entrypoint"][0]["match"]["disambiguator"] = json!(1);
    refused(
        &mut schema,
        &dir,
        &doc,
        "/entrypoint/0/match/disambiguator",
        "entrypoint[0].match: unknown key `disambiguator`",
    );
    let mut sql = examples().pop().unwrap();
    for (key, reason) in [
        ("params_arg", "cannot be combined with params_arg"),
        ("arity", "cannot be combined with arity"),
    ] {
        let mut mixed = sql.clone();
        mixed["sink"][0][key] = json!(2);
        refused(
            &mut schema,
            &dir,
            &mixed,
            &format!("/sink/0/{key}"),
            &format!("sink[0].params_from_arg: {reason}"),
        );
    }
    sql["sink"][0]["action"] = json!("read");
    refused(
        &mut schema,
        &dir,
        &sql,
        "/sink/0/action",
        "sink[0]: cannot mix explicit and SQL sink keys",
    );
}

#[test]
fn controls() {
    let mut schema = policy_schema();
    let dir = project();
    let fixture = Path::new("../../fixtures/ts/f01_login_vs_admin");
    let copy = dir.join("fixture");
    fs::create_dir_all(copy.join("src")).unwrap();
    for name in ["policy.toml", "src/workspace.ts"] {
        fs::copy(fixture.join(name), copy.join(name)).unwrap();
    }
    let out = analyze(&copy);
    assert!(out.status.success());
    let report: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert!(Schema::load("veryn.analysis/0").accepts(&report));
    assert!(!schema.accepts(&report));
    let doc = examples()
        .into_iter()
        .find(|v| v.get("guard").is_some())
        .unwrap();
    let original = schema.root.clone();
    assert!(schema.accepts(&doc));
    schema.root["$defs"]["Guard"]["properties"]["kind"]["enum"]
        .as_array_mut()
        .unwrap()
        .retain(|s| s != "throws");
    assert!(!schema.accepts(&doc));
    schema.root = original.clone();
    let mut missing = doc.clone();
    missing["guard"][0].as_object_mut().unwrap().remove("kind");
    assert!(!schema.accepts(&missing));
    schema.root["$defs"]["Guard"]["required"] = json!([]);
    assert!(schema.accepts(&missing));
    schema.root = original.clone();
    schema.root["additionalProperties"] = json!(true);
    assert!(!schema.accepts(&doc));
    schema.root = original;
    schema.root["properties"]["schema_version"]["const"] = json!(1);
    assert!(!schema.accepts(&doc));
    refused(
        &mut policy_schema(),
        &dir,
        &json!({"schema_version":1}),
        "/schema_version",
        "unsupported schema_version 1; this analyzer reads schema_version 0",
    );
}
