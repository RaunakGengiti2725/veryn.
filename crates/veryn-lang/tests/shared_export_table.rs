use std::io::Write;
macro_rules! report {
    ($($arg:tt)*) => { writeln!(std::io::stdout().lock(), $($arg)*).unwrap() };
}
use std::{collections::BTreeMap, fs, path::Path};
use veryn_core::{evidence::UnknownCause, id::RepoPath};
use veryn_lang::{
    frontend::UastFrontend,
    shared::scope::{ExportGap::*, Exported::*, *},
    ts::TypeScript,
    universal::Grammar::{self, *},
};

struct Case {
    src: &'static str,
    expected: ExportTable,
}

fn row<const N: usize>(
    src: &'static str,
    names: [(&str, Exported); N],
    star: bool,
    complete: bool,
) -> Case {
    Case {
        src,
        expected: ExportTable {
            names: names.into_iter().map(|(n, v)| (n.into(), v)).collect(),
            star,
            complete,
        },
    }
}
fn one(src: &'static str, n: &str, v: Exported) -> Case {
    let complete = !matches!(v, Opaque(Incomplete | Dynamic));
    row(src, [(n, v)], false, complete)
}
fn ts() -> Vec<Case> {
    vec![
        one("export function f() {}", "f", Definition(0)),
        one("function f() {} export { f };", "f", Definition(0)),
        one("function f() {} export { f as g };", "g", Definition(0)),
        one(
            "function f() {} export { f as default };",
            "default",
            Definition(0),
        ),
        one("export default function run() {}", "default", Definition(0)),
        one(
            "function f() {} export default f;",
            "default",
            Definition(0),
        ),
        row(
            "export function f() {} export { f as g };",
            [("f", Definition(0)), ("g", Definition(0))],
            false,
            true,
        ),
        one(
            "export function f() {} function f() {}",
            "f",
            Opaque(Redeclared),
        ),
        one("export const f = () => {};", "f", Opaque(NotFunction)),
        row(
            "export const x=1, y=2; export let z=3; export var a=4;",
            [
                ("x", Opaque(NotFunction)),
                ("y", Opaque(NotFunction)),
                ("z", Opaque(NotFunction)),
                ("a", Opaque(NotFunction)),
            ],
            false,
            true,
        ),
        one("export class C {}", "C", Opaque(Incomplete)),
        one("export abstract class C {}", "C", Opaque(Incomplete)),
        one("export enum E { A }", "E", Opaque(Incomplete)),
        row(
            "export interface I {} export type X = string;",
            [],
            false,
            true,
        ),
        row("export type { A }; export { type B };", [], false, true),
        row("export type * from 'm';", [], false, false),
        one("export { x } from './m';", "x", Opaque(Forward)),
        one("export { x as y } from './m';", "y", Opaque(Forward)),
        row("export * from './m';", [], true, true),
        one("export * as ns from './m';", "ns", Opaque(Forward)),
        one(
            "import { f } from './a'; export { f };",
            "f",
            Opaque(Forward),
        ),
        one(
            "function f() {} export default f; export default f;",
            "default",
            Opaque(Conflict),
        ),
        one("export { f };", "f", Opaque(Unbound)),
        one(
            "export default withAuth(handler); export function GET() {}",
            "GET",
            Opaque(Incomplete),
        ),
        one("export function f() {} eval(s);", "f", Opaque(Incomplete)),
        one("export function* g() {}", "g", Opaque(Incomplete)),
        one(
            "module.exports = {}; export function f() {}",
            "f",
            Opaque(Incomplete),
        ),
        one(
            "module.exports; export function f() {}",
            "f",
            Opaque(Dynamic),
        ),
        one("obj.exports; export function f() {}", "f", Opaque(Dynamic)),
        one(
            "export function f() {} const builtins = 1;",
            "f",
            Opaque(Dynamic),
        ),
        row("function f() {} export { f as \"x\" };", [], false, false),
        row("function f() {} export { type };", [], false, false),
        row("function f() {} export default class {}", [], false, false),
    ]
}
fn writes() -> Vec<Case> {
    vec![
        one("export function f() {} f=1;", "f", Opaque(Invalid)),
        one(
            "export function f() {} function g(){ f=1; }",
            "f",
            Opaque(Invalid),
        ),
        one("export function f() {} f++;", "f", Opaque(Incomplete)),
        one("export function f() {} f+=1;", "f", Opaque(Incomplete)),
        one("export function f() {} [f]=[g];", "f", Opaque(Incomplete)),
        one(
            "export function f() {} for(f of xs) {}",
            "f",
            Opaque(Invalid),
        ),
        one(
            "export function f() {} function g(){ let f=0; f=1; }",
            "f",
            Opaque(Written),
        ),
        one(
            "export function f() {} function g(){ let f=0; use(f); }",
            "f",
            Definition(0),
        ),
        one(
            "export function f() {} function g(){ let f=0; return f; }",
            "f",
            Definition(0),
        ),
    ]
}
fn py() -> Vec<Case> {
    vec![
        one("def f(): pass", "f", Definition(0)),
        one("def _private(): pass", "_private", Definition(0)),
        one("def f(): pass\nf=1", "f", Opaque(Redeclared)),
        one("def f(): pass\ndef f(): pass", "f", Opaque(Redeclared)),
        one("def f(): pass\nf: int=1", "f", Opaque(Redeclared)),
        one("def f(): pass\nimport a as f", "f", Opaque(Redeclared)),
        one("def f(): pass\nfor f in xs: pass", "f", Opaque(Redeclared)),
        one("@x\ndef f(): pass", "f", Opaque(Incomplete)),
        one("if x:\n def f(): pass", "f", Opaque(Incomplete)),
        one(
            "try:\n def f(): pass\nexcept: pass",
            "f",
            Opaque(NotTopLevel),
        ),
        row(
            "def f(): pass\ndef g():\n global f",
            [("f", Opaque(Incomplete)), ("g", Opaque(Incomplete))],
            false,
            false,
        ),
        one("def f(): pass\ndel f", "f", Opaque(Incomplete)),
        one("from m import f", "f", Opaque(Forward)),
        one("import os", "os", Opaque(Forward)),
        one("X=1", "X", Opaque(NotFunction)),
        one("f=lambda: 0", "f", Opaque(NotFunction)),
        row("class C: pass", [], false, false),
        one("def f(): pass\nvars()", "f", Opaque(Dynamic)),
        one("def f(): pass\nglobals().update(d)", "f", Opaque(Dynamic)),
        row(
            "def f(): pass\nimport builtins\nbuiltins.eval(\"(f := g)\")\n",
            [("f", Opaque(Dynamic)), ("builtins", Opaque(Dynamic))],
            false,
            false,
        ),
        one(
            "def f(): pass\n__builtins__.exec(\"f = g\")\n",
            "f",
            Opaque(Dynamic),
        ),
        row(
            "def f(): pass\nfrom builtins import exec as e\ne(\"f = g\")\n",
            [("f", Opaque(Dynamic)), ("e", Opaque(Dynamic))],
            false,
            false,
        ),
        row(
            "def f(): pass\nimport builtins as b\nb.exec(\"f = g\")\n",
            [("f", Opaque(Dynamic)), ("b", Opaque(Dynamic))],
            false,
            false,
        ),
        row(
            "def f(): pass\ndef h(): pass\nh.__globals__.__setitem__(\"f\", g)\n",
            [("f", Opaque(Dynamic)), ("h", Opaque(Dynamic))],
            false,
            false,
        ),
        row(
            "def f(): pass\nimport sys\nsys._getframe().f_globals.__setitem__(\"f\", g)\n",
            [("f", Opaque(Dynamic)), ("sys", Opaque(Dynamic))],
            false,
            false,
        ),
        row(
            "def f(): pass\nimport os\nos.environ.get(\"x\")\n",
            [("f", Definition(0)), ("os", Opaque(Forward))],
            false,
            true,
        ),
        row(
            "def f(): pass\nx = session.exec(stmt)\n",
            [("f", Definition(0)), ("x", Opaque(NotFunction))],
            false,
            true,
        ),
        row(
            "def f(): pass\nimport app as this\nsetattr(this, 'f', g)",
            [("f", Opaque(Dynamic)), ("this", Opaque(Dynamic))],
            false,
            false,
        ),
        one("def f(): pass\nexec(s)", "f", Opaque(Incomplete)),
        row(
            "def f(): pass\nfrom m import *",
            [("f", Opaque(Incomplete))],
            true,
            false,
        ),
        row(
            "from m import *\ndef f(): pass",
            [("f", Opaque(Incomplete))],
            true,
            false,
        ),
        row(
            "def f(): pass\ndef g():\n f=1",
            [("f", Definition(0)), ("g", Definition(1))],
            false,
            true,
        ),
        one("def f(): pass\nf+=1", "f", Opaque(Incomplete)),
        one("def f(): pass\n(f := 1)", "f", Opaque(Incomplete)),
        one(
            "def f(): pass\nwith open(p) as f: pass",
            "f",
            Opaque(Incomplete),
        ),
        one(
            "def f(): pass\ntry: ...\nexcept E as f: ...",
            "f",
            Opaque(Redeclared),
        ),
    ]
}

