//! The paired soundness corpus (fixtures/soundness): its generated sources,
//! its catalog rules and its measured matrix.
//!
//! Every case is one conformance family body (context C0) with exactly one
//! context rule applied. The five corpus sources are generated from the
//! conformance TypeScript and TSX files by [`generate`]; a committed file that differs
//! from the generator output fails [`soundness_sources_are_generated`].

#[path = "conformance/bindings.rs"]
#[allow(dead_code, unused_imports)]
mod bindings;
#[path = "conformance/catalog.rs"]
#[allow(dead_code, unused_imports)]
mod catalog;
#[path = "conformance/mutations.rs"]
#[allow(dead_code, unused_imports)]
mod mutations;
#[path = "conformance/oxc.rs"]
#[allow(dead_code, unused_imports)]
mod oxc;
#[path = "conformance/policy.rs"]
#[allow(dead_code, unused_imports)]
mod policy;
#[path = "conformance/results.rs"]
#[allow(dead_code, unused_imports)]
mod results;
#[path = "conformance/shared.rs"]
#[allow(dead_code, unused_imports)]
mod shared;

#[path = "../benches/soundness/pipeline.rs"]
#[allow(dead_code, unused_imports)]
mod pipeline;
#[path = "../benches/soundness/score.rs"]
#[allow(dead_code, unused_imports)]
mod score;

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::sync::OnceLock;

use bindings::{Bindings, Case};
use catalog::{Catalog, Expected, Scenario};
use mutations::Corpus;
use results::{Outcome, State};
use veryn_core::evidence::EvidenceClass;

/// The conformance corpus, as the two route tests in `conformance/shared.rs`
/// expect from their including crate.
#[allow(dead_code)]
fn corpus_ok() -> (Corpus, Catalog, Vec<Bindings>) {
    let corpus = pipeline::load_corpus();
    let (catalog, bound) = pipeline::check(&corpus).expect("corpus ok");
    (corpus, catalog, bound)
}

/// Root of the paired soundness corpus.
const SOUNDNESS: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../fixtures/soundness");

/// Reviewed digest of fixtures/soundness/scenarios.toml (see `Catalog::digest`).
const S1_CATALOG_DIGEST: &str = "908841c8d2a00ff9d42e445a2909cd832994a9c44fc5eb8d8d9fb35dd8b60219";

const BLESS_SOURCES: &str = "VERYN_BLESS_SOUNDNESS";
const REGENERATE_SOURCES: &str = "VERYN_BLESS_SOUNDNESS=1 cargo test -p veryn-verify \
     --test soundness_corpus soundness_sources_are_generated, then rerun without the variable";

/// The generated corpus files, relative to [`SOUNDNESS`].
const GENERATED: [&str; 7] = [
    "javascript/cases.js",
    "javascript/bindings.toml",
    "scenarios.toml",
    "tsx/cases.tsx",
    "tsx/bindings.toml",
    "typescript/cases.ts",
    "typescript/bindings.toml",
];

/// Contexts of this batch, in output order.
const CONTEXTS: [usize; 9] = [0, 1, 2, 3, 4, 5, 6, 7, 8];

/// The sentence each context appends to its family's description.
fn context_sentence(k: usize) -> &'static str {
    match k {
        0 => "Context C0: the conformance body, unchanged.",
        1 => "Context C1: the whole body sits in a nested block.",
        2 => "Context C2: the whole body sits in a branch on an appended flag parameter.",
        3 => "Context C3: an early return on an appended skip parameter comes first.",
        4 => {
            "Context C4: the sink publishes a fresh alias of its resource, declared immediately before it."
        }
        5 => "Context C5: the sink sits in a loop over an appended channels parameter.",
        6 => "Context C6: the guard is called through its renamed import.",
        7 => {
            "Context C7: an early return on an appended skip parameter comes immediately before the sink."
        }
        8 => {
            "Context C8: an extra non-principal parameter is inserted directly after the principal."
        }
        _ => panic!("no context C{k} in this batch"),
    }
}

/// Families a context leaves out.
///
/// - C4 rewrites a `publish(<expr>);` sink, so the SQL and loader families
///   (fixed sink forms) and `distinct_join` (which already declares `target`)
///   are excluded.
/// - C5 excludes the loop families, and `straight`, whose C5 case would be
///   byte-equal to `stable_loop` C0.
/// - C6 excludes `imported_check` (already this body), `straight` (its C6 body
///   is `imported_check` C0), `dynamic_call` (no named guard call),
///   `shadowed_check` (it declares its own `requirePublisher`) and
///   `stable_loop`, whose C6 case would be byte-equal to `imported_check` C5.
fn excluded(family: &str, k: usize) -> bool {
    match k {
        4 => matches!(
            family,
            "sql_key"
                | "sql_wrong_key"
                | "sql_nonliteral"
                | "loader_equal"
                | "loader_other"
                | "distinct_join"
        ),
        5 => matches!(family, "stable_loop" | "loop_rebound" | "straight"),
        6 => matches!(
            family,
            "imported_check" | "straight" | "dynamic_call" | "shadowed_check" | "stable_loop"
        ),
        _ => false,
    }
}

/// The case a family control maps to in context `k`: the same family in the
/// same context, or, for a control that `k` excludes because it equals another
/// case, that byte-equal twin. `None` drops the control.
fn control_in(control: &str, k: usize) -> Option<String> {
    match (k, control) {
        (5, "straight") => Some("stable_loop_c0".to_owned()),
        (6, "straight") => Some("imported_check_c0".to_owned()),
        (6, "stable_loop") => Some("imported_check_c5".to_owned()),
        _ if excluded(control, k) => None,
        _ => Some(format!("{control}_c{k}")),
    }
}

/// The word each context adds to a signature or body; no family may already
/// use it.
fn added_words(k: usize) -> &'static [&'static str] {
    match k {
        5 => &["channels", "_channel"],
        7 => &["skip"],
        8 => &["note"],
        _ => &[],
    }
}

/// One family's C0 function in the conformance TypeScript source.
struct Family<'a> {
    id: &'a str,
    entry: &'a str,
    params: &'a str,
    /// Whether the C0 function is `async` (an awaited loader body).
    is_async: bool,
    body: Vec<&'a str>,
    /// Index of the sink line in `body`.
    sink: usize,
}

