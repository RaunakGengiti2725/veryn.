//! The capture and policy boundaries of a mixed project.
use std::{
    fs,
    path::{Path, PathBuf},
    sync::Arc,
};
use veryn_core::{
    id::RepoPath,
    ir::Callee,
    snapshot::{
        CapturedPath, ProjectEntry, ProjectSnapshot, Route, UnsupportedLanguage,
        project::UnreadReason,
    },
};
use veryn_lang::universal::{Grammar, REGISTRY, index};
use veryn_store::capture::{self, ProjectOptions};
use veryn_verify::{
    cold::classify_project_path,
    perm::transfer::{CallClass, CallModel},
    policy::{self, PolicyError, SyntaxObservation, parse_project},
};

fn path(name: &str) -> RepoPath {
    RepoPath::new(name).unwrap()
}

fn directory(label: &str) -> PathBuf {
    for n in 0.. {
        let root = Path::new(env!("CARGO_TARGET_TMPDIR"))
            .join(format!("{label}-{}-{n}", std::process::id()));
        match fs::create_dir(&root) {
            Ok(()) => return root,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => panic!("{e}"),
        }
    }
    unreachable!()
}

fn capture(root: &Path, limit: u64) -> ProjectSnapshot {
    let mut options = ProjectOptions::new(Arc::new(classify_project_path));
    options.max_file_bytes = limit;
    capture::project(root, &path("policy.toml"), &options).unwrap()
}

fn entry<'a>(s: &'a ProjectSnapshot, name: &str) -> &'a ProjectEntry {
    &s.entries()[&CapturedPath::from_bytes(name.as_bytes())]
}

#[test]
fn registry_routes_through_capture() {
    let root = directory("routes");
    let mut sources = Vec::new();
    assert_eq!(REGISTRY.len(), 19);
    for &grammar in REGISTRY {
        for suffix in grammar.extensions() {
            let file = format!("source-{}.{suffix}", grammar.id());
            sources.push((file, grammar.id()));
        }
    }
    for (name, id) in [
        ("a.C", "cpp"),
        ("b.H", "cpp"),
        (".ts", "typescript"),
        ("a.CTS", "typescript"),
        ("b.JSX", "javascript"),
        ("c.TsX", "tsx"),
        ("d.d.tsx", "tsx"),
        ("e.PY", "python"),
    ] {
        sources.push((name.into(), id));
    }
    for (name, _) in &sources {
        fs::write(root.join(name), b"x").unwrap();
    }
    let declarations = ["x.d.cts", "y.D.MTS", ".D.TS"];
    let other = [
        "README.md",
        "package.json",
        "custom.JsOn",
        "hidden",
        ".secret",
        "large.ts",
    ];
    for name in declarations.into_iter().chain(other) {
        fs::write(root.join(name), b"large").unwrap();
    }
    for lang in UnsupportedLanguage::ALL {
        fs::write(
            root.join(format!("file.{}", lang.as_str().to_uppercase())),
            b"x",
        )
        .unwrap();
    }
    #[cfg(unix)]
    let _socket = {
        std::os::unix::fs::symlink("large.ts", root.join("link.py")).unwrap();
        std::os::unix::net::UnixListener::bind(root.join("socket.go")).unwrap()
    };
    let snapshot = capture(&root, 1);
    assert_eq!(
        snapshot.entries().len(),
        sources.len() + declarations.len() + other.len() + 4 + if cfg!(unix) { 2 } else { 0 }
    );
    assert_eq!(snapshot.files().count(), sources.len());
    for (name, id) in sources {
        let file = entry(&snapshot, &name).source().unwrap();
        assert_eq!(file.grammar().as_str(), id, "{name}");
        assert_eq!(file.bytes().as_ref(), b"x");
    }
    for name in declarations {
        assert_eq!(
            entry(&snapshot, name),
            &ProjectEntry::NotOpened(Route::Declaration)
        );
    }
    for lang in UnsupportedLanguage::ALL {
        let name = format!("file.{}", lang.as_str().to_uppercase());
        assert_eq!(
            entry(&snapshot, &name),
            &ProjectEntry::NotOpened(Route::UnsupportedLanguage(lang))
        );
    }
    for (name, suffix) in [
        ("custom.JsOn", Some("JsOn")),
        ("hidden", None),
        (".secret", Some("secret")),
    ] {
        assert_eq!(
            entry(&snapshot, name),
            &ProjectEntry::NotOpened(Route::Unknown {
                suffix: suffix.map(str::to_owned)
            })
        );
    }
    assert_eq!(snapshot.non_source().count(), 2);
    assert!(matches!(
        entry(&snapshot, "large.ts"),
        ProjectEntry::Unread {
            reason: UnreadReason::TooLarge,
            ..
        }
    ));
    #[cfg(unix)]
    {
        assert!(
            matches!(entry(&snapshot,"link.py"),ProjectEntry::Symlink(Route::Grammar(g)) if g.as_str()=="python")
        );
        assert!(matches!(
            entry(&snapshot, "socket.go"),
            ProjectEntry::Unread {
                reason: UnreadReason::ReadError(
                    veryn_core::snapshot::ReadErrorKind::NotRegularFile
                ),
                ..
            }
        ));
    }
}

