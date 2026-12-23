//! A loaded row that is given to a declared call may be changed by a function of the caller,
//! which runs in that call or after it. A check or a write after it supports no proof.
//! Inert inputs.
use veryn_core::{
    evidence::UnknownCause,
    id::RepoPath,
    snapshot::{
        CapturedPath, PolicySource, ProjectEntry, ProjectSnapshot, SourceFile, project::route_for,
    },
    task::{ResolvedClass::EstablishedUnderModel, TaskState},
};
use veryn_verify::cold::{analyze_project, classify_project_path};

const PROOF: TaskState = TaskState::Resolved(EstablishedUnderModel);

const POLICY: &str = r#"schema_version = 0
[[entrypoint]]
match = { file = "a.EXT", export = "run" }
principal = "param:0"
[[guard]]
callee = { import = "authlib", name = "may" }
kind = "throws"
establishes = { pred = "Editor", args = ["arg:0", "arg:1"] }
SHARED
[[implies]]
from = "Editor(p,r)"
to = "Allowed(p,'update',r)"
[[loader]]
callee = { import = "dblib", name = "getP" }
returns_row = { table = "projects", key_arg = 0 }
[[sink]]
callee = { import = "dblib", name = "query" }
sql_arg = 0
params_arg = 1
dialect = "postgres"
[sink.tables.projects]
key = "id"
action_for = { UPDATE = "update", SELECT = "update" }
[[sink]]
callee = { import = "dblib", name = "save" }
action = "update"
resource = "arg:0"
[[non_guard]]
callee = { import = "dblib", name = "noop" }
pure = true
"#;

/// The file ending and the name of the language in a policy, if the guard needs one.
const LANGUAGES: [(&str, &str); 4] = [
    ("ts", ""),
    ("tsx", "tsx"),
    ("js", "javascript"),
    ("py", "python"),
];

const LOAD: &str = "p = await getP(j)";
const CHECK: &str = "may(user, p)";
const WRITE: &str = r#"await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id])"#;

/// `log(a, b)` is a declared statement that no rule protects, with `a, b` as its arguments.
fn state(ext: &str, lang: &str, body: &[&str]) -> TaskState {
    let log = r#"query("INSERT INTO log(x) VALUES ($1)", "#;
    let lines: Vec<_> = body.iter().map(|line| line.replace("log(", log)).collect();
    let text = if ext == "py" {
        format!(
            "from authlib import may\nfrom dblib import query, getP\nfrom lib import strange, done\nasync def run(user, j, c, row):\n    {}\n",
            lines.join("\n    ")
        )
    } else {
        let lines: Vec<_> = lines
            .iter()
            .map(|line| {
                if ["p =", "f =", "b ="]
                    .iter()
                    .any(|new| line.starts_with(new))
                {
                    format!("const {line};\n")
                } else {
                    format!("{line};\n")
                }
            })
            .collect();
        format!(
            "import {{ may }} from \"authlib\";\nimport {{ query, getP, noop, save }} from \"dblib\";\nimport {{ strange, done }} from \"lib\";\nconst kept = strange(1);\nexport async function run(user, j, c, row) {{\n{}}}\n",
            lines.concat()
        )
    };
    let shared = if lang.is_empty() {
        String::new()
    } else {
        format!(
            "[[guard]]\ncallee = {{ lang = \"{lang}\", module = \"authlib\", name = \"may\" }}\nkind = \"throws\"\nestablishes = {{ pred = \"Editor\", args = [\"arg:0\", \"arg:1\"] }}"
        )
    };
    let policy = POLICY.replace("EXT", ext).replace("SHARED", &shared);
    let file = format!("a.{ext}");
    let path = RepoPath::new(&file).unwrap();
    let kind = route_for(&path, classify_project_path(&path));
    let grammar = kind.grammar().expect("grammar").clone();
    let entry = ProjectEntry::Captured(SourceFile::new(grammar, text.as_bytes()));
    let snapshot = ProjectSnapshot::new(
        Some(PolicySource::new(
            RepoPath::new("policy.toml").unwrap(),
            policy.as_str(),
        )),
        [(CapturedPath::from_bytes(file.as_bytes()), entry)].into(),
        Default::default(),
    )
    .unwrap();
    let report = analyze_project(&snapshot).expect("report");
    assert_eq!(report.shared_failures().count(), 0, "{ext}: {body:?}");
    let own = report.analysis().map_or(&[][..], |r| &r.obligations);
    let shared = report.shared().values().filter_map(|f| f.report.as_ref());
    let states: Vec<_> = own
        .iter()
        .chain(shared.flat_map(|r| &r.obligations))
        .map(|finding| finding.task.state.clone())
        .collect();
    // The write is the last statement. A load by SQL is a finding of its own.
    let loads = body.iter().filter(|line| line.contains("SELECT")).count();
    assert_eq!(states.len(), 1 + loads, "{ext}: {body:?} {states:?}");
    states[loads].clone()
}