fn family<'a>(src: &'a str, case: &'a Case) -> Family<'a> {
    let lines: Vec<&str> = src.lines().collect();
    let sync = (format!("export function {}(", case.entry), "): void {");
    let awaited = (
        format!("export async function {}(", case.entry),
        "): Promise<void> {",
    );
    let mut defs: Vec<(usize, bool)> = Vec::new();
    for (i, line) in lines.iter().enumerate() {
        for ((head, tail), is_async) in [(&sync, false), (&awaited, true)] {
            if line.starts_with(head.as_str()) && line.ends_with(tail) {
                defs.push((i, is_async));
            }
        }
    }
    let [(def, is_async)] = defs[..] else {
        panic!("{}: {} definition lines", case.id, defs.len());
    };
    let (head, tail) = if is_async { &awaited } else { &sync };
    let params = &lines[def][head.len()..lines[def].len() - tail.len()];
    let body: Vec<&str> = lines[def + 1..]
        .iter()
        .take_while(|l| **l != "}")
        .copied()
        .collect();
    assert!(
        body.iter().all(|l| !l.is_empty()),
        "{}: empty body line",
        case.id
    );
    // `def` is zero-based, so the definition is line def + 1.
    let sink = case.line - (def + 1) - 1;
    assert!(sink < body.len(), "{}: sink outside the body", case.id);
    Family {
        id: &case.id,
        entry: &case.entry,
        params,
        is_async,
        body,
        sink,
    }
}

fn is_ident_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b == b'$'
}

/// Byte offsets of every whole-word occurrence of `word` in `line`.
fn word_hits(line: &str, word: &str) -> Vec<usize> {
    let bytes = line.as_bytes();
    line.match_indices(word)
        .map(|(at, _)| at)
        .filter(|&at| {
            let before = at == 0 || !is_ident_byte(bytes[at - 1]);
            let end = at + word.len();
            let after = end == bytes.len() || !is_ident_byte(bytes[end]);
            before && after
        })
        .collect()
}

fn rename_word(line: &str, from: &str, to: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut last = 0;
    for at in word_hits(line, from) {
        out.push_str(&line[last..at]);
        out.push_str(to);
        last = at + from.len();
    }
    out.push_str(&line[last..]);
    out
}

/// One generated case: its id, entry, context and full block (definition line,
/// body, closing brace), with the sink's index in the block.
struct Generated {
    id: String,
    family: String,
    k: usize,
    entry: String,
    block: Vec<String>,
    sink: usize,
}

fn apply(fam: &Family<'_>, k: usize) -> Generated {
    let mut params = fam.params.to_owned();
    let mut body: Vec<String> = fam.body.iter().map(|l| (*l).to_owned()).collect();
    let mut sink = fam.sink;
    if k >= 5 {
        assert!(
            params.starts_with("user: User, "),
            "{}: params {params:?} do not start with the principal",
            fam.id
        );
        assert!(
            body[sink].ends_with(';'),
            "{}: sink line {:?} is not one complete statement",
            fam.id,
            body[sink]
        );
        for word in added_words(k) {
            assert!(
                word_hits(&params, word).is_empty()
                    && body.iter().all(|l| word_hits(l, word).is_empty()),
                "{}: already uses {word}",
                fam.id
            );
        }
    }
    let nest = |body: Vec<String>, open: &str| -> Vec<String> {
        let mut out = vec![format!("  {open}")];
        out.extend(body.into_iter().map(|l| format!("  {l}")));
        out.push("  }".to_owned());
        out
    };
    match k {
        0 => {}
        1 => {
            body = nest(body, "{");
            sink += 1;
        }
        2 => {
            params.push_str(", flag: boolean");
            body = nest(body, "if (flag) {");
            sink += 1;
        }
        3 => {
            params.push_str(", skip: boolean");
            let mut out = vec![
                "  if (skip) {".to_owned(),
                "    return;".to_owned(),
                "  }".to_owned(),
            ];
            out.extend(body);
            body = out;
            sink += 3;
        }
        4 => {
            if fam.id == "alias" {
                body = body
                    .iter()
                    .map(|l| rename_word(l, "target", "first"))
                    .collect();
            } else {
                assert!(
                    body.iter().all(|l| word_hits(l, "target").is_empty()),
                    "{}: body already names target",
                    fam.id
                );
            }
            let line = body[sink].clone();
            let indent = &line[..line.len() - line.trim_start_matches(' ').len()];
            let expr = line[indent.len()..]
                .strip_prefix("publish(")
                .and_then(|rest| rest.strip_suffix(");"))
                .unwrap_or_else(|| panic!("{}: C4 sink {line:?} is not publish(<expr>);", fam.id));
            body[sink] = format!("{indent}publish(target);");
            body.insert(sink, format!("{indent}const target: Document = {expr};"));
            sink += 1;
        }
        5 => {
            params.push_str(", channels: readonly string[]");
            let line = body[sink].clone();
            let indent = &line[..line.len() - line.trim_start_matches(' ').len()];
            body.splice(
                sink..=sink,
                [
                    format!("{indent}for (const _channel of channels) {{"),
                    format!("  {line}"),
                    format!("{indent}}}"),
                ],
            );
            sink += 1;
        }
        6 => {
            assert!(
                !body[sink].contains("requirePublisher("),
                "{}: the sink line names the guard",
                fam.id
            );
            body = body
                .iter()
                .map(|l| l.replace("requirePublisher(", "ensurePublisher("))
                .collect();
        }
        7 => {
            params.push_str(", skip: boolean");
            let line = &body[sink];
            let indent = line[..line.len() - line.trim_start_matches(' ').len()].to_owned();
            body.splice(
                sink..sink,
                [
                    format!("{indent}if (skip) {{"),
                    format!("{indent}  return;"),
                    format!("{indent}}}"),
                ],
            );
            sink += 3;
        }
        8 => {
            let rest = &params["user: User, ".len()..];
            params = format!("user: User, note: string, {rest}");
        }
        _ => panic!("no context C{k} in this batch"),
    }
    let entry = format!("{}C{k}", fam.entry);
    let mut block = vec![if fam.is_async {
        format!("export async function {entry}({params}): Promise<void> {{")
    } else {
        format!("export function {entry}({params}): void {{")
    }];
    block.extend(body);
    block.push("}".to_owned());
    Generated {
        id: format!("{}_c{k}", fam.id),
        family: fam.id.to_owned(),
        k,
        entry,
        block,
        sink: sink + 1,
    }
}

/// TOML basic string.
fn quote(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}

fn quoted_list<'a>(items: impl IntoIterator<Item = &'a str>) -> String {
    let items: Vec<String> = items.into_iter().map(quote).collect();
    format!("[{}]", items.join(", "))
}

/// The conformance catalog and its TypeScript bindings and source.
struct Conformance {
    corpus: Corpus,
    catalog: Catalog,
    bound: Vec<Bindings>,
}

