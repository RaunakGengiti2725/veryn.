use veryn_core::{
    evidence::UnknownCause,
    id::{RepoPath, SemanticKey, SiteKey, SiteKind},
};
use veryn_lang::{
    shared::{map, scope::*},
    universal::Grammar::{self, *},
};

const ALL: [Grammar; 3] = [Typescript, Tsx, Python];
fn unit(g: Grammar, s: &str) -> Inventory {
    resolve(g, &RepoPath::new("src/a").unwrap(), s.as_bytes()).unwrap()
}
fn example(g: Grammar, ts: &str, py: &str) -> Inventory {
    unit(g, if g == Python { py } else { ts })
}
fn targets(u: &Inventory) -> Vec<Result<usize, Reason>> {
    u.lexical.calls.iter().map(|c| c.target).collect()
}

#[test]
fn scope_import_aliases() {
    for g in ALL {
        let u = example(
            g,
            "import {run as go, other} from 'pkg'; import * as api from 'lib'; go(); api.run(); other();",
            "from pkg import run as go, other\nimport lib as api\ngo()\napi.run()\nother()",
        );
        assert!(!u.mapped.complete);
        assert!(u.lexical.complete(), "{:?}", u.lexical);
        assert_eq!(targets(&u), [Ok(0), Ok(2), Ok(1)]);
        assert_eq!(
            u.lexical.declarations[0].origin,
            Origin::Import {
                module: "pkg".into(),
                item: Import::Named("run".into())
            }
        );
        assert_eq!(
            u.lexical.declarations[2].origin,
            Origin::Import {
                module: "lib".into(),
                item: Import::Namespace
            }
        );
        assert!(u.lexical.calls[1].property.is_some());
        let u = example(
            g,
            "import run from 'lib'; obj.run(); run();",
            "from lib import run\nobj.run()\nrun()",
        );
        assert_eq!(targets(&u), [Err(Reason::Unbound), Ok(0)]);
        let bad = example(
            g,
            "import type {run} from 'lib'; run();",
            "from lib import *\nrun()",
        );
        if g == Python {
            assert!(!bad.lexical.unsupported.is_empty());
            assert!(targets(&bad)[0].is_err());
        } else {
            let l = &bad.lexical;
            assert!(l.unsupported.is_empty());
            assert!(l.declarations.is_empty());
            assert_eq!(l.references.len(), 1);
            assert_eq!(l.references[0].binding, Err(Reason::Unbound));
            assert_eq!(targets(&bad), [Err(Reason::Unbound)]);
            assert!(!l.complete());
        }
    }
}

#[test]
fn scope_shadowing() {
    for g in ALL {
        let u = example(
            g,
            "import {go} from 'lib'; function f(go){go();} go();",
            "from lib import go\ndef f(go):\n go()\ngo()",
        );
        assert_eq!(targets(&u), [Err(Reason::UnknownValue), Ok(0)]);
        assert_eq!(u.lexical.references[0].binding, Ok(2));
        assert_eq!(u.lexical.declarations[2].shadows, Some(0));
        let u = example(
            g,
            "import {go} from 'lib'; function f(){go(); let go=0; go();} go();",
            "from lib import go\ndef f():\n go()\n go=0\n go()\ngo()",
        );
        assert_eq!(
            targets(&u),
            [
                Err(Reason::BeforeInitialization),
                Err(Reason::UnknownValue),
                Ok(0)
            ]
        );
        assert_eq!(u.lexical.declarations[2].shadows, Some(0));
    }
}

#[test]
fn scope_reassignments() {
    for g in ALL {
        let u = example(
            g,
            "import {go} from 'lib'; go(); go=other; go();",
            "from lib import go\ngo()\ngo=other\ngo()",
        );
        let reason = if g == Python {
            Reason::Conflict
        } else {
            Reason::Written
        };
        assert_eq!(targets(&u), [Err(reason); 2]);
        let u = example(
            g,
            "function go(){} function go(){} go();",
            "def go():\n return 1\ndef go():\n return 2\ngo()",
        );
        assert_eq!(targets(&u), [Err(Reason::Conflict)]);
        assert_eq!(u.lexical.declarations[1].key.ordinal, 1);
        assert_eq!(u.mapped.index.definitions[1].key.disambiguator(), 1);
    }
}

