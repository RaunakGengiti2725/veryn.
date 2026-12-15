use veryn_core::{
    evidence::UnknownCause::{
        DepthCap, InterproceduralNotSupported, SkippedFile, UnsupportedConstruct,
    },
    id::RepoPath,
    report::{Finding, Report},
    snapshot::{FileEntry, Language, PolicySource, Snapshot},
    task::{
        ResolvedClass::{EstablishedUnderModel, StaticCandidate},
        TaskState,
    },
};
use veryn_lang::{
    shared::adapter,
    universal::{Grammar, REGISTRY},
};
use veryn_verify::{bind::shared, cold, policy};

// A new Language variant or a switch to shared lowering must break this
// tripwire. Add a cold DepthCap assertion for that grammar at that point.
fn routes(language: Language) -> &'static [Grammar] {
    match language {
        Language::Python => &[Grammar::Python],
        Language::TypeScript => &[Grammar::Typescript, Grammar::Tsx],
        Language::JavaScript => &[Grammar::Javascript],
    }
}

fn language(g: Grammar) -> Option<Language> {
    let mut matches = [Language::Python, Language::TypeScript, Language::JavaScript]
        .into_iter()
        .filter(|&l| routes(l).contains(&g));
    let first = matches.next();
    assert!(matches.next().is_none());
    first
}

fn path_for(g: Grammar) -> RepoPath {
    RepoPath::new(&format!("case.{}", g.extensions()[0])).unwrap()
}

fn reports(g: Grammar, pairs: Option<usize>) -> (Report, Option<Report>) {
    let n = pairs.unwrap_or_default();
    let x = format!("{}x{}", "(".repeat(n), ")".repeat(n));
    let (header, deep, sibling) = match g {
        Grammar::Python => (
            "from db import publish\n",
            format!("def deep(x):\n    publish(x)\n    return {x}\n"),
            "def shallow(x):\n    publish(x)\n",
        ),
        Grammar::Typescript | Grammar::Tsx | Grammar::Javascript => (
            "import {publish} from 'db';\n",
            format!("export function deep(x) {{ publish(x); return {x}; }}\n"),
            "export function shallow(x) { publish(x); }\n",
        ),
        Grammar::Go => (
            "package p\n",
            format!("func deep() {{ publish(x); return {x} }}\n"),
            "func shallow() { publish(x) }\n",
        ),
        Grammar::Java => (
            "class C {\n",
            format!("Object deep() {{ publish(x); return {x}; }}\n"),
            "void shallow() { publish(x); }\n}\n",
        ),
        Grammar::Csharp => (
            "class C {\n",
            format!("object deep() {{ publish(x); return {x}; }}\n"),
            "void shallow() { publish(x); }\n}\n",
        ),
        Grammar::Php => (
            "<?php\n",
            format!(
                "function deep() {{ publish($x); return {}$x{}; }}\n",
                "(".repeat(n),
                ")".repeat(n)
            ),
            "function shallow() { publish($x); }\n",
        ),
        Grammar::Ruby => (
            "",
            format!(
                "def deep(x)\n publish(x)\n y = {}x{}\nend\n",
                "f(".repeat(n),
                ")".repeat(n)
            ),
            "def shallow(x)\n publish(x)\nend\n",
        ),
        Grammar::Kotlin => (
            "import db.publish\n",
            format!("fun deep(x: Any): Any {{ publish(x); return {x} }}\n"),
            "fun shallow(x: Any) { publish(x) }\n",
        ),
        Grammar::C | Grammar::Cpp | Grammar::Dart => (
            "\n",
            format!("int deep(int x) {{ publish(x); return {x}; }}\n"),
            "void shallow(int x) { publish(x); }\n",
        ),
        Grammar::Scala => (
            "\n",
            format!("def deep(x:Int): Int = {{ publish(x); return {x} }}\n"),
            "def shallow(x:Int) = { publish(x) }\n",
        ),
        Grammar::Swift => (
            "\n",
            format!("func deep(_ x: Int) -> Int {{ publish(x); return {x} }}\n"),
            "func shallow(_ x: Int) { publish(x) }\n",
        ),
        Grammar::Elixir => (
            "\n",
            format!("def deep(x) do publish(x); {x} end\n"),
            "def shallow(x) do publish(x) end\n",
        ),
        Grammar::Bash => (
            "\n",
            format!("function deep {{ publish $x; echo $(({x})); }}\n"),
            "function shallow { publish $x; }\n",
        ),
        Grammar::Lua => (
            "\n",
            format!("function deep(x) publish(x); return {x} end\n"),
            "function shallow(x) publish(x) end\n",
        ),
        Grammar::Rust => (
            "use db::publish;\n",
            format!("fn deep(x: i64) -> i64 {{ publish(x); return {x}; }}\n"),
            "fn shallow(x: i64) { publish(x); }\n",
        ),
    };
    let source = format!(
        "{header}{}{sibling}",
        if pairs.is_some() { &deep } else { "" }
    );
    let path = path_for(g);
    let rules = format!(
        r#"schema_version = 0
[[entrypoint]]
match = {{ file = "{}", export = "deep" }}
principal = "param:0"
[[sink]]
callee = {{ import = "db", name = "publish" }}
action = "update"
resource = "arg:0"
"#,
        path.as_str()
    );
    let language = language(g);
    let snapshot = Snapshot::new(
        language
            .map(|l| (path.clone(), FileEntry::new(source.as_str(), l)))
            .into_iter()
            .collect(),
        Default::default(),
        Default::default(),
        PolicySource::new(RepoPath::new("policy.toml").unwrap(), rules.as_str()),
    );
    let cold = cold::analyze(&snapshot).unwrap();
    assert!(
        cold.obligations
            .iter()
            .all(|f| f.task.state != TaskState::Resolved(EstablishedUnderModel))
    );
    let report = shared::report(
        g,
        &path,
        source.as_bytes(),
        &policy::parse(&rules).unwrap(),
        cold.inputs.clone(),
    )
    .unwrap();
    (report, language.map(|_| cold))
}