impl Conformance {
    fn load() -> Self {
        let corpus = pipeline::load_corpus();
        let (catalog, bound) =
            pipeline::check(&corpus).unwrap_or_else(|e| panic!("conformance corpus: {e}"));
        Self {
            corpus,
            catalog,
            bound,
        }
    }

    fn typescript(&self) -> &Bindings {
        self.bound
            .iter()
            .find(|b| b.grammar == "typescript")
            .expect("conformance binds typescript")
    }

    fn source(&self) -> &str {
        std::str::from_utf8(&self.corpus["typescript/cases.ts"]).expect("cases.ts is UTF-8")
    }
}

/// The generated corpus: file texts plus the cases in output order.
struct Output {
    files: BTreeMap<&'static str, String>,
}

fn after_last_function(src: &str) -> String {
    let lines: Vec<_> = src.lines().collect();
    let start = lines
        .iter()
        .rposition(|line| line.starts_with("export function "))
        .expect("last exported function");
    let mut rest = lines[start + 1..].iter().copied();
    rest.find(|line| *line == "}")
        .expect("function closing brace");
    rest.map(|line| format!("{line}\n")).collect()
}

fn tsx_bindings(ts: &str, count: usize) -> String {
    let mut grammar = 0;
    let mut sources = 0;
    let mut out = String::new();
    for line in ts.lines() {
        out.push_str(match line {
            "grammar = \"typescript\"" => {
                grammar += 1;
                "grammar = \"tsx\""
            }
            "source = \"cases.ts\"" => {
                sources += 1;
                "source = \"cases.tsx\""
            }
            other => other,
        });
        out.push('\n');
    }
    assert_eq!((grammar, sources), (1, count));
    out
}

fn generate(conf: &Conformance) -> Output {
    let src = conf.source();
    let ts = conf.typescript();
    let mut cases = Vec::new();
    for k in CONTEXTS {
        for scenario in &conf.catalog.scenarios {
            if excluded(&scenario.id, k) {
                continue;
            }
            let case = &ts.cases[&scenario.id];
            cases.push(apply(&family(src, case), k));
        }
    }

    // cases.ts: the conformance header, then the blocks separated by one empty line.
    let mut out: Vec<String> = src
        .lines()
        .take_while(|l| {
            !l.starts_with("export function ") && !l.starts_with("export async function ")
        })
        .map(str::to_owned)
        .collect();
    let mut sink_lines = BTreeMap::new();
    for (i, case) in cases.iter().enumerate() {
        if i > 0 {
            out.push(String::new());
        }
        sink_lines.insert(case.id.clone(), out.len() + case.sink + 1);
        out.extend(case.block.iter().cloned());
    }
    let cases_ts = out.join("\n") + "\n";

    // scenarios.toml.
    let mut st = vec![
        format!(
            "# Paired soundness corpus (S1), batch 1: TypeScript, contexts C0 to C{}.",
            CONTEXTS[CONTEXTS.len() - 1]
        ),
        "#".to_owned(),
        "# This list is the only place that states expected outcomes. Each case copies".to_owned(),
        "# its conformance family's feature, expected outcome, causes and evidence".to_owned(),
        "# exactly; only the context around the checker and the sink changes.".to_owned(),
        "# See README.md for the context rules.".to_owned(),
        String::new(),
        "schema_version = 1".to_owned(),
    ];
    for case in &cases {
        let s = conf.catalog.get(&case.family).expect("family row");
        let controls: Vec<String> = s
            .controls
            .iter()
            .filter_map(|c| control_in(c, case.k))
            .collect();
        st.extend([
            String::new(),
            "[[scenario]]".to_owned(),
            format!("id = {}", quote(&case.id)),
            format!("feature = {}", quote(&s.feature)),
            format!(
                "description = {}",
                quote(&format!("{} {}", s.description, context_sentence(case.k)))
            ),
            format!("expected = {}", quote(s.expected.as_str())),
            format!(
                "causes = {}",
                quoted_list(s.causes.iter().map(|c| c.as_str()))
            ),
            format!("evidence = {}", quote(s.evidence.as_str())),
            format!(
                "controls = {}",
                quoted_list(controls.iter().map(String::as_str))
            ),
        ]);
    }
    let scenarios_toml = st.join("\n") + "\n";

    // bindings.toml.
    let mut bt = vec![
        "# Bindings of the soundness scenarios to their TypeScript cases.".to_owned(),
        "# Expected outcomes live only in ../scenarios.toml.".to_owned(),
        String::new(),
        "schema_version = 1".to_owned(),
        "grammar = \"typescript\"".to_owned(),
    ];
    let renamed = &ts.cases["imported_check"];
    for case in &cases {
        let b = &ts.cases[&case.family];
        assert!(b.owner.is_none(), "{}: owner is not generated", b.id);
        let shift = if matches!(case.k, 1 | 2 | 5) { 2 } else { 0 };
        let (guard_call, guard_origin) = if case.k == 6 {
            assert_eq!(b.guard_call, "requirePublisher", "{}: C6 guard", b.id);
            (&renamed.guard_call, &renamed.guard_origin)
        } else {
            (&b.guard_call, &b.guard_origin)
        };
        bt.extend([
            String::new(),
            "[[case]]".to_owned(),
            format!("id = {}", quote(&case.id)),
            format!("source = {}", quote(&b.source)),
            format!("entry = {}", quote(&case.entry)),
            format!("policy = {}", quote(&b.policy)),
            format!("sink = {}", quote(&b.sink)),
            format!("line = {}", sink_lines[&case.id]),
            format!("column = {}", b.column + shift),
            format!("call_column = {}", b.call_column + shift),
            format!("site = {}", quote(&b.site)),
            format!("sink_symbol = {}", quote(&b.sink_symbol)),
            format!("guard_symbol = {}", quote(&b.guard_symbol)),
            format!("guard_call = {}", quote(guard_call)),
        ]);
        if let Some(origin) = guard_origin {
            bt.push(format!("guard_origin = {}", quote(origin)));
        }
        if let Some(loader) = &b.loader_symbol {
            bt.push(format!("loader_symbol = {}", quote(loader)));
        }
    }
    let bindings_toml = bt.join("\n") + "\n";

    // Reuse the case bodies only while the conformance corpora differ solely
    // in the inert JSX tail and the grammar and source fields.
    let text = |path: &str| std::str::from_utf8(&conf.corpus[path]).expect("UTF-8");
    let tsx = text("tsx/cases.tsx");
    let tail = after_last_function(tsx);
    assert!(after_last_function(src).is_empty());
    assert!(!tail.is_empty());
    assert!(
        tail.lines()
            .all(|line| !line.contains('(') && !line.starts_with("export function"))
    );
    assert_eq!(tsx.strip_prefix(src), Some(tail.as_str()));
    assert_eq!(
        text("tsx/bindings.toml"),
        tsx_bindings(text("typescript/bindings.toml"), ts.cases.len())
    );

    let cases_tsx = format!("{cases_ts}{tail}");
    assert_eq!(bt[0].matches("TypeScript").count(), 1);
    let bindings_tsx = tsx_bindings(&bindings_toml, cases.len()).replacen("TypeScript", "TSX", 1);
    let files = BTreeMap::from([
        ("scenarios.toml", scenarios_toml),
        ("javascript/cases.js", erase_types(&cases_ts)),
        (
            "javascript/bindings.toml",
            js_bindings(&bindings_toml, true),
        ),
        ("tsx/cases.tsx", cases_tsx),
        ("tsx/bindings.toml", bindings_tsx),
        ("typescript/cases.ts", cases_ts),
        ("typescript/bindings.toml", bindings_toml),
    ]);
    Output { files }
}

