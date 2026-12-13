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
            let start = source.find(&format!("export function {entry}(")).unwrap();
            let body = &source[start..];
            let body = &body[..body.find("\n}").unwrap() + 2];
            let bare = body.strip_prefix("export ").unwrap();
            let mut rules = policy(g).replace("\"run\"", &format!("\"{entry}\""));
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
