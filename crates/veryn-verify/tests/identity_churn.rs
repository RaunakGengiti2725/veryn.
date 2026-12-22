//! Compare each route with itself, without consulting scenario expectations.
use std::{collections::BTreeMap, env, fmt::Write, fs, path::Path, sync::OnceLock};
use veryn_core::{
    id::RepoPath,
    report::{Finding, Report},
    snapshot::{FileEntry, Language, PolicySource, Snapshot},
};
use veryn_lang::universal::Grammar;
use veryn_verify::{bind::shared, cold};

#[allow(dead_code)]
#[path = "conformance/policy.rs"]
mod policy;

const ROOT: &str = "../../fixtures/conformance";
const REQUIRED: [&str; 4] = [
    "oxc/typescript",
    "tree-sitter/typescript",
    "tree-sitter/tsx",
    "tree-sitter/python",
];
const EDITS: [&str; 6] = ["E1", "E2", "E3", "E4a", "E4b", "E5"];

struct Case {
    file: String,
    entry: String,
    model: String,
    loads: bool,
    text: String,
    base: Report,
}

struct Lane {
    name: String,
    scenario_count: usize,
    cases: Vec<Case>,
    results: [OnceLock<Counts>; 6],
}

#[derive(Default)]
struct Counts {
    cases: usize,
    obligations: usize,
    churned: usize,
    verdict_changes: usize,
}

fn analyze(
    lane: &str,
    file: &str,
    (model, loads): (&str, bool),
    text: &str,
    entry: &str,
) -> Report {
    let python = lane == "tree-sitter/python";
    let modules = if python {
        &policy::PYTHON
    } else {
        &policy::TYPESCRIPT
    };
    let rules = policy::text(modules, file, entry, model, loads).unwrap();
    assert!(rules.contains(&format!("export = \"{entry}\"")));
    let path = RepoPath::new(file).unwrap();
    let language = if python {
        Language::Python
    } else {
        Language::TypeScript
    };
    let source = PolicySource::new(RepoPath::new("policy.toml").unwrap(), rules.clone());
    let snapshot = Snapshot::new(
        [(path.clone(), FileEntry::new(text, language))].into(),
        Default::default(),
        Default::default(),
        source.clone(),
    );
    let grammar = match lane {
        "oxc/typescript" => return cold::analyze(&snapshot).unwrap(),
        "tree-sitter/typescript" => Grammar::Typescript,
        "tree-sitter/tsx" => Grammar::Tsx,
        "tree-sitter/python" => Grammar::Python,
        _ => unreachable!(),
    };
    // Match the shared runner: obtain the configuration without parsing this file as TS.
    let config = Snapshot::new(
        Default::default(),
        Default::default(),
        Default::default(),
        source,
    );
    let mut inputs = cold::analyze(&config).unwrap().inputs;
    inputs.snapshot = *snapshot.digest();
    shared::report(
        grammar,
        &path,
        text.as_bytes(),
        &veryn_verify::policy::parse(&rules).unwrap(),
        inputs,
    )
    .unwrap()
}

fn lanes() -> &'static [Lane] {
    static LANES: OnceLock<Vec<Lane>> = OnceLock::new();
    LANES.get_or_init(|| {
        let root = Path::new(ROOT);
        let matrix = fs::read_to_string(root.join("matrix.tsv")).unwrap();
        let mut rows = BTreeMap::<&str, (bool, Vec<&str>)>::new();
        for line in matrix.lines().skip(1) {
            if let [lane, scenario, state, _] = line.split('\t').collect::<Vec<_>>()[..] {
                let (active, scenarios) = rows.entry(lane).or_default();
                *active |= state != "NotRun";
                scenarios.push(scenario);
            }
        }
        rows.into_iter()
            .filter_map(|(name, (active, mut scenarios))| {
                if !active {
                    return None;
                }
                let mut cases = Vec::new();
                if REQUIRED.contains(&name) {
                    let dir = root.join(name.split_once('/').unwrap().1);
                    let bindings = fs::read_to_string(dir.join("bindings.toml"))
                        .unwrap()
                        .parse::<toml::Table>()
                        .unwrap();
                    let mut ids = Vec::new();
                    for row in bindings["case"].as_array().unwrap() {
                        let field = |key: &str| row[key].as_str().unwrap().to_owned();
                        ids.push(field("id"));
                        let file = field("source");
                        let entry = field("entry");
                        let model = field("policy");
                        let loads = row.get("loader_symbol").is_some();
                        let text = fs::read_to_string(dir.join(&file)).unwrap();
                        let base = analyze(name, &file, (&model, loads), &text, &entry);
                        cases.push(Case {
                            file,
                            entry,
                            model,
                            loads,
                            text,
                            base,
                        });
                    }
                    ids.sort();
                    scenarios.sort();
                    assert_eq!(ids, scenarios, "{name}: bindings must cover the matrix");
                }
                Some(Lane {
                    name: name.into(),
                    scenario_count: scenarios.len(),
                    cases,
                    results: Default::default(),
                })
            })
            .collect()
    })
}

