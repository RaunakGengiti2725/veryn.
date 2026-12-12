#[path = "universal_mixed/registry.rs"]
mod registry;

use std::{collections::BTreeSet, fs, path::Path};
use veryn_core::id::{RepoPath, SemanticKey, SiteKey, SiteKind};
use veryn_lang::universal::{
    Grammar, Location, SourceKind, SyntaxIndex, classify, index, index_batch,
};

const ROOT: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../fixtures/universal/mixed"
);

struct Case {
    file: &'static str,
    lang: &'static str,
    source: &'static str,
    owner: &'static str,
    // These lines delimit the definition, excluding any enclosing class.
    lines: (usize, usize),
    calls: [Expected; 2],
}

struct Expected {
    line: usize,
    start: usize,
    column: usize,
    name: &'static str,
    text: &'static str,
}

const fn direct(line: usize, start: usize, name: &'static str, text: &'static str) -> Expected {
    Expected {
        line,
        start,
        column: start,
        name,
        text,
    }
}

macro_rules! workflow {
    ($file:literal, $lang:literal, $owner:literal, $lines:expr, $calls:expr) => {
        Case {
            file: $file,
            lang: $lang,
            source: include_str!(concat!("../../../fixtures/universal/mixed/", $file)),
            owner: $owner,
            lines: $lines,
            calls: $calls,
        }
    };
}

const MIXED: &[Case] = &[
    workflow!(
        "workflow.ts",
        "typescript",
        "review",
        (1, 5),
        [
            Expected {
                line: 2,
                start: 15,
                column: 22,
                name: "checkDraft",
                text: "editor.checkDraft(user, draft)"
            },
            Expected {
                line: 3,
                start: 3,
                column: 10,
                name: "publishDraft",
                text: "editor.publishDraft(draft)"
            },
        ]
    ),
    workflow!("workflow.py", "python", "review", (1, 4), pair(3, 5)),
    workflow!("workflow.go", "go", "review", (3, 7), pair(5, 5)),
    workflow!("Workflow.java", "java", "review", (2, 6), pair(4, 9)),
    workflow!(
        "workflow.php",
        "php",
        "review",
        (2, 6),
        [
            direct(4, 5, "checkDraft", "checkDraft($user, $draft)"),
            direct(5, 5, "publishDraft", "publishDraft($draft)"),
        ]
    ),
    workflow!("workflow.rb", "ruby", "review", (1, 5), pair(3, 3)),
    workflow!(
        "Workflow.cs",
        "csharp",
        "Review",
        (2, 6),
        [
            direct(4, 9, "CheckDraft", "CheckDraft(user, draft)"),
            direct(5, 9, "PublishDraft", "PublishDraft(draft)"),
        ]
    ),
];

const fn pair(line: usize, start: usize) -> [Expected; 2] {
    [
        direct(line, start, "checkDraft", "checkDraft(user, draft)"),
        direct(line + 1, start, "publishDraft", "publishDraft(draft)"),
    ]
}

impl Case {
    fn input(&self) -> (Grammar, RepoPath, &[u8]) {
        let path = RepoPath::new(self.file).unwrap();
        let SourceKind::Grammar(grammar) = classify(&path) else {
            panic!("Unrecognized fixture: {}", self.file);
        };
        assert_eq!(grammar.id(), self.lang);
        (grammar, path, self.source.as_bytes())
    }

    fn single(&self) -> SyntaxIndex {
        let (grammar, path, bytes) = self.input();
        index(grammar, &path, bytes).unwrap()
    }

    fn matches(&self, source: &str, result: &SyntaxIndex) -> bool {
        let (grammar, path, _) = self.input();
        let owner = SemanticKey::new(path.clone(), self.owner, 0).unwrap();
        let [definition] = result.definitions.as_slice() else {
            return false;
        };
        let lines: Vec<_> = source.lines().collect();
        let at = |line: usize, column: usize| Location {
            line,
            column,
            offset: lines[..line - 1].iter().map(|s| s.len() + 1).sum::<usize>() + column - 1,
        };
        let (first, last) = self.lines;
        if lines.len() < last {
            return false;
        }
        let header = lines[first - 1];
        let Some(name_at) = header.find(self.owner) else {
            return false;
        };
        let start = at(first, header.len() - header.trim_start().len() + 1).offset;
        let end = at(last, lines[last - 1].len() + 1).offset;
        result.complete
            && result.diagnostics.is_empty()
            && result.grammar == grammar
            && result.module == SemanticKey::new(path, "<module>", 0).unwrap()
            && definition.key == owner
            && definition.location == at(first, name_at + 1)
            && definition.span == (start..end)
            && result.calls.len() == 2
            && result
                .calls
                .iter()
                .zip(&self.calls)
                .all(|(call, expected)| {
                    let location = at(expected.line, expected.column);
                    let start = at(expected.line, expected.start).offset;
                    call.location == location
                        && call.name.as_deref() == Some(expected.name)
                        && call.key == SiteKey::new(owner.clone(), SiteKind::Call, expected.name, 0)
                        && call.span == (start..start + expected.text.len())
                        && source.get(call.span.clone()) == Some(expected.text)
                        && source.get(location.offset..location.offset + expected.name.len())
                            == Some(expected.name)
                })
    }
}

fn inventory() -> BTreeSet<String> {
    fs::read_dir(ROOT)
        .unwrap()
        .map(|entry| {
            let entry = entry.unwrap();
            assert!(entry.file_type().unwrap().is_file());
            entry.file_name().into_string().unwrap()
        })
        .collect()
}

