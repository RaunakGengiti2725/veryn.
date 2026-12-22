//! SQL breadth on the TypeScript route, end to end through the built binary.
//!
//! Each fixture under `fixtures/sql/` is owned by exactly one test below,
//! which pins the verdict of every sink in it. Those pins are written by hand
//! from the statement semantics, so they hold independently of the blessed
//! `expected.json`; `sql_canonical_references` then compares the report bytes.
use std::{
    collections::BTreeMap,
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::Command,
    sync::OnceLock,
};
use veryn_core::id::ContentDigest;

#[path = "../../veryn-verify/tests/support/fixed_version.rs"]
mod fixed_version;
use fixed_version::fixed_version;

const ROOT: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../fixtures");

/// Every fixture directory under `fixtures/sql/`, in sorted order.
const FIXTURES: [&str; 22] = [
    "sql_delete_correct",
    "sql_delete_wrong",
    "sql_dialect_mismatch",
    "sql_insert_case_duplicate",
    "sql_insert_guarded",
    "sql_insert_no_policy_parent_key",
    "sql_insert_returning",
    "sql_insert_without_parent",
    "sql_insert_wrong_parent",
    "sql_mixed_styles",
    "sql_select_altkey_guarded",
    "sql_select_altkey_wrong_row",
    "sql_select_clauses_guarded",
    "sql_select_clauses_wrong_row",
    "sql_select_for_update",
    "sql_select_join_guarded",
    "sql_select_join_wrong_row",
    "sql_select_reference_table",
    "sql_styles",
    "sql_update_from_and_cte",
    "sql_varargs",
    "sql_varargs_out_of_range",
];

/// The digest of the reports of every `fixtures/ts` fixture whose policy has
/// a SQL sink, measured on the base before the SQL breadth change. Adding
/// statement kinds, styles and policy keys must not move any of them.
// The 34 fixtures/ts SQL outputs at the merged base 6d8a66b.
const EXISTING_SQL_OUTPUTS: &str =
    "b3:aae442da9799fdf973366ea42e1a8ad9116fd211a2d9331db519d1b1f0de26dd";

const PROOF: &str = "EstablishedUnderModel";
const CANDIDATE: &str = "StaticCandidate";

fn sql_dir() -> PathBuf {
    Path::new(ROOT).join("sql")
}

fn analyze(root: &Path) -> String {
    let out = Command::new(env!("CARGO_BIN_EXE_veryn"))
        .arg("analyze")
        .arg(root)
        .args(["--format", "json", "--pretty"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0), "{root:?} {out:?}");
    assert!(out.stderr.is_empty(), "{out:?}");
    let text = String::from_utf8(out.stdout).unwrap();
    assert!(text.starts_with('{') && text.ends_with("}\n"), "{root:?}");
    assert!(!text.contains(root.to_str().unwrap()), "{root:?}");
    text
}

fn reports() -> &'static BTreeMap<&'static str, String> {
    static REPORTS: OnceLock<BTreeMap<&'static str, String>> = OnceLock::new();
    REPORTS.get_or_init(|| {
        FIXTURES
            .iter()
            .map(|name| (*name, analyze(&sql_dir().join(name))))
            .collect()
    })
}

/// `at` of each sink obligation mapped to `"<entrypoint> <verdict>"`, where an
/// Unknown verdict lists its causes as `Unknown{A, B}`.
fn verdicts(name: &str) -> BTreeMap<String, String> {
    let doc: serde_json::Value = serde_json::from_str(&reports()[name]).unwrap();
    let mut out = BTreeMap::new();
    for o in doc["obligations"].as_array().unwrap() {
        let state = &o["state"];
        let verdict = if let Some(causes) = state.get("Unknown") {
            let causes = causes
                .as_array()
                .unwrap()
                .iter()
                .map(|c| c.as_str().unwrap())
                .collect::<Vec<_>>();
            format!("Unknown{{{}}}", causes.join(", "))
        } else {
            state["Resolved"].as_str().unwrap().to_owned()
        };
        assert_eq!(o["site"]["kind"], "sink", "{name}");
        let at = o["site"]["at"].as_str().unwrap().to_owned();
        let entry = o["slice_root"]["qualified_symbol"].as_str().unwrap();
        assert!(
            out.insert(at.clone(), format!("{entry} {verdict}"))
                .is_none(),
            "{name}: two obligations at {at}"
        );
    }
    out
}