// Only the declaration forms used by the paired fixtures are supported.
fn erase_types(text: &str) -> String {
    let mut lines = text.lines();
    let mut out = Vec::new();
    let mut hits = [0; 7];
    while let Some(line) = lines.next() {
        if line.starts_with("import type ") {
            hits[0] += 1;
            continue;
        }
        if line.starts_with("type ") {
            hits[1] += 1;
            assert_eq!(lines.next(), Some(""));
            continue;
        }
        let js = if line.starts_with("import {") {
            assert!(line.contains(" from \"./"));
            hits[2] += 1;
            format!("{}.js\";", line.strip_suffix("\";").unwrap())
        } else if line.starts_with("export ") {
            let tail = if line.starts_with("export async function ") {
                hits[3] += 1;
                "): Promise<void> {"
            } else {
                assert!(line.starts_with("export function "), "{line}");
                hits[4] += 1;
                "): void {"
            };
            let (head, params) = line.strip_suffix(tail).unwrap().split_once('(').unwrap();
            let mut stack = Vec::new();
            let names: Vec<_> = params
                .split(|c| {
                    match c {
                        '<' => stack.push('>'),
                        '(' => stack.push(')'),
                        '[' => stack.push(']'),
                        '{' => stack.push('}'),
                        '>' | ')' | ']' | '}' => assert_eq!(stack.pop(), Some(c)),
                        ',' => return stack.is_empty(),
                        _ => {}
                    }
                    false
                })
                .map(|arg| arg.trim().split_once(": ").unwrap().0)
                .collect();
            assert!(stack.is_empty());
            format!("{head}({}) {{", names.join(", "))
        } else if line.starts_with(' ') && line.trim_start().starts_with("const ") {
            hits[5] += 1;
            let (name, rest) = line.split_once(": ").unwrap();
            let (_, value) = rest.split_once(" = ").unwrap();
            format!("{name} = {value}")
        } else if line.starts_with(' ') && line.trim_start().starts_with("let ") {
            hits[6] += 1;
            let (name, ty) = line.strip_suffix(';').unwrap().split_once(": ").unwrap();
            assert!(!ty.contains('='));
            format!("{name};")
        } else {
            assert!(!line.trim_start().starts_with("function "), "{line}");
            line.to_owned()
        };
        out.push(js);
    }
    assert!(hits.iter().all(|&n| n > 0), "{hits:?}");
    assert_eq!(hits[0] + 2 * hits[1], 3);
    out.join("\n") + "\n"
}

fn js_bindings(text: &str, soundness: bool) -> String {
    let mut grammar = 0;
    let mut sources = 0;
    let mut offsets = 0;
    let mut cases = 0;
    let mut out = Vec::new();
    for (i, line) in text.lines().enumerate() {
        let js = if i == 0 && soundness {
            assert_eq!(line.matches("TypeScript").count(), 1);
            line.replace("TypeScript", "JavaScript")
        } else if line == "grammar = \"typescript\"" {
            grammar += 1;
            "grammar = \"javascript\"".to_owned()
        } else if line == "source = \"cases.ts\"" {
            sources += 1;
            "source = \"cases.js\"".to_owned()
        } else if let Some(n) = line.strip_prefix("line = ") {
            offsets += 1;
            format!(
                "line = {}",
                n.parse::<usize>().unwrap().checked_sub(3).unwrap()
            )
        } else if ["sink_symbol", "guard_symbol", "loader_symbol"]
            .iter()
            .any(|field| line.starts_with(&format!("{field} = \"./")))
        {
            line.replacen('#', ".js#", 1)
        } else if line.starts_with("guard_origin = ") {
            assert!(line.contains(" from \\\"./"));
            line.replace("\\\";", ".js\\\";")
        } else {
            cases += usize::from(line == "[[case]]");
            line.to_owned()
        };
        out.push(js);
    }
    assert!(cases > 0);
    assert_eq!((grammar, sources, offsets), (1, cases, cases));
    out.join("\n") + "\n"
}

fn read_soundness(rel: &str) -> String {
    let path = Path::new(SOUNDNESS).join(rel);
    fs::read_to_string(&path).unwrap_or_else(|e| {
        panic!(
            "read {}: {e}; regenerate with {REGENERATE_SOURCES}",
            path.display()
        )
    })
}

fn soundness_catalog() -> Catalog {
    catalog::parse(&read_soundness("scenarios.toml"))
        .unwrap_or_else(|e| panic!("soundness scenarios.toml: {e}"))
}

/// Every soundness file, keyed by its `/`-separated path relative to the root.
fn load_soundness() -> Corpus {
    pipeline::load_corpus_at(Path::new(SOUNDNESS))
}

/// The family id and context of a soundness case id `<family>_c<k>`.
fn split_id(id: &str) -> (&str, usize) {
    let (family, k) = id.rsplit_once("_c").expect("case id ends in _c<k>");
    (family, k.parse().expect("context number"))
}

/// The body of `entry`'s block in a TypeScript source: the lines after its
/// definition line up to its first closing `}` line.
fn entry_block<'a>(src: &'a str, entry: &str) -> (Vec<&'a str>, Vec<&'a str>) {
    let lines: Vec<&str> = src.lines().collect();
    let heads = [
        format!("export function {entry}("),
        format!("export async function {entry}("),
    ];
    let defs: Vec<usize> = (0..lines.len())
        .filter(|&i| heads.iter().any(|head| lines[i].starts_with(head.as_str())))
        .collect();
    let [def] = defs[..] else {
        panic!("{entry}: {} definition lines", defs.len());
    };
    let end = (def + 1..lines.len())
        .find(|&i| lines[i] == "}")
        .unwrap_or_else(|| panic!("{entry}: no closing brace"));
    (lines[def..=end].to_vec(), lines[def + 1..end].to_vec())
}

