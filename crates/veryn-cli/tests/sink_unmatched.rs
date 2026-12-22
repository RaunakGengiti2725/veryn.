//! A `[[sink]]` entry that matches no call must never leave a clean, complete
//! report. An unmatched `[[guard]]` entry is listed only. Inert fixtures.
use serde_json::{Value, json};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::{Command, Output},
    time::{SystemTime, UNIX_EPOCH},
};

const PY_ENTRY: &str = r#"schema_version = 0

[[entrypoint]]
match = { file = "app/api.py", export = "delete_item" }
principal = "param:0"
"#;

const PY_API: &str =
    "from app.store import remove\n\n\ndef delete_item(user, item):\n    remove(item)\n";

fn ts_entry(file: &str) -> String {
    format!(
        "schema_version = 0\n\n[[entrypoint]]\nmatch = {{ file = \"{file}\", export = \"deleteItem\" }}\nprincipal = \"param:0\"\n"
    )
}

fn sink(import: &str, name: &str, method: Option<&str>, action: &str) -> String {
    let method = method
        .map(|m| format!(", method = \"{m}\""))
        .unwrap_or_default();
    format!(
        "\n[[sink]]\ncallee = {{ import = \"{import}\", name = \"{name}\"{method} }}\naction = \"{action}\"\nresource = \"arg:0\"\n"
    )
}

/// The form in which an explicit sink matches on each language.
fn sink_in(file: &str, import: &str, name: &str) -> String {
    if file.ends_with(".ts") {
        return sink(import, name, None, "delete");
    }
    format!(
        "\n[[sink]]\ncallee = {{ lang = \"javascript\", module = \"{import}\", name = \"{name}\" }}\naction = \"delete\"\nresource = \"arg:0\"\n"
    )
}

fn guard(import: &str, name: &str) -> String {
    format!(
        "\n[[guard]]\ncallee = {{ import = \"{import}\", name = \"{name}\" }}\nkind = \"async_throws\"\nestablishes = {{ pred = \"Authenticated\", args = [\"arg:0\"] }}\n"
    )
}

fn project(files: &[(&str, &str)]) -> PathBuf {
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let id = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "veryn-unmatched-{}-{id}-{stamp}",
        std::process::id()
    ));
    fs::create_dir(&dir).unwrap();
    for (name, body) in files {
        let path = dir.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::File::create_new(path)
            .unwrap()
            .write_all(body.as_bytes())
            .unwrap();
    }
    dir
}

fn run(root: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_veryn"))
        .arg("analyze")
        .arg(root)
        .args(args)
        .output()
        .unwrap()
}

/// The JSON report with the coverage of the project. `veryn analyze` exits 0 whenever
/// it writes a report, also an incomplete one.
#[track_caller]
fn report(root: &Path) -> Value {
    let o = run(root, &["--coverage", "--format=json"]);
    assert!(o.status.success(), "{o:?}");
    serde_json::from_slice(&o.stdout).unwrap()
}

fn entry(kind: &str, index: u64, callee: &str, reason: &str) -> Value {
    json!({ "callee": callee, "index": index, "kind": kind, "reason": reason })
}

/// Every obligation state of the report, wherever it is written, in order.
fn states(r: &Value) -> Vec<Value> {
    let mut out = Vec::new();
    fn walk(v: &Value, out: &mut Vec<Value>) {
        match v {
            Value::Object(m) => {
                if let Some(Value::Array(list)) = m.get("obligations") {
                    for o in list {
                        if let Some(s) = o.get("state") {
                            out.push(s.clone());
                        }
                    }
                }
                for v in m.values() {
                    walk(v, out);
                }
            }
            Value::Array(list) => list.iter().for_each(|v| walk(v, out)),
            _ => {}
        }
    }
    walk(r, &mut out);
    out
}

#[track_caller]
fn unmatched(r: &Value) -> Value {
    r["coverage"]
        .get("unmatched_policy_entries")
        .cloned()
        .unwrap_or(Value::Null)
}

