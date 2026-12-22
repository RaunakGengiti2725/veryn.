//! End-to-end checks for the inert workspace family. The structural test
//! and both twins can run before a JSON baseline exists.

#[path = "checkpoint/wire.rs"]
mod wire;

use std::{
    env, fs,
    io::{self, Write},
    path::{Path, PathBuf},
    process::Command,
    sync::OnceLock,
};
use wire::Case;

const FAMILY: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../fixtures/ts/cp01_workspace_family"
);
const SOURCE: &str = "src/workspace.ts";

fn run(root: &Path, format: &str, pretty: bool) -> String {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_veryn"));
    cmd.arg("analyze").arg(root).args(["--format", format]);
    if pretty {
        cmd.arg("--pretty");
    }
    let out = cmd.output().unwrap();
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    assert!(out.stderr.is_empty(), "{out:?}");
    let text = String::from_utf8(out.stdout).unwrap();
    assert!(text.ends_with('\n') && !text.ends_with("\n\n"));
    assert!(!text.contains('\r'));
    assert!(!text.contains(root.to_str().unwrap()));
    text
}

fn scratch() -> PathBuf {
    let base = Path::new(env!("CARGO_TARGET_TMPDIR")).join("checkpoint");
    fs::create_dir_all(&base).unwrap();
    for i in 0.. {
        let root = base.join(format!("{}-{i}", std::process::id()));
        match fs::create_dir(&root) {
            Ok(()) => {
                fs::create_dir(root.join("src")).unwrap();
                return root;
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => panic!("cannot create {}: {e}", root.display()),
        }
    }
    unreachable!()
}

fn project(source: &str) -> PathBuf {
    let root = scratch();
    for file in ["policy.toml", "src/auth.ts", "src/db.ts"] {
        fs::copy(Path::new(FAMILY).join(file), root.join(file)).unwrap();
    }
    fs::write(root.join(SOURCE), source).unwrap();
    root
}

fn variant(old: &str, new: &str) -> PathBuf {
    let source = fs::read_to_string(Path::new(FAMILY).join(SOURCE)).unwrap();
    assert_eq!(source.matches(old).count(), 1);
    project(&source.replace(old, new))
}

// Strip JSON whitespace without decoding or reordering members. A quoted
// space or escaped quote belongs to the string, even in a witness note.
fn compact(pretty: &str) -> String {
    let mut out = String::new();
    let (mut quoted, mut escaped) = (false, false);
    for ch in pretty.chars() {
        if !quoted && matches!(ch, ' ' | '\t' | '\n' | '\r') {
            continue;
        }
        out.push(ch);
        if escaped {
            escaped = false;
        } else if quoted && ch == '\\' {
            escaped = true;
        } else if ch == '"' {
            quoted = !quoted;
        }
    }
    assert!(!quoted && !escaped);
    out.push('\n');
    out
}

struct Output {
    pretty: String,
    compact: String,
    ids: Vec<String>,
}

fn check_project(root: &Path, case: Case, expected: &str) -> Output {
    let json = run(root, "json", false);
    let pretty = run(root, "json", true);
    assert!(pretty.lines().count() > 1);
    assert_eq!(json, compact(&pretty));
    let ids = wire::check(&json, case);
    assert_eq!(wire::check(&pretty, case), ids);
    assert_eq!(run(root, "json", false), json);
    assert_eq!(run(root, "json", true), pretty);
    for flag in [false, true] {
        for _ in 0..2 {
            assert_eq!(run(root, "summary", flag), expected);
        }
    }
    Output {
        pretty,
        compact: json,
        ids,
    }
}

fn checked_checkpoint() -> &'static Output {
    // Either test can run first, or alone. No caller gets bytes to record
    // until the handwritten oracle and both independent edits have passed.
    static CHECKED: OnceLock<Output> = OnceLock::new();
    CHECKED.get_or_init(|| {
        let root = Path::new(FAMILY);
        let summary = fs::read_to_string(root.join("expected.summary")).unwrap();
        let base = check_project(root, Case::Base, &summary);

        // Leave the line break in place to isolate the change in control flow.
        let no_guard = variant("    await requireWorkspaceAdmin(user, ws);", "");
        let expected = summary
            .replace("established=1 static_candidate=1", "established=0 static_candidate=2")
            .replace("EstablishedUnderModel", "StaticCandidate")
            .replace(
                concat!(
                    "  via: requireServiceWrite#0 at=src/workspace.ts:8:11 ServiceWrite(user#0,ws#0)\n",
                    "  via: requireWorkspaceAdmin#0 at=src/workspace.ts:10:11 WorkspaceAdmin(user#0,ws#0)",
                ),
                "  witness: entry -> branch false at=src/workspace.ts:7:7 -> sink\n  missing: no derivation for ws#0",
            );
        assert_eq!(check_project(&no_guard, Case::NoElseGuard, &expected).ids, base.ids);

        let literal = variant("checks[kind]", "checks.admin");
        let expected = summary.replace("DynamicCall", "OpaqueCall")
            .replace("complete=6 partial=1", "complete=7 partial=0");
        assert_eq!(check_project(&literal, Case::Literal, &expected).ids, base.ids);
        base
    })
}