fn unit(g: Grammar, path: &str, src: &[u8]) -> Inventory {
    let u = resolve(g, &RepoPath::new(path).unwrap(), src).unwrap();
    report!("{g:?} {path} {:?}", u.exports);
    u
}
fn check(grammars: &[Grammar], cases: Vec<Case>) {
    for c in cases {
        for &g in grammars {
            report!("{:?}", c.src);
            let u = unit(g, "sample", c.src.as_bytes());
            assert_eq!(
                u.exports, c.expected,
                "{g:?} {:?} {:?}",
                c.src, u.lexical.unsupported
            );
            if c.expected.complete || c.expected.names.values().any(|v| *v == Opaque(Dynamic)) {
                assert!(u.lexical.unsupported.is_empty());
            }
        }
    }
}
#[test]
fn export_table_ts_rules() {
    check(&[Typescript, Tsx], ts());
}
#[test]
fn export_table_ts_writes() {
    check(&[Typescript, Tsx], writes());
}
#[test]
fn export_table_python_rules() {
    check(&[Python], py());
}

#[test]
fn export_table_unknown_on_failure() {
    for g in [Typescript, Tsx, Python] {
        for src in ["x\n".repeat(MAX_NAMES + 1), "x".repeat(MAX_NAME_BYTES + 1)] {
            let u = unit(g, "sample", src.as_bytes());
            assert_eq!(
                u.lexical.unsupported[0].reason,
                Reason::Frontend(UnknownCause::BudgetExceeded)
            );
            assert_eq!(u.exports, ExportTable::default());
        }
    }
}

