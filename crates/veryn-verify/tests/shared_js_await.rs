//! JavaScript `await` on the shared route: every TypeScript async row of
//! shared_async_verdicts.rs runs unchanged on Grammar::Javascript and must
//! reach exactly the TypeScript task states, causes and witnesses.
#[allow(dead_code)]
#[path = "shared_straight/adapter.rs"]
mod adapter;
#[allow(dead_code)]
#[path = "shared_straight/fixtures.rs"]
mod fixtures;

use adapter::{Outcome, Run, run};
use veryn_core::{
    evidence::UnknownCause,
    task::{ResolvedClass, TaskState},
};
use veryn_lang::universal::Grammar::{self, Javascript, Typescript};

const EUM: TaskState = TaskState::Resolved(ResolvedClass::EstablishedUnderModel);

// The row tables are read from the TypeScript test's own source, so the
// JavaScript rows cannot drift from the TypeScript rows they mirror.
const VERDICTS: &str = include_str!("shared_async_verdicts.rs");

// Rows whose body uses a construct that the JavaScript wave-1 table does not
// admit. JavaScript stops at that node with a located UnsupportedConstruct gap
// where TypeScript reaches a verdict. Each entry names the unadmitted node and
// the source text it starts with.
const EXCEPTIONS: &[(&str, &str, &str)] = &[
    ("N9", "break_statement", "break;"),
    ("N16", "ternary_expression", "x ? requirePublisher"),
    ("N17", "while_statement", "while (x)"),
    ("L1", "while_statement", "while (true)"),
];

// A parsed Rust value from the row tables: a string literal, a path such as
// `K::AsyncThrows` or `None`, a call such as `Some(..)`, a tuple or a slice.
#[derive(Clone, Debug, PartialEq)]
enum Val {
    Str(String),
    Path(String),
    Call(String, Vec<Val>),
    Seq(Vec<Val>),
}

struct Parser<'a> {
    s: &'a [u8],
    i: usize,
}

impl Parser<'_> {
    fn skip(&mut self) {
        loop {
            while self.i < self.s.len() && self.s[self.i].is_ascii_whitespace() {
                self.i += 1;
            }
            if self.s[self.i..].starts_with(b"//") {
                while self.s[self.i] != b'\n' {
                    self.i += 1;
                }
            } else {
                return;
            }
        }
    }

    fn eat(&mut self, c: u8) -> bool {
        self.skip();
        if self.s[self.i] == c {
            self.i += 1;
            true
        } else {
            false
        }
    }

    fn list(&mut self, close: u8) -> Vec<Val> {
        let mut items = Vec::new();
        while !self.eat(close) {
            items.push(self.value());
            if !self.eat(b',') {
                assert!(self.eat(close), "unexpected token at byte {}", self.i);
                break;
            }
        }
        items
    }

    fn value(&mut self) -> Val {
        self.skip();
        match self.s[self.i] {
            b'"' => {
                self.i += 1;
                let mut out = String::new();
                loop {
                    match self.s[self.i] {
                        b'"' => break,
                        b'\\' => {
                            self.i += 1;
                            out.push(match self.s[self.i] {
                                b'n' => '\n',
                                b'"' => '"',
                                b'\\' => '\\',
                                other => panic!("unhandled escape \\{}", other as char),
                            });
                        }
                        c => out.push(char::from(c)),
                    }
                    self.i += 1;
                }
                self.i += 1;
                Val::Str(out)
            }
            b'(' => {
                self.i += 1;
                Val::Seq(self.list(b')'))
            }
            b'&' => {
                self.i += 1;
                assert!(self.eat(b'['), "a slice follows &");
                Val::Seq(self.list(b']'))
            }
            c if c.is_ascii_alphabetic() => {
                let start = self.i;
                while self.s[self.i].is_ascii_alphanumeric() || b"_:".contains(&self.s[self.i]) {
                    self.i += 1;
                }
                let name = String::from_utf8(self.s[start..self.i].to_vec()).unwrap();
                if self.eat(b'(') {
                    Val::Call(name, self.list(b')'))
                } else {
                    Val::Path(name)
                }
            }
            c => panic!("unexpected byte {:?} at {}", c as char, self.i),
        }
    }
}