fn expected_files() -> BTreeSet<String> {
    MIXED
        .iter()
        .map(|case| case.file)
        .chain(["workflow.unknown", "policy.toml"])
        .map(String::from)
        .collect()
}

fn policy() -> toml::Table {
    fs::read_to_string(Path::new(ROOT).join("policy.toml"))
        .unwrap()
        .parse()
        .unwrap()
}

fn valid_policy(data: &toml::Table) -> bool {
    if data.len() != 3 || data.get("schema_version").and_then(toml::Value::as_integer) != Some(0) {
        return false;
    }
    ["guard", "sink"].into_iter().enumerate().all(|(i, key)| {
        let Some(rows) = data.get(key).and_then(toml::Value::as_array) else {
            return false;
        };
        rows.len() == MIXED.len() && MIXED.iter().all(|case| {
            let module = if case.lang == "typescript" {
                ", module = 'documents'"
            } else {
                ""
            };
            let body = if key == "guard" {
                "kind = 'throws'\nestablishes = {pred = 'DraftChecked', args = ['arg:0', 'arg:1']}"
            } else {
                "action = 'publish'\nresource = 'arg:0'"
            };
            let row = format!(
                "callee = {{lang = '{}', name = '{}'{module}}}\n{body}",
                case.lang, case.calls[i].name
            );
            rows.contains(&toml::Value::Table(row.parse().unwrap()))
        })
    })
}

#[test]
fn mixed_exact_inventory() {
    assert_eq!(inventory(), expected_files());
    assert!(valid_policy(&policy()));
    assert_eq!(MIXED.len(), 7);
    assert_eq!(
        MIXED
            .iter()
            .map(|case| case.lang)
            .collect::<BTreeSet<_>>()
            .len(),
        7
    );
}

#[test]
fn mixed_terminal_positions() {
    for case in MIXED {
        let result = case.single();
        assert!(
            case.matches(case.source, &result),
            "{}: {result:?}",
            case.file
        );
        for call in result.calls {
            assert_eq!(
                call.qualifier.as_deref(),
                (case.lang == "typescript").then_some("editor")
            );
        }
    }
}

#[test]
fn mixed_lookalikes_and_unknown() {
    for case in MIXED {
        let sink = &case.calls[1];
        assert_eq!(case.source.matches(sink.name).count(), 2);
        let result = case.single();
        assert!(case.matches(case.source, &result));
    }
    let file = "workflow.unknown";
    assert!(
        fs::read_to_string(Path::new(ROOT).join(file))
            .unwrap()
            .contains("publishDraft(draft)")
    );
    assert_eq!(
        classify(&RepoPath::new(file).unwrap()),
        SourceKind::Unsupported(Some("unknown".into()))
    );
}

fn check_batches(cases: Vec<&Case>) {
    let mut owners = BTreeSet::new();
    let mut sites = BTreeSet::new();
    let mut inputs = Vec::new();
    for case in &cases {
        let result = case.single();
        assert!(
            case.matches(case.source, &result),
            "{}: {result:?}",
            case.file
        );
        assert!(owners.insert(result.definitions[0].key.clone()));
        for call in &result.calls {
            assert!(sites.insert(call.key.clone()));
        }
        inputs.push((case.input(), result));
    }
    assert_eq!((owners.len(), sites.len()), (cases.len(), cases.len() * 2));
    for order in 0..3 {
        if order == 1 {
            inputs.reverse();
        } else if order == 2 {
            inputs.reverse();
            inputs.rotate_left(1);
        }
        let batch: Vec<_> = inputs.iter().map(|((g, p, s), _)| (*g, p, *s)).collect();
        let results = index_batch(&batch);
        assert_eq!(results.len(), inputs.len());
        for (actual, (_, expected)) in results.iter().zip(&inputs) {
            assert_eq!(actual.as_ref(), Ok(expected));
        }
    }
}

#[test]
fn mixed_batch_permutations() {
    check_batches(MIXED.iter().collect());
}

#[test]
fn mixed_reject_drift() {
    let original = policy();
    assert!(valid_policy(&original));
    for key in ["guard", "sink"] {
        let mut copy = original.clone();
        let rows = copy.get_mut(key).unwrap().as_array_mut().unwrap();
        rows[1] = rows[0].clone();
        assert!(!valid_policy(&copy));
        let mut copy = original.clone();
        copy.get_mut(key).unwrap().as_array_mut().unwrap().pop();
        assert!(!valid_policy(&copy));
        for (field, replacement) in [("lang", "javascript"), ("name", "checkdraft")] {
            let mut copy = original.clone();
            copy.get_mut(key).unwrap()[0]["callee"][field] = replacement.into();
            assert!(!valid_policy(&copy));
        }
    }
    let mut files = inventory();
    assert_eq!(files, expected_files());
    files.insert("extra.ts".into());
    assert_ne!(files, expected_files());

    let case = &MIXED[0];
    let (grammar, path, _) = case.input();
    let control = case.single();
    assert!(case.matches(case.source, &control));
    let mut swapped = control.clone();
    swapped.grammar = Grammar::Javascript;
    assert!(!case.matches(case.source, &swapped));
    let mut shifted = control;
    shifted.calls[0].location.column -= 1;
    assert!(!case.matches(case.source, &shifted));
    for (replacement, count) in [
        ("editor.PublishDraft(draft)", 2),
        ("editor.publishDraft(draft); editor.publishDraft(draft)", 3),
        ("// editor.publishDraft(draft)", 1),
    ] {
        let source = case.source.replace(case.calls[1].text, replacement);
        let result = index(grammar, &path, source.as_bytes()).unwrap();
        assert!(result.complete);
        assert_eq!(result.calls.len(), count);
        assert!(!case.matches(&source, &result));
    }
}
