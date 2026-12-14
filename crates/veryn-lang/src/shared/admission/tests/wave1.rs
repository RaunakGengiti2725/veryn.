use super::*;
use scope::{Import, Inventory, Origin, Reason, resolve_mapped};
use veryn_core::ir::Callee;

const GO: &str = "package p\nimport a \"p\"\nfunc f(){a.m()}";
const JAVA: &str = "import static p.C.m; class T {void f(){m();}}";
const PHP: &str = r"<?php use function N\f; f();";
const ALIAS: &str = r"<?php use function N\f as g; g();";
const JS: &str = r#"const x = require("lit"); x.m();"#;

fn inventory(g: Grammar, src: &str) -> Inventory {
    let m = mapped(g, src);
    assert!(!m.operations.is_empty(), "{src}");
    resolve_mapped(m, src.as_bytes()).unwrap()
}
// These lambda productions are rejected before lexical collection.
fn empty_walk(g: Grammar, src: &str) {
    let v = resolve_mapped(mapped(g, src), src.as_bytes()).unwrap();
    assert!(v.mapped.operations.is_empty(), "{src}");
    assert_eq!(
        v.lexical.unsupported,
        [scope::Gap {
            operation: None,
            reason: Reason::Frontend(UnknownCause::UnsupportedConstruct),
            reach: scope::Reach::File,
        }],
        "{src}"
    );
    assert!(
        v.lexical.references.is_empty()
            && v.lexical.captures.is_empty()
            && v.lexical.declarations.is_empty()
    );
}
fn named(s: &str) -> Import {
    Import::Named(s.into())
}
fn edge(v: &Inventory, src: &str, name: &str) -> usize {
    let l = &v.lexical;
    let c = l.calls.last().unwrap_or_else(|| panic!("{src}"));
    let id = c.reference.unwrap_or_else(|| panic!("{src} {c:?}"));
    let r = &l.references[id];
    assert_eq!(&*r.key.name, name, "{src}");
    let op = &v.mapped.operations[r.operation];
    assert_eq!(r.location, op.location);
    assert_eq!(&src[op.span.clone()], name);
    assert_eq!(op.span.start, src.rfind(name).unwrap(), "{src}");
    assert_eq!(c.target, r.binding, "{src}");
    id
}
fn positive(
    g: Grammar,
    src: &str,
    name: &str,
    module: &str,
    item: Import,
    barrier: Option<Reason>,
) {
    let v = inventory(g, src);
    let l = &v.lexical;
    let (d, decl) = l
        .declarations
        .iter()
        .enumerate()
        .find(|(_, d)| d.key.name.as_ref() == name && matches!(d.origin, Origin::Import { .. }))
        .unwrap_or_else(|| panic!("{src} {:?}", l.declarations));
    assert_eq!(
        decl.origin,
        Origin::Import {
            module: module.into(),
            item
        }
    );
    let op = &v.mapped.operations[decl.operation];
    assert_eq!(&src[op.span.clone()], name);
    let prefix = match g {
        Go => "import ",
        Java => "p.C.",
        Csharp => "using ",
        Php if name == "g" => "as ",
        Php => "\\",
        Javascript => "const ",
        _ => unreachable!(),
    };
    let start = if g == Php && name == "f" {
        src.rfind(prefix)
    } else {
        src.find(prefix)
    }
    .unwrap()
        + prefix.len();
    let start = start + usize::from(src[start..].starts_with('('));
    assert_eq!(op.span, start..start + name.len());
    let r = edge(&v, src, name);
    assert_eq!(decl.invalid, barrier, "{src}");
    assert_eq!(l.references[r].binding, barrier.map_or(Ok(d), Err), "{src}");
    assert_eq!(
        l.captures
            .iter()
            .any(|c| c.reference == r && c.declaration == d),
        barrier == Some(Reason::Captured)
    );
}
fn excluded(g: Grammar, src: &str, name: &str, reason: Reason) {
    let v = inventory(g, src);
    let r = edge(&v, src, name);
    let l = &v.lexical;
    assert_eq!(l.references[r].binding, Err(reason), "{src}");
    assert!(
        !l.captures.iter().any(|c| c.reference == r
            && matches!(l.declarations[c.declaration].origin, Origin::Import { .. })),
        "capture bypass: {src}"
    );
}
fn no_import(g: Grammar, src: &str) {
    assert!(
        inventory(g, src)
            .lexical
            .declarations
            .iter()
            .all(|d| !matches!(d.origin, Origin::Import { .. })),
        "{src}"
    );
}
#[test]
fn wave1_go_alias_binds_namespace() {
    // A Go parameter now declares, so it shadows the import: the receiver
    // binds the parameter, never the import, and the call target is unknown.
    let src = "package p\nimport a \"p\"\nfunc f(a T){a.m()}";
    let v = inventory(Go, src);
    let l = &v.lexical;
    let c = l.calls.last().unwrap();
    let r = c.reference.unwrap();
    let d = l.references[r].binding.unwrap();
    assert_eq!(l.declarations[d].origin, Origin::Parameter);
    let op = &v.mapped.operations[l.declarations[d].operation];
    assert_eq!(op.span.start, src.find("(a T)").unwrap() + 1);
    assert_eq!(c.target, Err(Reason::UnknownValue));
    assert!(
        !l.captures.iter().any(|c| c.reference == r
            && matches!(l.declarations[c.declaration].origin, Origin::Import { .. })),
        "capture bypass: {src}"
    );
    excluded(
        Go,
        "package p\nimport a \"p\"\nfunc f(){a := other; a.m()}",
        "a",
        Reason::Dynamic,
    );
    // The package binding crosses the function owner boundary.
    positive(Go, GO, "a", "p", Import::Namespace, Some(Reason::Captured));
    positive(
        Go,
        "package p\nimport (a `example.org/a/v2`)\nfunc f(){a.m()}",
        "a",
        "example.org/a/v2",
        Import::Namespace,
        Some(Reason::Captured),
    );
}
#[test]
fn wave1_go_unaliased_import_default() {
    let s = "package p\nimport \"p\"\nfunc f(){p.m()}";
    no_import(Go, s);
    excluded(Go, s, "p", Reason::Unsupported);
}
#[test]
fn wave1_go_dot_import_poisons() {
    for body in ["m()", "func(){m()}()"] {
        let s = format!("package p\nimport . \"p\"\nfunc f(){{{body}}}");
        if body.starts_with("func") {
            empty_walk(Go, &s);
            continue;
        }
        no_import(Go, &s);
        excluded(Go, &s, "m", Reason::Dynamic);
    }
}
#[test]
fn wave1_go_blank_import_binds_nothing() {
    let s = "package p\nimport _ \"p\"\nfunc f(){m()}";
    no_import(Go, s);
    // The package clause is inert, so a free callee is an unresolved global.
    excluded(Go, s, "m", Reason::Unbound);
}
#[test]
fn wave1_java_static_single_import_binds() {
    // The admitted method reads a module import across a function
    // boundary. The captured import cannot bind or lower as a callee.
    positive(Java, JAVA, "m", "p.C", named("m"), Some(Reason::Captured));
    let v = inventory(Java, "import p.C; class T {void f(){C.m();}}");
    assert_eq!(
        v.lexical.declarations[0].origin,
        Origin::Import {
            module: "p".into(),
            item: named("C")
        }
    );
}
#[test]
fn wave1_java_on_demand_poisons() {
    for directive in ["p.*", "static p.C.*"] {
        for body in ["m();", "Runnable r = () -> m();"] {
            let s = format!("import {directive}; class T {{void f(){{{body}}}}}");
            // A Java lambda is node-local (D487): the nested call is walked
            // and held to the same check as the direct call.
            no_import(Java, &s);
            excluded(Java, &s, "m", Reason::Dynamic);
        }
    }
}
#[test]
fn wave1_java_member_shadowing_is_dynamic() {
    let src = "import static p.C.m; class T {void f(){other.m();}}";
    let v = inventory(Java, src);
    let l = &v.lexical;
    assert_eq!(l.calls.len(), 1);
    let call = &l.calls[0];
    let r = &l.references[call.reference.unwrap()];
    assert!(!r.write);
    assert_eq!(&*r.key.name, "other");
    let receiver = &v.mapped.operations[r.operation];
    assert_eq!(receiver.role, Role::Receiver);
    assert_eq!(&src[receiver.span.clone()], "other");
    let property = call.property.unwrap();
    let prop = &v.mapped.operations[property];
    assert_eq!(prop.parent, receiver.parent);
    assert_eq!(prop.role, Role::Property);
    assert_eq!(&src[prop.span.clone()], "m");
    assert!(l.references.iter().all(|r| r.operation != property));
    assert!(call.target.is_err());
    let u = lowered(Java, src);
    assert!(
        u.bodies
            .iter()
            .flat_map(|b| b.ir.blocks())
            .flat_map(|b| b.instrs())
            .all(|i| !matches!(
                i,
                Instr::Call {
                    callee: Callee::Import { .. },
                    ..
                }
            ))
    );
    for class in [
        "class T extends B {void f(){m();}}",
        "class T implements I {void f(){m();}}",
        "class T {class U {void f(){m();}}}",
        "class T {void m(){} void f(){m();}}",
        "class T extends B {void f(){Runnable r=()->m();}}",
    ] {
        // The lambda variant is node-local (D487) and gets the same check.
        excluded(
            Java,
            &format!("import static p.C.m; {class}"),
            "m",
            Reason::Dynamic,
        );
    }
    excluded(
        Java,
        "import static p.C.equals; class T {void f(){equals(x);}}",
        "equals",
        Reason::Dynamic,
    );
}
#[test]
fn wave1_csharp_alias_binds() {
    // The admitted method reads a module import across a function
    // boundary. The captured import cannot bind or lower as a callee.
    for prefix in ["", "namespace X; "] {
        let src = format!("{prefix}using A = N.T; class T {{void F(){{A.M();}}}}");
        positive(Csharp, &src, "A", "N", named("T"), Some(Reason::Captured));
        assert!(callees(Csharp, &src).is_empty(), "{src}");
    }
}
#[test]
fn wave1_csharp_using_static_poisons() {
    for directive in [
        "using static N.T;",
        "using static N.T; using static Q.T;",
        "using N;",
        "global using static N.T;",
    ] {
        for body in ["M();", "void H(){M();}", "Action a = () => M();"] {
            let s = format!("{directive} class T {{void F(){{{body}}}}}");
            // A C# local function is node-local (D487) and gets the same
            // check as the direct call; a lambda still rejects the unit.
            if body.contains("=>") {
                empty_walk(Csharp, &s);
                continue;
            }
            no_import(Csharp, &s);
            excluded(Csharp, &s, "M", Reason::Dynamic);
        }
    }
}
#[test]
fn wave1_csharp_member_shadowing_is_dynamic() {
    let src = "using A = N.T; class T {void F(int A){A.M();}}";
    let l = inventory(Csharp, src).lexical;
    assert_eq!(l.calls.len(), 1);
    let call = &l.calls[0];
    let receiver = &l.references[call.reference.unwrap()];
    assert_eq!(&*receiver.key.name, "A");
    assert_eq!(
        l.declarations[receiver.binding.unwrap()].origin,
        Origin::Parameter
    );
    assert_eq!(call.target, Err(Reason::UnknownValue));
    assert!(
        !l.captures
            .iter()
            .any(|c| matches!(l.declarations[c.declaration].origin, Origin::Import { .. }))
    );
    assert!(callees(Csharp, src).is_empty(), "{src}");
    for class in [
        "class T : B {void F(){M();}}",
        "class T : I {void F(){Action a=()=>M();}}",
        "class T {class U {void F(){M();}}}",
        "class T {void M(){} void F(){M();}}",
    ] {
        if class.contains("=>") {
            empty_walk(Csharp, &format!("using static N.T; {class}"));
            continue;
        }
        excluded(
            Csharp,
            &format!("using static N.T; {class}"),
            "M",
            Reason::Dynamic,
        );
    }
    excluded(
        Csharp,
        "using static N.T; class T {void F(){Equals(x);}}",
        "Equals",
        Reason::Dynamic,
    );
}
#[test]
fn wave1_php_use_function_binds() {
    let case = inventory(Php, r"<?php use function N\f; F();");
    assert_eq!(case.lexical.calls[0].target, Ok(0));
    for (s, n) in [
        (PHP, "f"),
        (ALIAS, "g"),
        (r"<?php namespace X {use function N\f; f();}", "f"),
        (r"<?php namespace X; use function N\f; f();", "f"),
    ] {
        // Namespace wrappers remain unsupported.
        positive(
            Php,
            s,
            n,
            "N",
            named("f"),
            s.contains("namespace").then_some(Reason::Unsupported),
        );
    }
}
#[test]
fn wave1_php_unqualified_without_use_is_dynamic() {
    excluded(
        Php,
        r"<?php use N\{a,b as c}; use function M\c; function outer(){c();}",
        "c",
        Reason::Dynamic,
    );
    for (s, n) in [
        (r"<?php f();", "f"),
        (r"<?php use N\C; C();", "C"),
        (r"<?php use N\C as D; D();", "D"),
        (r"<?php use N\C; function outer(){C();}", "C"),
        (r"<?php use N\{a,b as c}; a(); c();", "c"),
    ] {
        excluded(Php, s, n, Reason::Dynamic);
    }
    for (s, n) in [
        (r"<?php use N\C; C();", "C"),
        (r"<?php use N\C as D; D();", "D"),
    ] {
        let v = inventory(Php, s);
        assert_eq!(&*v.lexical.declarations[0].key.name, n);
        assert_eq!(
            v.lexical.declarations[0].origin,
            Origin::Import {
                module: "N".into(),
                item: named("C")
            }
        );
    }
    positive(
        Php,
        r"<?php use N\{a,b as c}; use function M\f; f();",
        "f",
        "M",
        named("f"),
        None,
    );
}
#[test]
fn wave1_php_require_binds_nothing() {
    let s = r#"<?php require "x"; require_once "y"; include "x"; include_once "y"; f();"#;
    no_import(Php, s);
    excluded(Php, s, "f", Reason::Dynamic);
}
#[test]
fn wave1_php_name_reference_recorded() {
    let v = inventory(Php, PHP);
    let i = edge(&v, PHP, "f");
    assert_eq!(v.lexical.references[i].operation, 14);
}
#[test]
fn wave1_php_csharp_namespace_blocks_scope_imports() {
    // Independent assertions for each boundary, including cross-owner reads.
    for s in [
        r"<?php namespace X {use function N\f;} namespace Y {f();}",
        r"<?php namespace X; use function N\f; namespace Y; f();",
    ] {
        excluded(Php, s, "f", Reason::Dynamic);
        no_import(Php, s);
    }
    excluded(
        Csharp,
        "namespace X {using A = N.T;} namespace Y {class T {void F(){A.M();}}}",
        "A",
        Reason::Dynamic,
    );
    excluded(Csharp, "class T {void F(){M();}}", "M", Reason::Dynamic);
}
#[test]
fn wave1_namespace_file_boundary() {
    excluded(
        Php,
        r"<?php namespace X; use function N\f; namespace Y; f();",
        "f",
        Reason::Dynamic,
    );
}
#[test]
fn wave1_namespace_nested_exclusions() {
    for s in [
        r"<?php namespace X; use function N\f; namespace Y; function outer(){f();}",
        r"<?php namespace X {use function N\f;} namespace Y {function outer(){f();}}",
    ] {
        excluded(Php, s, "f", Reason::Dynamic);
        no_import(Php, s);
    }
}
#[test]
fn wave1_namespace_csharp_boundary() {
    for body in ["A.M();", "void H(){A.M();}", "Action a=()=>A.M();"] {
        let s = format!(
            "namespace X {{using A = N.T;}} namespace Y {{class T {{void F(){{{body}}}}}}}"
        );
        // A C# local function is node-local (D487) and gets the same check.
        if body.contains("=>") {
            empty_walk(Csharp, &s);
            continue;
        }
        excluded(Csharp, &s, "A", Reason::Dynamic);
        no_import(Csharp, &s);
    }
    excluded(Csharp, "class T {void F(){M();}}", "M", Reason::Dynamic);
}
#[test]
fn wave1_ruby_has_no_import_origins() {
    let s = "require \"x\"\nrequire_relative \"y\"\nm()";
    no_import(Ruby, s);
    let v = inventory(Ruby, s);
    for name in ["require", "require_relative", "m"] {
        assert_eq!(
            v.lexical
                .references
                .iter()
                .find(|r| &*r.key.name == name)
                .unwrap()
                .binding,
            Err(Reason::Dynamic)
        );
    }
    excluded(Ruby, s, "m", Reason::Dynamic);
}
#[test]
fn wave1_conflicting_local_names() {
    excluded(
        Java,
        "import p.m; import static p.C.m; class T {void f(){m();}}",
        "m",
        Reason::Conflict,
    );
    excluded(
        Php,
        r"<?php use function N\f; function F(){} f();",
        "f",
        Reason::Conflict,
    );
    for (g, s, n) in [
        (
            Go,
            "package p\nimport (a \"x\";a \"y\")\nfunc f(){a.m()}",
            "a",
        ),
        (
            Java,
            "import static p.C.m; import p.m; class T {void f(){m();}}",
            "m",
        ),
        (
            Php,
            r"<?php use function N\f as g; use function M\h as g; g();",
            "g",
        ),
        (
            Php,
            r"<?php use function N\f as g; use function M\h as G; g();",
            "g",
        ),
        (
            Php,
            r"<?php use function N\f as g; use function M\h as g; function outer(){g();}",
            "g",
        ),
    ] {
        excluded(g, s, n, Reason::Conflict);
    }
}
#[test]
fn wave1_js_esm_matches_typescript_shape() {
    for s in [
        r#"import {f} from "x"; f();"#,
        r#"import {f as g} from "x"; g();"#,
        r#"import f from "x"; f();"#,
        r#"import * as x from "x"; x.m();"#,
        r#"import f, {a as g} from "x"; g();"#,
        r#"import f, * as x from "x"; x.m();"#,
        r#"import "x"; f();"#,
    ] {
        let js = inventory(Javascript, s);
        let ts = scope::resolve(Typescript, &RepoPath::new("demo").unwrap(), s.as_bytes()).unwrap();
        let shape = |v: &Inventory| {
            v.mapped
                .operations
                .iter()
                .map(|o| (o.syntax.clone(), o.parent, o.span.clone()))
                .collect::<Vec<_>>()
        };
        assert_eq!(shape(&js), shape(&ts));
        assert_eq!(js.lexical, ts.lexical);
    }
}
#[test]
fn wave1_js_require_binds_namespace() {
    positive(Javascript, JS, "x", "lit", Import::Namespace, None);
    excluded(
        Javascript,
        r#"const x=require("lit"); x=y; x.m();"#,
        "x",
        Reason::Written,
    );
}
#[test]
fn wave1_js_require_shadowed_binds_nothing() {
    for s in [
        r#"function require(){} const x=require("lit"); x.m();"#,
        r#"const x=require("lit"); require=loader; x.m();"#,
        r#"const x=require("lit"); function f(){require=other;} x.m();"#,
    ] {
        no_import(Javascript, s);
    }
    for s in [
        r#"const require=f; const x=require("lit"); x.m();"#,
        r#"require=f; const x=require("lit"); x.m();"#,
        r#"const x=require("lit"); function f(require){} x.m();"#,
        r#"let x=require("lit"); x.m();"#,
        "const x=require(`lit`); x.m();",
        r#"const x=require("lit","y"); x.m();"#,
        r#"const x=require("l\nit"); x.m();"#,
        r#"const {x}=require("lit"); x();"#,
        r#"const x=require("lit"),y=0; x.m();"#,
        r#"function f(){function h(require){const x=require("lit"); x.m();}}"#,
    ] {
        no_import(Javascript, s);
    }
    let v = inventory(
        Javascript,
        r#"const x=require("lit"); function f(x){function h(){x.m();}}"#,
    );
    let l = v.lexical;
    assert!(
        !l.captures
            .iter()
            .any(|c| matches!(l.declarations[c.declaration].origin, Origin::Import { .. }))
    );
}
fn callees(g: Grammar, s: &str) -> Vec<Callee> {
    lowered(g, s)
        .bodies
        .iter()
        .flat_map(|b| b.ir.blocks())
        .flat_map(|b| b.instrs())
        .filter_map(|i| match i {
            Instr::Call {
                callee: callee @ Callee::Import { .. },
                ..
            } => Some(callee.clone()),
            _ => None,
        })
        .collect()
}
#[test]
fn wave1_guard_lowers_to_import_callee() {
    for (specifier, name) in [
        ("requirePublisher", "requirePublisher"),
        ("requirePublisher as ensurePublisher", "ensurePublisher"),
    ] {
        let call = format!("{name}();");
        let s = format!("import {{{specifier}}} from './auth.js'; {call}");
        assert_eq!(
            callees(Javascript, &s),
            [Callee::Import {
                specifier: "./auth.js".into(),
                imported_name: "requirePublisher".into(),
                member_path: vec![]
            }]
        );
        assert!(callees(Javascript, &call).is_empty());
    }
}
#[test]
fn wave1_non_esm_import_origins_do_not_lower_yet() {
    for (g, s, n, module, item, barrier) in [
        (Go, GO, "a", "p", Import::Namespace, Some(Reason::Captured)),
        (Java, JAVA, "m", "p.C", named("m"), Some(Reason::Captured)),
        (Php, PHP, "f", "N", named("f"), None),
        (Php, ALIAS, "g", "N", named("f"), None),
        (Javascript, JS, "x", "lit", Import::Namespace, None),
    ] {
        positive(g, s, n, module, item, barrier);
        assert!(callees(g, s).is_empty(), "{s}");
    }
}

// JavaScript `await` lowers as the TypeScript `await` does. The production is
// admitted for JavaScript only, with exactly the Await kind and no fields.
#[test]
fn wave1_await_admitted_for_javascript_only() {
    let rule = |kind| Rule {
        node: "await_expression",
        kind,
        fields: &[],
    };
    for g in [Go, Java, Csharp, Javascript, Php, Ruby] {
        assert_eq!(
            admission::production(g, &rule(Kind::Await)),
            g == Javascript,
            "{g:?} await_expression"
        );
        assert!(!admission::production(g, &rule(Kind::Transparent)), "{g:?}");
    }
    let js = adapter(Javascript).expect("the JavaScript table is active");
    assert_eq!(
        js.rule("await_expression"),
        Some(&rule(Kind::Await)),
        "the JavaScript table maps await_expression to Await"
    );
}