fn unknown(cause: UnknownCause) -> TaskState {
    TaskState::Unknown([cause].into())
}

/// All rows are measured before the test fails, with what each one gave.
fn assert_rows(rows: &[(&[&str], Option<UnknownCause>)]) {
    let mut wrong = Vec::new();
    for (body, cause) in rows {
        let want = cause.map_or(PROOF, unknown);
        for (ext, lang) in LANGUAGES {
            let got = state(ext, lang, body);
            if got != want {
                wrong.push(format!("{ext} {body:?}: {got:?}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

const CHANGED: Option<UnknownCause> = Some(UnknownCause::MayMutation);

#[test]
fn a_row_that_is_an_argument_is_no_proof_on_typescript() {
    for given in ["log([1], p, c)", "log([1], c, p)", "log([1], p, row.done)"] {
        let got = state("ts", "", &[LOAD, given, CHECK, WRITE]);
        assert_eq!(got, unknown(UnknownCause::MayMutation), "{given}");
    }
}

/// The three other languages refused it before, for a reason that comes first.
#[test]
fn a_row_that_was_refused_before_keeps_its_cause() {
    for (ext, lang) in &LANGUAGES[1..] {
        let got = state(ext, lang, &[LOAD, "log([1], p, c)", CHECK, WRITE]);
        assert_eq!(got, unknown(UnknownCause::UnboundResource), "{ext}");
    }
}

#[test]
fn a_row_in_a_list_is_no_proof() {
    assert_rows(&[
        (&[LOAD, "log([p], c)", CHECK, WRITE], CHANGED),
        (&[LOAD, "log([p, c])", CHECK, WRITE], CHANGED),
        (&[LOAD, "log([p])", "log([1], c)", CHECK, WRITE], CHANGED),
        (&[LOAD, "log([1], c)", "log([p])", CHECK, WRITE], CHANGED),
        (&[LOAD, "log([p], row)", CHECK, WRITE], CHANGED),
        // The price: without a function the call is most likely harmless.
        (&[LOAD, "log([p])", CHECK, WRITE], CHANGED),
    ]);
}

#[test]
fn a_part_of_the_row_counts_only_beside_something_of_the_caller() {
    assert_rows(&[
        (&[LOAD, "log([1], p.owner, c)", CHECK, WRITE], CHANGED),
        (&[LOAD, "log([p.owner, c])", CHECK, WRITE], CHANGED),
        (
            &[LOAD, "log([1], p.owner)", "log([1], c)", CHECK, WRITE],
            CHANGED,
        ),
        (
            &[LOAD, "log([1], c)", "log([1], p.owner)", CHECK, WRITE],
            CHANGED,
        ),
        // The price: a text of the caller looks like an object.
        (&[LOAD, "log([p.owner, user.id])", CHECK, WRITE], CHANGED),
        (&[LOAD, "log([1], p.owner)", CHECK, WRITE], None),
        (&[LOAD, "log([p.owner])", CHECK, WRITE], None),
    ]);
}

/// The row is not always what one call returned.
#[test]
fn a_row_of_two_loads_or_inside_a_result_counts() {
    let loads: [&[&str]; 3] = [
        &["let p = await getP(j)", "if (c) { p = await getP(c); }"],
        &[
            "let p = await getP(j)",
            "for (const x of row) { p = await getP(x); }",
        ],
        &[
            r#"const rs = await query("SELECT * FROM projects WHERE id = $1", [j])"#,
            "const p = rs.rows[0]",
        ],
    ];
    for load in loads {
        let with = |call| state("ts", "", &[load, &[call, CHECK, WRITE]].concat());
        for call in ["log([p], c)", "log([p.owner, c])", "log([p])"] {
            assert_eq!(
                with(call),
                unknown(UnknownCause::MayMutation),
                "{load:?} {call}"
            );
        }
        for call in ["log([1], c)", "log([p.id], c)"] {
            assert_eq!(with(call), PROOF, "{load:?} {call}");
        }
    }
    // Another name for the row, also where only this name is ever given away.
    let call = "let z = 1; if (j) { z = p; } log([z], c)";
    for check in [CHECK, "may(user, p.id)"] {
        let got = state("ts", "", &[LOAD, call, check, WRITE]);
        assert_eq!(got, unknown(UnknownCause::MayMutation), "{check}");
    }
}

/// An object gets the row only after the write, and the loader was given a field of that
/// object before. Storing the row later costs nothing.
#[test]
fn a_row_that_is_stored_after_the_write_was_not_given_before() {
    let load = "p = await getP(row.id)";
    for store in ["row.p = p", "row.list = [p]"] {
        assert_eq!(state("ts", "", &[load, CHECK, WRITE, store]), PROOF);
    }
    let given = [load, "b = { v: 1 }", "log([1], b, c)", CHECK, WRITE];
    let after = [&given[..], &["b.v = p"]].concat();
    assert_eq!(state("ts", "", &after), PROOF);
    let earlier = [&given[..2], &["b.v = p"], &given[2..]].concat();
    assert_eq!(
        state("ts", "", &earlier),
        unknown(UnknownCause::MayMutation)
    );
}

/// In a loop, what stands after the write runs before the check of the next round. The same
/// call after a write that runs once keeps the proof.
#[test]
fn a_row_that_is_given_after_the_write_was_given_before_the_next_round() {
    let after = |call: &str| format!("{CHECK}; {WRITE}; {call};");
    let given = [
        after("log([p, c])"),
        after("log([p], c)"),
        after("log([p.owner, c])"),
        format!("log([c]); {}", after("log([p])")),
    ];
    for body in &given {
        let round = format!("for (const x of row) {{ {body} }}");
        let got = state("ts", "", &[LOAD, &round]);
        assert_eq!(got, unknown(UnknownCause::MayMutation), "{round}");
        assert_eq!(state("ts", "", &[LOAD, body]), PROOF, "{body}");
    }
    // The name that the call is given holds the row from the second round on.
    let named = format!("log([z, c]); {}", after("z = p"));
    let round = format!("let z = 1; for (const x of row) {{ {named} }}");
    let got = state("ts", "", &[LOAD, &round]);
    assert_eq!(got, unknown(UnknownCause::MayMutation), "{round}");
    assert_eq!(state("ts", "", &[LOAD, "let z = 1", &named]), PROOF);
    // A loop costs nothing by itself.
    for call in ["log([p.id, c])", "log([1], c)", "log([c])"] {
        let round = format!("for (const x of row) {{ {} }}", after(call));
        assert_eq!(state("ts", "", &[LOAD, &round]), PROOF, "{round}");
    }
}

/// The write of one round runs before the write of the next one. What it gives away is the
/// same row only if the row was loaded before the loop.
#[test]
fn a_write_that_gives_its_row_away_is_no_proof_in_the_next_round() {
    let write = |args: &str| {
        format!("{CHECK}; await query(\"UPDATE projects SET c = $1 WHERE id = $2\", {args});")
    };
    let given = [
        write("[p, p.id]"),
        write("[p, p.id], c"),
        write("[p.owner, p.id], c"),
        format!("{CHECK}; await save(p);"),
        format!("{CHECK}; await save(p, c);"),
        format!("{CHECK}; {WRITE}; log([p], c);"),
    ];
    for body in &given {
        let round = format!("for (const x of row) {{ {body} }}");
        let got = state("ts", "", &[LOAD, &round]);
        assert_eq!(got, unknown(UnknownCause::MayMutation), "{round}");
        let own = format!("for (const x of row) {{ const p = await getP(x); {body} }}");
        assert_eq!(state("ts", "", &[&own]), PROOF, "{own}");
        assert_eq!(state("ts", "", &[LOAD, body]), PROOF, "{body}");
        // Some rounds keep the row of the round before.
        let some = format!(
            "let p = await getP(j); for (const x of row) {{ if (x) {{ p = await getP(x); }} {body} }}"
        );
        let got = state("ts", "", &[&some]);
        assert_eq!(got, unknown(UnknownCause::MayMutation), "{some}");
    }
    // The key alone costs nothing in a loop.
    let round = format!("for (const x of row) {{ {} }}", write("[p.id, p.id], c"));
    assert_eq!(state("ts", "", &[LOAD, &round]), PROOF);
}

/// The walk back from the statement ends at the load only if no path leaves the load out.
#[test]
fn a_round_that_keeps_the_row_of_the_round_before_is_no_proof() {
    let gives = r#"await query("UPDATE projects SET c = $1 WHERE id = $2", [p, p.id], c);"#;
    let part = r#"await query("UPDATE projects SET c = $1 WHERE id = $2", [p.owner, p.id]);"#;
    let first = "let p = await getP(j);";
    for body in [
        format!(
            "for (const x of row) {{ const p = await getP(x); for (const y of row) {{ {CHECK}; {gives} }} }}"
        ),
        format!(
            "for (const x of row) {{ const p = await getP(x); for (const y of row) {{ {CHECK}; await save(p); }} }}"
        ),
        format!(
            "{first} for (const x of row) {{ try {{ p = await getP(x); }} catch (e) {{ }} {CHECK}; {gives} }}"
        ),
        format!(
            "{first} for (const x of row) {{ if (x) {{ p = await getP(x); }} if (!c) {{ continue; }} {CHECK}; {gives} }}"
        ),
        format!(
            "{first} for (const x of row) {{ {CHECK}; {gives} if (c) {{ continue; }} p = await getP(x); }}"
        ),
        format!("{first} for (const x of row) {{ log([1], c); {CHECK}; {part} }}"),
    ] {
        let got = state("ts", "", &[&body]);
        assert_eq!(got, unknown(UnknownCause::MayMutation), "{body}");
    }
    let own =
        format!("for (const x of row) {{ const p = await getP(x); log([1], c); {CHECK}; {part} }}");
    assert_eq!(state("ts", "", &[&own]), PROOF, "{own}");
    let next = format!("{first} for (const x of row) {{ {CHECK}; {WRITE}; p = await getP(x); }}");
    assert_eq!(state("ts", "", &[&next]), PROOF, "{next}");
}

/// The row that is written was loaded and given away in an earlier round, under another name.
#[test]
fn a_row_that_lives_on_under_a_second_name_was_given_before() {
    let body = |call: &str| {
        format!(
            "let r = await getP(j); let q = await getP(c); for (const x of row) {{ may(user, r); await query(\"UPDATE projects SET c = $1 WHERE id = $2\", [c, r.id]); {call} r = q; q = await getP(x); }}"
        )
    };
    let got = state("ts", "", &[&body("log([q]); log([c]);")]);
    assert_eq!(got, unknown(UnknownCause::MayMutation));
    assert_eq!(state("ts", "", &[&body("log([c]);")]), PROOF);
    // The price: the key of the second name counts as a part of the row.
    let got = state("ts", "", &[&body("log([q.id]); log([c]);")]);
    assert_eq!(got, unknown(UnknownCause::MayMutation));
}

/// A function or an object that a call was given before the load can reach the row later.
#[test]
fn what_was_given_before_the_load_counts_if_it_gets_the_row_later() {
    let object = ["b = { v: 1 }", "log([1], b, c)", LOAD];
    for (body, want) in [
        ([&object[..], &["b.v = p", CHECK, WRITE]].concat(), false),
        ([&object[..], &["b.v = [p]", CHECK, WRITE]].concat(), false),
        ([&object[..], &["b.v = c", CHECK, WRITE]].concat(), true),
        ([&object[..], &[CHECK, WRITE]].concat(), true),
        (
            vec!["log([1], c)", LOAD, "log([p.owner])", CHECK, WRITE],
            false,
        ),
        (vec!["log([1], c)", LOAD, "log([p.id])", CHECK, WRITE], true),
    ] {
        let want = if want {
            PROOF
        } else {
            unknown(UnknownCause::MayMutation)
        };
        assert_eq!(state("ts", "", &body), want, "{body:?}");
    }
}

/// The price: a call that the policy declares to change nothing is treated like a statement.
#[test]
fn a_pure_non_guard_that_is_given_the_row_costs_the_proof() {
    let with = |call| state("ts", "", &[LOAD, call, CHECK, WRITE]);
    for call in ["noop(p)", "noop(p.owner, c)"] {
        assert_eq!(with(call), unknown(UnknownCause::MayMutation), "{call}");
    }
    for call in ["noop(p.owner)", "noop(p.id, c)", "noop(c)"] {
        assert_eq!(with(call), PROOF, "{call}");
    }
}

/// The function need not be a parameter. Everything that is not known to be data counts.
#[test]
fn a_part_of_the_row_counts_beside_what_unknown_code_returned() {
    let unknown_code = "f = strange(1)";
    assert_rows(&[
        (
            &[unknown_code, LOAD, "log([1], p.owner, f)", CHECK, WRITE],
            CHANGED,
        ),
        (
            &[unknown_code, LOAD, "log([p.owner, f])", CHECK, WRITE],
            CHANGED,
        ),
        (
            &[
                unknown_code,
                LOAD,
                "log([1], p.owner, f.done)",
                CHECK,
                WRITE,
            ],
            CHANGED,
        ),
        (&[unknown_code, LOAD, "log([p.id], f)", CHECK, WRITE], None),
        (&[unknown_code, LOAD, CHECK, WRITE], None),
    ]);
}

/// Forms that the three other languages refuse before this rule is asked.
#[test]
fn other_sources_and_objects_read_back_count_on_typescript() {
    for given in [
        "log([1], p.owner, done)",
        "log([1], p.owner, kept)",
        "try { strange(1); } catch (e) { log([1], p.owner, e); }",
        "try { strange(1); } catch (e) { log([1], { m: e, w: p }); }",
        "try { strange(1); } catch (e) { log([e, p]); }",
        "log([1], p.owner, row[j])",
        "let g = 1; if (j) { g = c; } log([1], p.owner, g)",
        "b = { v: p }; log([1], b.v, c)",
        "b = [p]; log([1], b[0], c)",
        "b = { v: p.owner }; log([1], b.v, c)",
        "b = { v: c }; log([1], p.owner, b.v)",
    ] {
        let got = state("ts", "", &[LOAD, given, CHECK, WRITE]);
        assert_eq!(got, unknown(UnknownCause::MayMutation), "{given}");
    }
    for given in [
        "b = [p.id]; log([1], b[0], c)",
        "try { strange(1); } catch (e) { log([p.id], e); }",
        "log([1], p.owner, 1 + 1)",
        "let z = 1; if (j) { z = p.id; } log([z], c)",
    ] {
        let got = state("ts", "", &[LOAD, given, CHECK, WRITE]);
        assert_eq!(got, PROOF, "{given}");
    }
}

#[test]
fn calls_that_cannot_reach_the_row_keep_the_proof() {
    assert_rows(&[
        (&[LOAD, CHECK, WRITE], None),
        (&[LOAD, "log([1], c)", CHECK, WRITE], None),
        (&[LOAD, "log([p.id], c)", CHECK, WRITE], None),
        (&[LOAD, "log([p.id])", "log([1], c)", CHECK, WRITE], None),
        (&[LOAD, CHECK, WRITE, "log([1], p, c)"], None),
        (&[LOAD, CHECK, WRITE, "log([p], c)"], None),
    ]);
}
