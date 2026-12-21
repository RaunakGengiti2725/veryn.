use veryn_core::{
    canon::to_pretty_document,
    evidence::UnknownCause::{
        InterproceduralNotSupported, UnsupportedConstruct, UnsupportedResolution,
    },
    id::RepoPath,
    snapshot::{
        CapturedPath, PolicySource, ProjectEntry, ProjectSnapshot, SourceFile, SourceRoute,
    },
    task::TaskState,
};
use veryn_lang::universal::Grammar::{self, *};
use veryn_verify::cold::{self, Promotion};

#[path = "support/fixed_version.rs"]
mod fixed_version;
use fixed_version::fixed_version;

const LANGS: [Grammar; 5] = [Scala, C, Cpp, Lua, Dart];

fn file(g: Grammar) -> String {
    format!("src/demo.{}", g.extensions()[0])
}
fn program(g: Grammar) -> String {
    if g == Bash {
        return "function guarded { check $u $x; sink $x; }\nfunction plain { sink $x; }\nfunction branch { if test $u; then check $u $x; fi; sink $x; }\n".into();
    }
    let mut src = String::new();
    for (name, prefix) in [
        ("guarded", "check(u,x); "),
        ("plain", ""),
        (
            "branch",
            match g {
                Swift => "if u { check(u,x) }; ",
                Elixir => "if u do check(u,x) end; ",
                Lua => "if u then check(u,x) end ",
                _ => "if (u) check(u,x); ",
            },
        ),
    ] {
        let body = format!("{prefix}sink(x)");
        src += &match g {
            Swift => format!("func {name}(_ u: Bool, _ x: Int) {{ {body} }}\n"),
            Scala => format!("def {name}(u: Boolean,x: Int) = {{ {body} }}\n"),
            C | Cpp => format!("void {name}(int u,int x) {{ {body}; }}\n"),
            Elixir => format!("def {name}(u,x) do {body} end\n"),
            Lua => format!("function {name}(u,x) {body} end\n"),
            Dart => format!("void {name}(bool u,int x) {{ {body}; }}\n"),
            _ => unreachable!(),
        };
    }
    src
}
const ALL: [Grammar; 7] = [Scala, C, Cpp, Lua, Dart, Elixir, Bash];
fn project(langs: &[Grammar]) -> ProjectSnapshot {
    let mut policy = String::from("schema_version = 0\n");
    let entries = langs
        .iter()
        .copied()
        .map(|g| {
            let filename = file(g);
            let Some(SourceRoute::Grammar(id)) =
                cold::classify_project_path(&RepoPath::new(&filename).unwrap())
            else {
                panic!("{filename}")
            };
            policy += &format!(
                r#"[[entrypoint]]
match = {{ file = "{filename}", export = "guarded" }}
principal = "param:0"
[[sink]]
callee = {{ lang = "{}", name = "sink" }}
action = "update"
resource = "arg:0"
"#,
                g.id()
            );
            (
                CapturedPath::from_bytes(filename.as_bytes()),
                ProjectEntry::Captured(SourceFile::new(id, program(g).as_bytes())),
            )
        })
        .collect();
    ProjectSnapshot::new(
        Some(PolicySource::new(
            RepoPath::new("policy.toml").unwrap(),
            policy,
        )),
        entries,
        Default::default(),
    )
    .unwrap()
}
#[test]
fn wave2_unpromoted_project_unchanged() {
    let base = to_pretty_document(&cold::analyze_project(&project(&LANGS)).unwrap());
    let base = fixed_version(&base, 1);
    assert!(!base.contains("\"shared\""));
    assert_eq!(
        blake3::hash(base.as_bytes()).to_hex().as_str(),
        "a09bfbdcd3beec5e0282eb303fcb639eebe49c1b2c36d47d5f1aa5d66475d663"
    );
    // Every file without an analyzer is listed. The list and the digest that
    // covers it are the only parts of the report that this listing changes.
    let rows = ["c", "cc", "dart", "lua", "scala"].map(|ext| {
        format!(
            "        {{\n          \"path\": \"src/demo.{ext}\",\n          \"reason\": \"unsupported_language\"\n        }}"
        )
    });
    let listed = format!("\"skipped_files\": [\n{}\n      ]", rows.join(",\n"));
    let digest = "b3:2404f6b2dc4638c01248775c23a1f87d6c9c282d0ce5da2f363e2382bd6edec5";
    assert_eq!(base.matches(&listed).count(), 1);
    assert_eq!(base.matches(digest).count(), 1);
    let unlisted = base.replace(&listed, "\"skipped_files\": []").replace(
        digest,
        "b3:011d2b75a52c0ae9fab6ee4fd84db591095cda341d50fd551b62e7a70afe4ffa",
    );
    assert_eq!(
        blake3::hash(unlisted.as_bytes()).to_hex().as_str(),
        "888e82dd19533b1e6f373b216f5aaea4818fc1e0ad09c55b454f77fa179ee056"
    );
}
#[test]
fn wave2_sink_is_not_silent() {
    assert_promoted(&ALL);
}
fn assert_promoted(langs: &[Grammar]) {
    let result =
        cold::analyze_project_promoted(&project(langs), &Promotion::explicit(langs)).unwrap();
    for &g in langs {
        let f = &result.shared()[&RepoPath::new(&file(g)).unwrap()];
        assert_eq!(f.failure, None);
        assert!(f.report.as_ref().unwrap().obligations.is_empty());
        assert_eq!(f.grammar, g.id());
        if g == Swift {
            let src = program(g);
            for site in &f.unmatched {
                let o = &site.observation;
                assert!(o.legacy_site.is_none());
                assert_eq!(&src[o.start as usize..o.end as usize], "sink(x)");
            }
        }
        let mut sites = f
            .unmatched
            .iter()
            .map(|u| {
                (
                    u.observation.at.line().get(),
                    u.observation.callee.as_str(),
                    u.observation.owner.qualified_symbol(),
                    u.causes.clone(),
                )
            })
            .collect::<Vec<_>>();
        sites.sort();
        assert_eq!(
            sites,
            [
                (1, "sink", "guarded", vec![UnsupportedResolution]),
                (2, "sink", "plain", vec![UnsupportedResolution]),
                (3, "sink", "branch", vec![UnsupportedResolution])
            ],
            "{g:?}"
        );
    }
}