#[test]
fn unmatched_python_import_sink_is_not_complete() {
    let policy = format!("{PY_ENTRY}{}", sink("app.store", "remove", None, "delete"));
    let root = project(&[("policy.toml", &policy), ("app/api.py", PY_API)]);
    let r = report(&root);
    assert_eq!(r["coverage"]["enumeration_complete"], false, "{r:#}");
    assert_eq!(r["coverage"]["lower_bound"], true);
    assert_eq!(
        unmatched(&r),
        json!([entry("sink", 0, "app.store.remove", "no_site")])
    );
    assert!(states(&r).is_empty(), "{r:#}");
    let text = String::from_utf8(run(&root, &[]).stdout).unwrap();
    assert!(
        text.contains("policy entry matches no call: sink[0] app.store.remove (no_site)"),
        "{text}"
    );
}

/// The language form of the same entry matches, so it stays out of the list.
#[test]
fn matched_sinks_stay_complete() {
    let lang = format!(
        "{PY_ENTRY}\n[[sink]]\ncallee = {{ lang = \"python\", module = \"app.store\", name = \"remove\" }}\naction = \"delete\"\nresource = \"arg:0\"\n"
    );
    let sql = format!(
        "{PY_ENTRY}\n[[sink]]\ncallee = {{ import = \"app.store\", name = \"db\", method = \"query\" }}\nsql_arg = 0\nparams_arg = 1\ndialect = \"postgres\"\n\n[sink.tables.items]\nkey = \"id\"\naction_for = {{ DELETE = \"delete\" }}\n"
    );
    let sql_api = "from app.store import db\n\n\ndef delete_item(user, item):\n    db.query(\"DELETE FROM items WHERE id = %s\", [item.id])\n";
    let ts = format!(
        "{}{}",
        ts_entry("app/api.ts"),
        sink("./store", "remove", None, "delete")
    );
    let ts_api = "import { remove } from \"./store\";\n\nexport function deleteItem(user, item) {\n  remove(item);\n}\n";
    for (policy, file, body) in [
        (lang.as_str(), "app/api.py", PY_API),
        (sql.as_str(), "app/api.py", sql_api),
        (ts.as_str(), "app/api.ts", ts_api),
    ] {
        let r = report(&project(&[("policy.toml", policy), (file, body)]));
        assert_eq!(unmatched(&r), Value::Null, "{policy}\n{r:#}");
        assert!(!states(&r).is_empty(), "{policy}\n{r:#}");
        let files_complete = r["coverage"]["files"]
            .as_array()
            .unwrap()
            .iter()
            .all(|f| f["enumeration_complete"] == true);
        assert_eq!(
            r["coverage"]["enumeration_complete"], files_complete,
            "{policy}"
        );
    }
}

/// One entry matches, one does not, on TypeScript and JavaScript. The matched one
/// keeps its verdict.
#[test]
fn unmatched_sink_beside_matched_sink() {
    for file in ["app/api.ts", "app/api.js"] {
        let listed = if file.ends_with(".ts") {
            "./store.purge"
        } else {
            "javascript:./store.purge"
        };
        let api = "import { remove } from \"./store\";\n\nexport function deleteItem(user, item) {\n  remove(item);\n}\n";
        let alone = format!("{}{}", ts_entry(file), sink_in(file, "./store", "remove"));
        let both = format!("{alone}{}", sink_in(file, "./store", "purge"));
        let before = report(&project(&[("policy.toml", &alone), (file, api)]));
        let after = report(&project(&[("policy.toml", &both), (file, api)]));
        assert!(!states(&before).is_empty(), "{file}\n{before:#}");
        assert_eq!(states(&after), states(&before), "{file}");
        assert_eq!(after["coverage"]["enumeration_complete"], false, "{file}");
        assert_eq!(
            unmatched(&after),
            json!([entry("sink", 1, listed, "no_site")]),
            "{file}"
        );
    }
}

/// Names are compared whole: a call of `subquery` is no site of `query`.
#[test]
fn a_longer_name_is_no_site_of_a_shorter_one() {
    let api = "import { subquery } from \"./store\";\n\nexport function deleteItem(user, item) {\n  subquery(item);\n}\n";
    let policy = format!(
        "{}{}{}",
        ts_entry("app/api.ts"),
        sink("./store", "query", None, "delete"),
        sink("./store", "subquery", None, "delete")
    );
    let r = report(&project(&[("policy.toml", &policy), ("app/api.ts", api)]));
    assert_eq!(
        unmatched(&r),
        json!([entry("sink", 0, "./store.query", "no_site")]),
        "{r:#}"
    );
}