/// Asserts the exact verdict map of one fixture. `rows` are
/// `(line, entrypoint, verdict)`; every sink sits at column 9 of `src/main.ts`.
fn expect(name: &str, rows: &[(u32, &str, &str)]) {
    let want = rows
        .iter()
        .map(|(line, entry, verdict)| {
            (
                format!("src/main.ts:{line}:9"),
                format!("{entry} {verdict}"),
            )
        })
        .collect::<BTreeMap<_, _>>();
    assert_eq!(verdicts(name), want, "{name}");
}

#[test]
fn sql_fixture_set_is_exact() {
    let mut found = fs::read_dir(sql_dir())
        .unwrap()
        .map(|entry| {
            let entry = entry.unwrap();
            assert!(entry.file_type().unwrap().is_dir(), "{entry:?}");
            entry.file_name().into_string().unwrap()
        })
        .collect::<Vec<_>>();
    found.sort();
    assert_eq!(found, FIXTURES);
    for name in FIXTURES {
        let mut files = fs::read_dir(sql_dir().join(name))
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect::<Vec<_>>();
        files.sort();
        assert_eq!(
            files,
            ["FIXTURE.md", "expected.json", "policy.toml", "src"],
            "{name}"
        );
    }
}

#[test]
fn sql_select_altkey_guarded() {
    expect("sql_select_altkey_guarded", &[(6, "lookup", PROOF)]);
}

#[test]
fn sql_select_reference_table() {
    let name = "sql_select_reference_table";
    expect(name, &[(4, "lookup", PROOF)]);
    let doc: serde_json::Value = serde_json::from_str(&reports()[name]).unwrap();
    let [obligation] = doc["obligations"].as_array().unwrap().as_slice() else {
        panic!("{name}: expected one obligation");
    };
    let text = obligation.to_string();
    assert!(text.contains("A5-declared-reference-table"), "{text}");
    for guard_assumption in [
        "A1-guard-semantics-per-policy",
        "A2-property-reads-pure",
        "A3-policy-complete-for-entry",
        "A4-no-guard-monkeypatching",
        "A7-given-functions-leave-checked-values",
        "A8-entry-objects-not-shared",
    ] {
        assert!(!text.contains(guard_assumption), "{text}");
    }
    let out = Command::new(env!("CARGO_BIN_EXE_veryn"))
        .arg("analyze")
        .arg(sql_dir().join(name))
        .args(["--format", "summary"])
        .output()
        .unwrap();
    let summary = String::from_utf8(out.stdout).unwrap();
    assert!(
        summary.contains("need=Allowed(param:0,read,sql-reference:ref_items)"),
        "{summary}"
    );
}

#[test]
fn sql_select_altkey_wrong_row() {
    expect("sql_select_altkey_wrong_row", &[(6, "lookup", CANDIDATE)]);
}

// 1. DELETE.

#[test]
fn sql_delete_correct_row_passes() {
    expect("sql_delete_correct", &[(6, "deleteOk", PROOF)]);
}

#[test]
fn sql_delete_wrong_row_static_candidate() {
    expect("sql_delete_wrong", &[(6, "deleteWrong", CANDIDATE)]);
}

// 2 and 3. INSERT, checked on the policy parent key.

#[test]
fn sql_insert_guarded_parent_passes() {
    expect(
        "sql_insert_guarded",
        &[(6, "insertOk", PROOF), (11, "insertOkReordered", PROOF)],
    );
}

