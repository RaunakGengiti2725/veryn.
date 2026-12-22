//! The conformance cases through the real binary. The harness of `veryn-verify` calls the shared
//! analysis itself; a user runs `veryn analyze`. This test measures how far the two agree.

use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    process::Command,
    thread,
};

#[allow(dead_code)]
#[path = "readme_matrix/command_line.rs"]
mod command_line;
#[allow(dead_code)]
#[path = "../../veryn-verify/tests/conformance/policy.rs"]
mod policy;

use command_line::{LANGUAGES, SCENARIOS};

const BEGIN: &str = "<!-- veryn:command-line:begin -->\n";
const END: &str = "<!-- veryn:command-line:end -->";
const PROOF: &str = "EstablishedUnderModel";

type Row = BTreeMap<String, String>;

fn corpus() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/conformance")
}

/// The `key = value` lines of each `[[table]]`. Strings lose their quotes, other values stay text.
fn rows(text: &str, table: &str) -> Vec<Row> {
    let row = |part: &str| {
        part.lines()
            .filter_map(|line| line.split_once(" = "))
            .map(|(key, value)| (key.to_owned(), value.trim_matches('"').to_owned()))
            .collect()
    };
    text.split(&format!("[[{table}]]\n"))
        .skip(1)
        .map(row)
        .collect()
}

/// The expected answer of each scenario, as the GCC format writes it.
fn expected() -> BTreeMap<String, String> {
    let text = fs::read_to_string(corpus().join("scenarios.toml")).unwrap();
    let all: BTreeMap<_, _> = rows(&text, "scenario")
        .iter()
        .map(|row| {
            let class = &row["expected"];
            let causes = row["causes"].replace(['[', ']', '"', ' '], "");
            let answer = if class == "Unknown" {
                format!("Unknown({causes})")
            } else {
                class.clone()
            };
            (row["id"].clone(), answer)
        })
        .collect();
    assert_eq!(all.len(), SCENARIOS);
    all
}

/// The harness policy with a second guard and sink that name the language and the module. The
/// SQL sink names a method, so it stays as it is.
fn with_language(rules: &str, grammar: &str) -> String {
    let mut out = rules.to_owned();
    for block in rules.split("[[").skip(1) {
        let Some(at) = block.find("callee = { import = ") else {
            continue;
        };
        let line = block[at..].lines().next().unwrap();
        if line.contains("method = ") || !(block.starts_with("guard") || block.starts_with("sink"))
        {
            continue;
        }
        let named = line.replace("import = ", &format!("lang = \"{grammar}\", module = "));
        out.push_str(&format!("[[{}", block.replace(line, &named)));
    }
    out
}

/// [`run`] for a case of the corpus.
fn analyze(grammar: &str, case: &Row) -> (Vec<String>, Vec<String>) {
    let source = fs::read_to_string(corpus().join(grammar).join(&case["source"])).unwrap();
    run(grammar, case, &source)
}

/// The answer at the bound terminal, and every established place of the report.
fn run(grammar: &str, case: &Row, source: &str) -> (Vec<String>, Vec<String>) {
    let modules = match grammar {
        "python" => &policy::PYTHON,
        "javascript" => &policy::JAVASCRIPT,
        "java" => &policy::JAVA,
        _ => &policy::TYPESCRIPT,
    };
    let loads = case.contains_key("loader_symbol");
    let file = &case["source"];
    let rules = policy::text(modules, file, &case["entry"], &case["policy"], loads).unwrap();
    let root = std::env::temp_dir().join(format!(
        "veryn-conformance-cli-{}-{grammar}-{}",
        std::process::id(),
        case["id"]
    ));
    fs::create_dir_all(&root).unwrap();
    fs::write(root.join("policy.toml"), with_language(&rules, grammar)).unwrap();
    fs::write(root.join(file), source).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_veryn"))
        .args(["analyze", root.to_str().unwrap()])
        .args(["--coverage", "--format", "gcc", "--threads", "1"])
        .output()
        .unwrap();
    let _ = fs::remove_dir_all(&root);
    assert!(out.status.success(), "{grammar} {case:?}: {out:?}");
    let text = String::from_utf8(out.stdout).unwrap();
    // Only an obligation has an id. `file:line:column: severity: veryn ANSWER id=...`
    let answers: Vec<(&str, &str)> = text
        .lines()
        .filter_map(|line| {
            let (at, rest) = line.split_once(": ")?;
            let answer = rest.split_once(": veryn ")?.1.split_once(" id=")?.0;
            Some((at, answer))
        })
        .collect();
    let site = format!("{file}:{}:{}", case["line"], case["call_column"]);
    let here = answers.iter().filter(|(at, _)| *at == site);
    let proofs = answers.iter().filter(|(_, answer)| *answer == PROOF);
    (
        here.map(|(_, answer)| (*answer).to_owned()).collect(),
        proofs.map(|(at, _)| (*at).to_owned()).collect(),
    )
}

