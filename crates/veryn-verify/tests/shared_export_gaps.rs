//! Exact diagnostic ownership and byte coordinates for inert module snippets.
use std::collections::BTreeSet;
use veryn_core::{
    evidence::UnknownCause::{
        self, DynamicCall, InterproceduralNotSupported, UnsupportedConstruct as Construct,
        UnsupportedResolution as Resolution,
    },
    id::RepoPath,
    report::Report,
    snapshot::{FileEntry, Language, PolicySource, Snapshot},
    task::{ResolvedClass, TaskState},
};
use veryn_lang::universal::Grammar::{self, Python, Tsx, Typescript};
use veryn_verify::{bind::shared, cold, policy};

#[path = "support/fixed_version.rs"]
mod fixed_version;
use fixed_version::fixed_version;

// The row is loaded, on the line of the header, so that every row here differs from a proof
// only by the gap that it is about.
const TS: &str = "import { requirePublisher } from \"./auth\";\nimport { load, publish } from \"./store\";\nexport async function straight(user,id){ const doc = await load(id);\n  requirePublisher(user,doc);\n  publish(doc);\n}\n";
const PY: &str = "from docflow.auth import require_publisher\nfrom docflow.store import load, publish\nasync def straight(user, id):\n    doc = await load(id)\n    require_publisher(user, doc)\n    publish(doc)\n";
const MODULE: &str = "<module>";
const ENTRY: &str = "straight";
const PROVED: TaskState = TaskState::Resolved(ResolvedClass::EstablishedUnderModel);
type Record<'a> = (&'a str, UnknownCause, u32, u32);
const TS_BASE: Record<'static> = (MODULE, Construct, 3, 8);
const PY_MODULE: Record<'static> = (MODULE, Construct, 1, 1);
const CLAUSE: Record<'static> = (MODULE, Construct, 7, 1);

enum Rules {
    Export,
    Symbol,
    Mixed,
}

fn run(grammar: Grammar, source: &str) -> Report {
    run_with(grammar, source, Rules::Export)
}

