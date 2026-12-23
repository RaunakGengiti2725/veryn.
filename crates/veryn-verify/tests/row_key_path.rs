//! Which changes of a loaded row's key count against the SQL key link.
//!
//! A check of a row whose key was only compared with the bound key is no proof any more: the
//! comparison stands between. Those rows are `between`, and each has a twin that still proves,
//! where the statement takes the key from the checked row, or the compared key itself is checked.
use veryn_core::{
    evidence::UnknownCause,
    id::RepoPath,
    report::Finding,
    snapshot::{FileEntry, Language, PolicySource, Snapshot},
    task::{ResolvedClass, TaskState},
};
use veryn_verify::cold;

const RULES: &str = r#"schema_version = 0
[[entrypoint]]
match = { file="a.ts", export="run" }
principal = "param:0"
[[guard]]
callee = { import="./auth", name="admin" }
kind = "throws"
establishes = { pred="Admin", args=["arg:0","arg:1"] }
[[guard]]
callee = { import="./auth", name="equal" }
kind = "throws"
establishes = { pred="Equal", args=["arg:0","arg:1"] }
[[implies]]
from = "Admin(p,r)"
to = "Allowed(p,'update',r)"
[[sink]]
callee = { import="./db", name="save" }
action = "update"
resource = "arg:0"
[[loader]]
callee = { import="./db", name="fetch" }
arity = 3
returns_row = { table="t", key_arg=0 }
[[sink]]
callee = { import="./db", name="query" }
sql_arg = 0
params_arg = 1
dialect = "sqlite"
[sink.tables.t]
key = "id"
action_for = { UPDATE="update" }
"#;

const PROOF: TaskState = TaskState::Resolved(ResolvedClass::EstablishedUnderModel);
const MISS: TaskState = TaskState::Resolved(ResolvedClass::StaticCandidate);

fn unknown(cause: UnknownCause) -> TaskState {
    TaskState::Unknown(vec![cause])
}

/// No change was found, but something stands between the check and the statement.
fn between() -> TaskState {
    unknown(UnknownCause::MayMutation)
}

/// The keyed update; `KEY` is replaced by the bound key expression.
const SQL: &str = "query(\"UPDATE t SET x = ? WHERE id = ?\", [v, KEY])";

fn sql(key: &str) -> String {
    SQL.replace("KEY", key)
}

/// Loads the rows `xs` and `c`, which are parameters otherwise.
const LOADED: &str = "const xs=await fetch(id); const c=await get(id); ";

fn source(body: &str) -> String {
    let rows = if body.starts_with(LOADED) {
        "p,v,q"
    } else {
        "xs,v,c"
    };
    format!(
        "import {{admin,equal}} from './auth';
         import {{fetch,fetch as get,db,save,query}} from './db';
         import {{fetch as wrong}} from './other';
         export async function run(u,id,other,flag,{rows}) {{\n{body}\n}}"
    )
}

fn analyze(rules: &str, body: &str) -> Finding {
    let snapshot = Snapshot::new(
        [(
            RepoPath::new("a.ts").unwrap(),
            FileEntry::new(source(body), Language::TypeScript),
        )]
        .into(),
        Default::default(),
        Default::default(),
        PolicySource::new(RepoPath::new("policy.toml").unwrap(), rules),
    );
    let mut report = cold::analyze(&snapshot).unwrap();
    assert_eq!(report.obligations.len(), 1, "{body}");
    report.obligations.pop().unwrap()
}

/// Analyze every row, then fail once with all rows that are wrong. A row that is not proven
/// must not be `between` either, which is the answer without a change.
fn expect(proven: bool, rows: impl IntoIterator<Item = String>) {
    let mut wrong = Vec::new();
    let mut count = 0;
    for body in rows {
        count += 1;
        let state = analyze(RULES, &body).task.state;
        let changed = state != PROOF && state != between();
        if (proven && state != PROOF) || (!proven && !changed) {
            wrong.push(format!("{state:?}: {body}"));
        }
    }
    assert!(count > 0, "no rows");
    assert!(
        wrong.is_empty(),
        "{} of {count}:\n{}",
        wrong.len(),
        wrong.join("\n")
    );
}

