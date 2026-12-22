//! Compare the same inert entry body under different module syntax.
#[allow(dead_code)]
#[path = "shared_straight/adapter.rs"]
mod adapter;
#[allow(dead_code)]
#[path = "shared_straight/fixtures.rs"]
mod fixtures;

use adapter::{Outcome, Run, run};
use fixtures::{path, policy};
use std::io::Write;
use veryn_core::{
    evidence::UnknownCause,
    ir::{Callee, OpaqueReason},
    task::{ResolvedClass, TaskState},
};
use veryn_lang::universal::Grammar::{Tsx, Typescript};

/// Find an exported entry declaration, synchronous or `async` (the loader
/// scenarios await their record load).
fn entry_start(source: &str, entry: &str) -> usize {
    ["export function", "export async function"]
        .iter()
        .find_map(|header| source.find(&format!("{header} {entry}(")))
        .unwrap_or_else(|| panic!("no exported entry {entry}"))
}

fn compare(a: &Run, b: &Run) {
    assert!(a.entry.is_some() && b.entry.is_some());
    assert!(!a.outcomes.is_empty());
    assert_eq!(a.outcomes.len(), b.outcomes.len());
    for (x, y) in a.outcomes.iter().zip(&b.outcomes) {
        match (x, y) {
            (Outcome::Unresolved { .. }, _) | (_, Outcome::Unresolved { .. }) => {
                panic!("unresolved entry")
            }
            (
                Outcome::Checked {
                    task: l, site: s, ..
                },
                Outcome::Checked {
                    task: r, site: t, ..
                },
            ) => {
                assert_eq!(s, t);
                assert_eq!(l.state, r.state);
                assert_eq!(
                    l.obligation.stable_requirement,
                    r.obligation.stable_requirement
                );
                let left = l.ledger.evidence_log().collect::<Vec<_>>();
                let right = r.ledger.evidence_log().collect::<Vec<_>>();
                assert_eq!(left.len(), 1);
                assert_eq!(right.len(), 1);
                let (m, n) = (left[0].body(), right[0].body());
                assert_eq!(m.unknown_causes, n.unknown_causes);
                assert_eq!(m.path_witness.is_some(), n.path_witness.is_some());
                // Leading imports move coordinates, while call identity stays stable.
                assert_eq!(
                    m.fact_origins
                        .iter()
                        .map(|f| (&f.site, &f.fact))
                        .collect::<Vec<_>>(),
                    n.fact_origins
                        .iter()
                        .map(|f| (&f.site, &f.fact))
                        .collect::<Vec<_>>()
                );
            }
            _ => assert_eq!(x, y),
        }
    }
}

/// The conformance cases load the row that they check. Without this rule every answer would be
/// the same Unknown, and the comparison below would say nothing.
const LOADER: &str = r#"[[loader]]
callee = { import = "./store", name = "db", method = "loadDocument" }
returns_row = { table = "documents", key_arg = 0 }
"#;

#[test]
fn exports_equivalence() {
    let catalog =
        toml::from_str::<toml::Value>(include_str!("../../../fixtures/conformance/scenarios.toml"))
            .unwrap();
    let scenarios = catalog["scenario"].as_array().unwrap();
    for (g, source, bindings) in [
        (
            Typescript,
            include_str!("../../../fixtures/conformance/typescript/cases.ts"),
            include_str!("../../../fixtures/conformance/typescript/bindings.toml"),
        ),
        (
            Tsx,
            include_str!("../../../fixtures/conformance/tsx/cases.tsx"),
            include_str!("../../../fixtures/conformance/tsx/bindings.toml"),
        ),
    ] {
        let bindings = toml::from_str::<toml::Value>(bindings).unwrap();
        let cases = bindings["case"].as_array().unwrap();
        assert_eq!(cases.len(), scenarios.len());
        let imports = source
            .lines()
            .filter(|s| s.starts_with("import "))
            .collect::<Vec<_>>()
            .join("\n");
        for scenario in scenarios {
            let id = scenario["id"].as_str().unwrap();
            let case = cases.iter().find(|c| c["id"].as_str() == Some(id)).unwrap();
            let entry = case["entry"].as_str().unwrap();
            let start = entry_start(source, entry);
            let body = &source[start..];
            let body = &body[..body.find("\n}").unwrap() + 2];
            let bare = body.strip_prefix("export ").unwrap();
            let mut rules = policy(g).replace("\"run\"", &format!("\"{entry}\""));
            rules.push_str(LOADER);
            // The shared adapter selects explicit sinks by their terminal name.
            if case["sink"].as_str() == Some("execute") {
                rules = rules.replace("name = \"publish\"", "name = \"db\", method = \"execute\"");
            }
            let check = |prefix: &str, text: &str| {
                run(g, path(g), &format!("{imports}\n{prefix}{text}\n"), &rules)
            };
            let original = check("", body);
            for (label, variant) in [
                ("export", &original),
                ("bare", &check("", bare)),
                ("default", &check("export default ", bare)),
                (
                    "type",
                    &check("import type { Unused } from \"./types\";\n", body),
                ),
            ] {
                for outcome in &variant.outcomes {
                    let state = match outcome {
                        Outcome::Checked { task, .. } => format!("{:?}", task.state),
                        other => format!("{other:?}"),
                    };
                    writeln!(std::io::stdout().lock(), "{g:?} {id} {label} {state}").unwrap();
                }
                compare(&original, variant);
            }
        }
    }
}

