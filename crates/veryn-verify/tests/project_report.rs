use std::{
    collections::BTreeMap,
    fs,
    path::Path,
    sync::{Arc, Mutex},
};
use veryn_core::{
    canon::{to_compact_string, to_pretty_document},
    evidence::UnknownCause,
    id::RepoPath,
    report::project::{ProjectReport, SyntaxState},
    snapshot::{
        CapturedPath, GrammarId, Language, PolicySource, ProjectEntry, ProjectSnapshot, SourceFile,
        project::{InvalidPathReason, route_for},
    },
    task::TaskState,
};
use veryn_lang::universal::REGISTRY;
use veryn_store::capture::{self, CaptureOptions, ProjectOptions};
use veryn_verify::cold::{self, Driver, Phase, analyze_project, classify_project_path};

const FIXTURES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../fixtures");
const EMPTY: &str = "schema_version = 0\n";
const TS: &str = r#"schema_version = 0
[[sink]]
callee = { lang = "typescript", module = "elsewhere", name = "publish" }
action = "publish"
resource = "arg:0"
"#;
fn path(name: &str) -> RepoPath {
    RepoPath::new(name).unwrap()
}
fn source(policy: &str) -> PolicySource {
    PolicySource::new(path("policy.toml"), policy)
}
fn project(policy: Option<&str>, files: &[(&str, &str)]) -> ProjectSnapshot {
    let mut entries = BTreeMap::new();
    for &(file, text) in files {
        let p = path(file);
        let route = route_for(&p, classify_project_path(&p));
        let entry = match route.grammar() {
            Some(id) => ProjectEntry::Captured(SourceFile::new(id.clone(), text.as_bytes())),
            None => ProjectEntry::NotOpened(route),
        };
        entries.insert(CapturedPath::from_bytes(file.as_bytes()), entry);
    }
    ProjectSnapshot::new(policy.map(source), entries, Default::default()).unwrap()
}
fn analyze(policy: Option<&str>, files: &[(&str, &str)]) -> ProjectReport {
    analyze_project(&project(policy, files)).unwrap()
}
fn captured(root: &Path) -> ProjectSnapshot {
    capture::project(
        root,
        &path("policy.toml"),
        &ProjectOptions::new(Arc::new(classify_project_path)),
    )
    .unwrap()
}
fn mixed() -> ProjectSnapshot {
    captured(&Path::new(FIXTURES).join("universal/mixed"))
}
fn cp() -> ProjectSnapshot {
    captured(&Path::new(FIXTURES).join("ts/cp01_workspace_family"))
}
#[test]
fn project_policy_modes() {
    let files = [("f.ts", "function f(){ publish(d); }")];
    for input in [&[][..], &files] {
        let r = analyze(None, input);
        assert_eq!(r.policy_status(), "no policy");
        assert!(r.analysis().is_none() && !r.legacy_output_eligible());
        assert!(
            !r.inputs().policy_present
                && r.inputs().policy_digest.is_none()
                && r.inputs().policy_version.is_none()
        );
        let c = r.coverage();
        assert_eq!(c.functions, input.len() as u64);
        assert_eq!(c.sink_sites, 0);
        assert!(c.lower_bound && !c.enumeration_complete && !c.matching_available);
        assert!(to_compact_string(&r).contains(r#""policy_status":"no policy","analysis":null"#));
    }
    assert!(matches!(
        analyze_project(&project(Some(""), &files)),
        Err(cold::Error::Policy(_))
    ));
    let r = analyze(Some(EMPTY), &files);
    assert!(r.legacy_output_eligible() && r.analysis().is_some());
    let r = analyze(Some(TS), &files);
    assert!(r.analysis().is_none() && !r.legacy_output_eligible());
    assert_eq!(r.coverage().sink_sites, 1);
    assert!(r.coverage().enumeration_complete);
    assert_eq!(r.inputs().grammars.len(), 19);
}

#[test]
fn project_mixed_exact() {
    let r = analyze_project(&mixed()).unwrap();
    let c = r.coverage();
    // Python takes the shared route: its sink is an unmatched shared row with
    // a located cause, and every other sink stays syntax-only.
    assert_eq!(r.syntax_sinks().len(), 6);
    assert_eq!(r.syntax_guards().len(), 7);
    assert_eq!(
        r.shared().keys().collect::<Vec<_>>(),
        [&path("workflow.py")]
    );
    let shared = &r.shared()[&path("workflow.py")];
    assert_eq!((shared.grammar.as_str(), shared.failure), ("python", None));
    assert!(shared.report.as_ref().unwrap().obligations.is_empty());
    assert_eq!(shared.unmatched.len(), 1);
    assert!(
        shared.unmatched[0]
            .causes
            .iter()
            .eq(&[UnknownCause::UnsupportedResolution])
    );
    assert_eq!(
        (
            c.files.len(),
            c.languages.len(),
            c.functions,
            c.sink_sites,
            c.unanalyzed_sink_sites
        ),
        (8, 8, 7, 7, 7)
    );
    assert!(c.lower_bound && !c.enumeration_complete);
    assert!(r.analysis().is_none());
    for (i, (lang, file, line, col, sink_col)) in [
        ("csharp", "Workflow.cs", 4, 9, 9),
        ("go", "workflow.go", 5, 5, 5),
        ("java", "Workflow.java", 4, 9, 9),
        ("php", "workflow.php", 4, 5, 5),
        ("python", "workflow.py", 3, 5, 5),
        ("ruby", "workflow.rb", 3, 3, 3),
        ("typescript", "workflow.ts", 2, 22, 10),
    ]
    .into_iter()
    .enumerate()
    {
        let g = &r.syntax_guards()[i];
        let s = if lang == "python" {
            &shared.unmatched[0].observation
        } else {
            &r.syntax_sinks()
                .iter()
                .find(|s| s.0.language == lang)
                .unwrap()
                .0
        };
        assert_eq!((g.language, s.language), (lang, lang));
        assert_eq!(s.owner, g.owner);
        assert_eq!(
            s.owner.qualified_symbol(),
            if lang == "csharp" { "Review" } else { "review" }
        );
        assert_eq!(g.at.to_string(), format!("{file}:{line}:{col}"));
        assert_eq!(s.at.to_string(), format!("{file}:{}:{sink_col}", line + 1));
        let row = &c.languages[i];
        assert_eq!(
            (
                row.language.as_str(),
                row.files,
                row.functions,
                row.sink_sites,
                row.unanalyzed_sink_sites,
                row.enumeration_complete
            ),
            (lang, 1, 1, 1, 1, true)
        );
    }
    let u = c.files.last().unwrap();
    assert_eq!(u.language, "unknown:unknown");
    assert_eq!(u.causes, ["unknown_language"].into());
    assert!(!u.enumeration_complete && u.sink_sites == 0);
}
#[test]
fn project_syntax_never_proves() {
    let r = analyze_project(&mixed()).unwrap();
    let json = to_compact_string(&r);
    assert!(json.starts_with(r#"{"schema":"veryn.analysis/1","inputs":{"project_digest":"#));
    assert_eq!(
        json.matches(r#""state":{"Unknown":["UnsupportedLanguage"]}"#)
            .count(),
        6
    );
    assert_eq!(
        json.matches(r#""causes":["UnsupportedResolution"]"#)
            .count(),
        1
    );
    assert_eq!(json.matches(r#""scope_unverified":true"#).count(), 14);
    for word in [
        "EstablishedUnderModel",
        "StaticCandidate",
        "fact_origins",
        "path_witness",
        "evidence",
        "principal",
    ] {
        assert!(!json.contains(word));
    }
    assert!(
        r.syntax_sinks()
            .iter()
            .all(|s| s.state() == SyntaxState::UnknownUnsupportedLanguage)
    );
    let r = analyze(
        Some(TS),
        &[
            (
                "a.ts",
                "f(publish); obj[k](publish); Publish(); obj.publish(x); publish(y);",
            ),
            ("a.js", "publish(x)"),
        ],
    );
    assert_eq!(
        (
            r.coverage().sink_sites,
            r.coverage().dynamic_calls,
            r.coverage().unmatched_calls
        ),
        (2, 1, 3)
    );
    assert!(!r.coverage().enumeration_complete);
    assert_ne!(r.syntax_sinks()[0].0.start, r.syntax_sinks()[1].0.start);
}

#[test]
fn project_all_routes() {
    for &grammar in REGISTRY {
        let lang = grammar.id();
        let text = match lang {
            "bash" => "publish arg\nPublish arg",
            "php" => "<?php publish(); Publish();",
            "c" | "cpp" | "dart" => "void f(){publish(); Publish();}",
            "java" | "csharp" => "class A { void f(){publish(); Publish();} }",
            "go" => "package p\nfunc f(){publish(); Publish();}\n",
            "rust" => "fn f(){publish(); Publish();}",
            "kotlin" => "fun f(){publish(); Publish();}",
            "scala" => "def f() = {publish(); Publish();}",
            "lua" => "publish()\nPublish()",
            "elixir" => "publish()\nother()",
            _ => "publish(); Publish();",
        };
        let name = format!("test.{}", grammar.extensions()[0]);
        let r = analyze(Some(&TS.replace("typescript", lang)), &[(&name, text)]);
        if cold::PROMOTED.contains(&lang) {
            // The shared route reports the same sink once, as Unknown.
            assert!(r.syntax_sinks().is_empty(), "{lang}");
            let file = &r.shared()[&path(&name)];
            assert_eq!((file.grammar.as_str(), file.failure), (lang, None));
            assert!(file.unmatched.is_empty(), "{lang}");
            let found = &file.report.as_ref().unwrap().obligations;
            assert_eq!(found.len(), 1, "{lang}");
            assert_eq!(
                found[0].task.state,
                TaskState::Unknown(vec![
                    UnknownCause::InterproceduralNotSupported,
                    UnknownCause::OpaqueCall
                ]),
                "{lang}"
            );
            continue;
        }
        assert!(r.shared().is_empty(), "{lang}");
        assert_eq!(r.syntax_sinks().len(), 1, "{lang} {:?}", r.coverage());
        assert_eq!(r.syntax_sinks()[0].0.language, lang);
    }
    for id in ["python", "missing"] {
        let entry = ProjectEntry::Captured(SourceFile::new(
            GrammarId::new(id).unwrap(),
            b"publish()".as_slice(),
        ));
        let s = ProjectSnapshot::new(
            Some(source(TS)),
            [(CapturedPath::from_bytes(b"x.ts"), entry)].into(),
            Default::default(),
        )
        .unwrap();
        assert!(matches!(
            analyze_project(&s),
            Err(cold::Error::InvalidRoute(_))
        ));
    }
}
#[test]
fn project_file_accounting() {
    for (name, eligible, files, skips) in [
        (".ts", false, 0, 1),
        ("x.TS", false, 0, 1),
        ("x.d.ts", true, 0, 1),
        ("x.tsx", false, 0, 1),
        ("x.cts", true, 1, 0),
        ("x.d.mts", true, 0, 1),
        ("x.D.MTS", false, 0, 0),
        ("x.D.ts", false, 0, 0),
        ("neighbor", false, 0, 0),
    ] {
        let r = analyze(Some(EMPTY), &[(name, ""), ("README.md", "")]);
        assert_eq!(r.legacy_output_eligible(), eligible, "{name}");
        let c = &r.analysis().unwrap().coverage;
        assert_eq!(
            (c.files.len(), c.skipped_files.len()),
            (files, skips),
            "{name}"
        );
        assert_eq!(
            (r.coverage().non_source.len(), r.coverage().files.len()),
            (1, 1)
        );
    }
    let mut entries = project(None, &[("x.foo", ""), ("x.FOO", ""), ("q.sql", "")])
        .entries()
        .clone();
    for bytes in [
        b"\xff.ts".as_slice(),
        br"\xff.ts",
        b"\xff.xyz",
        b"bad/\xff/.ts",
    ] {
        entries.insert(
            CapturedPath::from_bytes(bytes),
            ProjectEntry::InvalidPath(InvalidPathReason::of_bytes(bytes).unwrap().unwrap()),
        );
    }
    let s = ProjectSnapshot::new(
        Some(source(EMPTY)),
        entries,
        [CapturedPath::from_bytes(b"dist")].into(),
    )
    .unwrap();
    let r = analyze_project(&s).unwrap();
    assert!(!r.legacy_output_eligible());
    let skips = &r.analysis().unwrap().coverage.skipped_files;
    assert_eq!(skips.len(), 4);
    assert_eq!(
        skips.iter().filter(|s| s.path.as_str() != "q.sql").count(),
        3
    );
    assert_eq!(
        skips
            .iter()
            .map(|s| s.path.to_bytes())
            .collect::<std::collections::BTreeSet<_>>(),
        [
            b"q.sql".to_vec(),
            b"\xff.ts".to_vec(),
            br"\xff.ts".to_vec(),
            b"bad/\xff/.ts".to_vec(),
        ]
        .into()
    );
    let c = r.coverage();
    assert_eq!(
        (c.files.len(), c.languages.len(), c.excluded_dirs.len()),
        (7, 4, 1)
    );
    assert!(c.files.iter().all(|f| !f.enumeration_complete));
    assert_eq!(
        c.files
            .iter()
            .map(|f| &f.path)
            .collect::<std::collections::BTreeSet<_>>()
            .len(),
        7
    );
}
#[test]
fn project_recovery_is_local() {
    let deep = "(".repeat(veryn_lang::universal::MAX_DEPTH + 1);
    let r = analyze(
        Some(TS),
        &[
            ("ok.ts", "publish(a);"),
            ("error.ts", "publish(b);\nfunction broken( {"),
            ("depth.ts", &deep),
        ],
    );
    assert_eq!(r.coverage().sink_sites, 2);
    let rows = &r.coverage().files;
    assert_eq!(rows[0].causes, ["DepthCap"].into());
    assert_eq!(rows[1].causes, ["ParseError"].into());
    assert!(!rows[1].diagnostics.is_empty());
    assert!(rows[2].enumeration_complete);
    assert!(!r.coverage().enumeration_complete);
}

#[test]
fn project_legacy_parity() {
    let mut count = 0;
    let mut project_format = Vec::new();
    for root in fs::read_dir(Path::new(FIXTURES).join("ts")).unwrap() {
        let root = root.unwrap().path();
        let strict = capture::from_dir(
            &root,
            &path("policy.toml"),
            &CaptureOptions::with_analyzed(cold::EXTENSIONS.map(|e| (e, Language::TypeScript))),
        )
        .unwrap();
        let r = analyze_project(&captured(&root)).unwrap();
        if !r.legacy_output_eligible() {
            // Nothing else may be the reason for the project format.
            assert!(r.coverage().has_unmatched_sink(), "{root:?}");
            assert!(r.shared().is_empty() && r.analysis().is_some(), "{root:?}");
            project_format.push(root.file_name().unwrap().to_str().unwrap().to_owned());
        }
        let bytes = to_pretty_document(r.analysis().unwrap());
        assert_eq!(bytes, to_pretty_document(&cold::analyze(&strict).unwrap()));
        assert_eq!(
            bytes,
            fs::read_to_string(root.join("expected.json")).unwrap()
        );
        count += 1;
    }
    assert_eq!(count, 41);
    // Their only handler file does not parse, so the sink of the policy matches no call.
    project_format.sort();
    assert_eq!(
        project_format,
        [
            "u_parse_error_fatal",
            "u_parse_error_recovered",
            "u_parse_error_semantic"
        ]
    );
}
#[test]
fn project_overlap_once() {
    let s = cp();
    let before = analyze_project(&s).unwrap();
    let text = format!(
        "{}\n{}",
        s.policy().unwrap().text(),
        TS.trim_start_matches(EMPTY)
            .replace("publish", "saveWorkspace")
    );
    let mixed = ProjectSnapshot::new(
        Some(source(&text)),
        s.entries().clone(),
        s.excluded_dirs().clone(),
    )
    .unwrap();
    let r = analyze_project(&mixed).unwrap();
    assert!(!r.legacy_output_eligible());
    let deep = r.analysis().unwrap();
    assert_ne!(Some(deep.inputs.policy_version), r.inputs().policy_version);
    assert_eq!(
        deep.inputs.policy_version,
        before.analysis().unwrap().inputs.policy_version
    );
    assert_eq!(deep.obligations.len(), 3);
    assert_eq!(r.syntax_sinks().len(), 3);
    for sink in r.syntax_sinks() {
        assert!(
            deep.obligations
                .iter()
                .any(
                    |f| Some(&f.task.obligation.site) == sink.0.legacy_site.as_ref()
                        && f.at == sink.0.at
                )
        );
    }
    assert_eq!(
        (
            before.coverage().sink_sites,
            before.coverage().unanalyzed_sink_sites
        ),
        (3, 1)
    );
    assert_eq!(
        (r.coverage().sink_sites, r.coverage().unanalyzed_sink_sites),
        (3, 3)
    );
}
#[test]
fn project_parallel_bytes() {
    for s in [mixed(), cp()] {
        let serial = analyze_project(&s).unwrap();
        let bytes = to_compact_string(&serial);
        let pretty = to_pretty_document(&serial);
        let reverse = ProjectSnapshot::new(
            s.policy().cloned(),
            s.entries().clone().into_iter().rev().collect(),
            s.excluded_dirs().clone(),
        )
        .unwrap();
        assert_eq!(
            to_compact_string(&analyze_project(&reverse).unwrap()),
            bytes
        );
        for width in [1, 2, 4, 10] {
            let d = Driver::new(width).unwrap();
            for seed in 0..8 {
                let log = Mutex::new(Vec::new());
                let r = d
                    .analyze_project_observed(&s, Some(seed), |phase, p| {
                        log.lock().unwrap().push((phase, p.clone()))
                    })
                    .unwrap();
                assert_eq!(to_compact_string(&r), bytes);
                assert_eq!(to_pretty_document(&r), pretty);
                let log = log.into_inner().unwrap();
                assert_eq!(log.iter().filter(|(phase,_)|matches!(phase,Phase::Started{width:w,worker:Some(i)} if *w==width && *i<width)).count(),s.files().count());
                for phase in [Phase::Scheduled, Phase::Merging] {
                    let paths = log
                        .iter()
                        .filter(|(ph, _)| *ph == phase)
                        .map(|(_, p)| p.as_str())
                        .collect::<Vec<_>>();
                    assert_eq!(paths.len(), s.files().count());
                    if seed == 0 && serial.analysis().is_some() {
                        let [a, d, w] = ["src/auth.ts", "src/db.ts", "src/workspace.ts"];
                        assert_eq!(
                            paths,
                            if phase == Phase::Scheduled {
                                [w, a, d]
                            } else {
                                [d, w, a]
                            }
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn project_declaration_precedence() {
    let base = cp();
    let expected = analyze_project(&base).unwrap();
    for suffix in ["ts", "mts", "cts"] {
        for (name, eligible, gap) in [
            (format!("x.d.{suffix}"), true, false),
            (format!("x.D.{suffix}"), false, true),
            (format!("x.d.{}", suffix.to_uppercase()), false, false),
        ] {
            for link in [false, true] {
                let mut entries = base.entries().clone();
                let path = CapturedPath::from_bytes(name.as_bytes());
                let route = veryn_core::snapshot::Route::Declaration;
                entries.insert(
                    path.clone(),
                    if link {
                        ProjectEntry::Symlink(route)
                    } else {
                        ProjectEntry::NotOpened(route)
                    },
                );
                let s = ProjectSnapshot::new(
                    base.policy().cloned(),
                    entries,
                    base.excluded_dirs().clone(),
                )
                .unwrap();
                let r = analyze_project(&s).unwrap();
                assert_eq!(r.legacy_output_eligible(), eligible);
                let c = r.coverage();
                assert!(c.lower_bound && !c.enumeration_complete);
                let row = c.files.iter().find(|f| f.path == path).unwrap();
                assert_eq!(
                    row.causes,
                    if link {
                        ["symlink"].into()
                    } else if gap {
                        ["declaration_file", "StrictSourceUnavailable"].into()
                    } else {
                        ["declaration_file"].into()
                    }
                );
                let deep = r.analysis().unwrap();
                assert_eq!(deep.obligations.len(), 3);
                assert_eq!(
                    deep.coverage.skipped_files.len(),
                    usize::from(link || eligible)
                );
                if link {
                    assert_eq!(
                        deep.coverage.skipped_files[0].reason,
                        veryn_core::snapshot::SkipReason::Symlink
                    );
                }
                if !link && !eligible {
                    assert_eq!(
                        to_compact_string(deep),
                        to_compact_string(expected.analysis().unwrap())
                    );
                }
            }
        }
    }
}
#[test]
fn project_same_line_dual_view() {
    let rules = r#"schema_version = 0
[[sink]]
callee = { import = "./db", name = "publish" }
action = "publish"
resource = "arg:0"
"#;
    let src =
        r#"import {publish} from "./db"; function f(d){publish(d); api.publish(d); publish(d);}"#;
    let both = format!("{rules}{}", TS.trim_start_matches(EMPTY));
    let r = analyze(Some(&both), &[("a.ts", src), ("b.ts", src)]);
    assert_eq!(r.analysis().unwrap().obligations.len(), 4);
    assert_eq!(r.syntax_sinks().len(), 6);
    assert_eq!(
        (r.coverage().sink_sites, r.coverage().unanalyzed_sink_sites),
        (6, 6)
    );
    assert_eq!(r.coverage().functions, 2);
    let mut keys = std::collections::BTreeSet::new();
    for hit in r.syntax_sinks() {
        let o = &hit.0;
        assert!(keys.insert((o.at.path(), o.start, o.end)));
        let call = &src[o.start as usize..o.end as usize];
        let legacy = o.legacy_site.as_ref().unwrap();
        assert_eq!(legacy.function().repo_path(), o.at.path());
        assert_eq!(
            legacy.kind() == veryn_core::id::SiteKind::Sink,
            call == "publish(d)"
        );
    }
}

#[test]
fn project_skips_and_rejected_bytes() {
    use veryn_core::snapshot::{ReadErrorKind, SkipReason, project::UnreadReason};
    let grammar = GrammarId::new("typescript").unwrap();
    let mut entries = project(None, &[("ok.ts", "publish(d);")]).entries().clone();
    entries.insert(
        CapturedPath::from_bytes(b"raw.ts"),
        ProjectEntry::Captured(SourceFile::new(grammar.clone(), b"\xff".as_slice())),
    );
    for (name, reason) in [
        ("big.ts", UnreadReason::TooLarge),
        (
            "socket.ts",
            UnreadReason::ReadError(ReadErrorKind::NotRegularFile),
        ),
    ] {
        entries.insert(
            CapturedPath::from_bytes(name.as_bytes()),
            ProjectEntry::Unread {
                grammar: grammar.clone(),
                reason,
            },
        );
    }
    let s = ProjectSnapshot::new(Some(source(EMPTY)), entries, Default::default()).unwrap();
    let r = analyze_project(&s).unwrap();
    let c = r.coverage();
    assert_eq!(c.files.len(), 4);
    assert_eq!(c.files[0].causes, ["too_large"].into());
    assert!(c.files[1].enumeration_complete);
    assert_eq!(c.files[2].causes, ["SkippedFile"].into());
    assert_eq!(c.files[3].causes, ["read_error:not_regular_file"].into());
    assert!(!c.enumeration_complete && c.lower_bound);
    assert_eq!(
        r.analysis()
            .unwrap()
            .coverage
            .skipped_files
            .iter()
            .map(|s| s.reason)
            .collect::<Vec<_>>(),
        [
            SkipReason::TooLarge,
            SkipReason::NonUtf8,
            SkipReason::ReadError(ReadErrorKind::NotRegularFile)
        ]
    );
}

fn mixed_case(ext: &str) -> String {
    ext.chars()
        .enumerate()
        .map(|(i, c)| {
            if i % 2 == 0 {
                c.to_ascii_uppercase()
            } else {
                c.to_ascii_lowercase()
            }
        })
        .collect()
}

#[test]
fn registry_suffixes_are_never_silently_dropped() {
    use veryn_core::snapshot::SkipReason;
    use veryn_lang::universal::{Grammar, REGISTRY, SourceKind, classify};

    let hosts: [(&str, &str); 4] = [
        ("host.ts", "export function f() { return 1; }\n"),
        ("host.py", "def f():\n    return 1\n"),
        ("host.js", "function f() { return 1; }\n"),
        ("host.tsx", "export function f() { return 1; }\n"),
    ];

    let mut variants = Vec::new();
    for &grammar in REGISTRY {
        for &ext in grammar.extensions() {
            variants.push((grammar, ext.to_owned()));
            let upper = ext.to_ascii_uppercase();
            if upper != ext {
                variants.push((grammar, upper));
            }
            let mixed = mixed_case(ext);
            if mixed != ext && mixed != ext.to_ascii_uppercase() {
                variants.push((grammar, mixed));
            }
        }
    }
    // Special C/C++ names follow the registry: .c/.h -> c, .C/.H -> cpp.
    assert_eq!(classify(&path("probe.c")), SourceKind::Grammar(Grammar::C));
    assert_eq!(classify(&path("probe.h")), SourceKind::Grammar(Grammar::C));
    assert_eq!(
        classify(&path("probe.C")),
        SourceKind::Grammar(Grammar::Cpp)
    );
    assert_eq!(
        classify(&path("probe.H")),
        SourceKind::Grammar(Grammar::Cpp)
    );

    for (host_name, host_src) in hosts {
        for (expected_grammar, suffix) in &variants {
            let probe = format!("probe.{suffix}");
            let probe_path = path(&probe);
            let actual_grammar = match classify(&probe_path) {
                SourceKind::Grammar(g) => g,
                other => panic!("expected grammar for {probe}, got {other:?}"),
            };
            if matches!(suffix.as_str(), "C" | "H") {
                assert_eq!(actual_grammar, Grammar::Cpp, "{probe}");
            } else {
                assert_eq!(actual_grammar, *expected_grammar, "{probe}");
            }

            let r = analyze(Some(EMPTY), &[(host_name, host_src), (&probe, "")]);
            let deep = r.analysis().expect("analysis report");
            let in_deep_files = deep.coverage.files.iter().any(|p| p.as_str() == probe);
            let in_shared = r.shared().contains_key(&probe_path);
            let skipped = deep
                .coverage
                .skipped_files
                .iter()
                .find(|s| s.path.as_str() == probe);

            if matches!(suffix.as_str(), "ts" | "mts" | "cts") {
                assert!(
                    in_deep_files && skipped.is_none(),
                    "host={host_name} probe={probe} should be deeply analyzed on TS route"
                );
            } else {
                if host_name == "host.ts" {
                    assert!(
                        !r.legacy_output_eligible(),
                        "host=host.ts probe={probe} must not be eligible for analysis/0 output"
                    );
                }
                assert!(
                    skipped.is_some(),
                    "host={host_name} probe={probe} (grammar={}) must be skipped on TS route",
                    actual_grammar.id()
                );
                assert_eq!(
                    skipped.unwrap().reason,
                    SkipReason::UnsupportedLanguage,
                    "host={host_name} probe={probe}"
                );
                if matches!(
                    actual_grammar,
                    Grammar::Javascript | Grammar::Python | Grammar::Tsx
                ) {
                    assert!(
                        in_shared,
                        "host={host_name} probe={probe} should take shared route"
                    );
                } else {
                    assert!(
                        !in_shared && !in_deep_files,
                        "host={host_name} probe={probe} has no deep route and must stay skipped"
                    );
                }
            }
        }
    }

    // Extra recognized suffixes not in the registry keep UnsupportedLanguage.
    for ext in ["vue", "svelte", "astro", "sql"] {
        let probe = format!("probe.{ext}");
        let r = analyze(
            Some(EMPTY),
            &[("host.ts", "export const x = 1;\n"), (&probe, "")],
        );
        let skips = &r.analysis().unwrap().coverage.skipped_files;
        assert_eq!(skips.len(), 1, "{probe}");
        assert_eq!(skips[0].path.as_str(), probe);
        assert_eq!(skips[0].reason, SkipReason::UnsupportedLanguage);
    }

    // Declaration files keep their present answers.
    for ext in [".d.ts", ".d.mts", ".d.cts"] {
        let probe = format!("types{ext}");
        let r = analyze(
            Some(EMPTY),
            &[("host.ts", "export const x = 1;\n"), (&probe, "")],
        );
        assert!(r.legacy_output_eligible(), "{probe}");
        let skips = &r.analysis().unwrap().coverage.skipped_files;
        assert_eq!(skips.len(), 1, "{probe}");
        assert_eq!(skips[0].reason, SkipReason::DeclarationFile);
    }
    for ext in [".D.ts", ".D.mts", ".D.cts"] {
        let probe = format!("types{ext}");
        let r = analyze(
            Some(EMPTY),
            &[("host.ts", "export const x = 1;\n"), (&probe, "")],
        );
        assert!(!r.legacy_output_eligible(), "{probe}");
        let row = r
            .coverage()
            .files
            .iter()
            .find(|f| f.path.as_str() == probe)
            .unwrap();
        assert!(row.causes.contains("StrictSourceUnavailable"), "{probe}");
    }
}

/// Deep analysis compares a TypeScript suffix exactly, while the registry folds its case.
/// A file that only the registry claims has no findings, so the run must not be complete.
#[test]
fn project_typescript_suffix_case_is_incomplete() {
    const RULES: &str = r#"schema_version = 0
[[entrypoint]]
match = { file = "src/ok.ts", export = "run" }
principal = "param:0"
[[guard]]
callee = { import = "authlib", name = "admin" }
kind = "throws"
establishes = { pred = "Admin", args = ["arg:0", "arg:1"] }
[[implies]]
from = "Admin(p,r)"
to = "Allowed(p,'update',r)"
[[sink]]
callee = { import = "store", name = "save" }
action = "update"
resource = "arg:0"
"#;
    const CAUSE: &str = "StrictSourceUnavailable";
    let code = |check: &str| {
        format!(
            "import {{ admin }} from \"authlib\";\nimport {{ save }} from \"store\";\nexport async function run(user, row) {{\n{check}  await save(row);\n}}\n"
        )
    };
    let (checked, unchecked) = (code("  admin(user, row);\n"), code(""));
    let ok = ("src/ok.ts", checked.as_str());
    let with = |policy, name: &str, text: &str| analyze(policy, &[ok, (name, text)]);
    fn row<'r>(r: &'r ProjectReport, name: &str) -> &'r veryn_core::report::project::FileRow {
        let files = &r.coverage().files;
        files.iter().find(|f| f.path.as_str() == name).unwrap()
    }
    fn typescript(r: &ProjectReport) -> bool {
        let languages = &r.coverage().languages;
        let row = languages.iter().find(|l| l.language == "typescript");
        row.unwrap().enumeration_complete
    }

    // `.ts` is a whole file name here, which has no suffix for deep analysis.
    for name in ["src/b.TS", "src/b.Ts", "src/b.MTS", "src/b.CTS", "src/.ts"] {
        let r = with(Some(RULES), name, &unchecked);
        let file = row(&r, name);
        assert_eq!(
            (file.status, file.causes.clone(), file.enumeration_complete),
            ("partial", [CAUSE].into(), false),
            "{name}"
        );
        assert!(!typescript(&r), "{name}");
        assert!(!r.coverage().enumeration_complete, "{name}");
        // The other file keeps its answer.
        assert!(row(&r, "src/ok.ts").enumeration_complete, "{name}");
        assert_eq!(r.analysis().unwrap().obligations.len(), 1, "{name}");
        assert!(!r.legacy_output_eligible(), "{name}");
    }

    // Every suffix that deep analysis reads.
    for suffix in cold::EXTENSIONS {
        let name = format!("src/b.{suffix}");
        let r = with(Some(RULES), &name, &unchecked);
        let file = row(&r, &name);
        assert_eq!(
            (file.status, file.causes.clone(), file.enumeration_complete),
            ("indexed", [].into(), true),
            "{name}"
        );
        assert!(
            typescript(&r) && r.coverage().enumeration_complete,
            "{name}"
        );
        assert_eq!(r.analysis().unwrap().obligations.len(), 2, "{name}");
        // Without rules for deep analysis no lowercase file goes there either.
        let r = with(Some(TS), &name, &unchecked);
        assert!(r.analysis().is_none(), "{name}");
        assert!(!row(&r, &name).causes.contains(CAUSE), "{name}");
    }

    // The other deep languages are read in every case.
    for name in ["src/a.TSX", "src/a.JS", "src/a.Jsx", "src/a.PY"] {
        let r = with(Some(RULES), name, "");
        assert!(!row(&r, name).causes.contains(CAUSE), "{name}");
    }

    // Another gap of the file stays beside the new cause.
    let r = with(Some(RULES), "src/b.TS", "const x = ;\n");
    let causes = &row(&r, "src/b.TS").causes;
    assert!(causes.contains(CAUSE), "{causes:?}");
    assert!(causes.contains("ParseError"), "{causes:?}");

    // A run without a policy is never complete, and it does not fail.
    let r = with(None, "src/b.TS", &unchecked);
    assert!(!r.coverage().enumeration_complete);
}