#[test]
fn wave2_never_proves() {
    assert_direct(&ALL);
}
#[test]
fn swift_syntax_only_never_proves() {
    assert_direct(&[Swift]);
    assert_promoted(&[Swift]);
}
fn assert_direct(langs: &[Grammar]) {
    use veryn_core::snapshot::Snapshot;
    use veryn_verify::{bind, policy};
    for &g in langs {
        let rules = format!(
            r#"schema_version = 0
[[entrypoint]]
match = {{ file = "{}", export = "guarded" }}
principal = "param:0"
[[sink]]
callee = {{ import = "db", name = "sink" }}
action = "update"
resource = "arg:0"
[[guard]]
callee = {{ import = "auth", name = "check" }}
kind = "throws"
establishes = {{ pred = "CanUpdate", args = ["arg:0", "arg:1"] }}
[[implies]]
from = "CanUpdate(p,r)"
to = "Allowed(p,'update',r)"
"#,
            file(g)
        );
        let snapshot = Snapshot::new(
            Default::default(),
            Default::default(),
            Default::default(),
            PolicySource::new(RepoPath::new("policy.toml").unwrap(), rules.clone()),
        );
        let inputs = cold::analyze(&snapshot).unwrap().inputs;
        let r = bind::shared::report(
            g,
            &RepoPath::new(&file(g)).unwrap(),
            program(g).as_bytes(),
            &policy::parse(&rules).unwrap(),
            inputs,
        )
        .unwrap();
        let mut lines = Vec::new();
        for o in &r.obligations {
            assert_eq!(o.task.obligation.site.callee_hint(), "sink");
            assert_eq!(
                o.task.state,
                TaskState::Unknown(vec![InterproceduralNotSupported, UnsupportedConstruct]),
                "{g:?}"
            );
            lines.push(o.at.line().get());
        }
        lines.sort_unstable();
        assert_eq!(lines, [1, 2, 3], "{g:?}");
    }
}