#[test]
fn type_import_guard_never_proves() {
    for g in [Typescript, Tsx] {
        let src = fixtures::STRAIGHT.source(g).replacen(
            "import { requirePublisher }",
            "import type { requirePublisher }",
            1,
        );
        assert!(src.contains("import type"));
        let r = run(g, path(g), &src, &policy(g));
        assert!(matches!(
            r.callee(0),
            Some(Callee::Opaque {
                reason: OpaqueReason::UnresolvedGlobal,
                ..
            })
        ));
        assert_eq!(r.outcomes.len(), 1);
        let checked = r.checked();
        assert_eq!(checked.len(), 1);
        let task = checked[0].2;
        writeln!(std::io::stdout().lock(), "{g:?} {:?}", task.state).unwrap();
        assert_ne!(
            task.state,
            TaskState::Resolved(ResolvedClass::EstablishedUnderModel)
        );
        assert_eq!(
            task.state,
            TaskState::Unknown(vec![UnknownCause::OpaqueCall])
        );
    }
}

const GUARD_IMPORT: &str = "import { requirePublisher } from \"./auth\";\n";
const ENTRY: &str = "export function run(";

/// One printed line per case: the outcome kinds, the task state, the unknown
/// causes and the callee of call 0.
fn summary(r: &Run) -> String {
    let kinds = r
        .outcomes
        .iter()
        .map(|o| match o {
            Outcome::Checked { task, .. } => {
                let log = task.ledger.evidence_log().collect::<Vec<_>>();
                let causes = log
                    .iter()
                    .map(|e| format!("{:?}", e.body().unknown_causes))
                    .collect::<Vec<_>>()
                    .join(",");
                format!("Checked state={:?} causes=[{causes}]", task.state)
            }
            other => format!("{other:?}"),
        })
        .collect::<Vec<_>>()
        .join("; ");
    format!("{kinds} callee0={:?}", r.callee(0))
}

fn print(g: veryn_lang::universal::Grammar, test: &str, label: &str, r: &Run) {
    writeln!(
        std::io::stdout().lock(),
        "{g:?} {test} {label} {}",
        summary(r)
    )
    .unwrap();
}

/// The single Checked outcome of `r` and its single evidence body.
fn single_checked(r: &Run) -> (&TaskState, veryn_core::evidence::EvidenceBody) {
    assert_eq!(r.outcomes.len(), 1);
    let checked = r.checked();
    assert_eq!(checked.len(), 1);
    let task = checked[0].2;
    let log = task.ledger.evidence_log().collect::<Vec<_>>();
    assert_eq!(log.len(), 1);
    (&task.state, log[0].body().clone())
}