/// Two entries with the same method and action. The engine records which entry it
/// matched a call to, so only that one counts as matched.
#[test]
fn a_call_credits_only_the_entry_it_was_matched_to() {
    let api = "import { db } from \"./a\";\n\nexport function deleteItem(user, item) {\n  db.execute(item);\n}\n";
    for action in ["delete", "update"] {
        let file = "app/api.ts";
        let policy = format!(
            "{}{}{}",
            ts_entry(file),
            sink("./a", "db", Some("execute"), "delete"),
            sink("./b", "db", Some("execute"), action)
        );
        let r = report(&project(&[("policy.toml", &policy), (file, api)]));
        assert!(!states(&r).is_empty(), "{file} {action}\n{r:#}");
        assert_eq!(r["coverage"]["enumeration_complete"], false);
        assert_eq!(
            unmatched(&r),
            json!([entry("sink", 1, "./b.db.execute", "no_site")]),
            "{file} {action}"
        );
    }
}

fn sql_sink(import: &str, name: &str, method: Option<&str>) -> String {
    let method = method
        .map(|m| format!(", method = \"{m}\""))
        .unwrap_or_default();
    format!(
        "\n[[sink]]\ncallee = {{ import = \"{import}\", name = \"{name}\"{method} }}\nsql_arg = 0\nparams_arg = 1\ndialect = \"postgres\"\n\n[sink.tables.items]\nkey = \"id\"\naction_for = {{ DELETE = \"delete\" }}\n"
    )
}

/// One module named from two folder depths, as an ordinary project does. Both entries
/// are used, so none is listed; with only one of them used the other one is.
#[test]
fn one_module_under_two_import_texts() {
    let call = |import: &str| {
        format!(
            "import {{ one }} from \"{import}\";\n\nexport function deleteItem(user, item) {{\n  one(\"DELETE FROM items WHERE id = $1\", [item.id]);\n}}\n"
        )
    };
    let policy = format!(
        "{}{}{}",
        ts_entry("src/api.ts"),
        sql_sink("./lib/db.js", "one", None),
        sql_sink("../lib/db.js", "one", None)
    );
    let near = ("src/api.ts", call("./lib/db.js"));
    let far = ("src/deep/api.ts", call("../lib/db.js"));
    let lib = (
        "src/lib/db.ts",
        "export function one(sql, params) {}\n".to_owned(),
    );
    let run = |files: &[&(&str, String)]| {
        let mut all = vec![("policy.toml", policy.as_str())];
        all.extend(files.iter().map(|(name, body)| (*name, body.as_str())));
        report(&project(&all))
    };
    let both = run(&[&near, &far, &lib]);
    assert_eq!(states(&both).len(), 2, "{both:#}");
    assert_eq!(unmatched(&both), Value::Null, "{both:#}");
    let only = run(&[&near, &lib]);
    assert_eq!(states(&only).len(), 1, "{only:#}");
    assert_eq!(only["coverage"]["enumeration_complete"], false);
    assert_eq!(
        unmatched(&only),
        json!([entry("sink", 1, "../lib/db.js.one", "no_site")])
    );
}

/// Import `a.b` with name `c` and import `a` with name `b` and method `c` read the
/// same when joined. The call of one is no call of the other.
#[test]
fn callees_that_read_the_same_are_told_apart() {
    let api =
        "import { c } from \"a.b\";\n\nexport function deleteItem(user, item) {\n  c(item);\n}\n";
    let policy = format!(
        "{}{}{}",
        ts_entry("app/api.ts"),
        sink("a.b", "c", None, "delete"),
        sink("a", "b", Some("c"), "delete")
    );
    let r = report(&project(&[("policy.toml", &policy), ("app/api.ts", api)]));
    assert_eq!(
        unmatched(&r),
        json!([entry("sink", 1, "a.b.c", "no_site")]),
        "{r:#}"
    );
}