/// The parsed rows of `const <name>: &[..] = &[ .. ];`.
fn table(name: &str) -> Vec<Vec<Val>> {
    let head = format!("const {name}: &[");
    let at = VERDICTS
        .find(&head)
        .unwrap_or_else(|| panic!("{name} table"));
    let eq = at + VERDICTS[at..].find("= ").unwrap() + 2;
    let mut p = Parser {
        s: VERDICTS.as_bytes(),
        i: eq,
    };
    let Val::Seq(rows) = p.value() else {
        panic!("{name} is a slice")
    };
    rows.into_iter()
        .map(|row| match row {
            Val::Seq(items) => items,
            other => panic!("{name} row {other:?}"),
        })
        .collect()
}

fn string_const(name: &str) -> String {
    let head = format!("const {name}: &str = ");
    let at = VERDICTS.find(&head).unwrap_or_else(|| panic!("{name}")) + head.len();
    let mut p = Parser {
        s: VERDICTS.as_bytes(),
        i: at,
    };
    match p.value() {
        Val::Str(s) => s,
        other => panic!("{name} {other:?}"),
    }
}

fn kind_text(kind: &Val) -> &'static str {
    match kind {
        Val::Path(p) if p == "K::Throws" => "throws",
        Val::Path(p) if p == "K::AsyncThrows" => "async_throws",
        Val::Path(p) if p == "K::ReturnsBool" => "returns_bool",
        Val::Path(p) if p == "K::AsyncReturnsBool" => "async_returns_bool",
        other => panic!("guard kind {other:?}"),
    }
}

fn path(g: Grammar) -> &'static str {
    if g == Javascript {
        "src/docflow.js"
    } else {
        fixtures::path(g)
    }
}

fn policy(g: Grammar, kind: &str, trigger: bool) -> String {
    let base = fixtures::policy(Typescript).replace("src/docflow.ts", path(g));
    assert!(base.contains("kind = \"throws\""));
    let mut text = base.replace("kind = \"throws\"", &format!("kind = \"{kind}\""));
    if trigger {
        text.push_str(&string_const("TRIGGER"));
    }
    text
}

fn source(body: &str) -> String {
    format!(
        "import {{ requirePublisher }} from \"./auth\";\nimport {{ publish }} from \"./store\";\nexport async function run(user, doc, x, k) {{\n  {body}\n}}\n"
    )
}

/// One TypeScript body under one policy.
struct Cell {
    label: String,
    kind: &'static str,
    body: String,
    trigger: bool,
}

fn cells() -> Vec<Cell> {
    let label = |v: &Val| match v {
        Val::Str(s) => s.split(' ').next().unwrap().to_string(),
        other => panic!("label {other:?}"),
    };
    let mut out = Vec::new();
    let rows = table("ROWS");
    for row in &rows {
        match &row[2] {
            Val::Call(some, body) if some == "Some" => {
                let [Val::Str(body)] = &body[..] else {
                    panic!("body {body:?}")
                };
                out.push(Cell {
                    label: label(&row[0]),
                    kind: kind_text(&row[1]),
                    body: body.clone(),
                    trigger: false,
                });
            }
            Val::Path(none) if none == "None" => {}
            other => panic!("TS body {other:?}"),
        }
    }
    let triggers = table("TRIGGER_ROWS");
    assert_eq!(triggers.len(), 9, "trigger row count");
    for row in &triggers {
        let Val::Str(body) = &row[2] else {
            panic!("trigger body")
        };
        for trigger in [false, true] {
            out.push(Cell {
                label: label(&row[0]),
                kind: kind_text(&row[1]),
                body: body.clone(),
                trigger,
            });
        }
    }
    assert_eq!(out.len(), 84, "TS row cells plus trigger cells");
    out
}