#[test]
fn scope_nested_captures() {
    for g in ALL {
        let u = example(
            g,
            "function f(){function go(){} function inner(){go();} go(); return inner;}",
            "def f():\n def go():\n  return 1\n def inner():\n  go()\n go()\n return inner",
        );
        assert_eq!(targets(&u), [Err(Reason::Captured); 2]);
        assert_eq!(
            u.lexical.captures,
            [Capture {
                reference: 0,
                declaration: 1
            }]
        );
        assert_eq!(u.lexical.references.last().unwrap().binding, Ok(2));
        let u = example(g, "const f=()=>1; f();", "f=lambda: 1\nf()");
        assert_eq!(targets(&u), [Ok(0)]);
        assert_eq!(u.lexical.declarations[0].origin, Origin::Callable(0));
    }
}

#[test]
fn scope_language_differences() {
    for g in ALL {
        let u = example(g, "go(); function go(){}", "go()\ndef go():\n return 1");
        assert_eq!(
            targets(&u),
            [if g == Python {
                Err(Reason::BeforeInitialization)
            } else {
                Ok(0)
            }]
        );
        let u = example(
            g,
            "import {go} from 'lib'; {let go=1; go();} go();",
            "from lib import go\nif True:\n go=1\n go()\ngo()",
        );
        if g == Python {
            assert_eq!(targets(&u), [Err(Reason::Conflict); 2]);
        } else {
            assert_eq!(targets(&u), [Err(Reason::UnknownValue), Ok(0)]);
            let v = unit(
                g,
                "import {go} from 'lib'; function f(){go(); {var go;} go();}",
            );
            assert_eq!(targets(&v), [Err(Reason::UnknownValue); 2]);
            assert_eq!(v.lexical.declarations[2].origin, Origin::Var);
            assert_eq!(v.lexical.references[0].binding, Ok(2));
        }
    }
}

#[test]
fn scope_identity_stability() {
    for g in ALL {
        let (a, b) = if g == Python {
            (
                "def f(x):\n x()\n x()",
                "# 雪\r\ndef unrelated():\r\n return 1\r\ndef f(x):\r\n x()\r\n x()",
            )
        } else {
            (
                "function f(x){x();x();}",
                "/* 雪 */ function unrelated(){}\r\nfunction f(x){x();x();}",
            )
        };
        let before = unit(g, a);
        let after = unit(g, b);
        let moved = resolve(g, &RepoPath::new("src/b").unwrap(), b.as_bytes()).unwrap();
        let owner = SemanticKey::new(RepoPath::new("src/a").unwrap(), "f", 0).unwrap();
        assert_eq!(
            before.lexical.declarations[1].key,
            after.lexical.declarations[2].key
        );
        for i in 0..2 {
            let key = NameKey {
                scope: ScopeKey {
                    owner: owner.clone().into(),
                    block: 0,
                },
                name: "x".into(),
                ordinal: i,
            };
            assert_eq!(before.lexical.references[i].key, key);
            assert_eq!(after.lexical.references[i].key, key);
            assert_ne!(moved.lexical.references[i].key, key);
            let site = SiteKey::new(owner.clone(), SiteKind::Call, "x", i as u32);
            assert_eq!(before.mapped.index.calls[i].key, site);
            assert_eq!(after.mapped.index.calls[i].key, site);
            assert_ne!(moved.mapped.index.calls[i].key, site);
            assert_eq!(
                after.lexical.references[i].location.offset,
                b.match_indices("x()").nth(i).unwrap().0
            );
        }
    }
}

