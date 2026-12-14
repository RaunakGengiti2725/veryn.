use super::*;
use std::io::Write;
use veryn_lang::shared::Operation;

mod scope_shape {
    pub mod exports {
        include!("../../src/shared/scope/exports.rs");
    }
}

const VALID: &[&str] = &[
    "export function f(user, doc) { requirePublisher(user, doc); publish(doc); }",
    "export default function f(user, doc) { requirePublisher(user, doc); publish(doc); }",
    "export /* a */ default /* b */ function f(user, doc) { requirePublisher(user, doc); publish(doc); }",
];
const OTHER: &[&str] = &[
    "export const x=1;",
    "export let x=1;",
    "export var x=1;",
    "export class C {}",
    "export interface I {}",
    "export type X = string;",
    "export { a };",
    "export { a as b };",
    "export type { A };",
    "export * from 'm';",
    "export * as ns from 'm';",
    "export default x;",
    "export default function () {}",
    "export = x;",
    "export import A = B.C;",
    "export declare function f(): void;",
    "export function f(x:number):void;",
    "export function* g() {}",
    "namespace N { export function f() {} }",
];
const IMPORTS: &str = "import {requirePublisher} from './auth'; import {publish} from './store';";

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

fn callee(u: &Lowered, n: usize) -> Option<&Callee> {
    let (b, r) = u.sites[n]?;
    let Instr::Call { callee, .. } =
        &u.bodies[b].ir.blocks()[r.block.index()].instrs()[r.index as usize]
    else {
        panic!()
    };
    Some(callee)
}

// Compare lexical identities independently of operation indices and byte offsets.
fn assert_scope_eq(a: &scope::Lexical, b: &scope::Lexical) {
    assert_eq!(a.unsupported, b.unsupported);
    assert_eq!(a.captures, b.captures);
    assert!(
        a.declarations
            .iter()
            .map(|d| (&d.key, d.shadows, &d.origin, d.invalid))
            .eq(b
                .declarations
                .iter()
                .map(|d| (&d.key, d.shadows, &d.origin, d.invalid)))
    );
    assert!(
        a.references
            .iter()
            .map(|r| (&r.key, r.write, r.binding))
            .eq(b.references.iter().map(|r| (&r.key, r.write, r.binding)))
    );
    assert!(
        a.calls
            .iter()
            .map(|c| (c.site, c.reference, c.target))
            .eq(b.calls.iter().map(|c| (c.site, c.reference, c.target)))
    );
}
#[test]
fn export_function_transparent() {
    for g in [Typescript, Tsx] {
        let bare = inspect(g, "function f(x) { return x; }");
        for prefix in ["export", "export default"] {
            let u = inspect(g, &format!("{prefix} function f(x) {{ return x; }}"));
            assert!(u.inventory.lexical.complete());
            assert_scope_eq(&u.inventory.lexical, &bare.inventory.lexical);
        }
        for form in VALID {
            let u = inspect(g, &format!("{IMPORTS} {form}"));
            let l = &u.inventory.lexical;
            assert!(l.unsupported.is_empty());
            assert_eq!(
                l.captures,
                [
                    scope::Capture {
                        reference: 0,
                        declaration: 0
                    },
                    scope::Capture {
                        reference: 3,
                        declaration: 1
                    },
                ]
            );
            for c in &l.captures {
                assert_eq!(
                    l.declarations[c.declaration].invalid,
                    Some(scope::Reason::Captured)
                );
                assert_eq!(
                    l.references[c.reference].binding,
                    Err(scope::Reason::Captured)
                );
            }
            let bare = inspect(
                g,
                &format!("{IMPORTS} {}", &form[form.find("function").unwrap()..]),
            );
            assert_scope_eq(l, &bare.inventory.lexical);
            assert_eq!(
                callee(&u, 0),
                Some(&import("./auth", "requirePublisher", &[]))
            );
            assert_eq!(callee(&u, 1), Some(&import("./store", "publish", &[])));
        }
    }
}