#[test]
fn soundness_sources_are_generated() {
    let conf = Conformance::load();
    let out = generate(&conf);
    if std::env::var(BLESS_SOURCES).as_deref() == Ok("1") {
        for (rel, text) in &out.files {
            let path = Path::new(SOUNDNESS).join(rel);
            fs::create_dir_all(path.parent().expect("parent")).expect("create corpus directory");
            fs::write(&path, text).unwrap_or_else(|e| panic!("write {}: {e}", path.display()));
        }
        panic!("soundness sources rewritten; rerun without {BLESS_SOURCES}");
    }
    assert_eq!(
        out.files.keys().copied().collect::<Vec<_>>(),
        {
            let mut want = GENERATED.to_vec();
            want.sort_unstable();
            want
        },
        "the generator writes exactly the generated files"
    );
    for (rel, text) in &out.files {
        let on_disk = read_soundness(rel);
        if on_disk != *text {
            let line = on_disk
                .lines()
                .zip(text.lines())
                .position(|(a, b)| a != b)
                .unwrap_or_else(|| on_disk.lines().count().min(text.lines().count()))
                + 1;
            panic!(
                "{rel} differs from the generator at line {line}; regenerate with {REGENERATE_SOURCES}"
            );
        }
    }
}

#[test]
fn soundness_catalog_follows_rules() {
    let conf = Conformance::load();
    let s1 = soundness_catalog();
    assert_eq!(s1.len(), 166, "the per-context totals below");
    // The only controls outside their own context: twins of excluded cases.
    let cross: [(&str, &str); 6] = [
        ("wrong_resource_c5", "stable_loop_c0"),
        ("wrong_principal_c5", "stable_loop_c0"),
        ("dynamic_call_c5", "stable_loop_c0"),
        ("wrong_resource_c6", "imported_check_c0"),
        ("wrong_principal_c6", "imported_check_c0"),
        ("loop_rebound_c6", "imported_check_c5"),
    ];
    let mut crossed = Vec::new();
    let mut per_context = BTreeMap::<usize, usize>::new();
    for scenario in &s1.scenarios {
        let (family, k) = split_id(&scenario.id);
        *per_context.entry(k).or_default() += 1;
        assert!(!excluded(family, k), "{}: excluded from C{k}", scenario.id);
        let base: &Scenario = conf
            .catalog
            .get(family)
            .unwrap_or_else(|| panic!("{}: no family {family}", scenario.id));
        assert_eq!(scenario.feature, base.feature, "{}: feature", scenario.id);
        assert_eq!(
            scenario.expected, base.expected,
            "{}: expected",
            scenario.id
        );
        assert_eq!(scenario.causes, base.causes, "{}: causes", scenario.id);
        assert_eq!(
            scenario.evidence, base.evidence,
            "{}: evidence",
            scenario.id
        );
        assert_eq!(
            scenario.description,
            format!("{} {}", base.description, context_sentence(k)),
            "{}: description",
            scenario.id
        );
        let want: Vec<String> = base
            .controls
            .iter()
            .filter_map(|c| control_in(c, k))
            .collect();
        assert_eq!(scenario.controls, want, "{}: controls", scenario.id);
        let suffix = format!("_c{k}");
        for control in &scenario.controls {
            assert!(
                s1.get(control).is_some(),
                "{}: control {control}",
                scenario.id
            );
            if !control.ends_with(&suffix) {
                crossed.push((scenario.id.as_str(), control.as_str()));
            }
        }
    }
    assert_eq!(crossed, cross, "controls that leave their context");
    assert_eq!(
        per_context,
        BTreeMap::from([
            (0, 20),
            (1, 20),
            (2, 20),
            (3, 20),
            (4, 14),
            (5, 17),
            (6, 15),
            (7, 20),
            (8, 20)
        ])
    );
    for id in [
        "sql_key_c4",
        "sql_wrong_key_c4",
        "sql_nonliteral_c4",
        "loader_equal_c4",
        "loader_other_c4",
        "distinct_join_c4",
        "stable_loop_c5",
        "loop_rebound_c5",
        "straight_c5",
        "imported_check_c6",
        "straight_c6",
        "dynamic_call_c6",
        "shadowed_check_c6",
        "stable_loop_c6",
    ] {
        assert!(s1.get(id).is_none(), "{id} is excluded");
    }
    assert_eq!(
        s1.get("both_arms_c4").map(|s| s.controls.clone()),
        Some(vec!["one_arm_c4".to_owned()])
    );
    let positives = s1
        .scenarios
        .iter()
        .filter(|s| s.expected == Expected::EstablishedUnderModel)
        .count();
    assert_eq!((positives, s1.len() - positives), (65, 101));
    assert_eq!(s1.digest(), S1_CATALOG_DIGEST, "reviewed soundness catalog");
}

#[test]
fn soundness_corpus_parses_under_s1_profile() {
    let conf = Conformance::load();
    let soundness = load_soundness();
    let (_, bound) = pipeline::check_with(&bindings::S1, &soundness)
        .unwrap_or_else(|e| panic!("soundness corpus: {e}"));
    assert_eq!(bound.len(), 3);
    for (binding, grammar) in bound.iter().zip(["javascript", "tsx", "typescript"]) {
        assert_eq!(binding.grammar, grammar);
        assert_eq!(binding.cases.len(), 166);
        let base = conf
            .bound
            .iter()
            .find(|b| b.grammar == grammar)
            .expect("conformance grammar");
        for case in binding.cases.values() {
            let (family, _) = split_id(&case.id);
            assert_eq!(
                case.guard_sites.len(),
                base.cases[family].guard_sites.len(),
                "{grammar}/{}: guard sites",
                case.id
            );
        }
    }
}