/// The guard import is absent in effect: the guard call is an unresolved global.
// Call 0 loads the row, call 1 is the guard.
fn assert_stripped(r: &Run) {
    let (state, body) = single_checked(r);
    assert_ne!(
        *state,
        TaskState::Resolved(ResolvedClass::EstablishedUnderModel),
        "false proof"
    );
    assert_eq!(*state, TaskState::Unknown(vec![UnknownCause::OpaqueCall]));
    assert_eq!(
        body.unknown_causes,
        std::collections::BTreeSet::from([UnknownCause::OpaqueCall])
    );
    assert!(body.fact_origins.is_empty());
    assert!(body.path_witness.is_none());
    assert!(matches!(
        r.callee(1),
        Some(Callee::Opaque {
            reason: OpaqueReason::UnresolvedGlobal,
            ..
        })
    ));
}

/// The same verdict as the unmodified file, with the guard import binding intact.
fn assert_original(original: &Run, r: &Run) {
    let (state, body) = single_checked(r);
    assert_eq!(
        *state,
        TaskState::Resolved(ResolvedClass::EstablishedUnderModel)
    );
    assert!(body.unknown_causes.is_empty());
    assert!(body.path_witness.is_none());
    compare(original, r);
    assert!(matches!(
        r.callee(1),
        Some(Callee::Import { specifier, imported_name, member_path })
            if specifier == "./auth"
                && imported_name == "requirePublisher"
                && member_path.is_empty()
    ));
}

#[test]
fn export_forms_equivalence() {
    let catalog =
        toml::from_str::<toml::Value>(include_str!("../../../fixtures/conformance/scenarios.toml"))
            .unwrap();
    let scenarios = catalog["scenario"].as_array().unwrap();
    let fresh = [
        "exportedLimit",
        "exportedStep",
        "exportedMode",
        "ExportedShape",
        "ExportedId",
        "helper",
        " ns",
    ];
    for source in [
        include_str!("../../../fixtures/conformance/typescript/cases.ts"),
        include_str!("../../../fixtures/conformance/tsx/cases.tsx"),
    ] {
        for name in fresh {
            assert!(!source.contains(name), "{name} already occurs");
        }
    }
    for (g, source, bindings) in [
        (
            Typescript,
            include_str!("../../../fixtures/conformance/typescript/cases.ts"),
            include_str!("../../../fixtures/conformance/typescript/bindings.toml"),
        ),
        (
            Tsx,
            include_str!("../../../fixtures/conformance/tsx/cases.tsx"),
            include_str!("../../../fixtures/conformance/tsx/bindings.toml"),
        ),
    ] {
        let bindings = toml::from_str::<toml::Value>(bindings).unwrap();
        let cases = bindings["case"].as_array().unwrap();
        assert_eq!(cases.len(), scenarios.len());
        let imports = source
            .lines()
            .filter(|s| s.starts_with("import "))
            .collect::<Vec<_>>()
            .join("\n");
        for scenario in scenarios {
            let id = scenario["id"].as_str().unwrap();
            let case = cases.iter().find(|c| c["id"].as_str() == Some(id)).unwrap();
            let entry = case["entry"].as_str().unwrap();
            let start = entry_start(source, entry);
            let body = &source[start..];
            let body = &body[..body.find("\n}").unwrap() + 2];
            let bare = body.strip_prefix("export ").unwrap();
            let mut rules = policy(g).replace("\"run\"", &format!("\"{entry}\""));
            rules.push_str(LOADER);
            // The shared adapter selects explicit sinks by their terminal name.
            if case["sink"].as_str() == Some("execute") {
                rules = rules.replace("name = \"publish\"", "name = \"db\", method = \"execute\"");
            }
            let check = |text: String| run(g, path(g), &text, &rules);
            let original = check(format!("{imports}\n{body}\n"));
            for (label, variant) in [
                (
                    "list",
                    check(format!("{imports}\n{bare}\nexport {{ {entry} }};\n")),
                ),
                (
                    "values",
                    check(format!(
                        "{imports}\nexport const exportedLimit = 1;\nexport let exportedStep = 2;\nexport var exportedMode = 3;\n{body}\n"
                    )),
                ),
                (
                    "types",
                    check(format!(
                        "{imports}\nexport interface ExportedShape {{ id: string }}\nexport type ExportedId = string;\n{body}\n"
                    )),
                ),
                (
                    "reexports",
                    check(format!(
                        "{imports}\nexport {{ helper }} from \"./other\";\nexport * from \"./more\";\nexport * as ns from \"./more\";\n{body}\n"
                    )),
                ),
                (
                    "default",
                    check(format!("{imports}\n{bare}\nexport default {entry};\n")),
                ),
            ] {
                for outcome in &variant.outcomes {
                    let state = match outcome {
                        Outcome::Checked { task, .. } => format!("{:?}", task.state),
                        other => format!("{other:?}"),
                    };
                    writeln!(std::io::stdout().lock(), "{g:?} {id} {label} {state}").unwrap();
                }
                compare(&original, &variant);
            }
        }
    }
}