fn exec(g: Grammar, cell: &Cell) -> Run {
    run(
        g,
        path(g),
        &source(&cell.body),
        &policy(g, cell.kind, cell.trigger),
    )
}

/// Everything a verdict reports, with the file path masked so that the
/// JavaScript and TypeScript runs of the same text compare equal.
fn key(r: &Run) -> Vec<String> {
    let mut out: Vec<String> = r
        .outcomes
        .iter()
        .map(|o| match o {
            Outcome::Checked { site, task, .. } => {
                let log = task.ledger.evidence_log().collect::<Vec<_>>();
                let evidence = log
                    .iter()
                    .map(|e| {
                        let body = e.body();
                        let steps = body.path_witness.as_ref().map(|w| {
                            w.steps
                                .iter()
                                .map(|s| {
                                    (s.at.line().get(), s.at.column().get(), s.note.to_string())
                                })
                                .collect::<Vec<_>>()
                        });
                        format!("causes={:?} witness={steps:?}", body.unknown_causes)
                    })
                    .collect::<Vec<_>>();
                format!("Checked {site:?} state={:?} {evidence:?}", task.state)
            }
            Outcome::Gap { site, causes } => format!("Gap {site:?} {causes:?}"),
            Outcome::Unbound { site, cause } => format!("Unbound {site:?} {cause:?}"),
            other => format!("{other:?}"),
        })
        .map(|line| {
            line.replace(path(Javascript), "PATH")
                .replace(path(Typescript), "PATH")
        })
        .collect();
    out.push(format!("callee0={:?}", r.callee(0)));
    out
}

fn is_eum(r: &Run) -> bool {
    r.outcomes
        .iter()
        .any(|o| matches!(o, Outcome::Checked { task, .. } if task.state == EUM))
}

#[test]
fn js_await_rows_match_typescript() {
    let mut matched = 0;
    let mut excepted = Vec::new();
    for cell in cells() {
        let tag = format!("{} trigger={}", cell.label, cell.trigger);
        let ts = exec(Typescript, &cell);
        let js = exec(Javascript, &cell);
        let exception = EXCEPTIONS.iter().find(|e| e.0 == cell.label);
        let unsupported = &js.lowered.inventory.mapped.unsupported;
        assert!(
            unsupported.iter().all(|u| u.syntax != "await_expression"),
            "{tag}: await_expression is unsupported on JavaScript"
        );
        let Some(&(_, node, text)) = exception else {
            assert_eq!(
                key(&js),
                key(&ts),
                "{tag}: JavaScript differs from TypeScript"
            );
            matched += 1;
            continue;
        };
        assert_ne!(
            key(&js),
            key(&ts),
            "{tag}: matches TS now; drop its exception"
        );
        assert!(!is_eum(&js), "{tag}: FALSE PROOF on JavaScript");
        assert!(!js.outcomes.is_empty(), "{tag}: no outcome");
        for o in &js.outcomes {
            let Outcome::Gap { causes, .. } = o else {
                panic!("{tag}: expected a gap, got {o:?}")
            };
            assert_eq!(
                *causes,
                [UnknownCause::UnsupportedConstruct].into(),
                "{tag}"
            );
        }
        let src = source(&cell.body);
        let unsupported = &js.lowered.inventory.mapped.unsupported;
        let located = unsupported
            .iter()
            .any(|u| u.syntax == node && src[u.span.clone()].starts_with(text));
        assert!(
            located,
            "{tag}: {node} `{text}` is not reported: {unsupported:?}"
        );
        excepted.push(cell.label);
    }
    assert_eq!(matched, 80, "cells equal to TypeScript");
    excepted.sort_unstable();
    assert_eq!(excepted, ["L1", "N16", "N17", "N9"], "excepted cells");
}