#[test]
fn structural_verdicts_and_twins() {
    checked_checkpoint();
}

#[test]
fn canonical_json_baseline() {
    let actual = checked_checkpoint();
    let path = Path::new(FAMILY).join("expected.json");
    if env::var_os("VERYN_BLESS").as_deref() == Some(std::ffi::OsStr::new("1")) {
        // Only the first baseline can be recorded here. Never replace a file.
        let mut file = fs::File::create_new(&path).unwrap();
        file.write_all(actual.pretty.as_bytes()).unwrap();
    }
    let expected = fs::read_to_string(path).expect("missing workspace JSON baseline");
    assert_eq!(actual.pretty, expected);
    assert_eq!(actual.compact, compact(&expected));
}

#[test]
fn sql_inventory_preserves_skips_exclusions_and_unknown_functions() {
    for matched in [false, true] {
        for statement in ["", "UPDATE unlisted SET value = 1 WHERE id = 2"] {
            check_inventory(statement, matched);
        }
    }
}

fn check_inventory(statement: &str, matched: bool) {
    use serde_json::json;
    let root = scratch();
    fs::create_dir(root.join("node_modules")).unwrap();
    fs::write(root.join("other.js"), "// skipped").unwrap();
    let mut policy = String::from(
        r#"schema_version = 0
[[sink]]
callee = { import="./db", name="query" }
sql_arg = 0
params_arg = 1
dialect = "sqlite"
[sink.tables.t]
key = "id"
action_for = { UPDATE="update" }
"#,
    );
    if matched {
        policy.push_str("[[entrypoint]]\nmatch={file=\"src/workspace.ts\",export=\"go\"}\nprincipal=\"param:0\"\n");
    }
    fs::write(root.join("policy.toml"), policy).unwrap();
    let param = if matched { "u" } else { "" };
    fs::write(
        root.join(SOURCE),
        format!(
            r#"import {{ query }} from "./db";
export function go({param}) {{ query("{statement}", []); }}
class A {{ @dec run() {{}} }}
"#
        ),
    )
    .unwrap();
    let project: serde_json::Value = serde_json::from_str(&run(&root, "json", false)).unwrap();
    assert_eq!(project["schema"], "veryn.analysis/1");
    assert_eq!(project["policy_status"], "loaded");
    assert_eq!(project["inputs"]["policy_present"], true);
    assert_eq!(project["syntax_sinks"], json!([]));
    assert_eq!(project["syntax_guards"], json!([]));
    // JavaScript is indexed by the project but skipped by the deep analysis.
    assert_eq!(
        project["coverage"],
        json!({
            "matching_available": true, "enumeration_complete": false, "lower_bound": true,
            "languages": [
                {"language":"javascript","files":1,"functions":0,"sink_sites":0,
                 "unanalyzed_sink_sites":0,"enumeration_complete":true},
                {"language":"typescript","files":1,"functions":2,"sink_sites":1,
                 "unanalyzed_sink_sites":1,"enumeration_complete":false}
            ],
            "files": [
                {"language":"javascript","path":"other.js","status":"indexed",
                 "causes":[],"diagnostics":[],"functions":0,"sink_sites":0,
                 "unanalyzed_sink_sites":0,"unmatched_calls":0,"dynamic_calls":0,
                 "enumeration_complete":true},
                {"language":"typescript","path":SOURCE,"status":"partial",
                 "causes":["DefinitionSpanGap"],"diagnostics":[],"functions":2,"sink_sites":1,
                 "unanalyzed_sink_sites":1,"unmatched_calls":0,"dynamic_calls":0,
                 "enumeration_complete":false}
            ],
            "functions":2,"sink_sites":1,"unanalyzed_sink_sites":1,
            "unmatched_calls":0,"dynamic_calls":0,"excluded_dirs":["node_modules"],"non_source":{}
        })
    );
    let doc = &project["analysis"];
    assert_eq!(doc["schema"], "veryn.analysis/0");
    let site = format!("{SOURCE}:2:{}", if matched { 25 } else { 24 });
    let tasks = doc["obligations"].as_array().unwrap();
    let inventory = &doc["coverage"];
    assert_eq!(
        inventory["skipped_files"],
        json!([{"path":"other.js","reason":"unsupported_language"}])
    );
    assert_eq!(inventory["excluded_dirs"], json!(["node_modules"]));
    assert_eq!(
        inventory["unknown_functions"],
        json!([{"repo_path":SOURCE,"qualified_symbol":"A::run","disambiguator":0}])
    );
    assert_eq!(doc["unknowns"][0]["cause"], "UnmodeledDecorator");
    assert_eq!(doc["unknowns"][0]["at"], "src/workspace.ts:3:11");
    if statement.is_empty() {
        assert_eq!(tasks.len(), 1);
        assert_eq!(inventory["unmodeled_sinks"], json!([]));
        let task = &tasks[0];
        let causes = if matched {
            vec!["UnsupportedSql"]
        } else {
            vec!["InterproceduralNotSupported", "UnsupportedSql"]
        };
        assert_eq!(
            task["site"],
            json!({"kind":"sink","callee_hint":"query","ordinal":0,"at":site})
        );
        assert_eq!(task["state"], json!({"Unknown":causes}));
        assert_eq!(task["evidence"][0]["unknown_causes"], json!(causes));
        assert_eq!(task["evidence"][0]["fact_origins"], json!([]));
        assert!(task["evidence"][0]["path_witness"].is_null());
        let causes = causes.join(",");
        assert_inventory_summary(
            &root,
            &format!(
                concat!(
                    "veryn. summary v0\n",
                    "obligations=1 established=0 static_candidate=0 unknown=1 conflict=0 unresolved=0\n",
                    "Unknown({}) src/workspace.ts::go sink=query#0 at={} need=Allowed(?,?,?)\n",
                    "coverage files=1 skipped=1 excluded_dirs=1 functions=2 complete=1 partial=0 unknown=1 unmodeled_sinks=0\n",
                ),
                causes, site
            ),
            1,
        );
        return;
    }
    assert!(tasks.is_empty());
    assert_eq!(
        inventory["unmodeled_sinks"],
        json!([{"site":{"function":{"repo_path":SOURCE,"qualified_symbol":"go","disambiguator":0},"kind":"sink","callee_hint":"query","ordinal":0},"at":site}])
    );
    assert_inventory_summary(
        &root,
        concat!(
            "veryn. summary v0\n",
            "obligations=0 established=0 static_candidate=0 unknown=0 conflict=0 unresolved=0\n",
            "coverage files=1 skipped=1 excluded_dirs=1 functions=2 complete=1 partial=0 unknown=1 unmodeled_sinks=1\n",
        ),
        0,
    );
}