#[test]
fn reexport_guard_never_proves() {
    for g in [Typescript, Tsx] {
        let base = &fixtures::loaded(g, fixtures::STRAIGHT.source(g));
        let original = run(g, path(g), base, &policy(g));
        for (label, line) in [
            ("named", "export { requirePublisher } from \"./auth\";"),
            ("star_as", "export * as requirePublisher from \"./auth\";"),
            (
                "alias_to_guard",
                "export { other as requirePublisher } from \"./auth\";",
            ),
            (
                "same_alias",
                "export { requirePublisher as requirePublisher } from \"./auth\";",
            ),
            (
                "type_only",
                "export type { requirePublisher } from \"./auth\";",
            ),
        ] {
            let src = base.replacen(GUARD_IMPORT, &format!("{line}\n"), 1);
            assert!(src.contains(line));
            assert!(!src.contains(GUARD_IMPORT));
            let r = run(g, path(g), &src, &policy(g));
            print(g, "reexport", label, &r);
            assert_stripped(&r);
        }
        for (label, line) in [
            (
                "import_and_reexport",
                "export { requirePublisher } from \"./auth\";",
            ),
            ("import_and_list", "export { requirePublisher };"),
        ] {
            let src = base.replacen(GUARD_IMPORT, &format!("{GUARD_IMPORT}{line}\n"), 1);
            assert!(src.contains(line));
            let r = run(g, path(g), &src, &policy(g));
            print(g, "reexport", label, &r);
            assert_original(&original, &r);
        }
    }
}

#[test]
fn redeclared_guard_never_proves() {
    for g in [Typescript, Tsx] {
        let base = &fixtures::loaded(g, fixtures::STRAIGHT.source(g));
        let original = run(g, path(g), base, &policy(g));
        let checked = original.checked();
        assert_eq!(checked.len(), 1);
        let sink = checked[0].0.clone();
        let before = |line: &str| base.replacen(ENTRY, &format!("{line}\n{ENTRY}"), 1);
        let gaps = [
            ("const", before("export const requirePublisher = 1;")),
            ("let", before("export let requirePublisher = 1;")),
            ("var", before("export var requirePublisher;")),
            (
                "arrow",
                before("export const requirePublisher = (u, d) => {};"),
            ),
            ("class", before("export class requirePublisher {}")),
            ("enum", before("export enum requirePublisher { A }")),
            ("function", before("export function requirePublisher() {}")),
            (
                "const_after_entry",
                format!("{base}export const requirePublisher = 1;\n"),
            ),
        ];
        for (label, src) in &gaps {
            assert_ne!(src, base);
            assert!(src.contains(GUARD_IMPORT));
            let r = run(g, path(g), src, &policy(g));
            print(g, "redeclared", label, &r);
            for (_, _, task) in r.checked() {
                assert_ne!(
                    task.state,
                    TaskState::Resolved(ResolvedClass::EstablishedUnderModel),
                    "false proof"
                );
            }
            assert!(r.checked().is_empty());
            assert_eq!(
                r.outcomes,
                vec![Outcome::Gap {
                    site: sink.clone(),
                    causes: std::collections::BTreeSet::from([UnknownCause::UnsupportedConstruct]),
                }]
            );
            assert_eq!(r.callee(0), None);
        }
        for (label, line) in [
            (
                "interface",
                "export interface requirePublisher { id: string }",
            ),
            ("type_alias", "export type requirePublisher = string;"),
        ] {
            let src = before(line);
            assert!(src.contains(line));
            let r = run(g, path(g), &src, &policy(g));
            print(g, "redeclared", label, &r);
            assert_original(&original, &r);
        }
    }
}