// Forms whose TypeScript behaviour is pinned elsewhere. Neither grammar may
// prove. `for await` reports exactly what TypeScript reports. An await in a
// nested arrow differs only because JavaScript does not admit arrow_function:
// TypeScript keeps the local call `f()` Unknown(DynamicCall), and JavaScript
// stops at the arrow with an UnsupportedConstruct gap.
#[test]
fn js_await_unsupported_forms_match_typescript() {
    let cell = |name: &str, body: &str| Cell {
        label: name.to_string(),
        kind: "async_throws",
        body: body.to_string(),
        trigger: false,
    };
    let gap = "Gap SiteKey { function: SemanticKey { repo_path: RepoPath(\"PATH\"), qualified_symbol: \"run\", disambiguator: 0 }, kind: Call, callee_hint: \"publish\", ordinal: 0 } {UnsupportedConstruct}";
    let for_await = cell(
        "for_await",
        "for await (const y of x) { await requirePublisher(user, doc); }\n  publish(doc);",
    );
    let (ts, js) = (exec(Typescript, &for_await), exec(Javascript, &for_await));
    assert_eq!(key(&js), key(&ts), "for_await");
    assert_eq!(key(&js), [gap, "callee0=None"], "for_await");
    assert!(!is_eum(&js) && !is_eum(&ts), "for_await: FALSE PROOF");

    let arrow = cell(
        "nested_arrow",
        "const f = async () => { await requirePublisher(user, doc); };\n  await f();\n  publish(doc);",
    );
    let (ts, js) = (exec(Typescript, &arrow), exec(Javascript, &arrow));
    assert!(!is_eum(&js) && !is_eum(&ts), "nested_arrow: FALSE PROOF");
    assert_eq!(key(&js), [gap, "callee0=None"], "nested_arrow JavaScript");
    // The await inside the arrow is reported only as part of the arrow.
    let unsupported = &js.lowered.inventory.mapped.unsupported;
    let arrow_span = unsupported
        .iter()
        .find(|u| u.syntax == "arrow_function")
        .map(|u| u.span.clone())
        .unwrap_or_else(|| panic!("nested_arrow: {unsupported:?}"));
    for u in unsupported
        .iter()
        .filter(|u| u.syntax == "await_expression")
    {
        assert!(
            arrow_span.start <= u.span.start && u.span.end <= arrow_span.end,
            "nested_arrow: await outside the arrow is unsupported: {u:?}"
        );
    }
    let [Outcome::Checked { task, .. }] = &ts.outcomes[..] else {
        panic!("nested_arrow TypeScript: {:?}", key(&ts))
    };
    assert_eq!(
        task.state,
        TaskState::Unknown(vec![UnknownCause::DynamicCall]),
        "nested_arrow TypeScript"
    );

    // Module-level await: the module body awaits before the entry is defined.
    let text = "import { requirePublisher } from \"./auth\";\nimport { publish } from \"./store\";\nawait requirePublisher(null, null);\nexport async function run(user, doc, x, k) {\n  publish(doc);\n}\n";
    let p = |g| policy(g, "async_throws", false);
    let ts = run(Typescript, path(Typescript), text, &p(Typescript));
    let js = run(Javascript, path(Javascript), text, &p(Javascript));
    assert_eq!(key(&js), key(&ts), "module_await");
    assert_eq!(key(&js), [gap, "callee0=None"], "module_await");
    assert!(!is_eum(&js), "module_await: FALSE PROOF");
}

#[test]
fn js_await_never_proves_unawaited_guard() {
    let cell = Cell {
        label: "unawaited".to_string(),
        kind: "async_throws",
        body: "const p = requirePublisher(user, doc); publish(doc); await p;".to_string(),
        trigger: false,
    };
    let js = exec(Javascript, &cell);
    assert!(!js.outcomes.is_empty());
    assert!(
        !is_eum(&js),
        "FALSE PROOF: publish runs before the guard settles"
    );
    assert_eq!(key(&js), key(&exec(Typescript, &cell)));
}