const SCHEMA: &str = "schema_version = 0\n";
const CHECK: &str = r#"lang="typescript", name="checkDraft""#;
const IMPORT: &str = r#"import="documents", name="checkDraft""#;
const SAVE: &str = r#"lang="typescript", name="save""#;
fn guard(c: &str) -> String {
    format!(
        "\n[[guard]]\ncallee={{ {c} }}\nkind='throws'\nestablishes={{pred='Checked',args=['arg:0']}}\n"
    )
}
fn sink(c: &str) -> String {
    format!("\n[[sink]]\ncallee={{ {c} }}\naction='edit'\nresource='arg:0'\n")
}

#[test]
fn project_policy_presence() {
    let root = directory("presence");
    let absent = capture(&root, 1024);
    assert!(absent.policy().is_none());
    for text in [
        "",
        "  ",
        "bad =",
        "[[guard]]",
        "schema_version='0'",
        "schema_version=1",
    ] {
        fs::write(root.join("policy.toml"), text).unwrap();
        let s = capture(&root, 1024);
        assert!(
            s.policy()
                .map(|p| parse_project(p.text()))
                .transpose()
                .is_err()
        );
    }
    fs::write(
        root.join("policy.toml"),
        format!("{SCHEMA}{}", guard(CHECK)),
    )
    .unwrap();
    let loaded = capture(&root, 1024);
    let p = parse_project(loaded.policy().unwrap().text()).unwrap();
    assert_eq!(p.syntax_guards().len(), 1);
    assert!(p.legacy().guards().is_empty());
    assert!(absent.policy().is_none());
}

#[test]
fn syntax_callee_shape() {
    for g in REGISTRY {
        let c = format!("lang='{}',name='save'", g.id());
        let text = format!("{SCHEMA}{}", sink(&c));
        assert_eq!(
            parse_project(&text).unwrap().syntax_sinks()[0]
                .callee
                .grammar,
            *g
        );
        assert!(policy::parse(&text).is_err());
    }
    for (lang, name) in [
        ("ruby", "ready?"),
        ("ruby", "save!"),
        ("elixir", "ok?"),
        ("python", "保存"),
        ("typescript", "$save"),
        ("bash", "save-file"),
    ] {
        let c = format!("lang='{lang}',name='{name}'");
        assert_eq!(
            parse_project(&format!("{SCHEMA}{}", guard(&c)))
                .unwrap()
                .syntax_guards()[0]
                .callee
                .name,
            name
        );
    }
    for c in [
        "lang='go'",
        "module='pkg',name='x'",
        "lang='Go',name='x'",
        "lang='js',name='x'",
        "lang='go',name='x',import='pkg'",
        "lang='go',name='x',method='m'",
        "lang='go',name='x',other=1",
        "lang='go',name='x',module=' '",
        "lang='go',name='x',module=''",
        "lang='go',name='x',module=1",
        "lang='bash',name='*'",
        "lang='bash',name='$command'",
        "lang='python',name='fn '",
        "lang=1,name='x'",
        "lang='go',name=[]",
        "lang='go',name=''",
        "lang='go',name='  '",
        "lang='go',name='a.b'",
        "lang='go',name=' x'",
        "lang='go',name='save!'",
        "lang='go',name='x()'",
        "lang='python',name='123'",
    ] {
        for rule in [guard(c), sink(c)] {
            assert!(parse_project(&format!("{SCHEMA}{rule}")).is_err(), "{c}");
        }
    }
    for (section, body) in [
        ("non_guard", "pure=true"),
        ("loader", "returns_row={table='x',key_arg=0}"),
        (
            "sink",
            "sql_arg=0\nparams_arg=1\ndialect='postgres'\ntables.x={key='id',action_for={UPDATE='edit'}}",
        ),
    ] {
        let text = format!("{SCHEMA}[[{section}]]\ncallee={{ {IMPORT} }}\n{body}");
        parse_project(&text).unwrap();
        assert!(parse_project(&text.replace(IMPORT, CHECK)).is_err());
    }
    for rule in [guard(CHECK), sink(SAVE)] {
        assert!(parse_project(&format!("{SCHEMA}{}", rule.replace("arg:0", "ret"))).is_err());
        assert!(matches!(
            parse_project(&format!("{SCHEMA}{rule}arity=0")),
            Err(PolicyError::RoleOutOfRange { .. })
        ));
    }
}