#[test]
fn scope_dynamic_unknown() {
    for g in ALL {
        if g != Python {
            let u = unit(g, "import('pkg')");
            assert!(u.mapped.index.calls.is_empty());
            assert_eq!(u.lexical.calls[0].site, None);
            assert_eq!(targets(&u), [Err(Reason::Dynamic)]);
        }
        let mixed = example(
            g,
            "import('pkg'); ordinary();",
            "__import__('pkg')\nordinary()",
        );
        assert_eq!(mixed.lexical.calls.len(), 2);
        let ordinary = &mixed.lexical.calls[1];
        let site = usize::from(g == Python);
        assert_eq!(ordinary.site, Some(site));
        assert_eq!(mixed.mapped.operations[ordinary.operation].call, Some(site));
        assert_eq!(
            mixed.mapped.index.calls[site].key,
            unit(g, "ordinary()").mapped.index.calls[0].key
        );
        assert_eq!(
            mixed.lexical.calls[0].site,
            if g == Python { Some(0) } else { None }
        );
        assert!(
            mixed
                .lexical
                .unsupported
                .iter()
                .any(|gap| gap.reason == Reason::Dynamic)
        );
        for u in [
            example(
                g,
                "if(flag){var go=()=>1;} go();",
                "while flag:\n from lib import go\ngo()",
            ),
            unit(g, "obj[key]()"),
            example(g, "import('pkg')", "__import__('pkg')"),
            example(
                g,
                "import {go} from 'lib'; eval(code); go();",
                "from lib import go\nexec(code)\ngo()",
            ),
            example(
                g,
                "import {go} from 'lib'; with(obj){go();}",
                "from lib import go\ndef f():\n global go\n go()",
            ),
        ] {
            assert!(!u.lexical.complete());
            assert!(!u.lexical.unsupported.is_empty());
            assert!(!u.lexical.calls.is_empty(), "{u:?}");
            assert!(targets(&u).iter().all(Result::is_err));
        }
    }
}

#[test]
fn scope_limits() {
    assert_eq!((MAX_NAMES, MAX_NAME_BYTES), (4096, 262144));
    for g in ALL {
        for s in ["x\n".repeat(MAX_NAMES), "x".repeat(MAX_NAME_BYTES)] {
            let exact = unit(g, &s);
            assert!(exact.lexical.unsupported.is_empty());
            assert_eq!(
                exact.lexical.references.len(),
                if s.contains('\n') { MAX_NAMES } else { 1 }
            );
            let over = unit(g, &format!("{s}x"));
            assert_eq!(
                over.lexical.unsupported[0].reason,
                Reason::Frontend(UnknownCause::BudgetExceeded)
            );
            assert!(over.lexical.references.is_empty());
            assert!(!over.mapped.operations.is_empty());
        }
        if g != Python {
            for extra in 0..=1 {
                let s = format!(
                    "import x from '{}'; x();",
                    "m".repeat(MAX_NAME_BYTES - 2 + extra)
                );
                let u = unit(g, &s);
                if extra == 0 {
                    assert_eq!(targets(&u), [Ok(0)]);
                } else {
                    assert_eq!(
                        u.lexical.unsupported[0].reason,
                        Reason::Frontend(UnknownCause::BudgetExceeded)
                    );
                    assert!(u.lexical.declarations.is_empty());
                }
            }
        }
        let s = format!("go()\n{}", "x".repeat(MAX_NAME_BYTES - 1));
        let over = unit(g, &s);
        assert_eq!(over.mapped.index.calls.len(), 1);
        assert!(over.lexical.calls.is_empty());
        assert_eq!(
            over.lexical.unsupported[0].reason,
            Reason::Frontend(UnknownCause::BudgetExceeded)
        );
        assert_eq!(
            targets(&example(
                g,
                "function go(){} go();",
                "def go():\n return 1\ngo()"
            )),
            [Ok(0)]
        );
    }
}

#[test]
fn scope_owner_sites() {
    for g in ALL {
        let u = example(
            g,
            "function f(x){x(x());} f(1);",
            "def f(x):\n x(x())\nf(1)",
        );
        assert_eq!(u.lexical.calls.len(), 3);
        for c in &u.lexical.calls {
            let op = &u.mapped.operations[c.operation];
            let call = &u.mapped.index.calls[c.site.unwrap()];
            assert_eq!(op.call, Some(c.site.unwrap()));
            assert_eq!(op.span, call.span);
            let r = &u.lexical.references[c.reference.unwrap()];
            assert_eq!(&*r.key.scope.owner, call.key.function());
            assert_eq!(u.mapped.operations[r.operation].owner, op.owner);
            assert_eq!(r.location, call.location);
        }
        let p = RepoPath::new("src/a").unwrap();
        let broken = unit(g, "go()\nbroken(");
        assert_eq!(broken.mapped, map(g, &p, b"go()\nbroken(").unwrap());
        assert!(!broken.lexical.complete());
        assert_eq!(
            resolve(g, &p, &[0xff]).unwrap_err(),
            map(g, &p, &[0xff]).unwrap_err()
        );
    }
}