#[test]
fn export_forms_stay_gapped() {
    for g in [Typescript, Tsx] {
        use scope::Reason::{Dynamic, Unsupported};
        for (form, indices) in OTHER.iter().zip([
            &[][..],
            &[],
            &[],
            &[3, 4, 5, 6],
            &[],
            &[],
            &[],
            &[],
            &[],
            &[],
            &[],
            &[],
            &[1, 2, 3],
            &[1, 2],
            &[1, 2, 3, 4, 4, 7],
            &[1, 2, 3, 4, 5],
            &[1, 2, 3],
            &[1, 2, 3, 5],
            &[2, 3, 7, 8],
        ]) {
            let u = inspect(g, form);
            let expected: Vec<_> = indices
                .iter()
                .enumerate()
                .map(|(n, &i)| scope::Gap {
                    operation: Some(i),
                    reason: if n > 0 && indices[n - 1] == i {
                        Dynamic
                    } else {
                        Unsupported
                    },
                    reach: scope::Reach::File,
                })
                .collect();
            assert_eq!(u.inventory.lexical.unsupported, expected, "{form}");
        }
        for form in [
            "export { requirePublisher };",
            "export const alias = requirePublisher;",
            "export default requirePublisher;",
            "export const x = 1;",
        ] {
            let u = inspect(
                g,
                &format!("{IMPORTS} {form} function test(u,d){{requirePublisher(u,d);}}"),
            );
            assert_eq!(u.inventory.lexical.unsupported, vec![]);
            writeln!(std::io::stdout().lock(), "{form} {:?}", callee(&u, 0)).unwrap();
            if matches!(form, "export const x = 1;" | "export { requirePublisher };") {
                assert_eq!(
                    callee(&u, 0),
                    Some(&import("./auth", "requirePublisher", &[]))
                );
            } else {
                assert_eq!(callee(&u, 0), None, "{form}");
            }
        }
    }
}

#[test]
fn export_shape_agreement() {
    for g in [Typescript, Tsx] {
        for form in VALID.iter().chain(OTHER) {
            let u = inspect(g, form);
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
                .unwrap();
            let accepted = scope_shape::exports::function(ops, &children, p).is_some();
            assert_eq!(accepted, VALID.contains(form), "{form}");
            let transparent = accepted || OTHER[..12].contains(form);
            assert_eq!(
                scope_shape::exports::classify(ops, &children, p, form).is_some(),
                transparent,
                "{form}"
            );
            assert_eq!(
                transparent,
                !u.inventory
                    .lexical
                    .unsupported
                    .iter()
                    .any(|gap| gap.operation == Some(p)),
                "{form}"
            );
        }
    }
}

#[test]
fn type_import_declares_nothing() {
    for g in [Typescript, Tsx] {
        for spec in ["{ A, B as C }", "D", "* as NS"] {
            let u = inspect(
                g,
                &format!("import type {spec} from 'm'; import {{b}} from 'v'; b();"),
            );
            let l = &u.inventory.lexical;
            assert!(l.complete());
            assert_eq!(l.declarations.len(), 1);
            assert_eq!(l.calls[0].target, Ok(0));
            let u = inspect(
                g,
                &format!(
                    "import type {spec} from 'm'; import {{b}} from 'v'; function f(){{b();}}"
                ),
            );
            assert_eq!(callee(&u, 0), Some(&import("v", "b", &[])));
        }
        let u = inspect(
            g,
            "import type {A} from 'm'; function f(x: typeof A): void {}",
        );
        assert!(u.inventory.lexical.unsupported.is_empty());
        assert!(
            !u.inventory
                .lexical
                .references
                .iter()
                .any(|r| r.key.name.as_ref() == "A")
        );
        let u = inspect(g, r"import type {A} from 'm\x41';");
        assert!(!u.inventory.lexical.unsupported.is_empty());
    }
}

#[test]
fn inline_type_specifier() {
    for g in [Typescript, Tsx] {
        for (spec, expected) in [
            ("type A, b", Some(("b", "b"))),
            ("type A as Z, b as y", Some(("y", "b"))),
            ("type", Some(("type", "type"))),
            ("type as foo", Some(("foo", "type"))),
            ("type as as foo", None),
        ] {
            let src = format!("import {{ {spec} }} from 'm';");
            let u = inspect(g, &src);
            let l = &u.inventory.lexical;
            writeln!(
                std::io::stdout().lock(),
                "{spec}: {:?}",
                u.inventory
                    .mapped
                    .operations
                    .iter()
                    .map(|o| (&o.syntax, &src[o.span.clone()]))
                    .collect::<Vec<_>>()
            )
            .unwrap();
            if expected.is_none() {
                assert!(l.declarations.is_empty());
                assert!(l.unsupported.iter().any(|gap| gap.operation == Some(1)));
                assert!(
                    u.inventory
                        .mapped
                        .operations
                        .iter()
                        .any(|o| o.syntax == "ERROR" && &src[o.span.clone()] == "foo")
                );
                continue;
            }
            assert!(l.complete(), "{l:?}");
            assert_eq!(l.declarations.len(), usize::from(expected.is_some()));
            if let Some((local, item)) = expected {
                assert_eq!(l.declarations[0].key.name.as_ref(), local);
                assert_eq!(
                    l.declarations[0].origin,
                    scope::Origin::Import {
                        module: "m".into(),
                        item: scope::Import::Named(item.into())
                    }
                );
            }
        }
        let u = inspect(g, "import { type 'A' as B, c } from 'm';");
        assert!(!u.inventory.lexical.unsupported.is_empty());
        assert!(u.inventory.lexical.declarations.is_empty());
    }
}