/// `unknown` is the project-wide Unknown count: the JavaScript file takes the
/// shared route, so the summary closes with its subtotal and the project line.
fn assert_inventory_summary(root: &Path, subtotal: &str, unknown: u32) {
    assert_eq!(
        run(root, "summary", false),
        [
            "veryn. project summary v1\nDeep analysis (subtotal)\n",
            subtotal,
            "file path=\"src/workspace.ts\" language=\"typescript\" status=partial causes={\"DefinitionSpanGap\"} enumeration_complete=false\n",
            "excluded directory path=\"node_modules\"\n",
            "language=\"javascript\" files=1 functions=0 sink_sites=0 unanalyzed_sink_sites=0 enumeration_complete=true\n",
            "language=\"typescript\" files=1 functions=2 sink_sites=1 unanalyzed_sink_sites=1 enumeration_complete=false\n",
            "Enumeration is incomplete. Observed counts are lower bounds.\n",
            "project coverage policy=\"loaded\" matching=available enumeration_complete=false lower_bound=true files=2 functions=2 sink_sites=1 unanalyzed_sink_sites=1 dynamic_calls=0 unmatched_calls=0 excluded_dirs=1 non_source=0\n",
            "Shared route path=\"other.js\" grammar=\"javascript\" (subtotal)\nveryn. summary v0\n",
            "obligations=0 established=0 static_candidate=0 unknown=0 conflict=0 unresolved=0\n",
            "coverage files=1 skipped=0 excluded_dirs=0 functions=1 complete=1 partial=0 unknown=0 unmodeled_sinks=0\n",
            format!("project obligations total={unknown} established=0 candidate=0 bounded=0 reproduced=0 unknown={unknown} conflict=0 unresolved=0\n").as_str(),
        ].concat()
    );
}