#[test]
fn sql_insert_wrong_parent_static_candidate() {
    // The guarded id flows into `name`, another value into `workspace_id`.
    expect(
        "sql_insert_wrong_parent",
        &[
            (6, "insertWrong", CANDIDATE),
            (11, "insertWrongReordered", CANDIDATE),
        ],
    );
}

#[test]
fn sql_insert_without_parent_column_unknown() {
    expect(
        "sql_insert_without_parent",
        &[
            (6, "noParentColumn", "Unknown{UnboundResource}"),
            (11, "literalParent", "Unknown{UnboundResource}"),
            (16, "upsert", "Unknown{UnsupportedSql}"),
            (21, "multiRow", "Unknown{UnsupportedSql}"),
            (26, "insertSelect", "Unknown{UnsupportedSql}"),
        ],
    );
    // Without `parent_key` in the policy an INSERT stays unsupported, exactly
    // as before the key existed.
    expect(
        "sql_insert_no_policy_parent_key",
        &[(6, "insertOk", "Unknown{UnsupportedSql}")],
    );
}

#[test]
fn sql_insert_case_variant_duplicate_unknown() {
    // SQLite stores the first of two case-variant columns. The guarded value
    // in the second one must never make the write look established.
    expect(
        "sql_insert_case_duplicate",
        &[
            (6, "insertCaseDupWrongFirst", "Unknown{UnsupportedSql}"),
            (11, "insertCaseDupGuardedFirst", "Unknown{UnsupportedSql}"),
        ],
    );
}

#[test]
fn sql_insert_returning_checks_parent_key() {
    expect(
        "sql_insert_returning",
        &[(6, "returningOk", PROOF), (11, "returningWrong", CANDIDATE)],
    );
}

// 4. Row locks.

#[test]
fn sql_select_clauses_guarded_establishes() {
    expect("sql_select_clauses_guarded", &[(6, "readGuarded", PROOF)]);
}

#[test]
fn sql_select_clauses_wrong_row_is_candidate() {
    expect(
        "sql_select_clauses_wrong_row",
        &[(6, "readWrongRow", CANDIDATE)],
    );
}

#[test]
fn sql_select_join_guarded_is_unsupported() {
    expect(
        "sql_select_join_guarded",
        &[(6, "readGuarded", "Unknown{UnsupportedSql}")],
    );
}

#[test]
fn sql_select_join_wrong_row_is_candidate() {
    expect(
        "sql_select_join_wrong_row",
        &[(6, "readWrongRow", CANDIDATE)],
    );
}

#[test]
fn sql_select_for_update_binds_like_select() {
    expect(
        "sql_select_for_update",
        &[
            (6, "forUpdateOk", PROOF),
            (11, "forUpdateWrong", CANDIDATE),
            (16, "selectOk", PROOF),
            (21, "forShare", "Unknown{UnsupportedSql}"),
            (26, "forUpdateNowait", "Unknown{UnsupportedSql}"),
        ],
    );
}

// 5 and 6. Placeholder styles and dialects.

#[test]
fn sql_placeholder_styles() {
    expect(
        "sql_styles",
        &[
            (6, "dollarOk", PROOF),
            (11, "dollarWrong", CANDIDATE),
            (16, "questionOk", PROOF),
            (21, "questionWrong", CANDIDATE),
            // Named styles: the marker identity is exact, but the object that
            // carries the values is not bound on this route.
            (26, "colonName", "Unknown{UnboundResource}"),
            // psycopg styles are normalized only on a Python host.
            (31, "percentS", "Unknown{UnsupportedSql}"),
            (36, "percentNamed", "Unknown{UnsupportedSql}"),
            // `%` (modulo) outside the key comparison does not move a slot.
            (41, "moduloOk", PROOF),
            (46, "moduloWrong", CANDIDATE),
            // A key wrapped in an expression is not a key comparison.
            (51, "moduloKey", "Unknown{UnboundResource}"),
        ],
    );
}