/// A call that could not be resolved has only a name. If two entries fit it, neither
/// counts as matched; a single one does.
#[test]
fn an_unresolved_call_that_fits_two_entries_credits_neither() {
    let api = "def delete_item(user, item, store):\n    store.query(\"DELETE FROM items WHERE id = %s\", [item.id])\n";
    let one = format!("{PY_ENTRY}{}", sql_sink("app.a", "db", Some("query")));
    let two = format!("{one}{}", sql_sink("app.b", "db", Some("query")));
    let r = report(&project(&[("policy.toml", &one), ("app/api.py", api)]));
    assert!(!states(&r).is_empty(), "{r:#}");
    assert_eq!(unmatched(&r), Value::Null, "{r:#}");
    let r = report(&project(&[("policy.toml", &two), ("app/api.py", api)]));
    assert_eq!(r["coverage"]["enumeration_complete"], false);
    assert_eq!(
        unmatched(&r),
        json!([
            entry("sink", 0, "app.a.db.query", "ambiguous"),
            entry("sink", 1, "app.b.db.query", "ambiguous")
        ])
    );
}

/// The name of an unresolved call is compared whole: `subquery` fits the entry
/// `subquery` and not `query`, so it is not ambiguous.
#[test]
fn an_unresolved_call_does_not_fit_a_shorter_name() {
    let api = "def delete_item(user, item, store):\n    store.subquery(\"DELETE FROM items WHERE id = %s\", [item.id])\n";
    let policy = format!(
        "{PY_ENTRY}{}{}",
        sql_sink("app.a", "db", Some("query")),
        sql_sink("app.b", "db", Some("subquery"))
    );
    let r = report(&project(&[("policy.toml", &policy), ("app/api.py", api)]));
    assert!(!states(&r).is_empty(), "{r:#}");
    assert_eq!(
        unmatched(&r),
        json!([entry("sink", 0, "app.a.db.query", "no_site")]),
        "{r:#}"
    );
}

/// An unresolved call has the action of no explicit entry, so it fits only the SQL
/// entry with its name and is not ambiguous.
#[test]
fn an_unresolved_call_does_not_fit_an_entry_with_another_action() {
    let api = "def delete_item(user, item, store):\n    store.query(\"DELETE FROM items WHERE id = %s\", [item.id])\n";
    let policy = format!(
        "{PY_ENTRY}{}{}",
        sql_sink("app.a", "db", Some("query")),
        sink("app.b", "db", Some("query"), "update")
    );
    let r = report(&project(&[("policy.toml", &policy), ("app/api.py", api)]));
    assert!(!states(&r).is_empty(), "{r:#}");
    assert_eq!(
        unmatched(&r),
        json!([entry("sink", 1, "app.b.db.query", "no_site")]),
        "{r:#}"
    );
}

/// An imported explicit sink matches nothing on JavaScript and Python today. The run
/// must not read as clean.
#[test]
fn import_form_on_javascript_is_not_complete() {
    let api = "import { remove } from \"./store\";\n\nexport function deleteItem(user, item) {\n  remove(item);\n}\n";
    let policy = format!(
        "{}{}",
        ts_entry("app/api.js"),
        sink("./store", "remove", None, "delete")
    );
    let r = report(&project(&[("policy.toml", &policy), ("app/api.js", api)]));
    assert!(states(&r).is_empty(), "{r:#}");
    assert_eq!(r["coverage"]["enumeration_complete"], false);
    assert_eq!(
        unmatched(&r),
        json!([entry("sink", 0, "./store.remove", "no_site")])
    );
}

/// A sink inside a helper is reported at its caller. The call still counts for the
/// entry that it was matched to, and only for that one.
#[test]
fn a_sink_inside_a_helper_counts_as_matched() {
    let api = "import { remove } from \"./a\";\n\nfunction drop(item) {\n  remove(item);\n}\n\nexport function deleteItem(user, item) {\n  drop(item);\n}\n";
    let policy = format!(
        "{}{}{}",
        ts_entry("app/api.ts"),
        sink("./a", "remove", None, "delete"),
        sink("./b", "remove", None, "delete")
    );
    let r = report(&project(&[("policy.toml", &policy), ("app/api.ts", api)]));
    assert!(!states(&r).is_empty(), "{r:#}");
    assert_eq!(
        unmatched(&r),
        json!([entry("sink", 1, "./b.remove", "no_site")]),
        "{r:#}"
    );
}