#[test]
fn empty_reached_set_is_distinct_from_absent_taint() {
    #[derive(serde::Deserialize)]
    struct Report {
        obligations: Vec<Finding>,
    }
    #[derive(serde::Deserialize)]
    struct Finding {
        taints: Vec<Taint>,
    }
    #[derive(serde::Deserialize)]
    struct Taint {
        cause: String,
        at: String,
        reached: Vec<String>,
    }

    let bad_guard = variant(
        "\n  await requireWorkspaceAdmin(user, ws);",
        "\n  await requireWorkspaceAdmin(user);",
    );
    let bad_sink = variant("saveWorkspace(other, { name })", "saveWorkspace()");
    for (root, has_taint) in [(&bad_guard, true), (&bad_sink, false)] {
        let report: Report = serde_json::from_str(&run(root, "json", false)).unwrap();
        let [_, _, wrong] = report.obligations.as_slice() else {
            panic!("expected three obligations")
        };
        let text = run(root, "summary", false);
        assert_eq!(run(root, "summary", true), text);
        assert!(text.contains("Unknown(UnboundResource) src/workspace.ts::renameWrongResource "));
        assert!(
            text.contains("  taint: DynamicCall at=src/workspace.ts:26:9 reaches user#0,ws#0\n")
        );
        if has_taint {
            let [taint] = wrong.taints.as_slice() else {
                panic!("expected one real guard taint")
            };
            assert_eq!(taint.cause, "UnboundResource");
            assert_eq!(taint.at, "src/workspace.ts:19:9");
            assert!(taint.reached.is_empty());
            assert!(
                text.contains("\n  taint: UnboundResource at=src/workspace.ts:19:9 reaches []\n")
            );
            assert_eq!(text.matches("  taint: ").count(), 2);
        } else {
            assert!(wrong.taints.is_empty());
            assert_eq!(text.matches("  taint: ").count(), 1);
            assert!(!text.contains("  taint: UnboundResource"));
        }
        assert!(text.lines().all(|line| line == line.trim_end()));
    }
}

