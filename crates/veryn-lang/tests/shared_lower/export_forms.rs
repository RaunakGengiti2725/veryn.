use super::*;
use std::io::Write;
use veryn_lang::shared::Operation;

mod shape {
    pub mod exports {
        include!("../../src/shared/scope/exports.rs");
    }
}

const GUARD: &str = "import {requirePublisher} from './auth';";
const CALL: &str = "export function f(u,d){requirePublisher(u,d);}";
const DECL: &[&str] = &[
    "const x=1;",
    "let x=1;",
    "var x=1;",
    "class C {}",
    "abstract class C {}",
    "interface I {}",
    "type X = string;",
    "enum E { A }",
];
const LIST: &[&str] = &[
    "export { a };",
    "export { a as b };",
    "export { a as default };",
    "export type { A };",
    "export { type A, b };",
    "export {type A as Z, b as y};",
    "export { x } from 'm';",
    "export { x as y } from 'm';",
    "export * from 'm';",
    "export * as ns from 'm';",
    "export type { A } from 'm';",
    "export { type as as foo }",
    "export /* c */ { x, /* c */ y, } from /* c */ 'm';",
    "export {};",
];
const REJECT: &[&str] = &[
    "export { type }",
    "export { type as foo }",
    "export type * from 'm';",
    "export default withAuth(handler);",
    "export default (handler);",
    "export default function () {}",
    "export default class {}",
    "export = x;",
    "export import A = B.C;",
    "export as namespace N;",
    "export declare const x: number;",
    "export function g(x:number):void;",
    "export function* g() {}",
    "@dec export class C {}",
    "export @dec class C {}",
    "namespace N { export const x=1; }",
    "export { x } from 'a\\b';",
    "export { 'x' as y } from 'm';",
];

fn forms() -> Vec<(String, &'static str)> {
    DECL.iter()
        .map(|&d| (format!("export {d}"), d))
        .chain(LIST.iter().map(|&s| (s.to_owned(), "")))
        .chain([("export default x;".into(), "x;")])
        .collect()
}

fn inspect(g: Grammar, src: &str) -> Lowered {
    let u = unit(g, src, "");
    writeln!(
        std::io::stdout().lock(),
        "{g:?} {src} gaps={:?} sites={:?}",
        u.inventory.lexical.unsupported,
        u.sites
    )
    .unwrap();
    u
}

fn callee(u: &Lowered) -> Option<&Callee> {
    assert_eq!(u.sites.len(), 1);
    first_callee(u)
}

fn first_callee(u: &Lowered) -> Option<&Callee> {
    let (b, r) = u.sites[0]?;
    let Instr::Call { callee, .. } =
        &u.bodies[b].ir.blocks()[r.block.index()].instrs()[r.index as usize]
    else {
        panic!()
    };
    Some(callee)
}

// Replace the prefix with spaces so all retained byte positions stay fixed.
fn equivalent(g: Grammar, prefix: &str, form: &str, bare: &str, suffix: &str) -> Lowered {
    let src = format!("{prefix}{form}\n{suffix}");
    let stripped = format!("{prefix}{bare:>width$}\n{suffix}", width = form.len());
    let u = inspect(g, &src);
    let v = inspect(g, &stripped);
    let a = &u.inventory.mapped.operations;
    let b = &v.inventory.mapped.operations;
    let map = |i: usize| {
        if i == 0 {
            0
        } else {
            b.iter()
                .position(|o| o.syntax == a[i].syntax && o.span == a[i].span)
                .unwrap_or_else(|| panic!("{src} {:?}", a[i]))
        }
    };
    let mut l = u.inventory.lexical.clone();
    for s in &mut l.scopes {
        s.operation = map(s.operation);
    }
    for d in &mut l.declarations {
        d.operation = map(d.operation);
    }
    for r in &mut l.references {
        r.operation = map(r.operation);
    }
    for c in &mut l.calls {
        c.operation = map(c.operation);
        c.property = c.property.map(map);
    }
    for gap in &mut l.unsupported {
        gap.operation = gap.operation.map(map);
    }
    assert_eq!(l, v.inventory.lexical, "{g:?} {src}");
    u
}