#[test]
fn syntax_overlap() {
    for other in [
        CHECK.to_owned(),
        format!("{CHECK},module='a'"),
        format!("{CHECK},module='b'"),
    ] {
        let a = guard(&format!("{CHECK},module='a'"));
        for b in [guard(&other), sink(&other)] {
            let text = format!("{SCHEMA}{}{a}{b}", guard(IMPORT));
            assert!(
                matches!(parse_project(&text),Err(PolicyError::DuplicateRule{first,second} | PolicyError::OverlappingCallee{first,second,..}) if first=="guard[1]" && (second=="guard[2]"||second=="sink[0]"))
            );
        }
    }
    let text = format!(
        "{SCHEMA}{}{}{}",
        guard(CHECK),
        sink(&CHECK.replace("typescript", "tsx")),
        guard(IMPORT)
    );
    parse_project(&text).unwrap();
    let mismatch = text.replace(
        &guard(IMPORT),
        &guard(IMPORT).replace("arg:0", "arg:0','arg:1"),
    );
    assert!(
        matches!(parse_project(&mismatch), Err(PolicyError::ArityMismatch{at,..}) if at=="guard[1].establishes")
    );
    let duplicate = format!(
        "{SCHEMA}{}{}",
        sink(SAVE),
        sink(&format!("{SAVE},module='other'"))
    );
    assert!(matches!(
        parse_project(&duplicate),
        Err(PolicyError::DuplicateRule { .. })
    ));
}

#[test]
fn syntax_modules_are_hints() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/universal/mixed");
    let snapshot = capture(&root, 1024 * 1024);
    let p = parse_project(snapshot.policy().unwrap().text()).unwrap();
    assert_eq!((p.syntax_guards().len(), p.syntax_sinks().len()), (7, 7));
    assert_eq!(p.legacy(), &policy::parse(SCHEMA).unwrap());
    assert_eq!(snapshot.files().count(), 7);
    for (file, source) in snapshot.files() {
        let grammar = REGISTRY
            .iter()
            .copied()
            .find(|g| g.id() == source.grammar().as_str())
            .unwrap();
        let idx = index(grammar, &path(file.as_str()), source.bytes()).unwrap();
        assert!(idx.complete);
        let [guard, sink] = idx.calls.as_slice() else {
            panic!("{file:?}")
        };
        assert!(matches!(
            p.observe(grammar, guard),
            Some(SyntaxObservation::Guard(_))
        ));
        assert!(matches!(
            p.observe(grammar, sink),
            Some(SyntaxObservation::Sink(_))
        ));
    }
    let dynamic = index(
        Grammar::Typescript,
        &path("dynamic.ts"),
        b"editor[key](checkDraft)",
    )
    .unwrap();
    assert_eq!(dynamic.calls.len(), 1);
    assert!(dynamic.calls[0].name.is_none());
    assert!(p.observe(Grammar::Typescript, &dynamic.calls[0]).is_none());
    let bytes = entry(&snapshot, "workflow.ts").source().unwrap().bytes();
    let indexed = index(Grammar::Typescript, &path("workflow.ts"), bytes).unwrap();
    let [check, publish] = indexed.calls.as_slice() else {
        panic!()
    };
    assert_eq!(check.qualifier.as_deref(), Some("editor"));
    for (call, is_guard) in [(check, true), (publish, false)] {
        for qualifier in [None, Some("editor"), Some("documents")] {
            let mut call = call.clone();
            call.qualifier = qualifier.map(str::to_owned);
            let hit = p.observe(Grammar::Typescript, &call).unwrap();
            assert!(hit.scope_unverified());
            assert_eq!(matches!(hit, SyntaxObservation::Guard(_)), is_guard);
            assert!(p.observe(Grammar::Tsx, &call).is_none());
            call.name = call.name.map(|n| n.to_uppercase());
            assert!(p.observe(Grammar::Typescript, &call).is_none());
            call.name = None;
            assert!(p.observe(Grammar::Typescript, &call).is_none());
        }
    }
}

