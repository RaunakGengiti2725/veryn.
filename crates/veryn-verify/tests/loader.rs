//! Inert loader inputs. The permission checks run on the lowered IR.
use veryn_core::{
    evidence::UnknownCause as Cause,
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

fn source(body: &str) -> String {
    format!(
        "import {{admin,equal}} from './auth';
         import {{fetch,fetch as get,db,save,query}} from './db';
         import {{fetch as wrong}} from './other';
         export async function run(u,id,other,flag,xs) {{\n{body}\n}}"
    )
}

/// A caller's array spread into a call: the call is opaque, and so is the spread.
fn spread() -> TaskState {
    TaskState::Unknown(vec![Cause::OpaqueCall, Cause::UnsupportedConstruct])
}

/// The check may be about an object that was changed before it.
fn changed() -> TaskState {
    TaskState::Unknown(vec![Cause::ContextUnsupported])
}

/// The same where the key argument has no known position.
fn spread_unbound() -> TaskState {
    TaskState::Unknown(vec![
        Cause::OpaqueCall,
        Cause::UnboundResource,
        Cause::UnsupportedConstruct,
    ])
}

/// What sets a policy apart from [`RULES`], for the tables of moved rows.
fn variant(rules: &str) -> String {
    let equal = rules.split("[[predicate]]\nname=\"Equal\"\n").nth(1);
    let marks = [
        ("context]\nsql_arg", "context on the table"),
        ("context]\narity", "context on the loader"),
        ("resource = \"arg:0.id\"", "field"),
        ("key_arg=1", "second argument"),
    ];
    let plain = rules
        .replace("context=[\"region\"]", "context]")
        .replace("context=[\"tenant\"]", "context]");
    let mut found: Vec<String> = marks
        .iter()
        .filter(|(text, _)| plain.contains(text))
        .map(|(_, name)| (*name).to_owned())
        .collect();
    // How often the table `t` is declared, and with which key.
    let tables = rules.matches("[sink.tables.t]\nkey = \"id\"").count();
    let slug = rules.contains("[sink.tables.t]\nkey = \"slug\"");
    if tables == 0 || slug {
        found.push("no single key".to_owned());
    }
    found.extend(equal.map(|text| format!("Equal {}", text.trim().replace('\n', " "))));
    found.join(", ")
}

/// The same program, but the key of the saved row goes to a write of the table `t`.
fn keyed(rules: &str, body: &str) -> String {
    let field = rules.contains("resource = \"arg:0.id\"");
    let mut text = String::new();
    let mut rest = body;
    while let Some((before, after)) = rest.split_once("save(") {
        let (key, behind) = after.split_once(')').unwrap();
        let part = if field { ".id" } else { "" };
        text += &format!("{before}query('UPDATE t SET x = ? WHERE id = ?',[1,{key}{part}])");
        rest = behind;
    }
    text + rest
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

/// Correct rows that lose their proof, with the variant of the policy and their exact causes. The
/// last list is the answer of the same program that gives the key to a write of the table `t`
/// instead of `save`: no cause means that this form is a proof.
///
/// `UnboundResource`: `save` names an action and gets a value that is no loaded row, so nothing
/// says that it is the object that the action changes. With the key: the column that is read is
/// not the key, or the row was changed before its check. `MayMutation`: a load, an `await` or a
/// write stands between the check, or the check of the key, and the sink. `ContextUnsupported`:
/// the table has a context, or an earlier write may be one of the checked row.
#[rustfmt::skip]
const LOST: &[(&str, &str, &[Cause], &[Cause])] = &[
    ("", "admin(u,id); await fetch(id); save(id)", &[Cause::MayMutation], &[Cause::MayMutation]),
    ("", "const a=await fetch();a.id=other; admin(u,a.id); save(a.id)", &[Cause::UnboundResource], &[]),
    ("", "const a=await fetch();admin(u,a.name); save(a.name)", &[Cause::UnboundResource], &[Cause::UnboundResource]),
    ("", "const a=await fetch(id); admin(u,a.id); save(id)", &[Cause::MayMutation], &[]),
    ("", "const a=await fetch(id);a.id=other; admin(u,a.id); save(a.id)", &[Cause::UnboundResource], &[]),
    ("", "const a=await fetch(id);admin(u,a.name); save(a.name)", &[Cause::UnboundResource], &[Cause::UnboundResource]),
    ("", "const o={}; const p=fetch(id); o.owner=1; const a=await p; admin(u,id); save(a.id)", &[Cause::UnboundResource], &[]),
    ("", "const orig=id; const p=get(id); const copy=p; id=other; const a=await copy; admin(u,orig); save(a.id)", &[Cause::UnboundResource], &[]),
    ("", "const p=fetch(); const a=await p; a.id=other; if(flag) a.id=id; admin(u,a.id);save(a.id)", &[Cause::UnboundResource], &[Cause::UnboundResource]),
    ("", "const p=fetch(); const a=await p; const b=a; b.id=other; admin(u,a.id);save(a.id)", &[Cause::UnboundResource], &[]),
    ("", "const p=fetch(); const a=await p; const b=await p; b.id=other; admin(u,a.id);save(a.id)", &[Cause::UnboundResource], &[Cause::UnboundResource]),
    ("", "const p=fetch(); const a=await p; if(flag) a.id=other; else a.id=id; admin(u,a.id);save(a.id)", &[Cause::UnboundResource], &[Cause::UnboundResource]),
    ("", "const p=fetch(); const a=await p;a.id=other; const saved=a.id; a.id=id; admin(u,saved); save(saved)", &[Cause::UnboundResource], &[]),
    ("", "const p=fetch(id); await other; const a=await p;if(flag) admin(u,id); else admin(u,id); save(a.id)", &[Cause::UnboundResource], &[]),
    ("", "const p=fetch(id); const a=await p; a.id=other; if(flag) a.id=id; admin(u,a.id);save(a.id)", &[Cause::UnboundResource], &[Cause::UnboundResource]),
    ("", "const p=fetch(id); const a=await p; const b=a; b.id=other; admin(u,a.id);save(a.id)", &[Cause::UnboundResource], &[]),
    ("", "const p=fetch(id); const a=await p; const b=await p; b.id=other; admin(u,a.id);save(a.id)", &[Cause::UnboundResource], &[Cause::UnboundResource]),
    ("", "const p=fetch(id); const a=await p; if(flag) a.id=other; admin(u,a.id);save(a.id)", &[Cause::UnboundResource], &[Cause::UnboundResource]),
    ("", "const p=fetch(id); const a=await p; if(flag) a.id=other; else a.id=id; admin(u,a.id);save(a.id)", &[Cause::UnboundResource], &[Cause::UnboundResource]),
    ("", "const p=fetch(id); const a=await p; if(flag) a.id=other; else a.name=other; admin(u,a.id);save(a.id)", &[Cause::UnboundResource], &[Cause::UnboundResource]),
    ("", "const p=fetch(id); const a=await p; if(flag){} else a.id=other; admin(u,a.id);save(a.id)", &[Cause::UnboundResource], &[Cause::UnboundResource]),
    ("", "const p=fetch(id); const a=await p; let q=p; if(flag) q=fetch(other); const b=await q; b.id=other; admin(u,a.id);save(a.id)", &[Cause::UnboundResource], &[Cause::UnboundResource]),
    ("", "const p=fetch(id); const a=await p;a.id=other; const saved=a.id; a.id=id; admin(u,saved); save(saved)", &[Cause::UnboundResource], &[]),
    ("", "const p=fetch(id); const a=await p;a.name=1; const b=await p; admin(u,id); save(b.id)", &[Cause::MayMutation], &[Cause::MayMutation]),
    ("", "const p=fetch(id); const a=await p;const b=await fetch(id); b.id=other; admin(u,id); save(a.id)", &[Cause::MayMutation], &[Cause::MayMutation]),
    ("", "const p=fetch(id); const a=await p;const b=await p; admin(u,id); save(b.id)", &[Cause::MayMutation], &[Cause::MayMutation]),
    ("", "const p=fetch(id); const a=await p;const saved=a.id; a.id=other; admin(u,saved); save(saved)", &[Cause::UnboundResource], &[Cause::UnboundResource]),
    ("", "const p=fetch(id); const a=await p;let q; if(flag) q=fetch(id); else q=fetch(other);\n            const b=await q; const key=a.id; admin(u,key); b.id=other; save(key)", &[Cause::MayMutation], &[Cause::MayMutation]),
    ("", "const p=fetch(id); const a=await p;let q; if(flag) q=fetch(id); else q=fetch(other);\n            const b=await q; const key=b.id; admin(u,key); a.id=other; save(key)", &[Cause::MayMutation], &[Cause::MayMutation]),
    ("", "const p=fetch(id); let q=p; if(flag) q=fetch(other);\n            await q; const a=await p; admin(u,id); save(a.id)", &[Cause::UnboundResource], &[]),
    ("", "const p=fetch(id); let q=p; if(flag) q=fetch(other);\n            const prev=await q; const a=await p; admin(u,id); save(a.id)", &[Cause::UnboundResource], &[]),
    ("", "const row=await db.fetch(id); admin(u,id); save(row.id)", &[Cause::UnboundResource], &[]),
    ("", "const row=await fetch(id); admin(u,id); save(row.id)", &[Cause::UnboundResource], &[]),
    ("", "const row=await get(id,other,flag,xs); admin(u,id); save(row.id)", &[Cause::UnboundResource], &[]),
    ("", "equal(other,u); save(other)", &[Cause::UnboundResource], &[]),
    ("", "let row; if(flag) row=await fetch(id); else row=await fetch(other);\n        admin(u,row.id); save(row.id)", &[Cause::UnboundResource], &[]),
    ("Equal invalidated_by=[\"await\"]", "const p=fetch(id); await other; const a=await p;admin(u,id); save(a.id)", &[Cause::UnboundResource], &[]),
    ("Equal invalidated_by=[\"await\"]", "const p=fetch(id); let q=p; if(flag) q=fetch(other);\n            await fetch(other); const a=await p; admin(u,id); save(a.id)", &[Cause::UnboundResource], &[]),
    ("Equal invalidated_by=[\"await\"]", "const p=fetch(id); let q=p; if(flag) q=fetch(other);\n            const prev=await fetch(other); const a=await p; admin(u,id); save(a.id)", &[Cause::UnboundResource], &[]),
    ("Equal invalidated_by=[\"field_write:name\"]", "const p=fetch(id); const a=await p;const saved=a.id; a.id=other; admin(u,id); save(saved)", &[Cause::MayMutation], &[Cause::MayMutation]),
    ("Equal invalidated_by=[]", "const p=fetch(id); const a=await p;const saved=a.id; a.id=other; admin(u,id); save(saved)", &[Cause::MayMutation], &[Cause::MayMutation]),
    ("Equal invalidated_by=[] context=[\"region\"]", "const a=await fetch(1);admin(u,a.name); save(a.name)", &[Cause::UnboundResource], &[Cause::UnboundResource]),
    ("Equal invalidated_by=[] context=[\"region\"]", "const a=await fetch(1);admin(u,other); save(other)", &[Cause::UnboundResource], &[]),
    ("Equal invalidated_by=[] context=[\"region\"]", "const a=await fetch(1,...xs);admin(u,other); save(other)", &[Cause::UnboundResource], &[]),
    ("Equal invalidated_by=[] context=[\"region\"]", "const a=await fetch(id);admin(u,a.name); save(a.name)", &[Cause::UnboundResource], &[Cause::UnboundResource]),
    ("Equal invalidated_by=[] context=[\"region\"]", "const a=await fetch(id);admin(u,other); save(other)", &[Cause::UnboundResource], &[]),
    ("Equal invalidated_by=[] context=[\"region\"]", "const unused=await fetch(); admin(u,other); save(other)", &[Cause::UnboundResource], &[]),
    ("Equal invalidated_by=[] context=[\"region\"]", "const unused=await fetch(...xs); admin(u,other); save(other)", &[Cause::UnboundResource], &[]),
    ("context on the loader", "const a=await fetch(); let row; if(flag) row=other; else row=xs; admin(u,row.id); save(row.id)", &[Cause::UnboundResource], &[Cause::UnboundResource]),
    ("context on the loader", "const a=await fetch(1);admin(u,a.name); save(a.name)", &[Cause::UnboundResource], &[Cause::UnboundResource]),
    ("context on the loader", "const a=await fetch(1);admin(u,other); save(other)", &[Cause::UnboundResource], &[]),
    ("context on the loader", "const a=await fetch(1,...xs);admin(u,other); save(other)", &[Cause::UnboundResource], &[]),
    ("context on the loader", "const unused=await fetch(); admin(u,other); save(other)", &[Cause::UnboundResource], &[]),
    ("context on the loader", "const unused=await fetch(...xs); admin(u,other); save(other)", &[Cause::UnboundResource], &[]),
    ("context on the loader", "let row; if(flag) row=await fetch(); else row=await fetch();\n        admin(u,row.name); save(row.name)", &[Cause::UnboundResource], &[Cause::UnboundResource]),
    ("context on the loader", "let row; if(flag) row=await fetch(1); else row=await fetch(2);\n        admin(u,row.name); save(row.name)", &[Cause::UnboundResource], &[Cause::UnboundResource]),
    ("context on the table", "const a=await fetch(1);admin(u,a.name); save(a.name)", &[Cause::UnboundResource], &[Cause::ContextUnsupported]),
    ("context on the table", "const a=await fetch(1);admin(u,other); save(other)", &[Cause::UnboundResource], &[Cause::ContextUnsupported]),
    ("context on the table", "const a=await fetch(1,...xs);admin(u,other); save(other)", &[Cause::UnboundResource], &[Cause::ContextUnsupported]),
    ("context on the table", "const a=await fetch(id); admin(u,id); save(a.id)", &[Cause::UnboundResource], &[]),
    ("context on the table", "const a=await fetch(id);admin(u,a.name); save(a.name)", &[Cause::UnboundResource], &[Cause::ContextUnsupported]),
    ("context on the table", "const a=await fetch(id);admin(u,other); save(other)", &[Cause::UnboundResource], &[Cause::ContextUnsupported]),
    ("context on the table", "const p=fetch(); const a=await p; a.id=other; if(flag) a.id=id; admin(u,a.id);save(a.id)", &[Cause::UnboundResource], &[Cause::ContextUnsupported]),
    ("context on the table", "const p=fetch(); const a=await p; const b=a; b.id=other; admin(u,a.id);save(a.id)", &[Cause::UnboundResource], &[Cause::ContextUnsupported]),
    ("context on the table", "const p=fetch(); const a=await p; const b=await p; b.id=other; admin(u,a.id);save(a.id)", &[Cause::UnboundResource], &[Cause::ContextUnsupported]),
    ("context on the table", "const p=fetch(); const a=await p; if(flag) a.id=other; else a.id=id; admin(u,a.id);save(a.id)", &[Cause::UnboundResource], &[Cause::ContextUnsupported]),
    ("context on the table", "const p=fetch(); const a=await p;a.id=other; const saved=a.id; a.id=id; admin(u,saved); save(saved)", &[Cause::UnboundResource], &[Cause::ContextUnsupported]),
    ("context on the table", "const p=fetch(id); const a=await p; a.id=other; if(flag) a.id=id; admin(u,a.id);save(a.id)", &[Cause::UnboundResource], &[Cause::ContextUnsupported]),
    ("context on the table", "const p=fetch(id); const a=await p; const b=a; b.id=other; admin(u,a.id);save(a.id)", &[Cause::UnboundResource], &[Cause::ContextUnsupported]),
    ("context on the table", "const p=fetch(id); const a=await p; const b=await p; b.id=other; admin(u,a.id);save(a.id)", &[Cause::UnboundResource], &[Cause::ContextUnsupported]),
    ("context on the table", "const p=fetch(id); const a=await p; if(flag) a.id=other; else a.id=id; admin(u,a.id);save(a.id)", &[Cause::UnboundResource], &[Cause::ContextUnsupported]),
    ("context on the table", "const p=fetch(id); const a=await p;a.id=other; const saved=a.id; a.id=id; admin(u,saved); save(saved)", &[Cause::UnboundResource], &[Cause::ContextUnsupported]),
    ("context on the table", "const unused=await fetch(); admin(u,other); save(other)", &[Cause::UnboundResource], &[Cause::ContextUnsupported]),
    ("context on the table", "const unused=await fetch(...xs); admin(u,other); save(other)", &[Cause::UnboundResource], &[Cause::ContextUnsupported]),
    ("context on the table, field", "const p=fetch(); const a=await p; a.id=other; if(flag) a.id=id; admin(u,a.id);save(a)", &[Cause::MayMutation], &[Cause::ContextUnsupported]),
    ("context on the table, field", "const p=fetch(); const a=await p; const b=a; b.id=other; admin(u,a.id);save(a)", &[Cause::MayMutation], &[Cause::ContextUnsupported]),
    ("context on the table, field", "const p=fetch(); const a=await p; const b=await p; b.id=other; admin(u,a.id);save(a)", &[Cause::MayMutation], &[Cause::ContextUnsupported]),
    ("context on the table, field", "const p=fetch(); const a=await p; if(flag) a.id=other; else a.id=id; admin(u,a.id);save(a)", &[Cause::MayMutation], &[Cause::ContextUnsupported]),
    ("context on the table, field", "const p=fetch(id); const a=await p; a.id=other; if(flag) a.id=id; admin(u,a.id);save(a)", &[Cause::MayMutation], &[Cause::ContextUnsupported]),
    ("context on the table, field", "const p=fetch(id); const a=await p; const b=a; b.id=other; admin(u,a.id);save(a)", &[Cause::MayMutation], &[Cause::ContextUnsupported]),
    ("context on the table, field", "const p=fetch(id); const a=await p; const b=await p; b.id=other; admin(u,a.id);save(a)", &[Cause::MayMutation], &[Cause::ContextUnsupported]),
    ("context on the table, field", "const p=fetch(id); const a=await p; if(flag) a.id=other; else a.id=id; admin(u,a.id);save(a)", &[Cause::MayMutation], &[Cause::ContextUnsupported]),
    ("field", "const a=await fetch();a.id=other; admin(u,a.id); save(a)", &[Cause::MayMutation], &[]),
    ("field", "const a=await fetch(id);a.id=other; admin(u,a.id); save(a)", &[Cause::MayMutation], &[]),
    ("field", "const p=fetch(); const a=await p; a.id=other; if(flag) a.id=id; admin(u,a.id);save(a)", &[Cause::MayMutation], &[Cause::UnboundResource]),
    ("field", "const p=fetch(); const a=await p; const b=a; b.id=other; admin(u,a.id);save(a)", &[Cause::MayMutation], &[]),
    ("field", "const p=fetch(); const a=await p; const b=await p; b.id=other; admin(u,a.id);save(a)", &[Cause::MayMutation], &[Cause::UnboundResource]),
    ("field", "const p=fetch(); const a=await p; if(flag) a.id=other; else a.id=id; admin(u,a.id);save(a)", &[Cause::MayMutation], &[Cause::UnboundResource]),
    ("field", "const p=fetch(id); const a=await p; a.id=other; if(flag) a.id=id; admin(u,a.id);save(a)", &[Cause::MayMutation], &[Cause::UnboundResource]),
    ("field", "const p=fetch(id); const a=await p; const b=a; b.id=other; admin(u,a.id);save(a)", &[Cause::MayMutation], &[]),
    ("field", "const p=fetch(id); const a=await p; const b=await p; b.id=other; admin(u,a.id);save(a)", &[Cause::MayMutation], &[Cause::UnboundResource]),
    ("field", "const p=fetch(id); const a=await p; if(flag) a.id=other; admin(u,a.id);save(a)", &[Cause::MayMutation], &[Cause::UnboundResource]),
    ("field", "const p=fetch(id); const a=await p; if(flag) a.id=other; else a.id=id; admin(u,a.id);save(a)", &[Cause::MayMutation], &[Cause::UnboundResource]),
    ("field", "const p=fetch(id); const a=await p; if(flag) a.id=other; else a.name=other; admin(u,a.id);save(a)", &[Cause::MayMutation], &[Cause::UnboundResource]),
    ("field", "const p=fetch(id); const a=await p; if(flag){} else a.id=other; admin(u,a.id);save(a)", &[Cause::MayMutation], &[Cause::UnboundResource]),
    ("field", "const p=fetch(id); const a=await p; let q=p; if(flag) q=fetch(other); const b=await q; b.id=other; admin(u,a.id);save(a)", &[Cause::MayMutation], &[Cause::UnboundResource]),
    ("second argument", "admin(u,id); save(id); const a=await fetch(...xs,id);", &[Cause::UnboundResource], &[]),
    ("second argument", "admin(u,id); save(id); const a=await fetch(other);", &[Cause::UnboundResource], &[]),
    ("second argument", "admin(u,id); save(id); const a=await fetch(other,...xs);", &[Cause::UnboundResource], &[]),
    ("second argument", "admin(u,id); save(id); const a=await fetch(other,...xs,id);", &[Cause::UnboundResource], &[]),
    ("second argument", "const a=await fetch(other);admin(u,id); save(id)", &[Cause::UnboundResource], &[]),
    ("second argument", "const a=await fetch(other,id); admin(u,id); save(a.id)", &[Cause::UnboundResource], &[]),
];

/// Rows that were Unknown already and have other causes now.
#[rustfmt::skip]
const MOVED: &[(&str, &str, &[Cause])] = &[
    ("", "const a=await fetch(...xs,id);a.id=other; admin(u,a.id); save(a.id)", &[Cause::MayMutation]),
    ("", "const a=await fetch(...xs,id);admin(u,a); save(a)", &[Cause::UnboundResource]),
    ("", "const a=await fetch(...xs,id);admin(u,a.name); save(a.name)", &[Cause::MayMutation]),
    ("", "const a=await fetch(id,...xs);a.id=other; admin(u,a.id); save(a.id)", &[Cause::MayMutation]),
    ("", "const a=await fetch(id,...xs);admin(u,a); save(a)", &[Cause::UnboundResource]),
    ("", "const a=await fetch(id,...xs);admin(u,a.id); save(a.id)", &[Cause::MayMutation]),
    ("", "const a=await fetch(id,...xs);admin(u,a.name); save(a.name)", &[Cause::MayMutation]),
    ("", "const p=fetch(...xs,id); const a=await p; a.id=other; if(flag) a.id=id; admin(u,a.id);save(a.id)", &[Cause::MayMutation]),
    ("", "const p=fetch(...xs,id); const a=await p; const b=a; b.id=other; admin(u,a.id);save(a.id)", &[Cause::MayMutation]),
    ("", "const p=fetch(...xs,id); const a=await p; const b=await p; b.id=other; admin(u,a.id);save(a.id)", &[Cause::MayMutation]),
    ("", "const p=fetch(...xs,id); const a=await p; if(flag) a.id=other; else a.id=id; admin(u,a.id);save(a.id)", &[Cause::MayMutation]),
    ("", "const p=fetch(...xs,id); const a=await p;a.id=other; const saved=a.id; a.id=id; admin(u,saved); save(saved)", &[Cause::UnboundResource]),
    ("", "const p=fetch(id); const a=await p; let b=a; if(flag) b=other; b.id=id; admin(u,a.id);save(a.id)", &[Cause::UnboundResource]),
    ("", "const p=fetch(id); const a=await p; let b=other; if(flag) b=a; b.id=other; admin(u,a.id);save(a.id)", &[Cause::UnboundResource]),
    ("", "const p=fetch(id); const a=await p;a.id=other;const b=await p;admin(u,b.id); save(b.id);", &[Cause::UnboundResource]),
    ("Equal invalidated_by=[] context=[\"region\"]", "const a=await fetch(1,...xs);admin(u,a.name); save(a.name)", &[Cause::MayMutation]),
    ("Equal invalidated_by=[] context=[\"region\"]", "const a=await fetch(id,...xs);admin(u,a.name); save(a.name)", &[Cause::MayMutation]),
    ("Equal invalidated_by=[] context=[\"region\"]", "const a=await fetch(id,...xs);admin(u,other); save(other)", &[Cause::UnboundResource]),
    ("context on the loader", "const a=await fetch(1,...xs);admin(u,a.name); save(a.name)", &[Cause::MayMutation]),
    ("context on the loader", "const a=await fetch(id,...xs);admin(u,a.name); save(a.name)", &[Cause::MayMutation]),
    ("context on the loader", "const a=await fetch(id,...xs);admin(u,other); save(other)", &[Cause::UnboundResource]),
    ("context on the table", "const a=await fetch(1,...xs);admin(u,a.name); save(a.name)", &[Cause::MayMutation]),
    ("context on the table", "const a=await fetch(id,...xs);admin(u,a.name); save(a.name)", &[Cause::MayMutation]),
    ("context on the table", "const a=await fetch(id,...xs);admin(u,other); save(other)", &[Cause::UnboundResource]),
    ("field", "const a=await fetch(...xs,id);a.id=other; admin(u,a.id); save(a)", &[Cause::MayMutation]),
    ("field", "const a=await fetch(id,...xs);a.id=other; admin(u,a.id); save(a)", &[Cause::MayMutation]),
    ("field", "const a=await fetch(id,...xs);admin(u,a.id); save(a)", &[Cause::MayMutation]),
    ("field", "const p=fetch(...xs,id); const a=await p; a.id=other; if(flag) a.id=id; admin(u,a.id);save(a)", &[Cause::MayMutation]),
    ("field", "const p=fetch(...xs,id); const a=await p; const b=a; b.id=other; admin(u,a.id);save(a)", &[Cause::MayMutation]),
    ("field", "const p=fetch(...xs,id); const a=await p; const b=await p; b.id=other; admin(u,a.id);save(a)", &[Cause::MayMutation]),
    ("field", "const p=fetch(...xs,id); const a=await p; if(flag) a.id=other; else a.id=id; admin(u,a.id);save(a)", &[Cause::MayMutation]),
    ("field", "const p=fetch(id); const a=await p; let b=a; if(flag) b=other; b.id=id; admin(u,a.id);save(a)", &[Cause::MayMutation]),
    ("field", "const p=fetch(id); const a=await p; let b=other; if(flag) b=a; b.id=other; admin(u,a.id);save(a)", &[Cause::MayMutation]),
    ("second argument", "const a=await fetch(...xs,id);admin(u,id); save(id)", &[Cause::UnboundResource]),
    ("second argument", "const a=await fetch(other,...xs);admin(u,id); save(id)", &[Cause::UnboundResource]),
    ("second argument", "const a=await fetch(other,...xs,id);admin(u,id); save(id)", &[Cause::UnboundResource]),
];

/// `state` is what the check and the loader say about the row. A row of [`LOST`] or [`MOVED`] is
/// Unknown for the causes that are listed there, so a row that moves in any direction fails.
fn check(rules: &str, body: &str, state: TaskState) -> Finding {
    let f = analyze(rules, body);
    let name = variant(rules);
    let lost = LOST.iter().find(|row| (row.0, row.1) == (&name, body));
    let moved = MOVED.iter().find(|row| (row.0, row.1) == (&name, body));
    let causes = lost.map(|row| row.2).or(moved.map(|row| row.2));
    assert_eq!(lost.is_some(), causes.is_some() && state == PROOF, "{body}");
    if let Some((.., with_key)) = lost {
        let with_key = match with_key {
            [] => PROOF,
            causes => TaskState::Unknown(causes.to_vec()),
        };
        let text = keyed(rules, body);
        assert_eq!(analyze(rules, &text).task.state, with_key, "{text}");
    }
    let state = causes.map_or(state, |causes| TaskState::Unknown(causes.to_vec()));
    assert_eq!(f.task.state, state, "{body}");
    let evidence = f.task.ledger.evidence_log().next().unwrap().body();
    assert_eq!(evidence.path_witness.is_some(), state == MISS, "{body}");
    assert_eq!(!evidence.fact_origins.is_empty(), state == PROOF, "{body}");
    if let TaskState::Unknown(causes) = state {
        assert_eq!(evidence.unknown_causes, causes.into_iter().collect());
    }
    f
}

/// The tables hold no row twice. Each row that they name is a row of the tests below.
#[test]
fn moved_rows_are_listed_once() {
    let lost = LOST.iter().map(|row| (row.0, row.1));
    let moved = MOVED.iter().map(|row| (row.0, row.1));
    let rows: std::collections::BTreeSet<_> = lost.chain(moved).collect();
    assert_eq!((LOST.len(), MOVED.len()), (102, 36));
    assert_eq!(rows.len(), LOST.len() + MOVED.len());
    let proofs = LOST.iter().filter(|row| row.3.is_empty()).count();
    assert_eq!(proofs, 40);
}

#[test]
fn loader_exact_call_original_argument_and_fulfilled_projection() {
    for expr in [
        "await fetch(id)",
        "await get(id,other,flag,xs)",
        "await db.fetch(id)",
    ] {
        let policy = if expr.contains("db.") {
            RULES.replace("name=\"fetch\"", "name=\"db\",method=\"fetch\"")
        } else {
            RULES.to_owned()
        };
        let body = format!("const row={expr}; admin(u,id); save(row.id)");
        check(&policy, &body, PROOF);
        let f = check(&policy, &keyed(&policy, &body), PROOF);
        // The key of the call. The row and its key are named too, but not for the call that
        // gives the loader other values of the caller.
        let named: &[&str] = if expr.contains("other") {
            &["id#0"]
        } else {
            &["id#0", "row#0", "row#0.id@0"]
        };
        assert!(f.task.requirement.candidates.iter().eq(named), "{expr}");
        check(
            &policy.replace("resource = \"arg:0\"", "resource = \"arg:0.id\""),
            &body.replace("save(row.id)", "save(row)"),
            PROOF,
        );
    }
    for body in [
        "const a=await wrong(id); admin(u,id); save(a.id)",
        "const a=await db.fetch(id); admin(u,id); save(a.id)",
    ] {
        check(RULES, body, TaskState::Unknown(vec![Cause::OpaqueCall]));
    }
    for body in [
        "const a=fetch(id); await other; admin(u,id); save(a.id)",
        "const a=fetch(id); const b=await fetch(other); admin(u,id); save(b.id)",
        // Given nothing of the caller, an unverified loader changes nothing.
        "const a=await wrong(1); admin(u,id); save(a.id)",
        "const a=await db.fetch(1); admin(u,id); save(a.id)",
        "const a=await fetch(id); admin(u,id); save(a.name)",
        "const a=await fetch(id); admin(u,id); save(a)",
        "let p=fetch(id); p=fetch(other); const a=await p; admin(u,id); save(a.id)",
        "let p=fetch(id); if(flag) p=fetch(other); const a=await p; admin(u,id); save(a.id)",
    ] {
        let f = check(RULES, body, MISS);
        assert!(!f.task.requirement.candidates.contains("id#0"));
    }
    let prefix = "const orig=id; const p=get(id); const copy=p; id=other; const a=await copy;";
    check(RULES, &format!("{prefix} admin(u,orig); save(a.id)"), PROOF);
    check(RULES, &format!("{prefix} admin(u,id); save(a.id)"), MISS);
    check(
        RULES,
        "const a=await fetch(id); admin(u,a.id); save(id)",
        PROOF,
    );
}

#[test]
fn loader_requires_unambiguous_exact_table_and_key() {
    let body = "const row=await fetch(id); admin(u,id); save(row.id)";
    let (first, table) = RULES
        .split_once("[[sink]]\ncallee = { import=\"./db\", name=\"query\" }")
        .unwrap();
    check(first, body, MISS);
    check(&RULES.replace("tables.t", "tables.T"), body, MISS);
    check(&RULES.replace("key = \"id\"", "key = \"ID\""), body, MISS);
    let duplicate = format!("[[sink]]\ncallee = {{ import=\"./db\", name=\"other\" }}{table}");
    check(&format!("{RULES}{duplicate}"), body, PROOF);
    let conflict = duplicate.replace("key = \"id\"", "key = \"slug\"");
    check(&format!("{RULES}{conflict}"), body, MISS);
    check(
        &format!("{RULES}{conflict}"),
        &body.replace("row.id", "row.slug"),
        MISS,
    );
    check(
        &format!("{RULES}{}", conflict.replace("tables.t", "tables.u")),
        body,
        PROOF,
    );
}

#[test]
fn loader_repeated_await_cannot_restore_changed_key_or_guard() {
    let prefix = "const p=fetch(id); const a=await p;";
    for suffix in [
        "const b=await p; admin(u,id); save(b.id)",
        "a.name=1; const b=await p; admin(u,id); save(b.id)",
        "const b=await fetch(id); b.id=other; admin(u,id); save(a.id)",
    ] {
        check(RULES, &format!("{prefix}{suffix}"), PROOF);
    }
    // The same loads, and nothing stands between the check of the key and the sink.
    for suffix in [
        "const b=await p; admin(u,b.id); save(b.id)",
        "const b=await p; admin(u,b.id); save(b.id); a.id=other",
        "const b=await p; admin(u,id); query('UPDATE t SET x = ? WHERE id = ?',[1,id])",
        "const saved=a.id; admin(u,saved); save(saved); a.id=other",
    ] {
        check(RULES, &format!("{prefix}{suffix}"), PROOF);
    }
    // MAYBE-CHANGED: another parameter may have changed the key, so this should be
    // Unknown. The same code that writes through the key itself is a candidate too.
    let given = format!("{prefix}a.name=other; const b=await p; admin(u,id); save(b.id)");
    check(RULES, &given, MISS);
    for suffix in [
        "a.id=other; const b=await p; admin(u,id); save(b.id)",
        "const b=await p; a.id=other; admin(u,id); save(b.id)",
        "const b=await p; b.id=other; admin(u,id); save(a.id)",
        "const b=await p; admin(u,a.id); b.id=other; save(a.id)",
        "const b=await a; b.id=other; admin(u,id); save(a.id)",
        "const b=await p; admin(u,b.id); a.id=other; save(b.id)",
        "const b=a; b.id=other; admin(u,id); save(a.id)",
        "const saved=a.id; a.id=other; admin(u,id); save(saved)",
        "let b=a; if(flag) b=other; b.id=other; admin(u,id); save(a.id)",
        "let q=p; if(flag) q=fetch(other); const b=await q; b.id=other; admin(u,id); save(a.id)",
    ] {
        check(RULES, &format!("{prefix}{suffix}"), MISS);
    }
    for triggers in ["", "\"field_write:name\""] {
        let rules = format!("{RULES}[[predicate]]\nname=\"Equal\"\ninvalidated_by=[{triggers}]");
        check(
            &rules,
            &format!("{prefix}a.id=other; const b=await p; admin(u,id); save(b.id)"),
            MISS,
        );
        check(
            &rules,
            &format!("{prefix}const saved=a.id; a.id=other; admin(u,id); save(saved)"),
            PROOF,
        );
    }
    let unknown = TaskState::Unknown(vec![Cause::OpaqueCall]);
    check(
        RULES,
        &format!("{prefix}const b=await p; mutate(b); admin(u,id); save(a.id)"),
        unknown,
    );
}

#[test]
fn loader_await_kill_precedes_generation_and_guards_are_path_sensitive() {
    let sensitive = format!("{RULES}[[predicate]]\nname=\"Equal\"\ninvalidated_by=[\"await\"]");
    let prefix = "const p=fetch(id); await other; const a=await p;";
    check(
        &sensitive,
        &format!("{prefix}admin(u,id); save(a.id)"),
        PROOF,
    );
    check(
        &sensitive,
        &format!("{prefix}await other; admin(u,id); save(a.id)"),
        MISS,
    );
    check(
        &sensitive,
        &format!("{prefix}const b=await p; admin(u,id); save(b.id)"),
        MISS,
    );
    check(
        RULES,
        &format!("{prefix}if(flag) admin(u,id); else admin(u,id); save(a.id)"),
        PROOF,
    );
    let f = check(
        RULES,
        &format!("{prefix}if(flag) admin(u,id); save(a.id)"),
        MISS,
    );
    assert!(
        f.task
            .ledger
            .evidence_log()
            .next()
            .unwrap()
            .body()
            .path_witness
            .as_ref()
            .unwrap()
            .steps
            .iter()
            .any(|s| s.note == "branch false")
    );
}

#[test]
fn loader_shifted_or_missing_argument_is_local_to_the_awaited_key() {
    let rules = RULES.replace("key_arg=0", "key_arg=1");
    let unknown = TaskState::Unknown(vec![Cause::UnboundResource]);
    for args in ["other", "...xs,id", "other,...xs", "other,...xs,id"] {
        let prefix = format!("const a=await fetch({args});");
        // Spreading `xs` gives it away, so the row may have changed as well.
        let spreads = args.contains("...xs");
        let (key, other) = if spreads {
            (spread_unbound(), spread())
        } else {
            (unknown.clone(), MISS)
        };
        let f = check(&rules, &format!("{prefix}admin(u,id); save(a.id)"), key);
        assert_eq!(f.taints.len(), if spreads { 3 } else { 1 });
        let unbound = f
            .taints
            .iter()
            .filter(|t| t.cause == Cause::UnboundResource);
        assert_eq!(unbound.count(), 1);
        // A call with a spread is given the values before the check, also `id` itself.
        let by_id = if spreads { changed() } else { PROOF };
        check(&rules, &format!("{prefix}admin(u,id); save(id)"), by_id);
        check(&rules, &format!("admin(u,id); save(id); {prefix}"), PROOF);
        check(&rules, &format!("{prefix}admin(u,id); save(a.name)"), other);
    }
    check(
        &rules,
        "const a=await fetch(other,id); admin(u,id); save(a.id)",
        PROOF,
    );
    check(
        &rules,
        "const a=await fetch(other,id,...xs); admin(u,id); save(a.id)",
        spread(),
    );
    for (call, local) in [
        ("await wrong(other,...xs)", "await wrong(1)"),
        ("fetch(...xs)", "fetch(1)"),
    ] {
        let body = format!("const a={call}; admin(u,id); save(a.id)");
        check(&rules, &body, spread());
        check(&rules, &body.replace(call, local), MISS);
    }
    let body =
        "let p; if(flag) p=fetch(); else p=fetch(...xs); const a=await p; admin(u,id); save(a.id)";
    check(&rules, body, spread_unbound());
    check(&rules, &body.replace("...xs", "other"), unknown);
}

#[test]
fn loader_context_applies_only_to_dependent_keys_even_with_direct_guard() {
    let table = RULES.replace("sql_arg =", "context=[\"region\"]\nsql_arg =");
    let loader = RULES.replace("arity =", "context=[\"region\"]\narity =");
    let predicate =
        format!("{RULES}[[predicate]]\nname=\"Equal\"\ninvalidated_by=[]\ncontext=[\"region\"]");
    let contextual = TaskState::Unknown(vec![Cause::ContextUnsupported]);
    for rules in [&table, &loader, &predicate] {
        for args in ["id", "id,...xs"] {
            let prefix = format!("const a=await fetch({args});");
            for guard in ["id", "a.id"] {
                let f = check(
                    rules,
                    &format!("{prefix}admin(u,{guard}); save(a.id)"),
                    contextual.clone(),
                );
                assert!(f.taints.iter().any(|t| t.cause == Cause::ContextUnsupported
                    && t.site.as_ref().is_some_and(|s| s.callee_hint() == "fetch")));
            }
            // MAYBE-CHANGED: the guard runs after the load, so these proofs do
            // not depend on the context of the load.
            let state = if *rules == loader && args == "id" {
                contextual.clone()
            } else {
                PROOF
            };
            // A call with a spread is given `id` and gives back any object, so there the check
            // may be about a changed one. With a literal it still gives back `a`.
            let spreads = args.contains("...xs");
            for key in ["other", "a.name"] {
                let body = format!("{prefix}admin(u,{key}); save({key})");
                let state = if spreads { changed() } else { state.clone() };
                check(rules, &body, state);
                let literal = if spreads && key == "a.name" {
                    changed()
                } else {
                    PROOF
                };
                check(rules, &body.replace("(id", "(1"), literal);
            }
        }
        for args in ["", "...xs"] {
            for guard in ["id", "a.id"] {
                check(
                    rules,
                    &format!("const a=await fetch({args}); admin(u,{guard}); save(a.id)"),
                    TaskState::Unknown(vec![Cause::ContextUnsupported, Cause::UnboundResource]),
                );
            }
            check(
                rules,
                &format!(
                    "const unused=await fetch({args}); const a=await fetch(id); admin(u,a.id); save(a.id)"
                ),
                contextual.clone(),
            );
            check(
                rules,
                &format!("const unused=await fetch({args}); admin(u,other); save(other)"),
                PROOF,
            );
        }
    }
    let other = &table[table
        .find("[[sink]]\ncallee = { import=\"./db\", name=\"query\" }")
        .unwrap()..];
    check(
        &format!("{RULES}{}", other.replace("\"query\"", "\"second\"")),
        "const a=await fetch(id); admin(u,id); save(a.id)",
        PROOF,
    );
}

#[test]
fn loader_equality_is_direct_only_and_does_not_run_guard_closure() {
    let rules = format!(
        r#"{RULES}
[[guard]]
callee = {{ import="./auth", name="equal" }}
kind = "throws"
establishes = {{ pred="Equal", args=["arg:0","arg:1"] }}
[[implies]]
from = "Equal(x,y)"
to = "Allowed(y,'update',x)"
"#
    );
    check(&rules, "const a=await fetch(u); save(a.id)", MISS);
    check(&rules, "equal(other,u); save(other)", PROOF);
    check(
        &rules,
        "const a=await fetch(id); equal(id,other); admin(u,other); save(a.id)",
        MISS,
    );
    check(
        &rules,
        "const a=await fetch(id); equal(a.id,other); admin(u,other); save(id)",
        MISS,
    );
    check(
        &rules,
        "const a=await fetch(id); admin(other,id); save(a.id)",
        MISS,
    );
}

#[test]
fn loader_synthetic_sql_requires_both_table_and_column_in_either_direction() {
    use veryn_core::{
        evidence::Location,
        id::{ContentDigest, SiteKind},
        ir::{Instr, Point},
    };
    use veryn_verify::{
        budget::Limits,
        perm::compile::{self, Resource, Sink},
        policy,
    };
    let path = RepoPath::new("a.ts").unwrap();
    let rules = policy::parse(RULES).unwrap();
    for body in [
        "const a=await fetch(id); admin(u,id); save(a.id)",
        "const a=await fetch(id); admin(u,a.id); save(id)",
    ] {
        // Use neutral hints throughout. Only the IR import may select a rule.
        let lowered =
            veryn_lang::ts::lower::file(&path, source(body).as_bytes(), |_| SiteKind::Call)
                .unwrap();
        let f = lowered
            .module
            .functions()
            .iter()
            .find(|f| f.key().qualified_symbol() == "run")
            .unwrap();
        let points: compile::Locations = lowered.locations[f.key()]
            .points
            .iter()
            .map(|(&point, loc)| {
                (
                    point,
                    Location::new(
                        path.clone(),
                        loc.line.try_into().unwrap(),
                        loc.column.try_into().unwrap(),
                    ),
                )
            })
            .collect();
        let (at, site) = points
            .keys()
            .find_map(|point| {
                let Point::Instr(at) = *point else {
                    return None;
                };
                let Instr::Call { site, .. } = &f.block(at.block)?.instrs()[at.index as usize]
                else {
                    return None;
                };
                (site.callee_hint() == "save").then_some((at, site.clone()))
            })
            .unwrap();
        for (table, column, expected) in [
            ("t", "id", PROOF),
            ("T", "id", MISS),
            ("schema.t", "id", MISS),
            ("t", "ID", MISS),
        ] {
            let sink = Sink {
                at,
                site: site.clone(),
                action: "update".into(),
                principal: rules.entrypoints()[0].principal.clone(),
                resource: Resource::SqlKey {
                    alternate: false,
                    index: 0,
                    table: table.into(),
                    column: column.into(),
                    placeholder: 1,
                },
                opaque_sql: false,
            };
            let run = |limits| {
                compile::check_with_dm(
                    f,
                    &rules,
                    &sink,
                    &points,
                    ContentDigest::snapshot("synthetic"),
                    limits,
                )
                .unwrap()
            };
            let result = run(Limits::default());
            assert_eq!(result.task.state, expected, "{body} {table}.{column}");
            assert_eq!(result.must_proved, expected == PROOF);
            assert_eq!(result.dm.unwrap().definitely_missing(), expected == MISS);
            let mut tiny = Limits::default();
            tiny.transfers.max_transfers_per_fn = 0;
            assert_eq!(
                run(tiny).task.state,
                TaskState::Unknown(vec![Cause::BudgetExceeded])
            );
        }
    }
}

#[test]
fn loader_key_object_mutations_and_saved_values_follow_the_selected_promise() {
    let prefix = "const p=fetch(id); const a=await p;";
    for suffix in [
        "a.id.child=other; const b=await p; admin(u,id); save(b.id)",
        "const b=await p; const saved=a.id; admin(u,saved); b.id=other; save(saved)",
        "const b=await p; const saved=b.id; admin(u,saved); a.id=other; save(saved)",
        "const b=await p; b.id.child=other; admin(u,id); save(a.id)",
    ] {
        check(RULES, &format!("{prefix}{suffix}"), MISS);
    }
    for (saved, written) in [("a", "b"), ("b", "a")] {
        let body = format!(
            "{prefix}let q; if(flag) q=p; else q=fetch(other);
            const b=await q; const key={saved}.id; admin(u,key); {written}.id=other; save(key)"
        );
        let f = check(RULES, &body, MISS);
        let item = f.task.ledger.evidence_log().next().unwrap().body();
        assert!(
            item.path_witness
                .as_ref()
                .unwrap()
                .steps
                .iter()
                .any(|s| s.note == "branch true")
        );
        let apart = body.replace("q=p;", "q=fetch(id);");
        check(RULES, &apart, PROOF);
        // The same write behind the sink costs nothing.
        let write = format!("{written}.id=other; ");
        let behind = format!("{}; {write}", apart.replace(&write, ""));
        check(RULES, &keyed(RULES, &behind), PROOF);
    }
    // MAYBE-CHANGED: storing `other` gives it away, and the second await may then
    // change the key, so this should be Unknown.
    check(
        RULES,
        &format!("{prefix}a.name.child=other; const b=await p; admin(u,id); save(b.id)"),
        MISS,
    );
}

#[test]
fn loader_diagnostics_select_the_row_at_a_join() {
    let unknown = TaskState::Unknown(vec![Cause::UnboundResource]);
    for body in [
        "let a; if(flag) a=await fetch(); else a=await fetch(...xs); admin(u,id); save(a.id)",
        "let key; if(flag) key=(await fetch()).id; else key=(await fetch(...xs)).id; admin(u,id); save(key)",
    ] {
        // Spreading `xs` gives it away, and it may reach the principal or the key.
        let f = check(RULES, body, spread_unbound());
        assert_eq!(f.taints.len(), 4);
        // Without the spread the only causes are the two missing arguments.
        let f = check(RULES, &body.replace("...xs", ""), unknown.clone());
        assert_eq!(f.taints.len(), 2);
    }
    let conditional = RULES.replace("arity =", "context=[\"region\"]\narity =");
    let body = "const a=await fetch(); let row; if(flag) row=other; else row=xs; admin(u,row.id); save(row.id)";
    check(&conditional, body, PROOF);
    let by_key =
        "const a=await fetch(); let key; if(flag) key=other; else key=xs; admin(u,key); save(key)";
    check(&conditional, &keyed(&conditional, by_key), PROOF);
    let affected = body.replace("row=other", "row=a");
    check(
        &conditional,
        &affected,
        TaskState::Unknown(vec![Cause::ContextUnsupported, Cause::UnboundResource]),
    );
}

#[test]
fn loader_first_await_of_selected_promise_consumes_possible_sources_only() {
    let sensitive = format!("{RULES}[[predicate]]\nname=\"Equal\"\ninvalidated_by=[\"await\"]");
    for assignment in ["", "const prev="] {
        let body = format!(
            "const p=fetch(id); let q=p; if(flag) q=fetch(other);
            {assignment}await q; const a=await p; admin(u,id); save(a.id)"
        );
        check(&sensitive, &body, MISS);
        check(&sensitive, &body.replace("await q", "await p"), MISS);
        check(
            &sensitive,
            &body.replace("await q", "await fetch(other)"),
            PROOF,
        );
        check(RULES, &body, PROOF);
        check(
            RULES,
            &body.replace("const a=await p", "const a=await q"),
            MISS,
        );
    }
}

#[test]
fn loader_context_survives_direct_guard_on_selected_key_only() {
    let policy = RULES.replace("arity =", "context=[\"region\"]\narity =");
    let body = "let row; if(flag) row=await fetch(id); else row=await fetch(other);
        admin(u,row.id); save(row.id)";
    check(
        &policy,
        body,
        TaskState::Unknown(vec![Cause::ContextUnsupported]),
    );
    check(RULES, body, PROOF);
    // MAYBE-CHANGED: the guard runs after both loads, so this proof does not
    // depend on their context.
    let named = body.replace("row.id", "row.name");
    check(
        &policy,
        &named,
        TaskState::Unknown(vec![Cause::ContextUnsupported]),
    );
    let local = named
        .replace("fetch(id)", "fetch(1)")
        .replace("fetch(other)", "fetch(2)");
    check(&policy, &local, PROOF);
    let missing = body
        .replace("fetch(id)", "fetch()")
        .replace("fetch(other)", "fetch()");
    check(
        &policy,
        &missing,
        TaskState::Unknown(vec![Cause::ContextUnsupported, Cause::UnboundResource]),
    );
    check(&policy, &missing.replace("row.id", "row.name"), PROOF);
}

#[test]
fn loader_later_spread_remains_opaque_and_key_argument_mutation_expires_the_link() {
    check(RULES, "admin(u,id); await fetch(id); save(id)", PROOF);
    check(
        RULES,
        "admin(u,id); await fetch(id,...xs); save(id)",
        TaskState::Unknown(vec![Cause::OpaqueCall, Cause::UnsupportedConstruct]),
    );
    // Spreading a local array gives nothing of the caller away.
    check(
        RULES,
        "admin(u,id); await fetch(id,...[1]); save(id)",
        TaskState::Unknown(vec![Cause::OpaqueCall]),
    );
    for change in ["id.owner=other;", "const alias=id; alias.owner=other;"] {
        for body in [
            format!("const p=fetch(id); {change} const a=await p; admin(u,id); save(a.id)"),
            format!("const a=await fetch(id); {change} admin(u,id); save(a.id)"),
        ] {
            check(RULES, &body, MISS);
        }
    }
    // MAYBE-CHANGED: another parameter may have changed the key, so this should be
    // Unknown. The same code that writes through the key itself is a candidate too.
    check(
        RULES,
        "const p=fetch(id); other.owner=flag; const a=await p; admin(u,id); save(a.id)",
        MISS,
    );
    // Nothing of the caller is stored, so nothing of it gets away.
    check(
        RULES,
        "const o={}; const p=fetch(id); o.owner=1; const a=await p; admin(u,id); save(a.id)",
        PROOF,
    );
}

#[test]
fn loader_unbound_key_survives_direct_guard_but_only_at_original_epoch() {
    let field = RULES.replace("resource = \"arg:0\"", "resource = \"arg:0.id\"");
    for (args, state) in [
        ("", TaskState::Unknown(vec![Cause::UnboundResource])),
        ("...xs,id", TaskState::Unknown(vec![Cause::UnboundResource])),
        ("id,...xs", changed()),
        ("id", PROOF),
    ] {
        let prefix = format!("const a=await fetch({args});");
        // The result of a call with a spread may be any object, so the check may be about a
        // changed one. The same rows without a spread are proofs.
        let direct = if args.contains("...xs") {
            changed()
        } else {
            PROOF
        };
        check(
            RULES,
            &format!("{prefix}admin(u,a.id); save(a.id)"),
            state.clone(),
        );
        check(&field, &format!("{prefix}admin(u,a.id); save(a)"), state);
        check(
            RULES,
            &format!("{prefix}admin(u,a); save(a)"),
            direct.clone(),
        );
        check(
            RULES,
            &format!("{prefix}admin(u,a.name); save(a.name)"),
            direct.clone(),
        );
        check(
            RULES,
            &format!("{prefix}a.id=other; admin(u,a.id); save(a.id)"),
            direct.clone(),
        );
        check(
            &field,
            &format!("{prefix}a.id=other; admin(u,a.id); save(a)"),
            direct.clone(),
        );
    }
    let f = check(
        RULES,
        "let a; if(flag) a=await fetch(); else a=await fetch(id); admin(u,other); save(a.id)",
        MISS,
    );
    let item = f.task.ledger.evidence_log().next().unwrap().body();
    assert!(
        item.path_witness
            .as_ref()
            .unwrap()
            .steps
            .iter()
            .any(|s| s.note == "branch false")
    );
}

/// A second await of one promise gives the same row again. A write through the first name is then
/// a change of the row that is checked under the second one.
#[test]
fn loader_reawaited_row_has_the_changes_of_the_first_name() {
    let prefix = "const p=fetch(id); const a=await p;";
    let (write, again) = ("a.id=other;", "const b=await p;");
    let guarded = "admin(u,b.id); save(b.id);";
    check(
        RULES,
        &format!("{prefix}{write}{again}{guarded}"),
        changed(),
    );
    check(RULES, &format!("{prefix}{again}{guarded}{write}"), PROOF);
}

#[test]
fn loader_only_definite_replacement_discharges_original_key_on_each_path() {
    let conditional = RULES.replace("sql_arg =", "context=[\"tenant\"]\nsql_arg =");
    for (rules, args, state) in [
        (RULES, "id", PROOF),
        (RULES, "", TaskState::Unknown(vec![Cause::UnboundResource])),
        (
            RULES,
            "...xs,id",
            TaskState::Unknown(vec![Cause::UnboundResource]),
        ),
        (
            &conditional,
            "id",
            TaskState::Unknown(vec![Cause::ContextUnsupported]),
        ),
        (
            &conditional,
            "",
            TaskState::Unknown(vec![Cause::ContextUnsupported, Cause::UnboundResource]),
        ),
    ] {
        let prefix = format!("const p=fetch({args}); const a=await p;");
        // `b` may be `a` or `other`, so the write may be one of `a` before its check, and the
        // key that is checked is not known to be the one that was written.
        let merged = if state == PROOF {
            changed()
        } else {
            state.clone()
        };
        // The result of a call with a spread may be any object, also after its key is written.
        let replaced = if args.contains("...xs") {
            changed()
        } else {
            PROOF
        };
        let field = rules.replace("resource = \"arg:0\"", "resource = \"arg:0.id\"");
        for (edit, expected) in [
            ("if(flag) a.id=other;", &state),
            ("if(flag){} else a.id=other;", &state),
            ("if(flag) a.id=other; else a.name=other;", &state),
            ("let b=other; if(flag) b=a; b.id=other;", &merged),
            ("let b=a; if(flag) b=other; b.id=id;", &merged),
            (
                "let q=p; if(flag) q=fetch(other); const b=await q; b.id=other;",
                &state,
            ),
            ("const b=a; b.id=other;", &replaced),
            ("const b=await p; b.id=other;", &replaced),
            ("if(flag) a.id=other; else a.id=id;", &replaced),
            ("a.id=other; if(flag) a.id=id;", &replaced),
        ] {
            let code = format!("{prefix} {edit} admin(u,a.id);");
            check(rules, &format!("{code}save(a.id)"), expected.clone());
            check(&field, &format!("{code}save(a)"), expected.clone());
            // Behind the write the edit changes nothing.
            if state == PROOF {
                let code = format!("{prefix} admin(u,a.id); save(a.id); {edit}");
                check(rules, &code, PROOF);
            }
        }
        check(
            rules,
            &format!("{prefix}const saved=a.id; a.id=other; admin(u,saved); save(saved)"),
            state,
        );
        check(
            rules,
            &format!("{prefix}a.id=other; const saved=a.id; a.id=id; admin(u,saved); save(saved)"),
            replaced,
        );
    }
}
