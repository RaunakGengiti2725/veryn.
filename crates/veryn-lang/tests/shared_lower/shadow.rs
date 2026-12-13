use super::*;
use std::io::Write;

fn site(u: &Lowered, name: &str) -> usize {
    u.inventory
        .mapped
        .index
        .calls
        .iter()
        .rposition(|c| c.name.as_deref() == Some(name))
        .unwrap_or_else(|| panic!("{name} {:?}", u.inventory.mapped.index.calls))
}

fn inspect<'a>(u: &'a Lowered, name: &str) -> Option<(&'a FunctionIr, &'a [Instr], &'a Callee)> {
    let n = site(u, name);
    let l = &u.inventory.lexical;
    let binding = l
        .calls
        .iter()
        .find(|c| c.site == Some(n))
        .and_then(|c| c.reference)
        .map(|r| l.references[r].binding);
    let result = u.sites[n].map(|(b, r)| {
        let body = &u.bodies[b];
        assert!(!u.gaps.iter().any(|g| g.owner == body.owner));
        let ins = body.ir.blocks()[r.block.index()].instrs();
        let Instr::Call { site, callee, .. } = &ins[r.index as usize] else {
            panic!()
        };
        assert_eq!(site, &u.inventory.mapped.index.calls[n].key);
        (&body.ir, &ins[..r.index as usize], callee)
    });
    writeln!(
        std::io::stdout().lock(),
        "{name} binding={binding:?} callee={:?} gaps={:?}",
        result.map(|(_, _, c)| c),
        u.gaps
    )
    .unwrap();
    result
}

fn dynamic(u: &Lowered, name: &str, parameter: bool) {
    let (ir, ins, callee) = inspect(u, name).unwrap();
    let Callee::Dynamic(Operand::Local(tmp)) = callee else {
        panic!("{callee:?}")
    };
    let local = ins
        .iter()
        .find_map(|i| match i {
            Instr::Assign {
                dst,
                src: Operand::Local(id),
            } if dst == tmp => Some(*id),
            _ => None,
        })
        .unwrap();
    assert_eq!(ir.local_name(local), Some(&LocalName::Source(name.into())));
    assert_eq!(ir.params().contains(&local), parameter);
}

pub(super) fn marked(g: Grammar, src: &str, parameter: bool) {
    let (prefix, rest) = src.split_once('|').unwrap();
    let src = format!("{prefix}{rest}");
    let u = unit(g, &src, &src);
    assert_eq!(
        u.inventory.mapped.index.calls[site(&u, "x")]
            .location
            .offset,
        prefix.len()
    );
    dynamic(&u, "x", parameter);
}

fn gap(u: &Lowered, name: &str) {
    assert!(inspect(u, name).is_none());
    let op = u
        .inventory
        .mapped
        .operations
        .iter()
        .find(|o| o.call == Some(site(u, name)))
        .unwrap();
    let g = u.gaps.iter().find(|g| g.owner == op.owner).unwrap();
    assert_eq!(g.cause, UnknownCause::UnsupportedConstruct);
    assert_eq!(
        g.location,
        u.inventory.mapped.operations[g.operation.unwrap()].location
    );
    assert!(!u.bodies.iter().any(|b| b.owner == op.owner));
}

fn sample(g: Grammar, params: &str, ts: &str, py: &str) -> Lowered {
    let ts = format!(
        "import {{requirePublisher}} from './auth'; import {{publish}} from './store'; export function run(user,doc,{params}){{{ts}}}"
    );
    let params = params.replace("requirePublisher", "require_publisher");
    let py = format!(
        "from docflow.auth import require_publisher\nfrom docflow.store import publish\ndef run(user, doc, {params}):\n    {py}"
    );
    unit(g, &ts, &py)
}

fn positive(parameter: bool) {
    for g in ALL {
        let (params, ts, py) = if parameter {
            ("requirePublisher", "", "")
        } else {
            (
                "hooks",
                "const requirePublisher = hooks.lookup('publisher');",
                "require_publisher = hooks.lookup('publisher')\n    ",
            )
        };
        let u = sample(
            g,
            params,
            &format!("{ts}requirePublisher(user,doc); publish(doc);"),
            &format!("{py}require_publisher(user,doc)\n    publish(doc)"),
        );
        dynamic(
            &u,
            if g == Python {
                "require_publisher"
            } else {
                "requirePublisher"
            },
            parameter,
        );
        assert_eq!(
            inspect(&u, "publish").unwrap().2,
            &import(
                if g == Python {
                    "docflow.store"
                } else {
                    "./store"
                },
                "publish",
                &[]
            )
        );
    }
}

#[test]
fn lower_shadow_local_dynamic() {
    positive(false)
}
#[test]
fn lower_shadow_parameter_dynamic() {
    positive(true)
}

#[test]
fn lower_shadow_outer_call_stays_gap() {
    // Python assignments bind across the whole function, not just the block.
    for g in [Typescript, Tsx] {
        // At module scope the outer binding is a direct reference rather
        // than a capture. A second declaration still blocks the target.
        gap(
            &unit(g, "import {x} from 'm'; function run(x){} x(1);", ""),
            "x",
        );
        gap(
            &unit(
                g,
                "import {x} from 'm'; function run(flag){if(flag){const x=1; x(1);} x(1);}",
                "",
            ),
            "x",
        );
        gap(
            &sample(
                g,
                "flag,hooks",
                "if(flag){const requirePublisher=hooks.lookup('p'); requirePublisher(user,doc);} requirePublisher(user,doc); publish(doc);",
                "",
            ),
            "requirePublisher",
        );
    }
}