/// The only call of the sink stands in a function that no entrypoint reaches. The entry
/// counts as matched, and the report says that the call was not decided.
#[test]
fn sink_called_only_outside_entrypoints() {
    let api = "import { remove } from \"./store\";\n\nexport function deleteItem(user, item) {\n  return item;\n}\n\nexport function other(item) {\n  remove(item);\n}\n";
    let policy = format!(
        "{}{}",
        ts_entry("app/api.ts"),
        sink("./store", "remove", None, "delete")
    );
    let r = report(&project(&[("policy.toml", &policy), ("app/api.ts", api)]));
    assert_eq!(unmatched(&r), Value::Null, "{r:#}");
    assert_eq!(
        states(&r),
        [json!({ "Unknown": ["InterproceduralNotSupported"] })],
        "{r:#}"
    );
    assert_eq!(r["coverage"]["sink_sites"], 1, "{r:#}");
    assert_eq!(r["coverage"]["unanalyzed_sink_sites"], 1, "{r:#}");
}

/// A language callee is matched by its name alone, so a wrong `module` still counts as
/// matched. The call must then stay visible as a sink site that was not analyzed. Go has
/// syntax-only coverage, Python has deep analysis.
#[test]
fn syntax_sink_with_wrong_module_shows_its_site() {
    let go =
        "package app\n\nfunc DeleteItem(user User, item string) {\n\tuser.Items.Remove(item)\n}\n";
    let python = "def delete_item(user, item):\n    user.items.remove(item)\n";
    for (lang, name, entrypoint, file, code) in [
        (
            "python",
            "remove",
            PY_ENTRY.to_owned(),
            "app/api.py",
            python,
        ),
        ("go", "Remove", ts_entry("app/api.ts"), "app/api.go", go),
    ] {
        let policy = format!(
            "{entrypoint}\n[[sink]]\ncallee = {{ lang = \"{lang}\", module = \"app.stor\", name = \"{name}\" }}\naction = \"delete\"\nresource = \"arg:0\"\n"
        );
        let r = report(&project(&[("policy.toml", &policy), (file, code)]));
        assert_eq!(unmatched(&r), Value::Null, "{lang}\n{r:#}");
        assert_eq!(r["coverage"]["enumeration_complete"], true, "{lang}");
        assert_eq!(r["coverage"]["sink_sites"], 1, "{lang}\n{r:#}");
        assert_eq!(r["coverage"]["unanalyzed_sink_sites"], 1, "{lang}\n{r:#}");
        if lang == "go" {
            let listed = r["syntax_sinks"].as_array().unwrap();
            assert_eq!(listed.len(), 1, "{r:#}");
            assert_eq!(
                listed[0]["state"],
                json!({ "Unknown": ["UnsupportedLanguage"] })
            );
        } else {
            assert_eq!(states(&r), [json!({ "Unknown": ["OpaqueCall"] })], "{r:#}");
        }
    }
}

/// The new side of a comparison removes the only call of a sink. That side is incomplete,
/// the old side is not, although both use the same policy.
#[test]
fn removing_the_only_call_makes_that_side_incomplete() {
    let policy = format!(
        "{}{}",
        ts_entry("app/api.ts"),
        sink("./store", "remove", None, "delete")
    );
    let before = "import { remove } from \"./store\";\n\nexport function deleteItem(user, item) {\n  remove(item);\n}\n";
    let after = "export function deleteItem(user, item) {\n  return item;\n}\n";
    let side = |code: &str| project(&[("policy.toml", &policy), ("app/api.ts", code)]);
    let o = Command::new(env!("CARGO_BIN_EXE_veryn"))
        .arg("diff")
        .args([side(before), side(after)])
        .arg("--format=json")
        .output()
        .unwrap();
    assert_eq!(o.status.code(), Some(3), "{o:?}");
    let r: Value = serde_json::from_slice(&o.stdout).unwrap();
    assert_eq!(r["base"]["incomplete"], json!([]), "{r:#}");
    assert_eq!(
        r["head"]["incomplete"],
        json!([
            "enumeration_incomplete",
            "lower_bound",
            "unmatched_policy_entries"
        ]),
        "{r:#}"
    );
}

