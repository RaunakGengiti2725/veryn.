//! Synthetic parser recovery cases. No source is executed.
use veryn_core::{
    evidence::UnknownCause::{self, *},
    id::RepoPath,
    report::Report,
    snapshot::{
        CapturedPath, PolicySource, ProjectEntry, ProjectSnapshot, Snapshot, SourceFile,
        SourceRoute,
    },
    task::{ResolvedClass, TaskState},
};
use veryn_lang::universal::Grammar::{self, *};
use veryn_verify::{bind::shared, cold, policy};

const RULES: &str = r#"schema_version = 0
[[entrypoint]]
match = { file = "a.py", export = "run" }
principal = "param:0"
[[guard]]
callee = { import = "docflow.auth", name = "check" }
kind = "throws"
establishes = { pred = "CanPublish", args = ["arg:0","arg:1"] }
[[implies]]
from = "CanPublish(p,r)"
to = "Allowed(p,'publish',r)"
[[loader]]
callee = { import = "docflow.store", name = "load" }
returns_row = { table = "docs", key_arg = 0 }
[[sink]]
callee = { import = "docflow.store", name = "sink" }
action = "publish"
resource = "arg:0"
"#;

fn path(s: &str) -> RepoPath {
    RepoPath::new(s).unwrap()
}

fn run(g: Grammar, s: &str) -> Report {
    let cfg = Snapshot::new(
        Default::default(),
        Default::default(),
        Default::default(),
        PolicySource::new(path("policy.toml"), RULES),
    );
    let inputs = cold::analyze(&cfg).unwrap().inputs;
    shared::report(
        g,
        &path(&format!("a.{}", g.extensions()[0])),
        s.as_bytes(),
        &policy::parse(RULES).unwrap(),
        inputs,
    )
    .unwrap()
}

fn check(g: Grammar, s: &str, causes: &[UnknownCause]) {
    let r = run(g, s);
    assert_eq!(r.obligations.len(), 1, "{g:?} {:?}", r.unknowns);
    let f = &r.obligations[0];
    let prefix = &s[..s.rfind("sink").unwrap()];
    assert_eq!(f.at.line().get() as usize, prefix.matches('\n').count() + 1);
    assert_eq!(
        f.at.column().get() as usize,
        prefix.rsplit('\n').next().unwrap().len() + 1
    );
    let mut expected = causes.to_vec();
    expected.sort();
    assert_eq!(f.task.state, TaskState::Unknown(expected), "{g:?}");
}

#[test]
fn error_shape_every_shared_grammar() {
    for (g, s) in [
        (Go, "package p\nfunc f(){sink(1,,2)}"),
        (Java, "class A{void f(){sink(1,,2);}}"),
        (Csharp, "class A{void F(){sink(1,,2);}}"),
        (Php, "<?php function f(){sink(1,,2);}"),
        (Ruby, "def f\n sink(1,,2)\nend"),
        (Python, "def f():\n    sink(1,,2)"),
        (Javascript, "function f(){sink(1 2);}"),
        (Typescript, "function f(){sink(1 2);}"),
        (Tsx, "function f(){sink(1 2);}"),
    ] {
        check(
            g,
            s,
            &[
                InterproceduralNotSupported,
                ParseError,
                UnsupportedConstruct,
            ],
        );
    }
}

#[test]
fn go_generic_call_sink_not_silent() {
    for expr in ["sink[int](x)", "db.sink[int](x)"] {
        check(
            Go,
            &format!("package p\nfunc f(){{{expr}}}"),
            &[InterproceduralNotSupported, UnsupportedConstruct],
        );
    }
    assert!(
        run(Go, "package p\nfunc f(){MyType[int](x)}")
            .obligations
            .is_empty()
    );
}

#[test]
fn suppressed_sink_never_proves_with_guard() {
    let head = "from docflow.auth import check\nfrom docflow.store import sink, load\n\ndef run(user, key):\n    doc = load(key)\n    check(user, doc)\n    ";
    let control = run(Python, &format!("{head}sink(doc)\n"));
    assert_eq!(control.obligations.len(), 1);
    assert_eq!(
        control.obligations[0].task.state,
        TaskState::Resolved(ResolvedClass::EstablishedUnderModel)
    );
    check(
        Python,
        &format!("{head}sink(doc,,2)\n"),
        &[
            InterproceduralNotSupported,
            ParseError,
            UnsupportedConstruct,
        ],
    );
}

fn kotlin(s: &str) -> veryn_core::report::project::ProjectReport {
    let policy = PolicySource::new(
        path("policy.toml"),
        r#"schema_version = 0
[[sink]]
callee = { lang = "kotlin", name = "sink" }
action = "publish"
resource = "arg:0"
"#,
    );
    let Some(SourceRoute::Grammar(id)) = cold::classify_project_path(&path("a.kt")) else {
        panic!()
    };
    let entries = [(
        CapturedPath::from_bytes(b"a.kt"),
        ProjectEntry::Captured(SourceFile::new(id, s.as_bytes())),
    )]
    .into();
    cold::analyze_project(&ProjectSnapshot::new(Some(policy), entries, Default::default()).unwrap())
        .unwrap()
}

fn u0(s: &str, cause: UnknownCause) {
    let r = kotlin(s);
    assert_eq!(r.syntax_sinks().len(), 1);
    let site = &r.syntax_sinks()[0].0;
    assert_eq!(site.at.column().get() as usize, s.find("sink").unwrap() + 1);
    let row = &r.coverage().files[0];
    assert_eq!((row.sink_sites, row.unanalyzed_sink_sites), (1, 1));
    assert!(!row.enumeration_complete);
    assert!(row.causes.contains(cause.as_str()));
    assert!(
        row.diagnostics
            .iter()
            .any(|d| d.cause == cause.as_str() && d.at == site.at)
    );
}

#[test]
fn u0_counts_suppressed_sinks() {
    u0(
        "class C { companion object { fun m() { sink(1) } } }",
        ParseError,
    );
}

#[test]
fn kotlin_generic_syntax_observations() {
    for e in ["sink<Int>(x)", "val y = sink<Int>(x)", "db.sink<Int>(x)"] {
        u0(&format!("fun f() {{ {e} }}"), UnsupportedConstruct);
    }
}

#[test]
fn suppressed_non_sink_no_obligation() {
    for s in [
        "fun f() { a<b>(x) }",
        "fun f() { a < b > (c) }",
        "class C { companion object { fun m() { other(1) } } }",
    ] {
        let r = kotlin(s);
        assert!(r.syntax_sinks().is_empty());
        assert_eq!(r.coverage().files[0].sink_sites, 0);
    }
    assert!(run(Python, "other(1,,2)").obligations.is_empty());
}