#[test]
fn multiple_causes_count_once_and_only_real_taints_are_printed() {
    let tainted = variant(
        "await checks[kind](user, ws);",
        "await checks[kind](user, ws);\n  await checks.admin(user, ws);",
    );
    let text = run(&tainted, "summary", false);
    assert!(text.contains(concat!(
        "obligations=3 established=1 static_candidate=1 unknown=1 conflict=0 unresolved=0\n",
        "Unknown(DynamicCall,OpaqueCall) src/workspace.ts::renameDynamic sink=saveWorkspace#0 at=src/workspace.ts:28:9 need=Allowed(user#0,update,ws#0)\n",
        "  taint: DynamicCall at=src/workspace.ts:26:9 reaches user#0,ws#0\n",
        "  taint: OpaqueCall at=src/workspace.ts:27:9 reaches user#0,ws#0\n",
    )));
    assert_eq!(text.matches("  taint:").count(), 2);

    let module = project(
        "import { saveWorkspace } from './db';\n\nsaveWorkspace(0);\nclass A { @dec run() {} }\n",
    );
    assert_eq!(
        run(&module, "summary", false),
        concat!(
            "veryn. summary v0\n",
            "obligations=1 established=0 static_candidate=0 unknown=1 conflict=0 unresolved=0\n",
            "Unknown(InterproceduralNotSupported,UnsupportedConstruct) src/workspace.ts::<module> sink=saveWorkspace#0 at=src/workspace.ts:3:1 need=Allowed(?,update,?)\n",
            "coverage files=3 skipped=0 excluded_dirs=0 functions=6 complete=4 partial=1 unknown=1 unmodeled_sinks=0\n",
        )
    );
}

#[test]
fn unbound_sink_has_no_fabricated_resource_or_witness() {
    let root = variant("saveWorkspace(other, { name })", "saveWorkspace()");
    let text = run(&root, "summary", false);
    assert!(text.contains(
        "obligations=3 established=1 static_candidate=0 unknown=2 conflict=0 unresolved=0\n"
    ));
    assert!(text.contains("Unknown(UnboundResource) src/workspace.ts::renameWrongResource sink=saveWorkspace#0 at=src/workspace.ts:20:9 need=Allowed(?,update,?)\ncoverage "));
    assert!(!text.contains("  witness:") && !text.contains("  missing:"));
    let base = fs::read_to_string(Path::new(FAMILY).join("expected.summary")).unwrap();
    let (before, rest) = base.split_once("StaticCandidate ").unwrap();
    let (_, coverage) = rest.split_once("coverage ").unwrap();
    let before = before.replace(
        "static_candidate=1 unknown=1",
        "static_candidate=0 unknown=2",
    );
    assert_eq!(
        text,
        format!(
            "{before}Unknown(UnboundResource) src/workspace.ts::renameWrongResource sink=saveWorkspace#0 at=src/workspace.ts:20:9 need=Allowed(?,update,?)\ncoverage {coverage}"
        )
    );
}

#[test]
fn origins_and_near_misses_retain_numeric_order_and_guard_ordinals() {
    let origins = variant(
        "    await requireServiceWrite(user, ws);",
        "    await requireServiceWrite(user, ws);\n    await requireWorkspaceAdmin(user, ws);",
    );
    let text = run(&origins, "summary", false);
    assert_eq!(text.matches("  via:").count(), 3);
    assert!(text.contains(concat!(
        "  via: requireServiceWrite#0 at=src/workspace.ts:8:11 ServiceWrite(user#0,ws#0)\n",
        "  via: requireWorkspaceAdmin#0 at=src/workspace.ts:9:11 WorkspaceAdmin(user#0,ws#0)\n",
        "  via: requireWorkspaceAdmin#1 at=src/workspace.ts:11:11 WorkspaceAdmin(user#0,ws#0)\n",
    )));

    let text = join_summary(
        "await requireWorkspaceAdmin(user,ws);\n\n\n\n\n\n  await requireWorkspaceAdmin(user,other);\n  saveWorkspace(flag);",
    );
    assert!(text.contains(concat!(
        "  missing: no derivation for flag#0; requireWorkspaceAdmin#0 at=src/workspace.ts:4:9 covers ws#0; ",
        "requireWorkspaceAdmin#1 at=src/workspace.ts:10:9 covers other#0\n",
    )));
}