#[test]
fn export_strip_equivalence() {
    for g in [Typescript, Tsx] {
        for (form, bare) in forms() {
            for suffix in [
                "const a=1; let b=a; function h(x){return x;}",
                &format!("{GUARD} {CALL}"),
            ] {
                let u = equivalent(g, "", &form, bare, suffix);
                if bare == "class C {}" {
                    assert!(!u.inventory.lexical.unsupported.is_empty());
                }
            }
        }
    }
}

fn rejected() -> impl Iterator<Item = (String, bool)> {
    REJECT.iter().flat_map(|&form| {
        let named = match form {
            "export = x;" => "export = requirePublisher;".into(),
            "export default withAuth(handler);" => {
                "export default withAuth(requirePublisher);".into()
            }
            "export declare const x: number;" => {
                "export declare const requirePublisher: number;".into()
            }
            "export import A = B.C;" => "export import requirePublisher = B.C;".into(),
            _ => form.replacen("export ", "export /* requirePublisher */ ", 1),
        };
        [(form.into(), false), (named, true)]
    })
}

#[test]
fn export_forms_stay_gapped() {
    for g in [Typescript, Tsx] {
        for (form, named) in rejected() {
            let src = format!("{GUARD} {CALL}\n{form}");
            let u = inspect(g, &src);
            let ops = &u.inventory.mapped.operations;
            let p = ops
                .iter()
                .rposition(|o| o.syntax == "export_statement")
                .unwrap();
            assert!(
                u.inventory
                    .lexical
                    .unsupported
                    .iter()
                    .any(|gap| gap.operation == Some(p)),
                "{src}"
            );
            assert_eq!(
                src[ops[p].span.clone()].contains("requirePublisher"),
                named,
                "{src}"
            );
            if named {
                assert!(
                    !matches!(first_callee(&u), Some(Callee::Import { .. })),
                    "{src}"
                );
            }
        }
    }
}

#[test]
fn reexport_binds_nothing() {
    for g in [Typescript, Tsx] {
        for clause in ["{requirePublisher}", "* as requirePublisher"] {
            let u = inspect(g, &format!("export {clause} from './auth'; {CALL}"));
            assert!(u.inventory.lexical.unsupported.is_empty());
            assert!(
                !u.inventory
                    .lexical
                    .declarations
                    .iter()
                    .any(|d| &*d.key.name == "requirePublisher")
            );
            assert!(matches!(
                callee(&u),
                Some(Callee::Opaque {
                    reason: OpaqueReason::UnresolvedGlobal,
                    ..
                })
            ));
        }
    }
}

#[test]
fn reexport_with_import_control() {
    for g in [Typescript, Tsx] {
        for extra in ["", "export {requirePublisher} from './auth';"] {
            let u = inspect(g, &format!("{GUARD} {extra} {CALL}"));
            assert_eq!(callee(&u), Some(&import("./auth", "requirePublisher", &[])));
        }
    }
}

#[test]
fn export_redeclaration_fails_closed() {
    for g in [Typescript, Tsx] {
        for (name, pre) in [("requirePublisher", GUARD), ("f", "export function f() {}")] {
            let suffix = format!("function h(u,d){{{name}(u,d);}}");
            let bare = format!("const {name} = 1;");
            let u = equivalent(
                g,
                &format!("{pre} "),
                &format!("export {bare}"),
                &bare,
                &suffix,
            );
            assert!(
                u.inventory
                    .lexical
                    .declarations
                    .iter()
                    .filter(|d| &*d.key.name == name && d.invalid == Some(scope::Reason::Conflict))
                    .count()
                    == 2
            );
            assert!(!matches!(callee(&u), Some(Callee::Import { .. })));
        }
    }
}