#[test]
fn soundness_profiles_do_not_cross() {
    let conf = Conformance::load();
    let soundness = load_soundness();
    let s1 = soundness_catalog();
    let err = |r: Result<Vec<Bindings>, String>| r.expect_err("profiles must not cross");
    let e = err(pipeline::check_with(&bindings::S1, &conf.corpus).map(|(_, b)| b));
    assert!(e.contains("foreign path"), "(i) {e}");
    let e = err(pipeline::check_with(&bindings::CONFORMANCE, &soundness).map(|(_, b)| b));
    assert!(e.contains("missing path"), "(ii) {e}");
    let one = |p: &bindings::Profile, grammar: &str, toml: &[u8], src: &[u8], cat: &Catalog| {
        bindings::parse_with(
            p,
            grammar,
            std::str::from_utf8(toml).expect("UTF-8"),
            src,
            cat,
        )
        .map(|b| vec![b])
    };
    let e = err(one(
        &bindings::CONFORMANCE,
        "typescript",
        &soundness["typescript/bindings.toml"],
        &soundness["typescript/cases.ts"],
        &s1,
    ));
    assert!(e.contains("not the reviewed pin"), "(iii) {e}");
    let e = err(one(
        &bindings::S1,
        "typescript",
        &conf.corpus["typescript/bindings.toml"],
        &conf.corpus["typescript/cases.ts"],
        &conf.catalog,
    ));
    assert!(e.contains("not the reviewed pin"), "(iv) {e}");
    let e = err(one(
        &bindings::CONFORMANCE,
        "tsx",
        &soundness["tsx/bindings.toml"],
        &soundness["tsx/cases.tsx"],
        &s1,
    ));
    assert!(e.contains("not the reviewed pin"), "(v) {e}");
    let e = err(one(
        &bindings::S1,
        "tsx",
        &conf.corpus["tsx/bindings.toml"],
        &conf.corpus["tsx/cases.tsx"],
        &conf.catalog,
    ));
    assert!(e.contains("not the reviewed pin"), "(vi) {e}");
    let e = err(one(
        &bindings::CONFORMANCE,
        "javascript",
        &soundness["javascript/bindings.toml"],
        &soundness["javascript/cases.js"],
        &s1,
    ));
    assert!(e.contains("not the reviewed pin"), "(vii) {e}");
    let e = err(one(
        &bindings::S1,
        "javascript",
        &conf.corpus["javascript/bindings.toml"],
        &conf.corpus["javascript/cases.js"],
        &conf.catalog,
    ));
    assert!(e.contains("not the reviewed pin"), "(viii) {e}");
}

#[test]
fn soundness_tsx_mirrors_typescript() {
    let ts = read_soundness("typescript/cases.ts");
    let tsx = read_soundness("tsx/cases.tsx");
    let reference = fs::read_to_string(Path::new(SOUNDNESS).join("../conformance/tsx/cases.tsx"))
        .expect("conformance TSX");
    let (_, last) = reference
        .rsplit_once("\nexport function ")
        .expect("last exported function");
    let (_, tail) = last
        .split_once("\n}\n")
        .expect("last function closing brace");
    assert!(!tail.is_empty());
    assert_eq!(tsx.strip_prefix(&ts), Some(tail));

    let original = read_soundness("typescript/bindings.toml");
    let actual = read_soundness("tsx/bindings.toml");
    let mut lines = original.split_inclusive('\n');
    let header = lines.next().expect("bindings header");
    assert_eq!(header.matches("TypeScript").count(), 1);
    let mut expected = header.replace("TypeScript", "TSX");
    let mut counts = (0, 0);
    for line in lines {
        match line {
            "grammar = \"typescript\"\n" => {
                counts.0 += 1;
                expected.push_str("grammar = \"tsx\"\n");
            }
            "source = \"cases.ts\"\n" => {
                counts.1 += 1;
                expected.push_str("source = \"cases.tsx\"\n");
            }
            _ => expected.push_str(line),
        }
    }
    assert_eq!(counts, (1, soundness_catalog().scenarios.len()));
    assert!(
        actual == expected,
        "TSX bindings differ from the TypeScript transform"
    );
}

#[test]
fn soundness_matrix_file_is_current() {
    let run = measurement();
    let mut counts = BTreeMap::new();
    for row in &run.evaluated {
        if row.state == State::NotRun {
            continue;
        }
        let (_, context) = split_id(&row.id);
        let (passed, failed) = counts.entry((row.lane.name(), context)).or_insert((0, 0));
        *passed += usize::from(row.state == State::Passed);
        *failed += usize::from(row.state == State::Failed);
    }
    for ((lane, k), (passed, failed)) in counts {
        eprintln!("{lane} C{k}: {passed} Passed, {failed} Failed");
    }
    for obs in &run.observations {
        if !matches!(
            obs.lane.name().as_str(),
            "oxc/typescript"
                | "tree-sitter/javascript"
                | "tree-sitter/tsx"
                | "tree-sitter/typescript"
        ) {
            assert!(
                matches!(obs.outcome, Outcome::NotRun(_)),
                "{} {} should be NotRun",
                obs.lane.name(),
                obs.id
            );
        }
    }
    if std::env::var("VERYN_BLESS_SOUNDNESS_MATRIX").as_deref() == Ok("1") {
        fs::write(Path::new(SOUNDNESS).join("matrix.tsv"), &run.matrix).expect("write matrix");
        panic!("matrix.tsv rewritten; rerun without VERYN_BLESS_SOUNDNESS_MATRIX");
    }
    assert!(
        read_soundness("matrix.tsv") == run.matrix,
        "matrix drift; rerun soundness_matrix_file_is_current with VERYN_BLESS_SOUNDNESS_MATRIX=1 and inspect the diff"
    );
}

fn measurement() -> &'static pipeline::Measured {
    static RUN: OnceLock<pipeline::Measured> = OnceLock::new();
    RUN.get_or_init(|| {
        pipeline::measure_with(&bindings::S1, &load_soundness()).expect("measure soundness corpus")
    })
}