fn rename(text: &str, entry: &str, new: &str) -> String {
    let boundary = |c: char| !(c.is_alphanumeric() || matches!(c, '_' | '$'));
    let mut result = String::new();
    for token in text.split_inclusive(boundary) {
        let word = token.trim_end_matches(boundary);
        result.push_str(if word == entry { new } else { word });
        result.push_str(&token[word.len()..]);
    }
    result
}

impl Case {
    fn edited(&self, lane: &str, edit: &str) -> Report {
        let (comment, pad, header, awaited, end, local, terminator) =
            if lane == "tree-sitter/python" {
                (
                    "#",
                    "def veryn_churn_pad():\n    pass\n",
                    "def",
                    "async def",
                    ':',
                    "    ",
                    "",
                )
            } else {
                (
                    "//",
                    "function veryn_churn_pad() {}\n",
                    "export function",
                    "export async function",
                    '{',
                    "  const ",
                    ";",
                )
            };
        let text = &self.text;
        let entry = &self.entry;
        let new = format!("{entry}_churned");
        let src = match edit {
            "E1" => format!("{comment} one\n\n{comment} two\n{text}"),
            "E2" => format!("{pad}{text}"),
            "E3" => format!("{text}\n{pad}"),
            "E4a" | "E4b" => {
                // An awaited loader body is an async function.
                let prefixes = [format!("{header} {entry}("), format!("{awaited} {entry}(")];
                let line = text
                    .lines()
                    .find(|l| prefixes.iter().any(|p| l.starts_with(p.as_str())))
                    .unwrap();
                assert!(line.ends_with(end), "{lane} {entry}: unsupported header");
                text.replacen(
                    line,
                    &format!("{line}\n{local}veryn_churn_{} = 1{terminator}", &edit[2..]),
                    1,
                )
            }
            "E5" => rename(text, entry, &new),
            _ => unreachable!(),
        };
        assert_ne!(&src, text, "{lane} {entry} {edit}: empty edit");
        analyze(
            lane,
            &self.file,
            (&self.model, self.loads),
            &src,
            if edit == "E5" { &new } else { entry },
        )
    }
}

fn same_location(a: &Finding, b: &Finding) -> bool {
    a.at == b.at && a.task.obligation.stable_requirement == b.task.obligation.stable_requirement
}

fn sorted(report: &Report) -> Vec<&Finding> {
    let mut findings: Vec<_> = report.obligations.iter().collect();
    findings.sort_by_key(|f| f.task.id);
    findings
}