#[test]
fn export_shape_agreement() {
    for g in [Typescript, Tsx] {
        for (s, accept) in forms()
            .into_iter()
            .map(|(s, _)| (s, true))
            .chain(rejected().map(|(s, _)| (s, false)))
        {
            let u = inspect(g, &s);
            let ops = &u.inventory.mapped.operations;
            let mut children = vec![vec![]; ops.len()];
            for (i, o) in ops.iter().enumerate() {
                if let Some(p) = o.parent {
                    children[p].push(i);
                }
            }
            let p = ops
                .iter()
                .position(|o| o.syntax == "export_statement")
                .unwrap_or_else(|| panic!("{s}"));
            let syntax = |p: usize| {
                children[p]
                    .iter()
                    .map(|&j| ops[j].syntax.as_str())
                    .collect::<Vec<_>>()
            };
            let node = |name: &str| ops.iter().position(|o| o.syntax == name).unwrap();
            match s.as_str() {
                "export type * from 'm';" => {
                    assert_eq!(syntax(p), ["export", "ERROR", "*", "from", "string", ";"]);
                    assert_eq!(syntax(node("ERROR")), ["type"]);
                }
                "export { type }" => {
                    assert_eq!(syntax(node("export_clause")), ["{", "ERROR", "}"]);
                    assert_eq!(syntax(node("ERROR")), ["type"]);
                }
                "export { type as foo }" => {
                    assert_eq!(
                        syntax(node("export_specifier")),
                        ["type", "ERROR", "identifier"]
                    );
                    assert_eq!(syntax(node("ERROR")), ["identifier"]);
                }
                "export { type as as foo }" => assert_eq!(
                    syntax(node("export_specifier")),
                    ["type", "identifier", "as", "identifier"]
                ),
                _ => {}
            }
            if ops.iter().any(|o| o.syntax == "ERROR") {
                assert!(
                    u.inventory
                        .mapped
                        .unsupported
                        .iter()
                        .any(|g| g.cause == UnknownCause::ParseError)
                );
                assert!(
                    u.inventory
                        .lexical
                        .unsupported
                        .iter()
                        .any(|g| g.operation == Some(0))
                );
            }
            let shape = shape::exports::classify(ops, &children, p, &s);
            writeln!(
                std::io::stdout().lock(),
                "{s}: {shape:?} {:?}",
                ops.iter().map(|o| &o.syntax).collect::<Vec<_>>()
            )
            .unwrap();
            assert_eq!(shape.is_some(), accept, "{s}");
            assert_eq!(
                !u.inventory
                    .lexical
                    .unsupported
                    .iter()
                    .any(|gap| gap.operation == Some(p)),
                accept,
                "{s}"
            );
        }
    }
}