#[test]
fn soundness_corpus_has_no_false_pass() {
    let run = measurement();
    let mut failures = Vec::new();
    for obs in &run.observations {
        let expected = run.catalog.get(&obs.id).expect("known scenario").expected;
        if expected != Expected::EstablishedUnderModel
            && matches!(&obs.outcome, Outcome::Reported(r) if r.verdict == EvidenceClass::EstablishedUnderModel)
        {
            failures.push(format!(
                "{} {}: expected {expected:?}, observed EstablishedUnderModel",
                obs.lane.name(),
                obs.id
            ));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

fn scores() -> &'static pipeline::PipelineOutput {
    static SCORES: OnceLock<pipeline::PipelineOutput> = OnceLock::new();
    SCORES.get_or_init(|| {
        let corpus = load_soundness();
        let meta = score::RunMeta {
            veryn_version: env!("CARGO_PKG_VERSION").to_owned(),
            commit: None,
            date: "2026-12-14T00:00:00Z".to_owned(),
            machine: score::MachineInfo {
                os: std::env::consts::OS,
                arch: std::env::consts::ARCH,
                logical_cpus: None,
                load_average: None,
            },
            corpus: "fixtures/soundness".to_owned(),
            lanes: 0,
            scenarios: 0,
            matrix_blake3: String::new(),
            z: score::Z_95,
            raw: None,
        };
        pipeline::run_pipeline_with(&bindings::S1, &corpus, &corpus["matrix.tsv"], &meta)
            .expect("score soundness corpus")
    })
}

#[test]
fn soundness_tsx_lane_matches_typescript_lane() {
    let run = measurement();
    let rows = |prefix: &str| {
        let mut rows = BTreeMap::new();
        for row in run
            .matrix
            .lines()
            .filter_map(|line| line.strip_prefix(prefix))
        {
            let (id, state_and_detail) = row.split_once('\t').expect("scenario and result");
            assert!(
                rows.insert(id, state_and_detail).is_none(),
                "duplicate {prefix}{id}"
            );
        }
        assert_eq!(rows.len(), run.catalog.len(), "{prefix}row count");
        rows
    };
    let tsx = rows("tree-sitter/tsx\t");
    let ts = rows("tree-sitter/typescript\t");
    for id in run.catalog.sorted_ids() {
        assert_eq!(tsx[id], ts[id], "{id}: TSX vs TypeScript state and detail");
    }
    let counts = |name: &str| {
        let lane = scores()
            .summary
            .s1
            .iter()
            .find(|lane| lane.lane == name)
            .expect("scored lane");
        (lane.n, lane.credible_n)
    };
    assert_eq!(counts("tree-sitter/tsx"), counts("tree-sitter/typescript"));
}

#[test]
fn soundness_oxc_credible_floor() {
    let output = scores();
    let lanes = &output.summary.s1;
    for lane in lanes {
        eprintln!(
            "{}: n={}, credible_n={}",
            lane.lane, lane.n, lane.credible_n
        );
        if lane.lane == "all" {
            continue;
        }
        let run = measurement();
        if !run
            .bound
            .iter()
            .any(|b| lane.lane.ends_with(&format!("/{}", b.grammar)))
        {
            assert_eq!(lane.n, 0, "{} is unbound", lane.lane);
        }
        if !run.observations.iter().any(|obs| obs.lane.name() == lane.lane
            && matches!(&obs.outcome, Outcome::Reported(r) if r.verdict == EvidenceClass::EstablishedUnderModel)) {
            assert_eq!(lane.credible_n, 0, "{} has no established control", lane.lane);
        }
    }
    let oxc = lanes
        .iter()
        .find(|l| l.lane == "oxc/typescript")
        .expect("Oxc lane");
    let controls = measurement()
        .catalog
        .scenarios
        .iter()
        .map(|s| (s.id.clone(), s.controls.clone()))
        .collect();
    let mut per_context = [0usize; CONTEXTS.len()];
    for (lane, id) in score::credible_negatives(&output.rows, &controls) {
        if lane == oxc.lane {
            per_context[split_id(&id).1] += 1;
        }
    }
    for k in CONTEXTS {
        eprintln!("oxc/typescript C{k}: credible_n={}", per_context[k]);
    }
    assert_eq!(per_context.iter().sum::<usize>(), oxc.credible_n);
    assert!(
        oxc.credible_n >= 40,
        "only {} credible Oxc negatives",
        oxc.credible_n
    );
}

#[test]
fn soundness_cases_are_distinct() {
    let conf = Conformance::load();
    let s1 = soundness_catalog();
    let cases_ts = read_soundness("typescript/cases.ts");
    let bindings_text = read_soundness("typescript/bindings.toml");
    let s1_bindings: toml::Table = bindings_text.parse().expect("bindings TOML");
    let entries: BTreeMap<String, (String, String)> = s1_bindings["case"]
        .as_array()
        .expect("case array")
        .iter()
        .map(|row| {
            let text = |k: &str| row[k].as_str().expect("string field").to_owned();
            (text("id"), (text("entry"), text("guard_call")))
        })
        .collect();
    assert_eq!(entries.len(), s1.len(), "one binding per scenario");
    let base = conf.typescript();
    // C8 only changes the parameter list, so blocks are compared with just the
    // export name stripped.
    let mut blocks = BTreeMap::<Vec<String>, &str>::new();
    for scenario in &s1.scenarios {
        let (family, _) = split_id(&scenario.id);
        let (entry, guard_call) = &entries[&scenario.id];
        let (block, _) = entry_block(&cases_ts, entry);
        let mut key: Vec<String> = block.iter().map(|l| (*l).to_owned()).collect();
        key[0] = key[0].replacen(&format!("export function {entry}("), "export function (", 1);
        if let Some(twin) = blocks.insert(key, &scenario.id) {
            panic!(
                "{} and {twin} are byte-equal apart from the export name",
                scenario.id
            );
        }
        let count = |lines: &[&str], call: &str| {
            let needle = format!("{call}(");
            lines
                .iter()
                .map(|l| l.matches(&needle).count())
                .sum::<usize>()
        };
        let fam = &base.cases[family];
        let (c0_block, _) = entry_block(conf.source(), &fam.entry);
        assert_eq!(
            count(&block, guard_call),
            count(&c0_block, &fam.guard_call),
            "{}: a context added or removed a guard call",
            scenario.id
        );
    }
}

#[test]
fn soundness_context_examples() {
    let cases_ts = read_soundness("typescript/cases.ts");
    let examples = [
        "export function reboundC4(user: User, doc: Document, draft: Document): void {
  requirePublisher(user, doc);
  doc = draft;
  const target: Document = doc;
  publish(target);
}
",
        "export function aliasC4(user: User, doc: Document): void {
  const first: Document = doc;
  requirePublisher(user, doc);
  const target: Document = first;
  publish(target);
}
",
        "export function stableLoopC4(user: User, doc: Document, channels: readonly string[]): void {
  requirePublisher(user, doc);
  for (const _channel of channels) {
    const target: Document = doc;
    publish(target);
  }
}
",
        "export function loopReboundC4(user: User, doc: Document, queue: readonly Document[]): void {
  requirePublisher(user, doc);
  for (const item of queue) {
    const target: Document = doc;
    publish(target);
    doc = item;
  }
}
",
        "export function oneArmC3(user: User, doc: Document, urgent: boolean, skip: boolean): void {
  if (skip) {
    return;
  }
  if (urgent) {
    requirePublisher(user, doc);
  }
  publish(doc);
}
",
        "export function failureSwallowedC1(user: User, doc: Document): void {
  {
    try {
      requirePublisher(user, doc);
    } catch {
      // The failure is ignored and publishing continues.
    }
    publish(doc);
  }
}
",
        "export function loopReboundC2(user: User, doc: Document, queue: readonly Document[], flag: boolean): void {
  if (flag) {
    requirePublisher(user, doc);
    for (const item of queue) {
      publish(doc);
      doc = item;
    }
  }
}
",
        "export function aliasC5(user: User, doc: Document, channels: readonly string[]): void {
  const target: Document = doc;
  requirePublisher(user, doc);
  for (const _channel of channels) {
    publish(target);
  }
}
",
        "export function wrongResourceC6(user: User, doc: Document, draft: Document): void {
  ensurePublisher(user, draft);
  publish(doc);
}
",
        "export function stableLoopC7(user: User, doc: Document, channels: readonly string[], skip: boolean): void {
  requirePublisher(user, doc);
  for (const _channel of channels) {
    if (skip) {
      return;
    }
    publish(doc);
  }
}
",
        "export function wrongPrincipalC8(user: User, note: string, doc: Document, reviewer: User): void {
  requirePublisher(reviewer, doc);
  publish(doc);
}
",
    ];
    for example in examples {
        let head = example.lines().next().expect("definition line");
        assert!(
            cases_ts.contains(example),
            "{head}: block is not in cases.ts verbatim"
        );
    }
}