fn join_summary(body: &str) -> String {
    let root = project(&format!(
        "import {{ requireServiceWrite, requireWorkspaceAdmin }} from './auth';\n\
         import {{ saveWorkspace }} from './db';\n\
         export async function renameJoin(user,ws,other,flag) {{\n  {body}\n}}\n"
    ));
    run(&root, "summary", false)
}

#[test]
fn witness_keeps_path_order_and_a_prior_explanation_without_a_sink_note() {
    let nested = join_summary(
        "if (flag) {\n    if (other) { await requireWorkspaceAdmin(user,ws); }\n  } else { await requireServiceWrite(user,ws); }\n  saveWorkspace(ws);",
    );
    assert!(nested.contains(concat!(
        "  witness: entry -> branch true at=src/workspace.ts:4:7 -> branch false at=src/workspace.ts:5:9 -> sink\n",
        "  missing: no derivation for ws#0\n",
    )));
    let changed = join_summary(
        "await requireWorkspaceAdmin(user,ws);\n  ws=other;\n  if(flag) { await requireServiceWrite(user,ws); }\n  saveWorkspace(ws);",
    );
    assert!(changed.contains(concat!(
        "  witness: entry -> branch false at=src/workspace.ts:6:6 -> sink\n",
        "  missing: established on ws#0; sink resource is other#0 (reassigned at 5:6) at=src/workspace.ts:5:6; ",
        "requireWorkspaceAdmin#0 at=src/workspace.ts:4:9 covers ws#0\n",
    )));
}

#[test]
fn repeated_sinks_use_original_utf8_byte_columns() {
    let text = join_summary("/*é*/ saveWorkspace(ws); saveWorkspace(ws);");
    assert_eq!(text.matches("StaticCandidate ").count(), 2);
    assert!(text.contains("sink=saveWorkspace#0 at=src/workspace.ts:4:10 "));
    assert!(text.contains("sink=saveWorkspace#1 at=src/workspace.ts:4:29 "));
}