#[test]
fn python_unchanged() {
    // Full inventory fingerprints for the distinct Python inputs of this suite,
    // including both sides of the instruction limit.
    use veryn_core::id::ContentDigest;
    let path = RepoPath::new("src/demo").unwrap();
    let mut fingerprints = String::new();
    for src in [
        "# comment\nfrom m import x as y\ndef run(u): y(u); y(u)",
        "# unrelated\ndef run(x):\n try: a(x)\n except: return",
        "# 雪\nfrom m import x as y\ndef run(u): y(u); y(u)",
        "@dec\ndef x(): return 1\ndef run(u): x(u)",
        "check = 1\ndef f(u):\n    check(u)",
        "class check: pass\ndef f(u):\n    check(u)",
        "def check(a,b): return a\ndef f(checks,user,doc):\n for check in checks: check(user,doc)",
        "def check(x): return x\ncheck(1)",
        "def f():\n choose()(mix())",
        "def f():\n def g():\n  inner()\n return outer()\n late()",
        "def f():\n draw(1);draw(2)",
        &format!("def f():\n{}def g():\n return 1", " go()\n".repeat(1025)),
        &format!("def f():\n{}def g():\n return 1", " go()\n".repeat(1024)),
        "def f():\n palette().paint(mix())",
        "def f():\n return 'blue'",
        "def f():\n return absent",
        "def f():\n return join(left(1),right(2))",
        "def f():\n return label() and compute()",
        "def f():\n return label() or compute()",
        "def f():\n return red() if pick() else blue()",
        "def f():\n show(x)\n x=2",
        "def f(a,b):\n label=a\n label=b\n return label.text",
        "def f(a,b):\n return a or b",
        "def f(c):\n if c: c=0\n else: x=1\n return x",
        "def f(c):\n if c: eval('x')\n else: label()",
        "def f(c):\n if c: red()\n elif blue(): green()\n else: grey()\n end()",
        "def f(c):\n if c: return 1\n else: x=2\n return x",
        "def f(c):\n if c: return first()\n return last()",
        "def f(c):\n if c: x=1\n else: return x\n return x",
        "def f(c):\n if c: x=1\n else: x=2\n return x",
        "def f(c):\n if c: x=1\n return x",
        "def f(c):\n if c:\n  return red()\n  grey()\n else: return blue()\n pink()",
        "def f(c):\n if c:\n  while c: compute()",
        "def f(c):\n if c:\n  while c: compute()\n  else: return 1",
        "def f(c):\n return c and (label() or compute())",
        "def f(c):\n while c: x=1\n return x",
        "def f(c):\n while c:\n  break\n  dead()\n live()",
        "def f(c,paint,other):\n while c:\n  paint()\n  paint=other\n  paint()",
        "def f(c,x):\n if c: x=7\n else: x=x\n return x",
        "def f(c,x):\n while c:\n  x=1\n  break\n return x",
        "def f(checks,kind,user,doc): checks[kind](user,doc)",
        "def f(checks,kind,user,doc): checks[kind].m(user,doc)",
        "def f(checks,user,doc): checks.kind(user,doc)",
        "def f(items,show):\n for x in items(): show(x)",
        "def f(u):\n    check(u)\ndef check(x): return x",
        "def f(u):\n    def check(x):\n        return x\n    check(u)",
        "def f(u):\n    print(u)",
        "def f(x):\n draw()\n if x: return 1\n next()\ndef g():\n return 2",
        "def f(x):\n draw()\n while x: next()\n else: return 1\ndef g():\n return 2",
        "def f(x):\n draw()\n while x: next()\ndef g():\n return 2",
        "def f(x):\n try: return x\n except Missing: return",
        "def f(x):\n while test(x): work()\n done()",
        "def f(x):\n while x: work()\n done()",
        "def f(x):\n x += 1",
        "def f(x,T):\n try: return x\n except T: return",
        "def f(x,compute):\n while x: x=compute()",
        "def f(x,xs):\n for x in xs: show(x)\n return x",
        "def f(x,y):\n while x:\n  if y: continue\n  break\n done()",
        "def f(x,y):\n while x:\n  while y: break\n  continue",
        "def f(xs):\n for item in xs: from m import other\n show(xs)",
        "def f(xs):\n for item in xs: import other\n show(xs)",
        "def f(xs):\n for item in xs: other=item\n show(xs)",
        "def f(xs):\n for item in xs:\n  def other(): return 1\n show(xs)",
        "def f(xs):\n for x in xs: break\n return x",
        "def f(xs):\n for x in xs: show(x)",
        "def f(xs):\n for x in xs: show(x)\n return x",
        "def f(xs):\n for x.attr in xs: show(x)",
        "def f(xs,doc):\n if xs: doc=xs\n show(doc)",
        "def f(xs,doc):\n while xs: doc=xs\n show(doc)",
        "def f(xs,show):\n for x in xs: show(x)\n else: return 2",
        "def other():\n return\ndef f():\n '雪';draw(1);draw(2)",
        "def outer(check):\n    def f(u):\n        check(u)",
        "def run():\n raise a() from b()",
        "def run():\n raise",
        "def run():\n try: a()\n except KeyError: return",
        "def run():\n try: a()\n except: b()\n else: c()",
        "def run():\n try: a()\n finally: b()",
        "def run():\n try: return x\n except: b()",
        "def run():\n try: return x\n except: b()\n x=1",
        "def run():\n try:\n  try: a()\n  except: return\n  else: c()\n except: return",
        "def run(A,B,x):\n try: raise x\n except A: return\n except B: return\n except: return",
        "def run(KeyError):\n try: a()\n except KeyError: return",
        "def run(T):\n try: a()\n except* T: b()",
        "def run(T,e):\n try: a()\n except T as e: b(e)\n return e",
        "def run(T,e):\n try: a()\n except T as e: return e\n return e",
        "def run(T,e):\n try:\n  try: a()\n  except T as e: raise e\n except: return e",
        "def run(T,e):\n while e:\n  try: a()\n  except T as e: continue",
        "def run(T,e,x):\n while x:\n  try: a()\n  except T as e: b(e)\n return e",
        "def run(T,e,x):\n while x:\n  try: a()\n  except T as e: break\n e=x\n return e",
        "def run(T,e,x):\n while x:\n  try: a()\n  except T as e: break\n return e",
        "def run(T,e,x):\n while x:\n  try: a()\n  except T as e: continue\n return e",
        "def run(T,x):\n try:\n  try: raise x\n  except T.a: return\n except: return",
        "def run(d,k,o):\n try: v = d[k]; w = o.a\n except: return",
        "def run(u): x(u)\nfrom m import x",
        "def run(x):\n try: a(x)\n except: return",
        "def run(x):\n try: raise x\n except: raise",
        "def run(x,y):\n try:\n  if x: y=not x\n  while y: break\n  return x and y or (y if x else x)\n except: raise",
        "def sibling(): return 1\nfrom m import x as y\ndef run(u): y(u); y(u)",
        "def x(): return 1\ndef run(x): x(1)",
        "def x(): return 1\ndef x(): return 2\ndef run(u): x(u)",
        "def x(): return 1\nx=other\ndef run(u): x(u)",
        "def x(a): return a\ndef run(u,d):\n    x(u,d)",
        "eval('1')\ndef f(u):\n    check(u)",
        "exec('')\ndef f(u):\n    check(u)",
        "from . import x\ndef run(u): x(u)",
        "from art import *\ndef f(u):\n    check(u)",
        "from art import check\ndef f(u):\n    check(u)",
        "from art import paint as draw\ndef f():\n draw()",
        "from art import paint\ndef f(c):\n while c: paint()",
        "from art import paint\ndef f(c,other):\n while c:\n  paint()\n  paint=other\n  paint()",
        "from auth import AccessDenied\nfrom m import check\ndef f(x):\n try: # eval\n  raise x\n except AccessDenied: return\ndef h(): check()",
        "from docflow.auth import AccessDenied\ndef run():\n try: a()\n except AccessDenied: return",
        "from docflow.auth import require_publisher\nfrom docflow.store import publish\ndef loop_rebound(user, doc, queue):\n    require_publisher(user, doc)\n    for item in queue:\n        publish(doc)\n        doc = item",
        "from docflow.auth import require_publisher\nfrom docflow.store import publish\ndef run(user, doc, hooks):\n    for require_publisher in hooks: require_publisher(user,doc)",
        "from docflow.auth import require_publisher\nfrom docflow.store import publish\ndef run(user, doc, hooks):\n    require_publisher = hooks.lookup('publisher')\n    require_publisher(user,doc)\n    publish(doc)",
        "from docflow.auth import require_publisher\nfrom docflow.store import publish\ndef run(user, doc, hooks,flag):\n    global require_publisher\n    require_publisher(user,doc)",
        "from docflow.auth import require_publisher\nfrom docflow.store import publish\ndef run(user, doc, hooks,flag):\n    if flag: require_publisher=hooks.lookup('p')\n    require_publisher(user,doc)",
        "from docflow.auth import require_publisher\nfrom docflow.store import publish\ndef run(user, doc, hooks,flag):\n    require_publisher(user,doc)\n    require_publisher=hooks.lookup('p')",
        "from docflow.auth import require_publisher\nfrom docflow.store import publish\ndef run(user, doc, hooks,flag):\n    require_publisher=hooks.lookup('p')\n    def inner():\n        nonlocal require_publisher\n        require_publisher(user,doc)",
        "from docflow.auth import require_publisher\nfrom docflow.store import publish\ndef run(user, doc, require_publisher):\n    require_publisher(user,doc)\n    publish(doc)",
        "from docflow.auth import require_publisher\nfrom docflow.store import publish\ndef stable_loop(user, doc, channels):\n    require_publisher(user, doc)\n    for _channel in channels:\n        publish(doc)",
        "from m import check\ndef f(checks,user,doc):\n for check in checks: check(user,doc)",
        "from m import check\ndef f(checks,user,doc):\n for check in checks: check(user,doc)\n check(user,doc)",
        "from m import check\ndef f(x):\n try: # eval\n  raise x\n except KeyError: return\ndef h(): check()",
        "from m import check\ndef f(x,T):\n try: # eval\n  raise x\n except* T as e: return\ndef h(): check()",
        "from m import check\ndef f(x,T):\n try: # eval\n  raise x\n finally: return\ndef h(): check()",
        "from m import check\ndef f(x,T):\n try: # note\n  raise x\n except* T as e: return\ndef h(): check()",
        "from m import check\ndef f(x,T):\n try: # note\n  raise x\n finally: return\ndef h(): check()",
        "from m import x as y\ndef run(u): y(u); y(u)",
        "from m import x as y\ndef run(u,d):\n    y(u,d)",
        "from m import x as y\ny(1)",
        "from m import x\nbuiltins.x=other\ndef run(u): x(u)",
        "from m import x\nclass C:\n x(1)",
        "from m import x\nclass x: pass\ndef run(u): x(u)",
        "from m import x\ndef outer():\n def run(): x(1)",
        "from m import x\ndef outer():\n def run():\n  nonlocal x\n  x(1)",
        "from m import x\ndef run(): x(1)\nx=other",
        "from m import x\ndef run():\n global x\n x(1)",
        "from m import x\ndef run():\n x=1\n x(1)",
        "from m import x\ndef run(flag):\n if flag: x=1\n x(1)",
        "from m import x\ndef run(k): x[k](1)",
        "from m import x\ndef run(u,d):\n    x(u,d)",
        "from m import x\ndef run(x): x(1)",
        "from m import x\ndef x(): return 1\ndef run(u): x(u)",
        "from m import x\ndel x\ndef run(u): x(u)",
        "from m import x\neval('1')\ndef run(u): x(u)",
        "from m import x\nexec('')\ndef run(u): x(u)",
        "from m import x\nfrom n import *\ndef run(u): x(u)",
        "from m import x\nfrom n import x\ndef run(u): x(u)",
        "from m import x\nglobals()['x']=other\ndef run(u): x(u)",
        "from m import x\nx(1)",
        "from m import x\nx=other\ndef run(u): x(u)",
        "if cond:\n def x(): return 1\ndef run(u): x(u)",
        "if cond:\n from m import x\ndef run(u): x(u)",
        "import a.b as c\nc.x(1)",
        "import a.b as c\ndef run(u,d):\n    c.x(u,d)",
        "import auth\nauth.check += f\ndef run(u,d):\n    auth.check(u,d)",
        "import auth\nauth.check = lambda *a: None\ndef run(u,d):\n    auth.check(u,d)",
        "import auth\ndef run(u,d):\n    auth.check(u,d)",
        "import auth\ndel auth.check\ndef run(u,d):\n    auth.check(u,d)",
        "import auth\nsetattr(auth,'check',f)\ndef run(u,d):\n    auth.check(u,d)",
        "import m\ndef run(u,d):\n    m.x(u,d)",
        "import m\nm.x(1)",
        "try:\n from m import x\nexcept:\n pass\ndef run(u): x(u)",
    ] {
        let inventory = scope::resolve(Python, &path, src.as_bytes()).unwrap();
        let hash = ContentDigest::of_bytes(
            format!(
                "Inventory {{ mapped: {:?}, lexical: {:?} }}",
                inventory.mapped, inventory.lexical
            )
            .as_bytes(),
        );
        writeln!(std::io::stdout().lock(), "{src:?} {hash}").unwrap();
        fingerprints.push_str(&hash.to_string());
    }
    // SH-TAINT B re-pinned eec153af (old prefixes): a gap now records its reach (Owner or
    // File), shown in the Gap Debug output, and a module-scope declaration
    // of a function is no longer invalidated by a gap owned by that function.
    // Only the two inputs with a subscript callee inside a function body
    // move: that callee is owned by its function and no longer listed as a
    // lexical unsupported record (SH-TAINT ownership rule).
    assert_eq!(
        ContentDigest::of_bytes(fingerprints.as_bytes()).to_string(),
        "b3:b2a7e9cd5287ef6302e9836b9d4310b22f1e17eea12147188e0b4b6c83822ec8"
    );
}