#[test]
fn lower_shadow_before_init_gap() {
    for g in [Typescript, Tsx] {
        for keyword in ["const", "let"] {
            gap(
                &sample(
                    g,
                    "hooks",
                    &format!(
                        "requirePublisher(user,doc); {keyword} requirePublisher=hooks.lookup('p');"
                    ),
                    "",
                ),
                "requirePublisher",
            );
        }
        gap(
            &unit(g, "import {x} from 'm'; function run(){x(1); let x=1;}", ""),
            "x",
        );
    }
}

#[test]
fn lower_shadow_must_not_import() {
    for g in [Typescript, Tsx] {
        for src in [
            "eval(''); export function run(x){x(1);}",
            "@dec class C {} export function run(x){x(1);}",
            "export function run(x){var x; x(1);}",
            "export function run(a,b){let x=a; x=b; x(1);}",
            "export function run(flag){if(flag){const x=1;} x(1);}",
            "if(flag){function x(){}} export function run(x){x(1);}",
        ] {
            writeln!(std::io::stdout().lock(), "{g:?} {src}").unwrap();
            gap(&unit(g, &format!("import {{x}} from 'm'; {src}"), ""), "x");
        }
        marked(
            g,
            "import {x} from 'm'; export default function run(x){|x(1);}",
            true,
        );
        let skipped = sample(
            g,
            "hooks",
            "try {} catch(requirePublisher){requirePublisher(user,doc);}",
            "",
        );
        assert_eq!(skipped.sites, [None]);
        assert!(!skipped.gaps.iter().any(|gap| gap.owner == Some(0)));
        let ir = &body(&skipped, 0).ir;
        assert_eq!(ir.blocks().len(), 1);
        assert!(ir.blocks()[0].instrs().is_empty());
        assert_eq!(ir.blocks()[0].terminator(), &Terminator::Return(None));
        for s in [
            "requirePublisher(user,doc); var requirePublisher=hooks.lookup('p');",
            "const {requirePublisher}=hooks; requirePublisher(user,doc);",
        ] {
            writeln!(std::io::stdout().lock(), "{g:?} {s}").unwrap();
            gap(&sample(g, "hooks", s, ""), "requirePublisher");
        }
        let u = sample(
            g,
            "hooks",
            "const requirePublisher=hooks.lookup('p'); const f=()=>requirePublisher(user,doc);",
            "",
        );
        let child = body(&u, 1);
        let parent = body(&u, 0);
        let key = |name: &str| {
            veryn_core::id::SemanticKey::new(RepoPath::new("src/demo").unwrap(), name.to_owned(), 0)
                .unwrap()
        };
        assert_eq!(child.ir.key(), &key("run::f"));
        assert_eq!(parent.ir.key(), &key("run"));
        assert_eq!(
            u.sites,
            [
                Some((
                    0,
                    InstrRef {
                        block: parent.ir.entry(),
                        index: 1
                    }
                )),
                None
            ]
        );
        for b in &u.bodies {
            for instr in b.ir.blocks().iter().flat_map(|block| block.instrs()) {
                if let Instr::Call { callee, .. } = instr {
                    assert!(
                        !matches!(callee, Callee::Local(_) | Callee::Import { .. }),
                        "{callee:?}"
                    );
                }
            }
        }
        assert_eq!(child.ir.blocks().len(), 1);
        let block = &child.ir.blocks()[0];
        assert!(block.instrs().is_empty());
        assert_eq!(
            block.terminator(),
            &Terminator::Unknown(UnsupportedReason::Expression)
        );
        let at = child.locations[&Point::Terminator(child.ir.entry())].operation;
        let op = &u.inventory.mapped.operations[at];
        assert_eq!(op.owner, Some(1));
        assert_eq!(op.span, 164..180);
        assert_eq!(parent.ir.blocks().len(), 1);
        let block = &parent.ir.blocks()[0];
        assert_eq!(block.terminator(), &Terminator::Return(None));
        let [
            Instr::Assign { .. },
            Instr::Call {
                callee: Callee::Opaque { name, .. },
                ..
            },
            Instr::Assign { .. },
            Instr::Alloc {
                kind: AllocKind::Closure { func, captures },
                ..
            },
            Instr::Assign { .. },
        ] = block.instrs()
        else {
            panic!("{block:?}")
        };
        assert_eq!(name, "lookup");
        assert_eq!(func, child.ir.key());
        assert_eq!(
            captures.iter().map(|id| id.index()).collect::<Vec<_>>(),
            [0, 1, 3]
        );
        gap(
            &unit(g, "if(flag){function x(){}} function run(x){x(1);}", ""),
            "x",
        );
        dynamic(
            &sample(
                g,
                "hooks",
                "for(const requirePublisher of hooks) requirePublisher(user,doc);",
                "",
            ),
            "requirePublisher",
            false,
        );
    }
    for s in [
        "require_publisher(user,doc)\n    require_publisher=hooks.lookup('p')",
        "if flag: require_publisher=hooks.lookup('p')\n    require_publisher(user,doc)",
        "global require_publisher\n    require_publisher(user,doc)",
        "require_publisher=hooks.lookup('p')\n    def inner():\n        nonlocal require_publisher\n        require_publisher(user,doc)",
    ] {
        writeln!(std::io::stdout().lock(), "{s}").unwrap();
        gap(&sample(Python, "hooks,flag", "", s), "require_publisher");
    }
    dynamic(
        &sample(
            Python,
            "hooks",
            "",
            "for require_publisher in hooks: require_publisher(user,doc)",
        ),
        "require_publisher",
        false,
    );
}