#[test]
fn scope_loop_target_bind() {
    for g in ALL {
        for kw in if g == Python {
            &[""][..]
        } else {
            &["const", "let", "var"][..]
        } {
            let u = example(
                g,
                &format!("function f(xs){{for({kw} x of xs){{return x;}}}}"),
                "def f(xs):\n for x in xs: return x",
            );
            let l = &u.lexical;
            assert!(l.complete(), "{l:?}");
            let d = &l.declarations[2];
            assert_eq!(&*d.key.name, "x");
            assert_eq!(
                d.origin,
                if *kw == "var" {
                    Origin::Var
                } else {
                    Origin::Local
                }
            );
            assert_eq!(
                d.key.scope.block,
                usize::from(matches!(*kw, "let" | "const"))
            );
            assert_eq!(d.key.scope.owner, l.declarations[1].key.scope.owner);
            assert_eq!(
                l.references
                    .iter()
                    .find(|r| &*r.key.name == "x")
                    .unwrap()
                    .binding,
                Ok(2)
            );
        }
    }
}

#[test]
fn scope_loop_target_after() {
    for g in ALL {
        let u = example(
            g,
            "function f(xs){for(var x of xs){}return x;}",
            "def f(xs):\n for x in xs: show(x)\n return x",
        );
        assert_eq!(u.lexical.references.last().unwrap().binding, Ok(2));
        if g != Python {
            let u = unit(g, "function f(xs){for(const x of xs){}return x;}");
            assert_eq!(
                u.lexical.references.last().unwrap().binding,
                Err(Reason::Unbound)
            );
            let u = unit(g, "function f(xs,x){for(let x of xs){show(x);}return x;}");
            assert_eq!(u.lexical.declarations[3].shadows, Some(2));
            assert_eq!(u.lexical.references.last().unwrap().binding, Ok(2));
            let u = unit(g, "function f(x){for(let x of x){show(x);}}");
            assert_eq!(
                u.lexical.references[0].binding,
                Err(Reason::BeforeInitialization)
            );
        }
    }
}

#[test]
fn scope_loop_target_existing() {
    for g in [Typescript, Tsx] {
        for src in [
            "function f(x,xs){for(x of xs)show(x);}",
            "function f(xs){let x=1;for(x of xs)show(x);}",
        ] {
            let u = unit(g, src);
            assert!(u.lexical.unsupported.is_empty());
            let w = u.lexical.references.iter().find(|r| r.write).unwrap();
            assert_eq!(&*w.key.name, "x");
            assert_eq!(w.binding, Err(Reason::Written));
        }
    }
}

#[test]
fn scope_loop_target_patterns() {
    for g in ALL {
        for target in if g == Python {
            &["a,b", "x.attr", "xs[0]"][..]
        } else {
            &["const {a}", "const [a,b]", "x.attr", "xs[0]"][..]
        } {
            let u = example(
                g,
                &format!("function f(xs,x){{for({target} of xs){{show(x);}}}}"),
                &format!("def f(xs,x):\n for {target} in xs: show(x)"),
            );
            assert!(
                u.lexical
                    .unsupported
                    .iter()
                    .any(|gap| gap.reason == Reason::Written
                        && gap.operation.is_some_and(
                            |i| u.mapped.operations[i].role == veryn_lang::shared::Role::Target
                        )),
                "{target} {:?}",
                u.lexical
            );
        }
    }
}

#[test]
fn py_except_as_scope_local() {
    let u = unit(
        Python,
        "from m import check\ndef f(T,u):\n check(u)\n try: work()\n except T as check: check(u)",
    );
    let local = u
        .lexical
        .declarations
        .iter()
        .position(|d| &*d.key.name == "check" && d.origin == Origin::Local)
        .unwrap();
    let refs: Vec<_> = u
        .lexical
        .references
        .iter()
        .filter(|r| &*r.key.name == "check")
        .map(|r| r.binding)
        .collect();
    assert_eq!(refs, [Err(Reason::BeforeInitialization), Ok(local)]);
    assert_ne!(targets(&u)[0], Ok(0));
}