/// A change that no path from the load to the sink contains.
#[test]
fn key_change_outside_the_load_to_sink_path_keeps_the_proof() {
    let q = sql("id");
    let mut wrong = Vec::new();
    for change in ["a.id=other;", "wrong(a);", "const b=a; b.id=other;"] {
        for body in [
            format!("const a=await fetch(id); admin(u,a); {q}; {change}"),
            format!("const a=await fetch(id); if(flag){{ {change} return; }} admin(u,a); {q}"),
            format!("const a=await fetch(id); if(flag){{ admin(u,a); {q}; }} else {{ {change} }}"),
        ] {
            let state = analyze(RULES, &body).task.state;
            if state != PROOF {
                wrong.push(format!("{state:?}: {body}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// A change that some path from the load to the sink contains.
#[test]
fn key_change_on_a_load_to_sink_path_is_not_proven() {
    let q = sql("id");
    let mut wrong = Vec::new();
    for change in ["a.id=other;", "wrong(a);", "const b=a; b.id=other;"] {
        for body in [
            format!("const a=await fetch(id); {change} admin(u,a); {q}"),
            format!("const a=await fetch(id); admin(u,a); {change} {q}"),
            format!("const a=await fetch(id); if(flag){{ {change} }} admin(u,a); {q}"),
            format!("const a=await fetch(id); while(flag){{ admin(u,a); {q}; {change} }}"),
            format!("const a=await fetch(id); while(flag){{ {change} }} admin(u,a); {q}"),
            format!(
                "const a=await fetch(id); try {{ {change} v(); }} catch(e) {{}} admin(u,a); {q}"
            ),
            format!(
                "while(flag){{ const a=await fetch(id); while(xs){{ admin(u,a); {q}; {change} }} }}"
            ),
        ] {
            let state = analyze(RULES, &body).task.state;
            if state == PROOF || state == between() {
                wrong.push(format!("{state:?}: {body}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// Guard `b` by an equality check of its key, then save by that key.
fn equal_then_save() -> String {
    format!("equal(b.id,id); admin(u,b); {}", sql("id"))
}

/// The same with the key of the checked row, for rows that a declared loader returned.
fn equal_then_save_own() -> String {
    format!("equal(b.id,id); admin(u,b); {}", sql("b.id"))
}

/// The compared key is checked, not the row.
fn equal_then_save_id() -> String {
    format!("equal(b.id,id); admin(u,id); {}", sql("id"))
}

/// Without a change `steps`, which make `b`, are `between` for a parameter whose key was
/// compared, and proven in both twins. Lists all rows that are wrong.
fn expect_unchanged(steps: impl IntoIterator<Item = String>) {
    let mut wrong = Vec::new();
    for steps in steps {
        for (body, expected) in [
            (format!("{steps} {}", equal_then_save()), between()),
            (format!("{LOADED}{steps} {}", equal_then_save_own()), PROOF),
            (format!("{steps} {}", equal_then_save_id()), PROOF),
        ] {
            let state = analyze(RULES, &body).task.state;
            if state != expected {
                wrong.push(format!("{state:?}: {body}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// How the row `xs` can get the new name `b`. `CHANGE` stands before it.
const RENAMES: [&str; 12] = [
    "CHANGE const b=flag?xs:c;",
    "let b=c; if(flag){ CHANGE b=xs; }",
    "CHANGE let b=c; if(flag){ b=xs; }",
    "CHANGE const b=xs||c;",
    "CHANGE const b=xs??c;",
    "CHANGE let b=flag?xs:c; b=v?b:c;",
    "let b=c; switch(flag){ case 1: CHANGE b=xs; break; default: }",
    "CHANGE const b=await xs;",
    "CHANGE const h={row:xs}; const b=h.row;",
    "CHANGE const b=[xs][0];",
    "CHANGE const f=(r)=>r; const b=f(xs);",
    "CHANGE const b=xs;",
];

/// The first eight have a proof without a change, so a refusal of the changed
/// form of a loaded row is caused by the change.
#[test]
fn renamed_row_without_a_change_is_proven() {
    expect_unchanged(
        RENAMES[..8]
            .iter()
            .map(|rename| rename.replace("CHANGE", "")),
    );
}

#[test]
fn key_change_before_a_rename_is_not_proven() {
    let mut wrong = Vec::new();
    for (index, rename) in RENAMES.into_iter().enumerate() {
        for change in ["xs.id=id;", "wrong(xs);"] {
            // What an unknown call did to the row before another unknown body
            // returned it is not counted, only a direct write of the key.
            if rename.contains("f(xs)") && change == "wrong(xs);" {
                continue;
            }
            let steps = rename.replace("CHANGE", change);
            // With the comparison only the first eight loaded forms have a proof without a change.
            for (body, compared) in [
                (format!("{steps} {}", equal_then_save()), true),
                (
                    format!("{LOADED}{steps} {}", equal_then_save_own()),
                    index < 8,
                ),
            ] {
                let state = analyze(RULES, &body).task.state;
                if state == PROOF || (compared && state == between()) {
                    wrong.push(format!("{state:?}: {body}"));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// Two more names of a loaded row have a proof where nothing compares its key, so here too the
/// refusal is caused by the change.
#[test]
fn renamed_loaded_row_without_a_comparison_is_proven_only_unchanged() {
    let unbound = || unknown(UnknownCause::UnboundResource);
    let checked = format!("admin(u,b); {}", sql("b.id"));
    let mut wrong = Vec::new();
    for (rename, after_call) in [(RENAMES[8], between()), (RENAMES[11], unbound())] {
        for (change, expected) in [
            ("", PROOF),
            ("xs.id=id;", unbound()),
            ("wrong(xs);", after_call),
        ] {
            let steps = rename.replace("CHANGE", change);
            let body = format!("{LOADED}{steps} {checked}");
            let state = analyze(RULES, &body).task.state;
            if state != expected {
                wrong.push(format!("{state:?}, not {expected:?}: {body}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn key_change_of_a_merged_row_or_its_source_after_the_merge_is_not_proven() {
    let mut wrong = Vec::new();
    for steps in [
        "let b=c; if(flag) b=xs; b.id=id;",
        "let b=c; if(flag) b=xs; xs.id=id;",
        "let b=xs; while(flag){ b.id=id; b=c; }",
    ] {
        for body in [
            format!("{steps} {}", equal_then_save()),
            format!("{LOADED}{steps} {}", equal_then_save_own()),
        ] {
            let state = analyze(RULES, &body).task.state;
            if state == PROOF || state == between() {
                wrong.push(format!("{state:?}: {body}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn source_of_a_merged_row_changed_off_the_path_keeps_the_proof() {
    let merge = "const b=flag?xs:c;";
    expect_unchanged([
        format!("if(v){{ xs.id=id; return; }} {merge}"),
        format!("const z={{}}; z.id=id; {merge}"),
    ]);
    let after = "; xs.id=id;";
    for (body, expected) in [
        (format!("{merge} {}{after}", equal_then_save()), between()),
        (
            format!("{LOADED}{merge} {}{after}", equal_then_save_own()),
            PROOF,
        ),
        (format!("{merge} {}{after}", equal_then_save_id()), PROOF),
    ] {
        assert_eq!(analyze(RULES, &body).task.state, expected, "{body}");
    }
}

/// A row that is a parameter is walked to the function's entry.
#[test]
fn parameter_row_key_change_counts_only_before_the_sink() {
    let guarded = format!("equal(xs.id,id); admin(u,xs); {}", sql("id"));
    assert_eq!(analyze(RULES, &guarded).task.state, between());
    let before = format!("xs.id=id; {guarded}");
    let changed = analyze(RULES, &before).task.state;
    assert_ne!(changed, PROOF, "{before}");
    assert_ne!(changed, between(), "{before}");
    let after = format!("{guarded}; xs.id=id;");
    assert_eq!(analyze(RULES, &after).task.state, between(), "{after}");
    // The same for a loaded row, and the statement takes its key.
    let own = format!("equal(xs.id,id); admin(u,xs); {}", sql("xs.id"));
    let loaded = format!("{LOADED}{own}");
    assert_eq!(analyze(RULES, &loaded).task.state, PROOF, "{loaded}");
    let before = format!("{LOADED}xs.id=id; {own}");
    assert_ne!(analyze(RULES, &before).task.state, PROOF, "{before}");
    let after = format!("{loaded}; xs.id=id;");
    assert_eq!(analyze(RULES, &after).task.state, PROOF, "{after}");
}

/// A row loaded again on every loop turn is not proven today, with or
/// without a change, so the path rule cannot show a gain there.
#[test]
fn row_loaded_in_a_loop_is_a_candidate_with_or_without_a_change() {
    let q = sql("id");
    for change in ["", "a.id=other;", "wrong(a);"] {
        let body = format!("while(flag){{ const a=await fetch(id); admin(u,a); {q}; {change} }}");
        assert_eq!(analyze(RULES, &body).task.state, MISS, "{body}");
    }
}

/// The row `r` is checked, with `middle` between the two checks.
fn r_checked(load: &str, middle: &str, end: &str) -> String {
    format!(
        "{load} equal(r.id,id); {middle} admin(u,r); {end} {}",
        sql("id")
    )
}

/// The checked row `r` gives the key itself.
fn r_checked_own(load: &str) -> String {
    format!("{load} equal(r.id,id); admin(u,r); {}", sql("r.id"))
}

/// The compared key is checked, not the row `r`.
fn r_checked_id(load: &str) -> String {
    format!("{load} equal(r.id,id); admin(u,id); {}", sql("id"))
}

/// Loads without a rule whose row has the checked key, each beside one that the policy declares.
const UNDECLARED: [(&str, &str); 7] = [
    ("const r=await other.find(id);", "const r=await fetch(id);"),
    (
        "const r=await other.find({id,a:1});",
        "const r=await fetch(id);",
    ),
    (
        "const r=await other.find({where:{id}});",
        "const r=await fetch(id);",
    ),
    ("const r=await wrong(id);", "const r=await fetch(id);"),
    (
        "const ld=async(i)=>{return await wrong(i);}; const r=await ld(id);",
        "const r=await fetch(id);",
    ),
    (
        "const p=other.find(id); const r=await p;",
        "const p=fetch(id); const r=await p;",
    ),
    (
        "const q=await other.query('x',[id]); const r=q.rows[0];",
        "const q=await fetch(id); const r=q.rows[0];",
    ),
];

/// Every first load is undeclared and every second one is declared. If only the compared key links
/// the row to the statement, both are `between`. The twins still tell them apart: the declared row
/// is a proof where the statement takes its key, and where the compared key itself is checked.
/// Lists all rows that are wrong.
fn only_the_second_is_proven(rows: impl IntoIterator<Item = (String, String)>) {
    let unbound = || unknown(UnknownCause::UnboundResource);
    let changed = || unknown(UnknownCause::ContextUnsupported);
    let mut wrong = Vec::new();
    let mut count = 0;
    for (undeclared, declared) in rows {
        count += 1;
        // The row comes from a declared loader, but through a function of the handler.
        let through = undeclared.contains("=>fetch(i)") || undeclared.contains("await fetch(i)");
        // A part of what a loader returned is no row with a key of its own.
        let part = declared.contains("const r=q.rows[0];") || declared.contains("const r=w.row;");
        // The row itself comes from a declared loader, so what other code was given does not
        // count against a check of the compared key.
        let kept = undeclared.contains("wrong(w);") || undeclared.contains("=>fetch(i)");
        for (body, expected) in [
            (r_checked(&undeclared, "", ""), between()),
            (r_checked(&declared, "", ""), between()),
            (
                r_checked_own(&undeclared),
                if through { changed() } else { unbound() },
            ),
            (
                r_checked_own(&declared),
                if part { unbound() } else { PROOF },
            ),
            (
                r_checked_id(&undeclared),
                if kept { PROOF } else { changed() },
            ),
            (r_checked_id(&declared), PROOF),
        ] {
            let state = analyze(RULES, &body).task.state;
            if state != expected {
                wrong.push(format!("{state:?}, not {expected:?}: {body}"));
            }
        }
    }
    assert!(count > 0, "no rows");
    assert!(wrong.is_empty(), "of {count}:\n{}", wrong.join("\n"));
}

/// A load without a rule may return an object that other code changed, so a check of its row is no
/// proof. The same steps with a declared loader are one. What an unknown body does is not modeled,
/// so an ordinary statement before the load costs the declared row nothing.
#[test]
fn row_of_an_undeclared_load_is_unknown() {
    let before = [
        "",
        "wrong(v);",
        "await wrong(v);",
        "const z={}; z.n=1;",
        "const z={}; z.id=v;",
        "const w=await fetch(v);",
    ];
    let mut rows = Vec::new();
    for (load, declared) in UNDECLARED {
        rows.extend(before.map(|first| (format!("{first} {load}"), format!("{first} {declared}"))));
        rows.push((
            format!("const w=await other.find(v); {load}"),
            format!("const w=await other.find(v); {declared}"),
        ));
        let tested = "if(!r) throw new Error('x');";
        rows.push((format!("{load} {tested}"), format!("{declared} {tested}")));
    }
    let plain = "const r=await fetch(id);";
    for (load, declared) in [
        (
            "let r=await other.find(id); if(!r){ r=await other.find(v); }",
            "let r=await fetch(id); if(!r){ r=await fetch(v); }",
        ),
        (
            "const r=(await other.find(id))??(await fetch(id));",
            "const r=(await fetch(id))??(await fetch(id));",
        ),
        (
            "const r=flag?await other.find(id):await other.get(id);",
            "const r=flag?await fetch(id):await get(id);",
        ),
        (
            "let r; try { r=await other.find(id); } catch(e) { return; }",
            "let r; try { r=await fetch(id); } catch(e) { return; }",
        ),
        (
            "const o={}; o.id=id; const r=await other.find(o);",
            "const o={}; o.id=id; const r=await fetch(o);",
        ),
        // Here the declared row itself was given away before the check.
        (
            "const w=await fetch(v); wrong(w); const r=w.row;",
            "const w=await fetch(v); const r=w.row;",
        ),
        // A function of the handler around the load costs the proof if it is async, if it
        // calls another one, or if an unknown call came first.
        (
            "const f=(i)=>fetch(i); wrong(v); const r=await f(id);",
            "const f=(i)=>fetch(i); const r=await f(id);",
        ),
        ("const f=(i)=>wrong(i); const r=await f(id);", plain),
        (
            "const f=async(i)=>{return await fetch(i);}; const r=await f(id);",
            plain,
        ),
        (
            "const g=(i)=>i; const f=(i)=>g(i); const r=await f(id);",
            plain,
        ),
        (
            "const g=(i)=>wrong(i); const f=(i)=>wrong(i); const r=await wrong(id);",
            plain,
        ),
    ] {
        rows.push((load.to_owned(), declared.to_owned()));
    }
    only_the_second_is_proven(rows);
    // A part of a parameter that no call was given.
    let part = "wrong(v); const r=xs.row;";
    let state = analyze(RULES, &r_checked(part, "", "")).task.state;
    assert_eq!(state, between());
    expect(true, [r_checked_id(part)]);
}

/// A lost proof, not a finding: these handlers are correct. A function that captures
/// another function which calls other code may return it or store it in any object, so from
/// its creation on a call that is given an object may run it. This also holds if it is never
/// called, as in the last row. The rows of the test above have the same loads with one
/// function, with two that do not use each other, or with an inner one that calls nothing, and
/// another cause.
#[test]
fn row_loaded_beside_a_function_that_captures_another_is_unknown() {
    use UnknownCause::{InterproceduralNotSupported, OpaqueCall};
    for (load, causes) in [
        (
            "const g=(i)=>wrong(i); const f=(i)=>g(i); const r=await f(id);",
            vec![OpaqueCall],
        ),
        (
            "const g=async(i)=>{return await fetch(i);}; const f=async(i)=>{return await g(i);}; const r=await f(id);",
            vec![InterproceduralNotSupported, OpaqueCall],
        ),
        (
            "const g=(i)=>wrong(i); const f=(i)=>g(i); const r=await wrong(id);",
            vec![OpaqueCall],
        ),
    ] {
        let body = r_checked(load, "", "");
        assert_eq!(
            analyze(RULES, &body).task.state,
            TaskState::Unknown(causes),
            "{body}"
        );
    }
}

#[test]
fn row_of_an_undeclared_load_changed_after_the_check_is_not_proven() {
    let rows = [
        ("const r=wrong(xs);", "wrong(xs);"),
        ("const r=wrong(xs);", "wrong();"),
        ("const r=wrong(xs);", "xs.id=v;"),
        ("const r=await other.find(id);", "wrong();"),
        ("const r=await other.find(id);", "await wrong();"),
        ("const r=await other.find(id);", "r.id=v;"),
        ("const p=other.find(id); const r=await p;", "wrong(p);"),
        (
            "const p=other.find(id); const r=await p;",
            "await wrong(p);",
        ),
        (
            "const p=other.find(id); const r=await p; const s=await p;",
            "s.id=v;",
        ),
        (
            "const p=other.find(id); const r=await p; const s=await p;",
            "wrong(s);",
        ),
        (
            "const q=await other.query('x',[id]); const r=q.rows[0];",
            "q.rows[0].id=v;",
        ),
        (
            "const q=await other.query('x',[id]); const r=q.rows[0];",
            "wrong(q);",
        ),
    ];
    expect(
        false,
        rows.into_iter()
            .flat_map(|(load, change)| [r_checked(load, change, ""), r_checked(load, "", change)]),
    );
}

/// A merge may select the row under its older name. Both names count.
#[test]
fn merged_row_changed_under_either_name_is_not_proven() {
    let merge = "const r=flag?xs:v;";
    let mut rows = Vec::new();
    for change in ["wrong(xs);", "xs.id=v;"] {
        rows.push(r_checked(&format!("{merge} {change}"), "", ""));
        rows.push(r_checked(merge, change, ""));
        rows.push(r_checked(merge, "", change));
        rows.push(r_checked(&format!("{change} {merge}"), "", ""));
    }
    rows.extend(
        [
            "let r=v; if(flag){ wrong(xs); r=xs; }",
            "let r=xs; if(flag){ r=v; } else { wrong(xs); }",
            "let r=flag?xs:v; wrong(xs); r=id?r:other;",
            "wrong(xs); let r=flag?xs:v; r=id?r:other;",
            "let r=v; while(flag){ wrong(xs); r=xs; }",
            "let r=xs; while(flag){ wrong(r); r=v; }",
            "let r=v; while(flag){ r=xs; wrong(xs); }",
            "let r=v; try { r=xs; wrong(xs); } catch(e) {}",
            "let r=xs; try { wrong(xs); r=v; } catch(e) {}",
            "const w=await fetch(v); const r=flag?w:xs; wrong(w);",
            "const p=flag?xs:v; const r=await p; wrong(xs);",
            "wrong(xs); const p=flag?xs:v; const r=await p;",
            "let r=await other.find(v); if(!r){ r=await other.find(id); } r.id=id;",
            "let r=await other.find(v); r.id=id; if(flag){ r=await other.find(id); }",
            "const w=await fetch(v); w.row.id=id; const r=w.row;",
        ]
        .map(|load| r_checked(load, "", "")),
    );
    expect(false, rows);
    let leaves = format!("if(id){{ wrong(xs); return; }} {merge}");
    for load in [merge, leaves.as_str()] {
        let state = analyze(RULES, &r_checked(load, "", "")).task.state;
        assert_eq!(state, between(), "{load}");
    }
    expect(true, [r_checked_id(merge), r_checked_id(&leaves)]);
    // The same merge of two loaded rows, whose checked row gives the key.
    let merge = "const r=flag?xs:c;";
    let own = |load: &str| format!("{LOADED}{}", r_checked_own(load));
    expect(
        true,
        [
            own(merge),
            own(&format!("if(v){{ wrong(xs); return; }} {merge}")),
        ],
    );
    expect(
        false,
        ["wrong(xs);", "xs.id=v;"].into_iter().flat_map(|change| {
            [
                own(&format!("{change} {merge}")),
                own(&format!("{merge} {change}")),
            ]
        }),
    );
}

/// The load may return the very object whose key was written before.
#[test]
fn undeclared_load_after_a_key_write_to_its_possible_result_is_unknown() {
    let load = "const r=await other.find(id);";
    let state = |first: &str| {
        analyze(RULES, &r_checked(&format!("{first} {load}"), "", ""))
            .task
            .state
    };
    assert_eq!(
        state("v.id=id;"),
        TaskState::Unknown(vec![UnknownCause::OpaqueCall])
    );
    // Another field is no change of the key, but the load may still return a changed object.
    // A declared load returns a new one.
    let other = "v.name=id;";
    only_the_second_is_proven([(
        format!("{other} {load}"),
        format!("{other} const r=await fetch(id);"),
    )]);
}

/// Accepted loss (R602): `Promise.all` may return any part of its argument, so
/// the awaits of the rows count as changes.
#[test]
fn equality_check_of_a_row_from_promise_all_is_unknown() {
    let state = |load: &str| analyze(RULES, &r_checked(load, "", "")).task.state;
    let all = "const a=await Promise.all([other.find(id),other.get(v)]); const r=a[0];";
    assert_eq!(
        state(all),
        TaskState::Unknown(vec![UnknownCause::OpaqueCall])
    );
    // One by one they are only loads without a rule.
    only_the_second_is_proven([(
        "const s=await other.get(v); const r=await other.find(id);".to_owned(),
        "const s=await get(v); const r=await fetch(id);".to_owned(),
    )]);
}

/// An object that holds only the key is no longer one when the handler fills
/// another field, also after the check.
#[test]
fn built_object_filled_after_the_check_is_not_proven() {
    let body = |change: &str| format!("const d={{id}}; admin(u,d); {change} {}", sql("d.id"));
    let state = |body: String| analyze(RULES, &body).task.state;
    let unbound = unknown(UnknownCause::UnboundResource);
    expect(false, [body("d.ownerId=u.id;")]);
    assert_ne!(state(body("d.ownerId=u.id;")), unbound);
    assert_eq!(state(body("")), unbound);
    assert_eq!(state(body("const e={}; e.ownerId=u.id;")), between());
    // The key that the object holds is checked instead.
    let key = |change: &str| format!("const d={{id}}; {change} admin(u,id); {}", sql("id"));
    expect(true, [key(""), key("const e={}; e.ownerId=u.id;")]);
    let row = |change: &str| {
        format!(
            "const d=await fetch(id); admin(u,d); {change} {}",
            sql("d.id")
        )
    };
    expect(true, [row("")]);
    expect(false, [row("d.ownerId=u.id;")]);
}