fn has_depth_cap(report: &Report) -> bool {
    report.unknowns.iter().any(|u| u.cause == DepthCap)
        || report.obligations.iter().any(|f| {
            matches!(&f.task.state, TaskState::Unknown(c) if c.contains(&DepthCap))
                || f.taints.iter().any(|t| t.cause == DepthCap)
        })
}

fn sink<'a>(report: &'a Report, name: &str) -> &'a Finding {
    let mut matches = report.obligations.iter().filter(|f| {
        let site = &f.task.obligation.site;
        site.function().qualified_symbol() == name && site.callee_hint() == "publish"
    });
    let finding = matches
        .next()
        .unwrap_or_else(|| panic!("missing publish in {name}"));
    assert!(matches.next().is_none());
    finding
}

#[test]
fn shared_depth_sink_in_over_cap_function_is_unknown_in_report() {
    let active: Vec<_> = REGISTRY
        .iter()
        .copied()
        .filter(|&g| adapter(g).is_some())
        .collect();
    for g in [Grammar::Python, Grammar::Typescript, Grammar::Tsx] {
        assert!(active.contains(&g));
    }
    const NO_COLD_ROUTE: [Grammar; 15] = [
        Grammar::Go,
        Grammar::Java,
        Grammar::Csharp,
        Grammar::Php,
        Grammar::Ruby,
        Grammar::Kotlin,
        Grammar::C,
        Grammar::Cpp,
        Grammar::Swift,
        Grammar::Bash,
        Grammar::Elixir,
        Grammar::Dart,
        Grammar::Lua,
        Grammar::Scala,
        Grammar::Rust,
    ];
    let mut cases = Vec::new();
    for &g in &active {
        assert_ne!(language(g).is_some(), NO_COLD_ROUTE.contains(&g), "{g:?}");
        let n = match g {
            Grammar::Go => 60,
            Grammar::Php => 61,
            Grammar::Ruby => 31,
            Grammar::Kotlin | Grammar::Dart | Grammar::Lua | Grammar::Swift => 61,
            _ => 62,
        };
        let (report, cold) = reports(g, Some(n));
        cases.push((g, report, cold));
    }
    let states: Vec<_> = cases
        .iter()
        .map(|(g, r, _)| (*g, sink(r, "deep").task.state.clone()))
        .collect();
    assert_eq!(
        states,
        active
            .iter()
            .map(|&g| {
                let causes = match g {
                    // JS: the export binds; the cap removes the otherwise lowered publish.
                    Grammar::Python
                    | Grammar::Typescript
                    | Grammar::Tsx
                    | Grammar::Javascript => {
                        vec![DepthCap, UnsupportedConstruct]
                    }
                    // C#: deep is not bound as an export; potential finds publish without a lowered site.
                    Grammar::Csharp
                    // Go: the export does not bind and the indexed publish lacks a lowered site.
                    | Grammar::Go
                    // Java: no matching export and no lowered site for the indexed publish.
                    | Grammar::Java
                    // PHP: no matching export and no lowered site for the indexed publish.
                    | Grammar::Php
                    // Ruby: the export does not bind and the indexed publish lacks a lowered site.
                    | Grammar::Ruby
                    // Kotlin: functions are unmapped, so the export does not bind and publish has no lowered site.
                    | Grammar::Kotlin | Grammar::C | Grammar::Cpp | Grammar::Dart | Grammar::Lua | Grammar::Scala | Grammar::Swift => {
                        vec![DepthCap, InterproceduralNotSupported, UnsupportedConstruct]
                    }
                    // Rust: depth is unreachable under the eight-row table (function_item
                    // takes the root fallback), so no DepthCap is reported.
                    Grammar::Rust => vec![InterproceduralNotSupported, UnsupportedConstruct],
                    // These syntax-only tables leave this fixture unsupported before the cap.
                    Grammar::Bash | Grammar::Elixir => {
                        vec![InterproceduralNotSupported, UnsupportedConstruct]
                    }
                };
                (g, TaskState::Unknown(causes))
            })
            .collect::<Vec<_>>()
    );
    for (g, report, cold) in cases {
        let deep = sink(&report, "deep");
        if g == Grammar::Rust {
            assert!(!has_depth_cap(&report));
            let (alone, _) = reports(g, None);
            assert!(!has_depth_cap(&alone));
            for r in [&report, &alone] {
                assert!(
                    r.obligations
                        .iter()
                        .all(|f| f.task.state != TaskState::Resolved(EstablishedUnderModel))
                );
            }
            assert_eq!(
                sink(&report, "shallow").task.state,
                sink(&alone, "shallow").task.state
            );
            assert!(cold.is_none());
            continue;
        }
        assert_eq!(
            deep.at.line().get(),
            if g == Grammar::Python { 3 } else { 2 }
        );
        assert_ne!(deep.task.state, TaskState::Resolved(EstablishedUnderModel));
        let owner = deep.task.obligation.site.function();
        let expected = if matches!(g, Grammar::Bash | Grammar::Elixir) {
            assert!(!has_depth_cap(&report));
            UnsupportedConstruct
        } else {
            DepthCap
        };
        assert!(
            report
                .unknowns
                .iter()
                .any(|u| u.function.as_ref() == Some(owner) && u.cause == expected)
        );
        let (alone, _) = reports(g, None);
        assert_eq!(
            sink(&report, "shallow").task.state,
            sink(&alone, "shallow").task.state,
            "{g:?}"
        );

        // This tripwire must fail when cold starts using shared lowering.
        // That change must assert DepthCap on the cold sink instead.
        let Some(cold) = cold else { continue };
        match g {
            Grammar::Python | Grammar::Tsx | Grammar::Javascript => {
                assert!(
                    cold.unknowns
                        .iter()
                        .any(|u| u.path == path_for(g) && u.cause == SkippedFile)
                )
            }
            Grammar::Typescript => {
                // Check Oxc's cause set without pinning its prescan boundary.
                let (_, within) = reports(g, Some(30));
                let within = within.unwrap();
                assert!(!has_depth_cap(&within));
                assert_eq!(
                    sink(&within, "deep").task.state,
                    TaskState::Resolved(StaticCandidate)
                );
                assert!(cold.unknowns.iter().all(|u| u.cause != SkippedFile));
                let deep = sink(&cold, "deep");
                if has_depth_cap(&cold) {
                    assert_eq!(deep.task.state, TaskState::Unknown(vec![DepthCap]));
                }
            }
            _ => panic!("no depth fixture for {g:?}"),
        }
    }
    assert_eq!(states.len(), active.len());
}