/// All cases of one grammar in the order of its bindings, four programs at once.
fn measured(grammar: &str) -> BTreeMap<String, (Vec<String>, Vec<String>)> {
    let text = fs::read_to_string(corpus().join(grammar).join("bindings.toml")).unwrap();
    let cases = rows(&text, "case");
    assert_eq!(cases.len(), SCENARIOS, "{grammar}");
    thread::scope(|scope| {
        let parts: Vec<_> = cases
            .chunks(SCENARIOS.div_ceil(4))
            .map(|part| {
                scope.spawn(move || {
                    part.iter()
                        .map(|case| (case["id"].clone(), analyze(grammar, case)))
                        .collect::<Vec<_>>()
                })
            })
            .collect();
        parts
            .into_iter()
            .flat_map(|part| part.join().unwrap())
            .collect()
    })
}

#[test]
fn the_command_line_answers_as_both_readmes_say() {
    let expected = expected();
    for language in &LANGUAGES {
        let grammar = language.grammar;
        let mut differ = Vec::new();
        for (id, (answers, proofs)) in measured(grammar) {
            let want = &expected[&id];
            // A wrong example is established nowhere in its file, not only not at its terminal.
            assert!(
                want == PROOF || proofs.is_empty(),
                "{grammar} {id}: {proofs:?}"
            );
            let [answer] = answers.as_slice() else {
                panic!("{grammar} {id}: one answer at the terminal, not {answers:?}");
            };
            if answer != want {
                differ.push((id, answer.clone()));
            }
        }
        let table: Vec<_> = language
            .differ
            .iter()
            .map(|(id, answer)| ((*id).to_owned(), (*answer).to_owned()))
            .collect();
        assert_eq!(differ, table, "{grammar}");
    }
}

/// The text says that seven wrong examples are Unknown where the harness has a finding.
#[test]
fn seven_wrong_examples_are_unknown_on_the_command_line() {
    let expected = expected();
    for language in &LANGUAGES {
        let missed = language.differ.iter().filter(|(id, answer)| {
            assert_ne!(*answer, PROOF, "{id}");
            expected[*id] == "StaticCandidate" && answer.starts_with("Unknown(")
        });
        let want = if language.grammar == "typescript" {
            0
        } else {
            7
        };
        assert_eq!(missed.count(), want, "{}", language.grammar);
    }
}

#[test]
fn java_has_no_answer_on_the_command_line() {
    for (id, (answers, proofs)) in measured("java") {
        assert!(answers.is_empty() && proofs.is_empty(), "{id}: {answers:?}");
    }
}

#[test]
fn the_conformance_readme_holds_the_measured_table() {
    let text = fs::read_to_string(corpus().join("README.md")).unwrap();
    let (_, rest) = text.split_once(BEGIN).expect("begin marker");
    let (table, _) = rest.split_once(END).expect("end marker");
    assert_eq!(table, command_line::table());
}

/// The cases load the row that they check, except `stable_loop` and `loop_rebound`. A row that the caller passes as a parameter is not
/// established, with the check or without it: other code may have changed it before.
#[test]
fn a_row_of_the_caller_is_not_established() {
    for language in &LANGUAGES {
        let grammar = language.grammar;
        let (file, head, check, end) = match grammar {
            "python" => (
                "cases.py",
                "from docflow.auth import require_publisher\nfrom docflow.store import publish\n\n\n\
                 def straight(user, doc):\n",
                "    require_publisher(user, doc)\n",
                "    publish(doc)\n",
            ),
            _ => (
                match grammar {
                    "javascript" => "cases.js",
                    "tsx" => "cases.tsx",
                    _ => "cases.ts",
                },
                "import { requirePublisher } from \"./auth\";\nimport { publish } from \"./store\";\n\n\
                 export function straight(user, doc) {\n",
                "  requirePublisher(user, doc);\n",
                "  publish(doc);\n}\n",
            ),
        };
        let head = match grammar {
            "javascript" => head
                .replace("./auth", "./auth.js")
                .replace("./store", "./store.js"),
            _ => head.to_owned(),
        };
        for (id, check) in [("parameter", check), ("unchecked", "")] {
            let source = format!("{head}{check}{end}");
            let line = source
                .lines()
                .position(|l| l.trim_start().starts_with("publish("))
                .unwrap();
            let column = if grammar == "python" { "5" } else { "3" };
            let case = [
                ("id", id),
                ("source", file),
                ("entry", "straight"),
                ("policy", "docflow.publish"),
                ("line", &(line + 1).to_string()),
                ("call_column", column),
            ]
            .map(|(key, value)| (key.to_owned(), value.to_owned()));
            let (answers, proofs) = run(grammar, &Row::from(case), &source);
            assert_eq!(answers.len(), 1, "{grammar} {id}: {answers:?}");
            if id == "parameter" {
                assert_eq!(answers, ["Unknown(UnboundResource)"], "{grammar}");
            }
            assert!(proofs.is_empty(), "{grammar} {id}: {proofs:?}");
        }
    }
}