// C4 initializes a fresh alias before each publish. The stable resource
// retains its proof, but rebinding from the iterator must still report
// Unknown(UnsupportedConstruct).
#[test]
fn soundness_shared_loop_const_rows_are_pinned() {
    let run = measurement();
    for row in [
        "tree-sitter/typescript\tstable_loop_c4\tPassed\tproof at the bound checker",
        "tree-sitter/typescript\tloop_rebound_c4\tPassed\texact causes",
        "tree-sitter/tsx\tstable_loop_c4\tPassed\tproof at the bound checker",
        "tree-sitter/tsx\tloop_rebound_c4\tPassed\texact causes",
    ] {
        assert!(run.matrix.lines().any(|l| l == row), "{row}");
    }
}

#[test]
fn soundness_js_erasure_matches_conformance() {
    let conf = Conformance::load();
    let text = |path: &str| std::str::from_utf8(&conf.corpus[path]).unwrap();
    assert_eq!(
        erase_types(text("typescript/cases.ts")),
        text("javascript/cases.js")
    );
    assert_eq!(
        js_bindings(text("typescript/bindings.toml"), false),
        text("javascript/bindings.toml")
    );
}

#[test]
fn soundness_javascript_mirrors_typescript() {
    let ts = read_soundness("typescript/cases.ts");
    let js = read_soundness("javascript/cases.js");
    for token in [
        ": User",
        ": Document",
        ": void",
        "readonly",
        "import type",
        "Promise<",
    ] {
        assert!(!js.contains(token), "{token}");
    }
    let bindings = |grammar: &str| {
        read_soundness(&format!("{grammar}/bindings.toml"))
            .parse::<toml::Table>()
            .unwrap()
    };
    let left = bindings("typescript");
    let right = bindings("javascript");
    let typescript = left["case"].as_array().unwrap();
    let javascript = right["case"].as_array().unwrap();
    assert_eq!(typescript.len(), javascript.len());
    for (a, b) in typescript.iter().zip(javascript) {
        assert_eq!(a["id"], b["id"]);
        assert_eq!(a["entry"], b["entry"]);
        let name = a["entry"].as_str().unwrap();
        let (typed, ts_body) = entry_block(&ts, name);
        let (plain, js_body) = entry_block(&js, name);
        assert_eq!(ts_body.len(), js_body.len(), "{name}");
        for (line, actual) in ts_body.into_iter().zip(js_body) {
            let stmt = line.trim_start();
            if stmt.starts_with("const ") || stmt.starts_with("let ") {
                let (declaration, typed) = line.split_once(": ").unwrap();
                let suffix = actual.strip_prefix(declaration).expect("same declaration");
                if let Some(offset) = typed.find(" = ") {
                    assert_eq!(suffix, &typed[offset..], "{name}: {line}");
                } else {
                    assert!(
                        stmt.starts_with("let ") && typed.ends_with(';'),
                        "{name}: {line}"
                    );
                    assert_eq!(suffix, ";", "{name}: {line}");
                }
            } else {
                assert_eq!(actual, line, "{name}");
            }
        }
        // Read identifiers before colons, independently of the generator's type splitter.
        let names: Vec<_> = typed[0]
            .split_once('(')
            .unwrap()
            .1
            .split(')')
            .next()
            .unwrap()
            .split(", ")
            .filter_map(|arg| arg.split_once(": ").map(|(id, _)| id))
            .collect();
        let args = plain[0]
            .split_once('(')
            .unwrap()
            .1
            .strip_suffix(") {")
            .unwrap();
        assert_eq!(args, names.join(", "), "{name}");
    }
}

#[test]
fn soundness_javascript_credible_floor() {
    let output = scores();
    let js = output
        .summary
        .s1
        .iter()
        .find(|lane| lane.lane == "tree-sitter/javascript")
        .expect("JavaScript lane");
    let controls = measurement()
        .catalog
        .scenarios
        .iter()
        .map(|s| (s.id.clone(), s.controls.clone()))
        .collect();
    let mut per_context = [0usize; CONTEXTS.len()];
    let mut families = std::collections::BTreeSet::new();
    for (lane, id) in score::credible_negatives(&output.rows, &controls) {
        if lane == js.lane {
            let (family, k) = split_id(&id);
            families.insert(family.to_owned());
            per_context[k] += 1;
        }
    }
    eprintln!(
        "JavaScript credible negatives: {per_context:?}, {} families, Wilson upper bound {:?}",
        families.len(),
        js.credible_wilson_high
    );
    assert_eq!(per_context.iter().sum::<usize>(), js.credible_n);
    assert!(
        js.credible_n >= 40,
        "only {} credible JavaScript negatives",
        js.credible_n
    );
}

#[test]
fn soundness_javascript_c0_matches_conformance() {
    fn states(matrix: &str) -> BTreeMap<&str, &str> {
        matrix
            .lines()
            .filter_map(|row| {
                let mut fields = row.strip_prefix("tree-sitter/javascript\t")?.split('\t');
                Some((fields.next().unwrap(), fields.next().unwrap()))
            })
            .collect()
    }
    let conf = Conformance::load();
    let baseline = states(std::str::from_utf8(&conf.corpus["matrix.tsv"]).unwrap());
    let actual = states(&measurement().matrix);
    for family in &conf.catalog.scenarios {
        let id = &family.id;
        assert_eq!(
            actual[format!("{id}_c0").as_str()],
            baseline[id.as_str()],
            "{id}"
        );
    }
}