/// A misspelled guard is listed. Findings and completeness are as without it.
#[test]
fn unmatched_guard_is_listed() {
    let api = "import { remove } from \"./store\";\nimport { requireAdmin } from \"./auth\";\n\nexport async function deleteItem(user, item) {\n  await requireAdmin(user, item);\n  remove(item);\n}\n";
    let base = format!(
        "{}{}",
        ts_entry("app/api.ts"),
        sink("./store", "remove", None, "delete")
    );
    let typo = format!("{base}{}", guard("./auth", "requireAdmn"));
    let before = report(&project(&[("policy.toml", &base), ("app/api.ts", api)]));
    let after = report(&project(&[("policy.toml", &typo), ("app/api.ts", api)]));
    assert_eq!(
        before["coverage"]["enumeration_complete"], true,
        "{before:#}"
    );
    assert_eq!(after["coverage"]["enumeration_complete"], true, "{after:#}");
    assert_eq!(states(&after), states(&before));
    assert_eq!(
        unmatched(&after),
        json!([entry("guard", 0, "./auth.requireAdmn", "no_site")])
    );
    let sarif = run(
        &project(&[("policy.toml", &typo), ("app/api.ts", api)]),
        &["--coverage", "--format=sarif"],
    );
    let sarif: Value = serde_json::from_slice(&sarif.stdout).unwrap();
    let props = &sarif["runs"][0]["properties"]["veryn"];
    // Listed, but not a reason for an incomplete run.
    assert!(
        !props["incomplete"]
            .as_array()
            .unwrap()
            .contains(&json!("unmatched_policy_entries")),
        "{props:#}"
    );
    assert_eq!(
        props["unmatched_policy_entries"],
        json!([entry("guard", 0, "./auth.requireAdmn", "no_site")])
    );
}

/// The run is incomplete, and `veryn analyze` still exits 0 because it wrote a
/// report. SARIF names the reason.
#[test]
fn unmatched_entry_exit_status_and_flag() {
    let policy = format!("{PY_ENTRY}{}", sink("app.store", "remove", None, "delete"));
    let root = project(&[("policy.toml", &policy), ("app/api.py", PY_API)]);
    let o = run(&root, &["--format=sarif"]);
    assert!(o.status.success(), "{o:?}");
    let sarif: Value = serde_json::from_slice(&o.stdout).unwrap();
    let props = &sarif["runs"][0]["properties"]["veryn"];
    let reasons = props["incomplete"].as_array().unwrap();
    assert!(
        reasons.contains(&json!("unmatched_policy_entries")),
        "{props:#}"
    );
    assert_eq!(
        props["unmatched_policy_entries"],
        json!([entry("sink", 0, "app.store.remove", "no_site")])
    );
}

/// A project with only TypeScript files writes a report without project coverage unless
/// `--coverage` is given. Such a report would read as clean, so a run with an unmatched
/// sink always writes the project report. A run in which every sink matches does not.
#[test]
fn typescript_alone_without_the_coverage_flag() {
    let api = "import { remove } from \"./store\";\n\nexport function deleteItem(user, item) {\n  remove(item);\n}\n";
    let good = format!(
        "{}{}",
        ts_entry("app/api.ts"),
        sink("./store", "remove", None, "delete")
    );
    let bad = format!("{good}{}", sink("./store", "purge", None, "delete"));
    let json = |policy: &str, format: &str| -> Value {
        let root = project(&[("policy.toml", policy), ("app/api.ts", api)]);
        let o = run(&root, &[format]);
        assert!(o.status.success(), "{o:?}");
        serde_json::from_slice(&o.stdout).unwrap()
    };
    let r = json(&bad, "--format=json");
    assert_eq!(r["coverage"]["enumeration_complete"], false, "{r:#}");
    assert_eq!(
        unmatched(&r),
        json!([entry("sink", 1, "./store.purge", "no_site")])
    );
    let sarif = json(&bad, "--format=sarif");
    let reasons = &sarif["runs"][0]["properties"]["veryn"]["incomplete"];
    assert!(
        reasons
            .as_array()
            .unwrap()
            .contains(&json!("unmatched_policy_entries")),
        "{reasons:#}"
    );
    let last = sarif["runs"][0]["results"]
        .as_array()
        .unwrap()
        .last()
        .unwrap();
    assert_eq!(last["ruleId"], "veryn.IncompleteCoverage", "{sarif:#}");
    let r = json(&good, "--format=json");
    assert_eq!(states(&r).len(), 1, "{r:#}");
    assert_eq!(r["coverage"].get("enumeration_complete"), None, "{r:#}");
}