fn run_with(grammar: Grammar, source: &str, mode: Rules) -> Report {
    let (file, language) = match grammar {
        Python => ("a.py", Language::Python),
        Typescript => ("a.ts", Language::TypeScript),
        Tsx => ("a.tsx", Language::TypeScript),
        _ => unreachable!(),
    };
    let (auth, guard, store) = if grammar == Python {
        ("docflow.auth", "require_publisher", "docflow.store")
    } else {
        ("./auth", "requirePublisher", "./store")
    };
    let mut rules = format!(
        r#"schema_version = 0
[[entrypoint]]
match = {{ file = "{file}", export = "straight" }}
principal = "param:0"
[[guard]]
callee = {{ import = "{auth}", name = "{guard}" }}
kind = "throws"
establishes = {{ pred = "CanPublish", args = ["arg:0", "arg:1"] }}
[[implies]]
from = "CanPublish(p,r)"
to = "Allowed(p,'publish',r)"
[[loader]]
callee = {{ import = "{store}", name = "load" }}
returns_row = {{ table = "docs", key_arg = 0 }}
[[sink]]
callee = {{ import = "{store}", name = "publish" }}
action = "publish"
resource = "arg:0"
"#
    );
    if source.contains(" g(") {
        rules += &format!(
            r#"[[entrypoint]]
match = {{ file = "{file}", export = "g" }}
principal = "param:0"
"#
        );
    }
    if matches!(mode, Rules::Symbol | Rules::Mixed) {
        rules = rules.replace(r#"export = "straight""#, r#"symbol = "a""#);
        if matches!(mode, Rules::Mixed) {
            let name = if grammar == Python { "a" } else { ENTRY };
            rules += &format!(
                r#"[[entrypoint]]
match = {{ file = "{file}", export = "{name}" }}
principal = "param:0"
"#
            );
        }
    }
    let path = RepoPath::new(file).unwrap();
    let snapshot = |files| {
        Snapshot::new(
            files,
            Default::default(),
            Default::default(),
            PolicySource::new(RepoPath::new("policy.toml").unwrap(), rules.as_str()),
        )
    };
    let mut inputs = cold::analyze(&snapshot(Default::default())).unwrap().inputs;
    inputs.snapshot = *snapshot([(path.clone(), FileEntry::new(source, language))].into()).digest();
    shared::report(
        grammar,
        &path,
        source.as_bytes(),
        &policy::parse(&rules).unwrap(),
        inputs,
    )
    .unwrap()
}

fn check(report: &Report, states: &[(&str, TaskState)], records: &[Record<'_>]) {
    assert_eq!(report.obligations.len(), states.len());
    for (name, state) in states {
        let mut found = report
            .obligations
            .iter()
            .filter(|f| f.task.obligation.site.function().qualified_symbol() == *name);
        assert_eq!(&found.next().expect(name).task.state, state, "{name}");
        assert!(found.next().is_none());
    }
    let observed: BTreeSet<_> = report
        .unknowns
        .iter()
        .map(|u| {
            let at = u.at.as_ref().expect("located diagnostic");
            let owner = u.function.as_ref().expect("diagnostic owner");
            assert_eq!(at.path(), &u.path);
            assert_eq!(owner.repo_path(), &u.path);
            (
                owner.qualified_symbol(),
                u.cause,
                at.line().get(),
                at.column().get(),
            )
        })
        .collect();
    assert_eq!(observed, records.iter().copied().collect());
    assert_eq!(report.unknowns.len(), records.len());
}

fn unknown(cause: UnknownCause) -> TaskState {
    TaskState::Unknown(vec![cause])
}

#[test]
fn export_gap_jsx_const_names_its_cause() {
    let report = run(
        Tsx,
        &format!("{TS}export const draftBanner = <p className=\"x\">draft</p>;\n"),
    );
    // SH-TAINT B: the JSX element nodes under a module-scope declaration
    // map as values, so the declaration makes no lexical gap, the export
    // table stays complete and `straight` proves. Only the base record is
    // left (formerly six `<module>` records at 7:28..53 and Unknown).
    check(&report, &[(ENTRY, PROVED)], &[TS_BASE]);
}

#[test]
fn export_gap_python_branch_assignment_names_its_cause() {
    let source = format!("{PY}def g(c,a,b):\n    if c:\n        target = a\n");
    // SH-TAINT B: a conditional assignment inside `g` is a gap owned by
    // `g` (reach Owner), so its record names `g`, the export table stays
    // complete and `straight` proves (formerly `<module>` and Unknown).
    let first = ("g", Construct, 9, 9);
    check(&run(Python, &source), &[(ENTRY, PROVED)], &[first]);
    check(
        &run(Python, &format!("{source}    else:\n        target = b\n")),
        &[(ENTRY, PROVED)],
        // Rule 5 stops `g` at its first gap, so the second arm's assignment
        // (11:9) is not reported separately.
        &[first],
    );
}

#[test]
fn export_gap_computed_call_names_its_cause() {
    // A computed call inside a function body is owned by that function: `g`
    // names DynamicCall at the call, no `<module>` record sits inside its
    // body, and `straight` still proves.
    for (g, source, line, column, base) in [
        (
            Typescript,
            format!(
                "{TS}export function g(user,doc,checks,kind){{\n  checks[kind](user,doc);\n  publish(doc);\n}}\n"
            ),
            8,
            3,
            vec![TS_BASE],
        ),
        (
            Python,
            format!(
                "{PY}def g(user,doc,checks,kind):\n    checks[kind](user,doc)\n    publish(doc)\n"
            ),
            8,
            5,
            vec![],
        ),
    ] {
        let mut records = base;
        records.push(("g", DynamicCall, line, column));
        check(
            &run(g, &source),
            &[(ENTRY, PROVED), ("g", unknown(DynamicCall))],
            &records,
        );
    }
    // Paired negative: a module-level computed call still taints every
    // function, with located module records.
    let module =
        format!("{TS}import {{ checks }} from \"./hooks\";\nchecks[\"publisher\"](null, null);\n");
    check(
        &run(Typescript, &module),
        &[(ENTRY, unknown(Construct))],
        &[
            TS_BASE,
            (MODULE, Construct, 8, 1),
            (MODULE, Construct, 8, 7),
            (MODULE, Construct, 8, 19),
            (ENTRY, Construct, 3, 60),
        ],
    );
}

#[test]
fn export_gap_written_export_never_proves() {
    for (g, source, base, line) in [
        (Typescript, format!("{TS}straight = other;\n"), TS_BASE, 7),
        (Python, format!("{PY}straight = other\n"), PY_MODULE, 7),
    ] {
        let report = run(g, &source);
        for f in &report.obligations {
            assert_ne!(
                f.task.state, PROVED,
                "written export {g:?} must never be EstablishedUnderModel"
            );
        }
        check(
            &report,
            &[(ENTRY, unknown(Resolution))],
            &[base, (MODULE, Resolution, line, 1)],
        );
    }
}

#[test]
fn export_gap_dynamic_namespace_names_its_cause() {
    check(
        &run(Typescript, &format!("{TS}module.exports.x = 1;\n")),
        &[(ENTRY, unknown(Construct))],
        &[
            TS_BASE,
            (ENTRY, Construct, 3, 60),
            (MODULE, Construct, 7, 1),
        ],
    );
    check(
        &run(Python, &format!("{PY}globals()[\"x\"] = 1\n")),
        &[(ENTRY, unknown(Construct))],
        &[
            PY_MODULE,
            (ENTRY, Construct, 4, 17),
            (MODULE, Construct, 7, 1),
            (MODULE, Construct, 7, 10),
            (MODULE, Construct, 7, 14),
        ],
    );
}

#[test]
fn export_gap_dynamic_only_names_its_cause() {
    check(
        &run(Typescript, &format!("{TS}module;\n")),
        &[(ENTRY, unknown(Resolution))],
        &[TS_BASE, (MODULE, Resolution, 7, 1)],
    );
    check(
        &run(Python, &format!("{PY}globals\n")),
        &[(ENTRY, TaskState::Unknown(vec![Construct, Resolution]))],
        &[
            PY_MODULE,
            (ENTRY, Construct, 4, 17),
            (MODULE, Resolution, 7, 1),
        ],
    );
}

#[test]
fn export_gap_alias_and_forward() {
    let base = TS.replace("export async function straight", "async function a");
    check(
        &run(
            Typescript,
            &format!("{base}export {{ a as straight }};\na = other;\n"),
        ),
        &[("a", unknown(Resolution))],
        &[CLAUSE, (MODULE, Resolution, 8, 1)],
    );
    check(
        &run(
            Typescript,
            &format!("{base}export {{ straight }} from \"./other\";\n"),
        ),
        &[("a", unknown(InterproceduralNotSupported))],
        &[CLAUSE, (MODULE, Resolution, 7, 1)],
    );
    check(
        &run(Python, &format!("{PY}straight = other\n")),
        &[(ENTRY, unknown(Resolution))],
        &[PY_MODULE, (MODULE, Resolution, 7, 1)],
    );
}

#[test]
fn export_gap_controls_prove() {
    for (grammar, base, records) in [
        (Tsx, TS, &[TS_BASE][..]),
        (Typescript, TS, &[TS_BASE][..]),
        (Python, PY, &[][..]),
    ] {
        check(
            &run(grammar, &format!("{base}\n")),
            &[(ENTRY, PROVED)],
            records,
        );
    }
    for blanks in ["\n", "\n\n\n"] {
        check(
            &run(Python, &format!("{PY}def g(c,a,b):\n    pass\n{blanks}")),
            &[(ENTRY, PROVED)],
            &[],
        );
    }
    for (grammar, source, records) in [
        (
            Typescript,
            format!("{TS}export function g(user,doc,checks,kind){{\n\n  publish(doc);\n}}\n"),
            &[TS_BASE][..],
        ),
        (
            Python,
            format!("{PY}def g(user,doc,checks,kind):\n\n    publish(doc)\n"),
            &[][..],
        ),
    ] {
        check(
            &run(grammar, &source),
            &[
                (ENTRY, PROVED),
                ("g", TaskState::Resolved(ResolvedClass::StaticCandidate)),
            ],
            records,
        );
    }
    let base = TS.replace("export async function straight", "async function a");
    for blank in ["", "\n"] {
        check(
            &run(
                Typescript,
                &format!("{base}export {{ a as straight }};\n{blank}"),
            ),
            &[("a", PROVED)],
            &[CLAUSE],
        );
    }
}

#[test]
fn export_gap_beside_valid_role_keeps_its_verdict() {
    use veryn_core::canon::to_compact_string;
    let base = TS.replace("export async function straight", "async function a");
    for (grammar, source, record, line, pins) in [
        (
            Typescript,
            format!("{base}export {{ a as straight }};\na = other;\n"),
            CLAUSE,
            8,
            [
                (
                    "b3:008ef6b1f1baf0080fe3169c0747fba407bdf0492d05ccfa78bf76407549b7c8",
                    "32ba66a14fe333a4871ef5c5dc8af601038db97129370d8ccf3a4476ac730c6b",
                ),
                (
                    "b3:4db27a26aa093f8b84dd71f7bd5e550599fc037125c096cc2df9f29c882aa712",
                    "90077ffdb679c204825a26ad09f2df9746478bed9d25f7004bc7ffbb06bfe744",
                ),
            ],
        ),
        (
            Python,
            format!("{}a = other\n", PY.replace("straight", "a")),
            PY_MODULE,
            7,
            [
                (
                    "b3:268857e8319fbf61bc0d74fbd6ae2c7ef1783e54265cc529b487d986b5011121",
                    "bf950e86d6b798943a9290d0bdff97daeb3ef670f76c90f4e7868cdce08f165b",
                ),
                (
                    "b3:abd313a1c6608d83dd3c2f775630b7ad6d2079bc9a7a479d4837d4730a9e34a5",
                    "55a5cce10020c99771613697f30582942ae531d943f8d60854792c4d0ab05f46",
                ),
            ],
        ),
    ] {
        let symbol = run_with(grammar, &source, Rules::Symbol);
        let mut mixed = run_with(grammar, &source, Rules::Mixed);
        check(&symbol, &[("a", PROVED)], &[record]);
        check(
            &mixed,
            &[("a", PROVED)],
            &[record, (MODULE, Resolution, line, 1)],
        );
        // The policy affects input digests. Compare evidence independently of those IDs.
        let evidence = |report: &Report| {
            report.obligations[0]
                .task
                .ledger
                .evidence_log()
                .map(|e| {
                    let b = e.body();
                    (
                        b.unknown_causes.clone(),
                        b.witness_extent.clone(),
                        b.witness_trace.clone(),
                        b.path_witness.clone(),
                    )
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(evidence(&symbol), evidence(&mixed));
        // Each compact report must match its own baseline after removing the one new record.
        mixed.unknowns.retain(|u| u.cause != Resolution);
        for (report, (version, digest)) in [&symbol, &mixed].into_iter().zip(pins) {
            assert_eq!(report.inputs.policy_version.to_string(), version);
            assert_eq!(
                blake3::hash(fixed_version(&to_compact_string(report), 1).as_bytes()).to_string(),
                digest
            );
        }
    }
}