#[test]
fn sql_mixed_styles_unsupported() {
    expect(
        "sql_mixed_styles",
        &[
            (6, "mixedPg", "Unknown{UnsupportedSql}"),
            (11, "mixedLite", "Unknown{UnsupportedSql}"),
            // Each style alone is valid Sqlite, so only the mixed-style
            // rejection stops these two.
            (16, "bareAndNumbered", "Unknown{UnsupportedSql}"),
            (21, "bareAndNamed", "Unknown{UnsupportedSql}"),
        ],
    );
}

#[test]
fn sql_dialect_mismatch_unsupported() {
    expect(
        "sql_dialect_mismatch",
        &[
            (6, "questionUnderPg", "Unknown{UnsupportedSql}"),
            (11, "dollarUnderLite", "Unknown{UnsupportedSql}"),
        ],
    );
}

#[test]
fn sql_update_from_and_cte_unsupported() {
    expect(
        "sql_update_from_and_cte",
        &[
            (6, "updateFrom", "Unknown{UnsupportedSql}"),
            (11, "cte", "Unknown{UnsupportedSql}"),
        ],
    );
}

// 7. Varargs.

#[test]
fn sql_varargs_params_from_arg() {
    expect(
        "sql_varargs",
        &[
            (7, "varargsOk", PROOF),
            (12, "varargsWrong", CANDIDATE),
            (17, "varargsTooFew", "Unknown{UnboundResource}"),
            (22, "varargsTooMany", "Unknown{UnboundResource}"),
            (27, "varargsSpread", "Unknown{UnboundResource}"),
            // A key read from a call result is not a supported key shape, with
            // varargs exactly as with an array.
            (33, "varargsCallKey", "Unknown{UnboundResource}"),
            (39, "arrayCallKey", "Unknown{UnboundResource}"),
        ],
    );
    expect(
        "sql_varargs_out_of_range",
        &[(6, "outOfRange", "Unknown{UnboundResource}")],
    );
}

// 11 and the canonical bytes.

#[test]
fn sql_existing_outputs_unchanged() {
    let ts = Path::new(ROOT).join("ts");
    let mut names = fs::read_dir(&ts)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .filter(|name| {
            fs::read_to_string(ts.join(name).join("policy.toml"))
                .unwrap()
                .contains("sql_arg")
        })
        .collect::<Vec<_>>();
    names.sort();
    assert!(names.len() >= 30, "{names:?}");
    let mut bytes = Vec::new();
    for name in &names {
        bytes.extend_from_slice(name.as_bytes());
        bytes.push(0);
        bytes.extend_from_slice(fixed_version(&analyze(&ts.join(name)), 1).as_bytes());
        bytes.push(0);
    }
    assert_eq!(
        ContentDigest::of_bytes(&bytes).to_string(),
        EXISTING_SQL_OUTPUTS,
        "{} fixtures",
        names.len()
    );
}

#[test]
fn sql_fixtures_are_deterministic() {
    for name in FIXTURES {
        assert_eq!(analyze(&sql_dir().join(name)), reports()[name], "{name}");
    }
}

#[test]
fn sql_canonical_references() {
    let path = |name: &str| sql_dir().join(name).join("expected.json");
    if std::env::var_os("VERYN_BLESS").as_deref() == Some(std::ffi::OsStr::new("1")) {
        for (name, text) in reports() {
            if !path(name).try_exists().unwrap() {
                fs::File::create_new(path(name))
                    .unwrap()
                    .write_all(text.as_bytes())
                    .unwrap();
            }
        }
        panic!("VERYN_BLESS=1 wrote the missing references; rerun without it");
    }
    for (name, text) in reports() {
        let reference = fs::read_to_string(path(name)).unwrap();
        assert_eq!(*text, reference, "{name}");
    }
}