fn fixtures(dir: &Path, files: &mut Vec<std::path::PathBuf>) {
    for e in fs::read_dir(dir).unwrap() {
        let e = e.unwrap();
        let ty = e.file_type().unwrap();
        if ty.is_dir() {
            fixtures(&e.path(), files);
        } else if ty.is_file()
            && matches!(
                e.path().extension().and_then(|x| x.to_str()),
                Some("ts" | "tsx")
            )
        {
            files.push(e.path());
        }
    }
}

fn corpus(mut visit: impl FnMut(&str, &[u8])) {
    for (i, c) in ts().into_iter().chain(writes()).enumerate() {
        visit(&format!("src/case{i}.ts"), c.src.as_bytes());
    }
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut paths = vec![];
    fixtures(&root.join("fixtures"), &mut paths);
    paths.sort();
    for p in paths {
        visit(
            p.strip_prefix(&root).unwrap().to_str().unwrap(),
            &fs::read(&p).unwrap(),
        );
    }
}

fn alias(g: Grammar, src: &[u8], local: &str, public: &str) -> bool {
    let language = match g {
        Typescript => tree_sitter_typescript::LANGUAGE_TYPESCRIPT,
        Tsx => tree_sitter_typescript::LANGUAGE_TSX,
        _ => return false,
    };
    let mut parser = tree_sitter::Parser::new();
    parser.set_language(&language.into()).unwrap();
    let tree = parser.parse(src, None).unwrap();
    let typed = |n: tree_sitter::Node<'_>| n.children(&mut n.walk()).any(|k| k.kind() == "type");
    for e in tree.root_node().named_children(&mut tree.walk()) {
        if e.kind() != "export_statement"
            || e.child_by_field_name("source").is_some()
            || typed(e)
            || e.has_error()
        {
            continue;
        }
        for list in e
            .named_children(&mut e.walk())
            .filter(|n| n.kind() == "export_clause")
        {
            for spec in list
                .named_children(&mut list.walk())
                .filter(|n| n.kind() == "export_specifier")
            {
                let matches = |field: &str, value: &str| {
                    spec.child_by_field_name(field).is_some_and(|n| {
                        n.kind() == "identifier" && &src[n.byte_range()] == value.as_bytes()
                    })
                };
                if !typed(spec) && matches("name", local) && matches("alias", public) {
                    return true;
                }
            }
        }
    }
    false
}

fn invariant(g: Grammar, path: &str, src: &[u8]) {
    let u = unit(g, path, src);
    let l = &u.lexical;
    let ops = &u.mapped.operations;
    for (public, entry) in &u.exports.names {
        let Definition(d) = *entry else { continue };
        // A complete table admits confined (function or value) gaps only.
        assert!(!l.file_gap());
        let local = u.mapped.index.definitions[d].key.qualified_symbol();
        let roots: Vec<_> = l.scopes.iter().filter(|s| s.parent.is_none()).collect();
        assert_eq!(roots.len(), 1);
        let group: Vec<_> = l
            .declarations
            .iter()
            .enumerate()
            .filter(|(_, e)| e.key.name.as_ref() == local && e.key.scope == roots[0].key)
            .collect();
        assert_eq!(group.len(), 1, "{path} {public}");
        let (index, decl) = group[0];
        assert_eq!(decl.origin, Origin::Callable(d));
        assert!(decl.invalid.is_none() && decl.shadows.is_none());
        let id = &ops[decl.operation];
        assert_eq!(&src[id.span.clone()], local.as_bytes());
        let f = &ops[id.parent.unwrap()];
        assert_eq!(
            f.syntax,
            if g == Python {
                "function_definition"
            } else {
                "function_declaration"
            }
        );
        let p = f.parent.unwrap();
        assert!(
            p == 0
                || (g != Python && ops[p].syntax == "export_statement" && ops[p].parent == Some(0))
        );
        for r in &l.references {
            if r.write && r.key.name.as_ref() == local {
                assert!(
                    r.binding
                        .is_ok_and(|i| i != index && i < l.declarations.len())
                );
            }
        }
        assert!(
            public.as_ref() == local
                || public.as_ref() == "default"
                || alias(g, src, local, public),
            "{path} {public} {local}"
        );
    }
}