fn measure(lane: &Lane, index: usize) -> &Counts {
    lane.results[index].get_or_init(|| {
        let edit = EDITS[index];
        let mut counts = Counts::default();
        for case in &lane.cases {
            let context = format!("{} {} {edit}", lane.name, case.entry);
            let edited = case.edited(&lane.name, edit);
            let before = sorted(&case.base);
            let mut after = sorted(&edited);
            assert_eq!(before.len(), after.len(), "{context}: obligation count");
            if matches!(edit, "E2" | "E3") {
                assert_eq!(
                    edited.functions.len(),
                    case.base.functions.len() + 1,
                    "{context}: pad"
                );
            }
            if edit == "E5" {
                for report in [&before, &after] {
                    for (i, f) in report.iter().enumerate() {
                        assert!(
                            !report[..i].iter().any(|g| same_location(f, g)),
                            "{context}: ambiguous verdict key"
                        );
                    }
                }
                // The rename changes the sort key. Recover the original order by location.
                after.sort_by_key(|g| {
                    before
                        .iter()
                        .position(|f| same_location(f, g))
                        .expect("missing rename match")
                });
            }
            counts.cases += 1;
            counts.obligations += before.len();
            for (f, g) in before.into_iter().zip(after) {
                let a = &f.task.obligation;
                let b = &g.task.obligation;
                if edit == "E1" {
                    assert_eq!(g.at.line().get(), f.at.line().get() + 3, "{context}: line");
                }
                if edit == "E5" && a.slice_root.qualified_symbol() == case.entry {
                    assert_eq!(
                        b.slice_root.qualified_symbol(),
                        format!("{}_churned", case.entry),
                        "{context}"
                    );
                    assert_eq!(
                        a.slice_root.repo_path(),
                        b.slice_root.repo_path(),
                        "{context}"
                    );
                    assert_eq!(
                        a.slice_root.disambiguator(),
                        b.slice_root.disambiguator(),
                        "{context}"
                    );
                    assert_ne!(a.site, b.site, "{context}");
                    assert_ne!(f.task.id, g.task.id, "{context}");
                    counts.churned += 1;
                } else {
                    assert_eq!(
                        (&a.slice_root, &a.site, f.task.id),
                        (&b.slice_root, &b.site, g.task.id),
                        "{context}"
                    );
                }
                counts.verdict_changes += usize::from(f.task.state != g.task.state);
                assert_eq!(counts.verdict_changes, 0, "{context}: verdict");
            }
        }
        assert_eq!(counts.cases, lane.scenario_count);
        assert!(counts.obligations > 0);
        if edit == "E5" {
            assert!(counts.churned > 0, "{}: no entry roots", lane.name);
        }
        counts
    })
}

fn check(indices: &[usize]) {
    for lane in lanes().iter().filter(|l| !l.cases.is_empty()) {
        for &i in indices {
            measure(lane, i);
        }
    }
}

#[test]
fn identity_churn_covers_every_active_lane() {
    for name in REQUIRED {
        assert!(
            lanes()
                .iter()
                .any(|l| l.name == name && !l.cases.is_empty()),
            "{name}"
        );
    }
    for lane in lanes() {
        if lane.cases.is_empty() {
            eprintln!("{}: NotMeasured(no edit-syntax entry)", lane.name);
        } else {
            assert_eq!(lane.scenario_count, lane.cases.len());
        }
    }
}

#[test]
fn identity_stable_under_comments_and_blank_lines() {
    check(&[0]);
}
#[test]
fn identity_stable_under_unrelated_function_added_or_reordered() {
    check(&[1, 2]);
}
#[test]
fn identity_stable_under_unrelated_local() {
    check(&[3, 4]);
}
#[test]
fn identity_churns_only_the_renamed_function() {
    check(&[5]);
}

#[test]
fn identity_churn_report() {
    let mut table = String::from(
        "| Lane | Edit | Cases | Obligations | Stable | Churned | Verdict changes | Exclusions |\n|---|---|---:|---:|---:|---:|---:|---|\n",
    );
    for lane in lanes() {
        for (i, edit) in EDITS.iter().enumerate() {
            if lane.cases.is_empty() {
                writeln!(
                    table,
                    "| {} | {edit} | - | - | - | - | - | NotMeasured(no edit-syntax entry) |",
                    lane.name
                )
                .unwrap();
            } else {
                let c = measure(lane, i);
                writeln!(
                    table,
                    "| {} | {edit} | {} | {} | {} | {} | {} | 0 |",
                    lane.name,
                    c.cases,
                    c.obligations,
                    c.obligations - c.churned,
                    c.churned,
                    c.verdict_changes
                )
                .unwrap();
            }
        }
    }
    eprintln!("{table}");
    if let Some(path) = env::var_os("VERYN_CHURN_REPORT") {
        fs::write(path, table).unwrap();
    }
}