#[test]
fn syntax_version_separation() {
    let base = format!("{SCHEMA}{}", guard(IMPORT));
    let a = guard(&format!("{CHECK},module='documents'"));
    let b = guard(&CHECK.replace("typescript", "go"));
    let c = sink(SAVE);
    let d = sink(&SAVE.replace("typescript", "tsx"));
    let text = format!("{base}{a}{b}{c}{d}");
    let p = parse_project(&text).unwrap();
    let reordered = parse_project(&format!("{base}{d}{c}{b}{a}context=[]")).unwrap();
    assert_eq!(p, reordered);
    assert_eq!(p.canonical_document(), reordered.canonical_document());
    assert!(p.canonical_document().contains("\"syntax\""));
    assert_ne!(p.version(), p.legacy().version());
    let legacy = policy::parse(&base).unwrap();
    for changed in [
        a.replace("documents", "other"),
        a.replace(",module='documents'", ""),
        a.replace("typescript", "tsx"),
        a.replace("checkDraft", "CheckDraft"),
        a.replace("throws", "returns_bool"),
        a.replace("Checked", "Other"),
        a.replace("arg:0", "arg:1"),
        format!("{a}arity=2"),
        format!("{a}context=['x']"),
    ] {
        let q = parse_project(&text.replace(&a, &changed)).unwrap();
        assert_eq!(q.legacy(), &legacy);
        assert_ne!(p.canonical_document(), q.canonical_document());
        assert_ne!(p.version(), q.version());
    }
    for changed in [
        c.replace("save", "Save"),
        c.replace("edit", "read"),
        c.replace("arg:0", "arg:1"),
        format!("{c}arity=1"),
        format!("{c}context=['x']"),
    ] {
        let q = parse_project(&text.replace(&c, &changed)).unwrap();
        assert_eq!(q.legacy(), &legacy);
        assert_ne!(p.version(), q.version());
    }
}

#[test]
fn syntax_rules_never_reach_deep_model() {
    let neutral = format!(
        "{SCHEMA}{}{}",
        guard(&format!("{CHECK},module='documents'")),
        sink(&format!("{SAVE},module='documents'"))
    );
    let only = parse_project(&neutral).unwrap();
    let deep = format!(
        "{}{}",
        guard(IMPORT),
        sink(&IMPORT.replace("checkDraft", "save"))
    );
    let mixed = parse_project(&format!("{neutral}{deep}")).unwrap();
    let legacy = policy::parse(&format!("{SCHEMA}{deep}")).unwrap();
    for name in ["checkDraft", "save"] {
        let callee = Callee::Import {
            specifier: "documents".into(),
            imported_name: name.into(),
            member_path: vec![],
        };
        assert_eq!(
            CallModel::new(only.legacy()).classify(&callee),
            CallClass::Opaque
        );
        let class = CallModel::new(mixed.legacy()).classify(&callee);
        assert_eq!(class, CallModel::new(&legacy).classify(&callee));
        assert!(matches!(
            class,
            CallClass::Guard(_) | CallClass::Explicit(_)
        ));
    }
    assert_eq!(mixed.legacy(), &legacy);
    assert!(only.legacy().predicate("Checked").is_none());
    for tail in [
        "[[predicate]]\nname='Checked'\ninvalidated_by=['await']",
        "[[implies]]\nfrom='Checked(x)'\nto='Authenticated(x)'",
    ] {
        assert!(matches!(
            parse_project(&format!("{neutral}{tail}")),
            Err(PolicyError::UndefinedPredicate { .. })
        ));
        parse_project(&format!("{neutral}{deep}{tail}")).unwrap();
    }
}

#[test]
fn legacy_identity() {
    let fixture = include_str!("../../../fixtures/ts/f01_login_vs_admin/policy.toml");
    for text in [SCHEMA, fixture, &format!("{SCHEMA}{}", guard(IMPORT))] {
        let legacy = policy::parse(text).unwrap();
        let project = parse_project(text).unwrap();
        assert_eq!(project.legacy(), &legacy);
        assert_eq!(project.version(), legacy.version());
        assert_eq!(project.legacy().predicates(), legacy.predicates());
        assert_eq!(project.canonical_document(), legacy.canonical_document());
        assert!(project.syntax_guards().is_empty() && project.syntax_sinks().is_empty());
    }
}