#[test]
fn type_import_value_use_fails_closed() {
    for g in [Typescript, Tsx] {
        let computed = inspect(g, "export function f(checks,k){checks[k](); missing();}");
        assert!(matches!(
            callee(&computed, 1),
            Some(Callee::Opaque {
                reason: OpaqueReason::UnresolvedGlobal,
                ..
            })
        ));
        let unsupported = inspect(g, "export const x = 1; function f(){missing();}");
        assert!(matches!(
            callee(&unsupported, 0),
            Some(Callee::Opaque {
                reason: OpaqueReason::UnresolvedGlobal,
                ..
            })
        ));
        for spec in ["type {requirePublisher}", "{type requirePublisher}"] {
            let u = inspect(
                g,
                &format!(
                    "import {spec} from './auth'; export function f(u,d){{requirePublisher(u,d);}}"
                ),
            );
            assert!(matches!(
                callee(&u, 0),
                Some(Callee::Opaque {
                    reason: OpaqueReason::UnresolvedGlobal,
                    ..
                })
            ));
        }
    }
}

#[test]
fn shadow_callees_unchanged() {
    for g in [Typescript, Tsx] {
        for prefix in ["export", "export default"] {
            let sample = |params: &str, body: &str| {
                inspect(
                    g,
                    &format!("{IMPORTS} {prefix} function run(user,doc,{params}){{{body}}}"),
                )
            };
            for (param, init) in [
                ("requirePublisher", ""),
                ("hooks", "const requirePublisher=hooks.lookup('publisher');"),
            ] {
                let u = sample(
                    param,
                    &format!("{init}requirePublisher(user,doc); publish(doc);"),
                );
                let n = u.sites.len();
                assert!(matches!(
                    callee(&u, n - 2),
                    Some(Callee::Dynamic(Operand::Local(_)))
                ));
                assert_eq!(callee(&u, n - 1), Some(&import("./store", "publish", &[])));
            }
            let u = sample(
                "hooks",
                "for(const requirePublisher of hooks) requirePublisher(user,doc);",
            );
            assert!(matches!(
                callee(&u, 0),
                Some(Callee::Dynamic(Operand::Local(_)))
            ));
            for body in [
                "if(flag){const requirePublisher=hooks.lookup('p'); requirePublisher(user,doc);} requirePublisher(user,doc); publish(doc);",
                "requirePublisher(user,doc); const requirePublisher=hooks.lookup('p');",
                "requirePublisher(user,doc); let requirePublisher=hooks.lookup('p');",
                "requirePublisher(user,doc); var requirePublisher=hooks.lookup('p');",
                "try {} catch(requirePublisher){requirePublisher(user,doc);}",
                "const {requirePublisher}=hooks; requirePublisher(user,doc);",
                "const requirePublisher=hooks.lookup('p'); const f=()=>requirePublisher(user,doc);",
            ] {
                let u = sample("hooks,flag", body);
                let n = u
                    .inventory
                    .mapped
                    .index
                    .calls
                    .iter()
                    .rposition(|c| c.name.as_deref() == Some("requirePublisher"))
                    .unwrap();
                assert_eq!(callee(&u, n), None);
            }
            for rest in [
                "function run(x){} x(1);",
                "function run(flag){if(flag){const x=1; x(1);} x(1);}",
                "function run(){x(1); let x=1;}",
                "function run(x){var x; x(1);}",
                "function run(a,b){let x=a; x=b; x(1);}",
                "function run(flag){if(flag){const x=1;} x(1);}",
            ] {
                let u = inspect(g, &format!("import {{x}} from 'm'; {prefix} {rest}"));
                assert_eq!(callee(&u, u.sites.len() - 1), None);
            }
            for other in ["eval('');", "@dec class C {}", "if(flag){function x(){}}"] {
                let u = inspect(
                    g,
                    &format!("import {{x}} from 'm'; {other} {prefix} function run(x){{x(1);}}"),
                );
                assert_eq!(callee(&u, u.sites.len() - 1), None);
            }
            shadow::marked(
                g,
                &format!("import {{x}} from 'm'; {prefix} function run(x){{|x(1);}}"),
                true,
            );
        }
    }
}