#[test]
fn compact_oracle_preserves_escaped_quotes_backslashes_and_inner_spaces() {
    let pretty = r#"{ "z": "a \" b", "a": "\\", "b": [ "λ x" ] }"#;
    assert_eq!(
        compact(pretty),
        concat!(r#"{"z":"a \" b","a":"\\","b":["λ x"]}"#, "\n")
    );
}

#[test]
fn protected_call_and_rejection_have_distinct_unwind_locations() {
    // The joint case selects the first missing path. Moving the call outside
    // the try leaves only rejection capable of reaching the handler.
    for (prefix, operation, guard, unwind, sink) in [
        (
            "",
            "await requireWorkspaceAdmin(user,ws)",
            "4:15",
            "4:15",
            "5:3",
        ),
        (
            "const p = requireWorkspaceAdmin(user,ws);\n  ",
            "await p",
            "4:13",
            "5:9",
            "6:3",
        ),
    ] {
        for exits in [false, true] {
            let handler = if exits { " return; " } else { "" };
            let root = project(&format!(
                "import {{ requireWorkspaceAdmin }} from './auth';\n\
                 import {{ loadWorkspace, saveWorkspace }} from './db';\n\
                 export async function renameJoin(user,wsId) {{ const ws = await loadWorkspace(wsId);\n  {prefix}try {{ {operation}; }} catch {{{handler}}}\n  saveWorkspace(ws);\n}}\n"
            ));
            let json = run(&root, "json", false);
            assert_eq!(compact(&run(&root, "json", true)), json);
            let summary = run(&root, "summary", false);
            let id = "b3:a745081cdb39bc7721570012632b2e42b2bef9b81848ff9d3a98c34d87a31727";
            assert!(json.contains(&format!(r#""obligations":[{{"id":"{id}","#)));
            assert!(json.contains(&format!(r#""obligation":"{id}","#)));
            let (class, details) = if exits {
                let origin = format!(
                    r#""fact_origins":[{{"at":"{SOURCE}:{guard}","site":{{"function":{{"repo_path":"{SOURCE}","qualified_symbol":"renameJoin","disambiguator":0}},"kind":"guard","callee_hint":"requireWorkspaceAdmin","ordinal":0}},"fact":"WorkspaceAdmin(user#0,ws#0)"}}],"path_witness":null,"near_misses":[],"unknown_causes":[]"#
                );
                assert!(json.contains(&origin), "{json}");
                (
                    "EstablishedUnderModel",
                    format!(
                        "  via: requireWorkspaceAdmin#0 at={SOURCE}:{guard} WorkspaceAdmin(user#0,ws#0)\n"
                    ),
                )
            } else {
                let path = format!(
                    r#""fact_origins":[],"path_witness":{{"steps":[{{"at":"{SOURCE}:{unwind}","note":"completion unwind"}},{{"at":"{SOURCE}:{sink}","note":"no derivation for ws#0"}}]}},"near_misses":[],"unknown_causes":[]"#
                );
                assert!(json.contains(&path), "{json}");
                (
                    "StaticCandidate",
                    format!(
                        "  witness: entry -> completion unwind at={SOURCE}:{unwind} -> sink\n  missing: no derivation for ws#0\n"
                    ),
                )
            };
            assert!(json.contains(&format!(r#""site":{{"kind":"sink","callee_hint":"saveWorkspace","ordinal":0,"at":"{SOURCE}:{sink}"}},"state":{{"Resolved":"{class}"}}"#)));
            assert_eq!(
                summary,
                format!(
                    "veryn. summary v0\nobligations=1 established={} static_candidate={} unknown=0 conflict=0 unresolved=0\n\
                 {class} {SOURCE}::renameJoin sink=saveWorkspace#0 at={SOURCE}:{sink} need=Allowed(user#0,update,ws#0)\n\
                 {details}coverage files=3 skipped=0 excluded_dirs=0 functions=5 complete=5 partial=0 unknown=0 unmodeled_sinks=0\n",
                    u8::from(exits),
                    u8::from(!exits)
                )
            );
        }
    }
}

#[test]
fn protected_catch_var_cannot_exchange_facts_with_undefined() {
    for (guard, sink) in [("undefined", "e"), ("e", "undefined")] {
        for overwrite in ["", " = undefined"] {
            let root = project(&format!(
                "import {{ requireWorkspaceAdmin }} from './auth';\n\
                 import {{ loadWorkspace, saveWorkspace }} from './db';\n\
                 export async function renameJoin(user,wsId) {{ const ws = await loadWorkspace(wsId);\n  try {{ await requireWorkspaceAdmin(user,ws); }} catch (e) {{\n    var e{overwrite};\n    await requireWorkspaceAdmin(user,{guard});\n    saveWorkspace({sink});\n  }}\n}}\n"
            ));
            let json = run(&root, "json", false);
            assert_eq!(compact(&run(&root, "json", true)), json);
            let summary = run(&root, "summary", false);
            assert!(json.contains(r#""obligations":[{"id":"b3:a745081cdb39bc7721570012632b2e42b2bef9b81848ff9d3a98c34d87a31727""#));
            if overwrite.is_empty() {
                // The payload of a call-only try is an opaque value: it never
                // trades facts with `undefined`, so neither side is proved.
                assert!(
                    json.contains(r#""state":{"Resolved":"StaticCandidate"}"#),
                    "{json}"
                );
                assert!(json.contains(r#""fact_origins":[],"path_witness":{"steps":[{"at":"src/workspace.ts:4:15","note":"completion unwind"}"#));
                let need = if sink == "e" { "e#1" } else { "undefined" };
                assert!(summary.contains(&format!("StaticCandidate src/workspace.ts::renameJoin sink=saveWorkspace#0 at=src/workspace.ts:7:5 need=Allowed(user#0,update,{need})")));
                assert!(summary.contains("established=0 static_candidate=1 unknown=0"));
            } else {
                // Both sides are `undefined` here. An awaited check in the handler of
                // a check that failed gives no proof any more.
                assert!(
                    json.contains(r#""state":{"Unknown":["MayMutation"]}"#),
                    "{json}"
                );
                assert!(json.contains(r#""fact_origins":[],"path_witness":null"#));
                assert!(!summary.contains("  via: "));
            }
        }
    }
}