#[test]
fn export_table_definition_invariant() {
    corpus(|p, s| {
        if p.ends_with(".ts") {
            invariant(Typescript, p, s);
        }
        invariant(Tsx, p, s);
    });
    for c in py() {
        invariant(Python, "src/a.py", c.src.as_bytes());
    }
}

#[test]
fn export_table_repeatable() {
    for (g, cases) in [
        (Typescript, ts().into_iter().chain(writes()).collect()),
        (Tsx, ts().into_iter().chain(writes()).collect()),
        (Python, py()),
    ] {
        for c in cases {
            let run = || unit(g, "sample", c.src.as_bytes()).exports;
            let (a, b) = (run(), run());
            assert_eq!(a, b);
            assert_eq!(format!("{a:?}"), format!("{b:?}"));
        }
    }
}

#[test]
fn export_table_oxc_differential() {
    let mut totals = BTreeMap::from([
        ("files", 0usize),
        ("names", 0),
        ("skips", 0),
        ("agreements", 0),
        ("opaque vs local", 0),
        ("opaque vs forward", 0),
        ("opaque vs opaque", 0),
        ("shared only", 0),
        ("Oxc only", 0),
    ]);
    let mut count = |kind| *totals.entry(kind).or_default() += 1;
    corpus(|p, s| {
        if !p.ends_with(".ts") {
            return;
        }
        count("files");
        let u = unit(Typescript, p, s);
        let t = &u.exports;
        let o = match TypeScript
            .analyze(&[(&RepoPath::new(p).unwrap(), s)])
            .remove(0)
        {
            Ok(o) => o,
            Err(e) => {
                report!("skip {p} {e:?}");
                count("skips");
                return;
            }
        };
        if t.complete {
            assert_eq!(t.star, o.export_star, "{p}");
        }
        for (n, v) in &t.names {
            count("names");
            let local = o.exports.get(n.as_ref());
            let other = o.other_exports.get(n.as_ref());
            report!("{p} {n} {v:?} {local:?} {other:?}");
            match v {
                Definition(d) => {
                    assert_eq!(local, Some(&u.mapped.index.definitions[*d].key), "{p} {n}");
                    count("agreements");
                }
                Opaque(gap) if local.is_some() => {
                    assert!(
                        !matches!(gap, Forward | Unbound | Conflict),
                        "{p} {n} {gap:?}"
                    );
                    count("opaque vs local");
                }
                Opaque(_) => count(match other {
                    Some(veryn_lang::symbols::OtherExport::Forward { .. }) => "opaque vs forward",
                    Some(veryn_lang::symbols::OtherExport::Opaque) => "opaque vs opaque",
                    None => "shared only",
                }),
            }
        }
        for n in o.exports.keys().chain(o.other_exports.keys()) {
            if !t.names.contains_key(n.as_str()) {
                report!("{p} {n} Oxc only");
                assert!(!t.complete, "{p} {n}");
                count("names");
                count("Oxc only");
            }
        }
    });
    report!("totals {totals:?}");
    assert!(totals["agreements"] > 0);
}

#[test]
fn export_table_ts_tsx_agree() {
    corpus(|p, s| {
        let a = unit(Typescript, p, s);
        let b = unit(Tsx, p, s);
        for u in [&a, &b] {
            if !u.mapped.index.complete
                || u.mapped
                    .unsupported
                    .iter()
                    .any(|x| x.cause == UnknownCause::ParseError)
                || u.lexical
                    .unsupported
                    .iter()
                    .any(|x| matches!(x.reason, Reason::Frontend(_)))
            {
                report!(
                    "excluded {p} {:?} {:?} {:?}",
                    u.mapped.index.grammar,
                    u.mapped.index.diagnostics,
                    u.lexical.unsupported
                );
                return;
            }
        }
        assert_eq!(a.exports, b.exports, "{p}");
        for e in a.exports.names.values() {
            if let Definition(d) = *e {
                assert_eq!(
                    a.mapped.index.definitions[d].key, b.mapped.index.definitions[d].key,
                    "{p}"
                );
            }
        }
    });
}