/// When every sink matches, the output is byte for byte what veryn. wrote before it
/// listed unmatched entries. The expected files come from that version; only the
/// package version in them may differ.
#[test]
fn output_with_every_sink_matched_keeps_its_bytes() {
    let api = "import { remove } from \"./store\";\n\nexport function deleteItem(user, item) {\n  remove(item);\n}\n";
    let policy = format!(
        "{}{}",
        ts_entry("app/api.ts"),
        sink("./store", "remove", None, "delete")
    );
    let root = project(&[("policy.toml", &policy), ("app/api.ts", api)]);
    for (format, expected, key) in [
        (
            "--format=json",
            include_str!("sink_unmatched/matched.json"),
            "version",
        ),
        (
            "--format=sarif",
            include_str!("sink_unmatched/matched.sarif"),
            "semanticVersion",
        ),
    ] {
        let captured = format!("\"{key}\":\"0.0.0\"");
        assert_eq!(expected.matches(&captured).count(), 1, "{format}");
        let current = format!("\"{key}\":\"{}\"", env!("CARGO_PKG_VERSION"));
        let expected = expected.replace(&captured, &current);
        let o = run(&root, &[format]);
        assert!(o.status.success(), "{o:?}");
        assert_eq!(String::from_utf8(o.stdout).unwrap(), expected, "{format}");
    }
}

/// The list of entries is not part of the canonical policy: the version of an
/// existing policy is the one of main.
#[test]
fn entry_list_leaves_the_policy_version_unchanged() {
    let text = include_str!("../../../fixtures/universal/mixed/policy.toml");
    let policy = veryn_verify::policy::parse_project(text).unwrap();
    assert_eq!(
        veryn_core::canon::to_compact_document(policy.version()),
        "\"b3:60747dc75e2629e9e6696edf624d56b198bd4769723d334b16ab6c31e727360d\"\n"
    );
    assert_eq!(policy.entries().len(), 14);
    let first = &policy.entries()[0];
    assert_eq!((first.kind(), first.index()), ("sink", 0));
}

/// Two orders of the same tables are the same policy, but each report numbers the tables
/// of the file that was read.
#[test]
fn an_entry_is_numbered_in_the_order_of_its_file() {
    let (used, unused) = (
        sink("./store", "remove", None, "delete"),
        sink("./store", "erase", None, "delete"),
    );
    let code = "import { remove } from \"./store\";\n\nexport function deleteItem(user, item) {\n  remove(item);\n}\n";
    let mut parsed = Vec::new();
    for (index, sinks) in [(1, [&used, &unused]), (0, [&unused, &used])] {
        let policy = format!("{}{}{}", ts_entry("app/api.ts"), sinks[0], sinks[1]);
        let r = report(&project(&[("policy.toml", &policy), ("app/api.ts", code)]));
        assert_eq!(
            unmatched(&r),
            json!([entry("sink", index, "./store.erase", "no_site")])
        );
        parsed.push(veryn_verify::policy::parse_project(&policy).unwrap());
    }
    assert_eq!(parsed[0], parsed[1]);
    assert_eq!(parsed[0].version(), parsed[1].version());
}

/// A Python call that is not bound cannot belong to the entry of another language, so
/// that entry has no site. It is not ambiguous.
#[test]
fn an_entry_of_another_language_is_not_ambiguous() {
    let policy = include_str!("../../../fixtures/universal/mixed/policy.toml");
    let code = include_str!("../../../fixtures/universal/mixed/workflow.py");
    let r = report(&project(&[("policy.toml", policy), ("workflow.py", code)]));
    assert_eq!(r["coverage"]["enumeration_complete"], false);
    let sinks: Vec<_> = unmatched(&r)
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e["kind"] == "sink")
        .cloned()
        .collect();
    let want = [
        (0, "typescript:documents.publishDraft"),
        (2, "go:publishDraft"),
        (3, "java:publishDraft"),
        (4, "php:publishDraft"),
        (5, "ruby:publishDraft"),
        (6, "csharp:PublishDraft"),
    ];
    assert_eq!(
        sinks,
        want.map(|(index, callee)| entry("sink", index, callee, "no_site"))
    );
}
