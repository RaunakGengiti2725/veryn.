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
const S1_CATALOG_DIGEST: &str = "1331d7a14a9a8f0a92416ba4bf07f06b6af887cd5fc93100f8529b47aab417bc";

const BLESS_SOURCES: &str = "VERYN_BLESS_SOUNDNESS";
const REGENERATE_SOURCES: &str = "VERYN_BLESS_SOUNDNESS=1 cargo test -p veryn-verify \
     --test soundness_corpus soundness_sources_are_generated, then rerun without the variable";

/// The generated corpus files, relative to [`SOUNDNESS`].
const GENERATED: [&str; 9] = [
    "javascript/cases.js",
    "javascript/bindings.toml",
    "scenarios.toml",
    "python/cases.py",
    "python/bindings.toml",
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
        1 => "Context C1: the body after its leading loads sits in a nested block.",
        2 => {
            "Context C2: the body after its leading loads sits in a branch on an appended flag parameter."
        }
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
    // The leading loads stay before the block of C1 and C2.
    let nest = |mut body: Vec<String>, open: &str| -> Vec<String> {
        let rest = body.split_off(leading_loads(&body));
        let mut out = body;
        out.push(format!("  {open}"));
        out.extend(rest.into_iter().map(|l| format!("  {l}")));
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

    fn python(&self) -> &Bindings {
        self.bound
            .iter()
            .find(|b| b.grammar == "python")
            .expect("conformance binds python")
    }

    fn python_source(&self) -> &str {
        std::str::from_utf8(&self.corpus["python/cases.py"]).expect("cases.py is UTF-8")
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
        .rposition(|line| {
            line.starts_with("export function ") || line.starts_with("export async function ")
        })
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

fn python_block<'a>(src: &'a str, entry: &str) -> (usize, Vec<&'a str>) {
    let lines: Vec<_> = src.lines().collect();
    let head = format!("def {entry}(");
    let awaited = format!("async {head}");
    let mut defs = lines
        .iter()
        .enumerate()
        .filter(|(_, l)| l.starts_with(&head) || l.starts_with(&awaited));
    let (start, def) = defs.next().expect("Python definition");
    assert!(defs.next().is_none() && def.ends_with("):"), "{entry}");
    let end = (start + 1..lines.len())
        .find(|&i| lines[i].is_empty())
        .unwrap_or(lines.len());
    assert!(
        end > start + 1 && lines[start + 1..end].iter().all(|l| l.starts_with("    ")),
        "{entry}"
    );
    if end < lines.len() {
        assert_eq!(&lines[end..end + 2], &["", ""]);
        assert!(lines[end + 2].starts_with("def ") || lines[end + 2].starts_with("async def "));
    }
    (start + 1, lines[start..end].to_vec())
}

/// How many lines at the start of a body load a row.
fn leading_loads(body: &[String]) -> usize {
    body.iter()
        .take_while(|l| {
            l.contains("await db.loadDocument(") || l.contains("await db.load_document(")
        })
        .count()
}

fn python_case(src: &str, base: &Case, k: usize) -> Generated {
    let (def, block) = python_block(src, &base.entry);
    let mut params = block[0]
        .split_once('(')
        .unwrap()
        .1
        .strip_suffix("):")
        .unwrap()
        .to_owned();
    assert!(params.starts_with("user, "));
    let mut body: Vec<_> = block[1..].iter().map(|s| (*s).to_owned()).collect();
    let mut sink = base.line - def - 1;
    let stmt = body[sink].trim_start().to_owned();
    let indent = " ".repeat(body[sink].len() - stmt.len());
    let words: &[&str] = match k {
        2 => &["flag"],
        3 | 7 => &["skip"],
        5 => &["channels", "_channel"],
        8 => &["note"],
        _ => &[],
    };
    for word in words {
        assert!(
            word_hits(&params, word).is_empty()
                && body.iter().all(|l| word_hits(l, word).is_empty()),
            "{}: {word}",
            base.id
        );
    }
    let prefix = |line: &mut String| {
        let spaces = line.len() - line.trim_start().len();
        line.insert_str(0, "    ");
        assert_eq!(line.len() - line.trim_start().len(), spaces + 4);
    };
    match k {
        0 => {}
        1 | 2 => {
            let loads = leading_loads(&body);
            body[loads..].iter_mut().for_each(prefix);
            let condition = if k == 1 {
                "True"
            } else {
                params.push_str(", flag");
                "flag"
            };
            body.insert(loads, format!("    if {condition}:"));
            sink += 1;
        }
        3 | 7 => {
            params.push_str(", skip");
            let (at, pad) = if k == 3 {
                (0, "    ")
            } else {
                (sink, indent.as_str())
            };
            body.splice(
                at..at,
                [format!("{pad}if skip:"), format!("{pad}    return")],
            );
            sink += 2;
        }
        4 => {
            for line in &mut body {
                if base.id == "alias" {
                    *line = rename_word(line, "target", "first");
                } else {
                    assert!(word_hits(line, "target").is_empty(), "{}", base.id);
                }
            }
            let expr = body[sink]
                .trim_start()
                .strip_prefix("publish(")
                .and_then(|s| s.strip_suffix(')'))
                .expect("C4 publish sink");
            let assignment = format!("{indent}target = {expr}");
            body[sink] = format!("{indent}publish(target)");
            body.insert(sink, assignment);
            sink += 1;
        }
        5 => {
            params.push_str(", channels");
            prefix(&mut body[sink]);
            body.insert(sink, format!("{indent}for _channel in channels:"));
            sink += 1;
        }
        6 => {
            assert!(!stmt.contains("require_publisher("));
            for line in &mut body {
                *line = line.replace("require_publisher(", "ensure_publisher(");
            }
        }
        8 => params.insert_str("user, ".len(), "note, "),
        _ => unreachable!(),
    }
    let id = format!("{}_c{k}", base.id);
    let prefix = if block[0].starts_with("async def ") {
        "async "
    } else {
        ""
    };
    body.insert(0, format!("{prefix}def {id}({params}):"));
    Generated {
        entry: id.clone(),
        id,
        family: base.id.clone(),
        k,
        block: body,
        sink: sink + 1,
    }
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

    let bindings_toml = render_bindings(ts, &cases, &sink_lines);
    let (cases_tsx, bindings_tsx) = generate_tsx(conf, &cases_ts, &bindings_toml, cases.len());
    let py = conf.python();
    let src = conf.python_source();
    let mut out: Vec<_> = src
        .lines()
        .take_while(|l| !l.starts_with("def ") && !l.starts_with("async def "))
        .map(str::to_owned)
        .collect();
    let mut lines = BTreeMap::new();
    let mut python = Vec::new();
    for case in &cases {
        let generated = python_case(src, &py.cases[&case.family], case.k);
        assert_eq!(generated.id, case.id);
        if !python.is_empty() {
            out.extend([String::new(), String::new()]);
        }
        lines.insert(generated.id.clone(), out.len() + generated.sink + 1);
        out.extend(generated.block.iter().cloned());
        python.push(generated);
    }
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
        ("python/cases.py", out.join("\n") + "\n"),
        ("python/bindings.toml", render_bindings(py, &python, &lines)),
    ]);
    Output { files }
}

fn render_bindings(
    base: &Bindings,
    cases: &[Generated],
    sink_lines: &BTreeMap<String, usize>,
) -> String {
    let python = base.grammar == "python";
    let language = if python { "Python" } else { "TypeScript" };
    let mut bt = vec![
        format!("# Bindings of the soundness scenarios to their {language} cases."),
        "# Expected outcomes live only in ../scenarios.toml.".to_owned(),
        String::new(),
        "schema_version = 1".to_owned(),
        format!("grammar = {}", quote(&base.grammar)),
    ];
    let renamed = &base.cases["imported_check"];
    for case in cases {
        let b = &base.cases[&case.family];
        assert!(b.owner.is_none(), "{}: owner is not generated", b.id);
        let width = if python { 4 } else { 2 };
        let shift = if matches!(case.k, 1 | 2 | 5) {
            width
        } else {
            0
        };
        let (guard_call, guard_origin) = if case.k == 6 {
            assert_eq!(
                b.guard_call,
                if python {
                    "require_publisher"
                } else {
                    "requirePublisher"
                },
                "{}: C6 guard",
                b.id
            );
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
    bt.join("\n") + "\n"
}

fn generate_tsx(
    conf: &Conformance,
    cases_ts: &str,
    bindings_toml: &str,
    count: usize,
) -> (String, String) {
    let src = conf.source();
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
        tsx_bindings(
            text("typescript/bindings.toml"),
            conf.typescript().cases.len()
        )
    );

    let cases_tsx = format!("{cases_ts}{tail}");
    assert_eq!(
        bindings_toml
            .lines()
            .next()
            .expect("header")
            .matches("TypeScript")
            .count(),
        1
    );
    let bindings_tsx = tsx_bindings(bindings_toml, count).replacen("TypeScript", "TSX", 1);
    (cases_tsx, bindings_tsx)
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
    assert_eq!(bound.len(), 4);
    for (binding, grammar) in bound
        .iter()
        .zip(["javascript", "python", "tsx", "typescript"])
    {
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
        "python",
        &soundness["python/bindings.toml"],
        &soundness["python/cases.py"],
        &s1,
    ));
    assert!(e.contains("not the reviewed pin"), "(vii) {e}");
    let e = err(one(
        &bindings::S1,
        "python",
        &conf.corpus["python/bindings.toml"],
        &conf.corpus["python/cases.py"],
        &conf.catalog,
    ));
    assert!(e.contains("not the reviewed pin"), "(viii) {e}");
    let e = err(one(
        &bindings::CONFORMANCE,
        "javascript",
        &soundness["javascript/bindings.toml"],
        &soundness["javascript/cases.js"],
        &s1,
    ));
    assert!(e.contains("not the reviewed pin"), "(ix) {e}");
    let e = err(one(
        &bindings::S1,
        "javascript",
        &conf.corpus["javascript/bindings.toml"],
        &conf.corpus["javascript/cases.js"],
        &conf.catalog,
    ));
    assert!(e.contains("not the reviewed pin"), "(x) {e}");
}

#[test]
fn soundness_tsx_mirrors_typescript() {
    let ts = read_soundness("typescript/cases.ts");
    let tsx = read_soundness("tsx/cases.tsx");
    let reference = fs::read_to_string(Path::new(SOUNDNESS).join("../conformance/tsx/cases.tsx"))
        .expect("conformance TSX");
    let last = ["\nexport function ", "\nexport async function "]
        .iter()
        .filter_map(|head| reference.rfind(head))
        .max()
        .map(|at| &reference[at..])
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
                | "tree-sitter/python"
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
    for (base, source, file) in [
        (conf.typescript(), conf.source(), "typescript/cases.ts"),
        (conf.python(), conf.python_source(), "python/cases.py"),
    ] {
        let cases = read_soundness(file);
        let bindings_text = read_soundness(&format!("{}/bindings.toml", base.grammar));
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
        let python = base.grammar == "python";
        let block_for = |src, name: &str| {
            if python {
                python_block(src, name).1
            } else {
                entry_block(src, name).0
            }
        };
        // C8 only changes the parameter list, so blocks are compared with just the
        // function name stripped.
        let mut blocks = BTreeMap::<Vec<String>, &str>::new();
        for scenario in &s1.scenarios {
            let (family, _) = split_id(&scenario.id);
            let (entry, guard_call) = &entries[&scenario.id];
            let block = block_for(&cases, entry);
            let mut key: Vec<String> = block.iter().map(|l| (*l).to_owned()).collect();
            let prefix = if python { "def" } else { "export function" };
            key[0] = key[0].replacen(&format!("{prefix} {entry}("), &format!("{prefix} ("), 1);
            if let Some(twin) = blocks.insert(key, &scenario.id) {
                panic!(
                    "{} and {twin} are byte-equal apart from the function name",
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
            let c0_block = block_for(source, &fam.entry);
            assert_eq!(
                count(&block, guard_call),
                count(&c0_block, &fam.guard_call),
                "{}: a context added or removed a guard call",
                scenario.id
            );
        }
    }
}

#[test]
fn soundness_python_mirrors_typescript() {
    let ts = read_soundness("typescript/cases.ts");
    let py = read_soundness("python/cases.py");
    let bindings = |grammar: &str| {
        read_soundness(&format!("{grammar}/bindings.toml"))
            .parse::<toml::Table>()
            .unwrap()
    };
    let ts_bindings = bindings("typescript");
    let py_bindings = bindings("python");
    let left = ts_bindings["case"].as_array().unwrap();
    let right = py_bindings["case"].as_array().unwrap();
    assert_eq!(left.len(), right.len());
    for (a, b) in left.iter().zip(right) {
        assert_eq!(a["id"], b["id"]);
        assert_eq!(b["entry"], b["id"]);
        let head = entry_block(&ts, a["entry"].as_str().unwrap()).0[0];
        let params = head.split_once('(').unwrap().1.split_once(')').unwrap().0;
        let mut depth = 0usize;
        let mut names = Vec::new();
        for arg in params.split(|c| match c {
            '<' | '[' | '{' | '(' => {
                depth += 1;
                false
            }
            '>' | ']' | '}' | ')' => {
                depth -= 1;
                false
            }
            ',' => depth == 0,
            _ => false,
        }) {
            let mut name = String::new();
            for c in arg.trim().split_once(':').unwrap().0.chars() {
                if c.is_ascii_uppercase() {
                    name.push('_');
                }
                name.push(c.to_ascii_lowercase());
            }
            names.push(name);
        }
        assert_eq!(depth, 0);
        let entry = b["entry"].as_str().unwrap();
        let prefix = if head.starts_with("export async function ") {
            "async "
        } else {
            ""
        };
        assert_eq!(
            python_block(&py, entry).1[0],
            format!("{prefix}def {entry}({}):", names.join(", "))
        );
    }
}

#[test]
fn soundness_context_examples() {
    let python = read_soundness("python/cases.py");
    for example in [
        "async def alias_c1(user, doc_id):
    doc = await db.load_document(doc_id)
    if True:
        target = doc
        require_publisher(user, doc)
        publish(target)",
        "def loop_rebound_c2(user, doc, queue, flag):
    if flag:
        require_publisher(user, doc)
        for item in queue:
            publish(doc)
            doc = item",
        "async def one_arm_c3(user, doc_id, urgent, skip):
    if skip:
        return
    doc = await db.load_document(doc_id)
    if urgent:
        require_publisher(user, doc)
    publish(doc)",
        "async def rebound_c4(user, doc_id, draft_id):
    draft = await db.load_document(draft_id)
    doc = await db.load_document(doc_id)
    require_publisher(user, doc)
    doc = draft
    target = doc
    publish(target)",
        "async def alias_c5(user, doc_id, channels):
    doc = await db.load_document(doc_id)
    target = doc
    require_publisher(user, doc)
    for _channel in channels:
        publish(target)",
        "def stable_loop_c7(user, doc, channels, skip):
    require_publisher(user, doc)
    for _channel in channels:
        if skip:
            return
        publish(doc)",
        "async def wrong_principal_c8(user, note, doc_id, reviewer):
    doc = await db.load_document(doc_id)
    require_publisher(reviewer, doc)
    publish(doc)",
    ] {
        assert!(
            python
                .trim_end()
                .split("\n\n\n")
                .any(|block| block == example),
            "missing block: {example}"
        );
    }
    let cases_ts = read_soundness("typescript/cases.ts");
    let examples = [
        "export async function reboundC4(user: User, docId: string, draftId: string): Promise<void> {
  const draft: Document = await db.loadDocument(draftId);
  let doc: Document = await db.loadDocument(docId);
  requirePublisher(user, doc);
  doc = draft;
  const target: Document = doc;
  publish(target);
}
",
        "export async function aliasC4(user: User, docId: string): Promise<void> {
  const doc: Document = await db.loadDocument(docId);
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
        "export async function oneArmC3(user: User, docId: string, urgent: boolean, skip: boolean): Promise<void> {
  if (skip) {
    return;
  }
  const doc: Document = await db.loadDocument(docId);
  if (urgent) {
    requirePublisher(user, doc);
  }
  publish(doc);
}
",
        "export async function failureSwallowedC1(user: User, docId: string): Promise<void> {
  const doc: Document = await db.loadDocument(docId);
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
        "export async function aliasC5(user: User, docId: string, channels: readonly string[]): Promise<void> {
  const doc: Document = await db.loadDocument(docId);
  const target: Document = doc;
  requirePublisher(user, doc);
  for (const _channel of channels) {
    publish(target);
  }
}
",
        "export async function wrongResourceC6(user: User, docId: string, draftId: string): Promise<void> {
  const draft: Document = await db.loadDocument(draftId);
  const doc: Document = await db.loadDocument(docId);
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
        "export async function wrongPrincipalC8(user: User, note: string, docId: string, reviewer: User): Promise<void> {
  const doc: Document = await db.loadDocument(docId);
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

// C4 initializes a fresh alias before each publish. The check stands before the loop, so in a
// later round the row was already given to the sink and may have changed: `stable_loop` is
// Unknown(MayMutation) and no proof. Rebinding from the iterator must still report
// Unknown(UnsupportedConstruct). A loop with its check in the round proves, see
// `check_directly_before_the_sink_proves_and_its_twins_do_not`.
#[test]
fn soundness_shared_loop_const_rows_are_pinned() {
    let run = measurement();
    for lane in ["tree-sitter/typescript", "tree-sitter/tsx"] {
        for (id, cause) in [
            ("stable_loop_c4", "MayMutation"),
            ("loop_rebound_c4", "UnsupportedConstruct"),
        ] {
            let seen = run
                .observations
                .iter()
                .find(|o| o.lane.name() == lane && o.id == id)
                .expect("observed row");
            let Outcome::Reported(report) = &seen.outcome else {
                panic!("{lane} {id}: no report");
            };
            assert_eq!(report.verdict, EvidenceClass::Unknown, "{lane} {id}");
            assert_eq!(report.causes, [cause], "{lane} {id}");
        }
    }
}

/// Pairs with the check directly before the sink, for the two contexts that move it away: C5 has
/// it before a loop, and in Python C7 the truth test of an unknown object stands between check
/// and sink. The right body has to prove in every lane. Each wrong one is a finding, or Unknown
/// for the Python loop over an id, and never a proof. So these contexts keep a control that says something also where their own cases are Unknown.
#[test]
fn check_directly_before_the_sink_proves_and_its_twins_do_not() {
    let script = |typed: bool| {
        let (row, checks) = if typed {
            (": Document", "User")
        } else {
            ("", "")
        };
        let old = format!(
            "  const doc{row} = await db.loadDocument(docId);\n  const target{row} = doc;\n  requirePublisher(user, doc);\n  for (const _channel of channels) {{\n    publish(target);\n"
        );
        let new = |check: &str| {
            format!(
                "  for (const _channel of channels) {{\n    const doc{row} = await db.loadDocument(docId);\n    const target{row} = doc;\n    {check}\n    publish(target);\n"
            )
        };
        let other = if checks.is_empty() {
            "requirePublisher(doc, doc);".to_owned()
        } else {
            format!("requirePublisher(doc as unknown as {checks}, doc);")
        };
        let wrong = vec![new("// no check"), new(&other)];
        (old, new("requirePublisher(user, doc);"), wrong)
    };
    let sql = |check: &str| {
        format!(
            "    doc = await db.load_document(doc_id)\n    for _channel in channels:\n        {check}\n        db.execute(\"UPDATE documents SET status = $1 WHERE id = $2\", [status, doc_id])\n"
        )
    };
    let exit = |check: &str| {
        format!(
            "    if skip:\n        return\n    doc = await db.load_document(doc_id)\n    {check}\n    publish(doc)\n"
        )
    };
    let python_loop = (
        "    doc = await db.load_document(doc_id)\n    require_publisher(user, doc)\n    for _channel in channels:\n        db.execute(\"UPDATE documents SET status = $1 WHERE id = $2\", [status, doc.id])\n".to_owned(),
        sql("require_publisher(user, doc_id)"),
        vec![sql("pass"), sql("require_publisher(doc_id, doc_id)")],
    );
    let python_exit = (
        "    doc = await db.load_document(doc_id)\n    require_publisher(user, doc)\n    if skip:\n        return\n    publish(doc)\n".to_owned(),
        exit("require_publisher(user, doc)"),
        vec![exit("pass"), exit("require_publisher(doc, doc)")],
    );
    let corpus = load_soundness();
    let (_, bound) = pipeline::check_with(&bindings::S1, &corpus).expect("corpus");
    let mut answers = Vec::new();
    for (file, header, id, (old, right, wrong)) in [
        (
            "typescript/cases.ts",
            "function aliasC5(",
            "alias_c5",
            script(true),
        ),
        (
            "tsx/cases.tsx",
            "function aliasC5(",
            "alias_c5",
            script(true),
        ),
        (
            "javascript/cases.js",
            "function aliasC5(",
            "alias_c5",
            script(false),
        ),
        (
            "python/cases.py",
            "def sql_key_c5(",
            "sql_key_c5",
            python_loop,
        ),
        (
            "python/cases.py",
            "def straight_c7(",
            "straight_c7",
            python_exit,
        ),
    ] {
        let grammar = file.split_once('/').unwrap().0;
        let source = std::str::from_utf8(&corpus[file]).unwrap();
        assert_eq!(source.matches(header).count(), 1, "{file} {header}");
        let at = source.find(header).unwrap();
        let body = at + source[at..].find('\n').unwrap() + 1;
        assert!(source[body..].starts_with(&old), "{file} {id}: body moved");
        // The answers at the sink of the case, in every lane that reads this file.
        let measure = |text: &str| {
            assert_eq!(text.lines().count(), old.lines().count(), "{file} {id}");
            let mut edited = corpus.clone();
            let whole = format!("{}{text}{}", &source[..body], &source[body + old.len()..]);
            edited.insert(file.to_owned(), whole.into_bytes());
            let mut seen = shared::observe(&edited, &bound, &[id]);
            if grammar == "typescript" {
                seen.extend(oxc::observe(&edited, &bound, &[id]));
            }
            seen.into_iter()
                .filter(|o| o.lane.grammar == grammar)
                .map(|o| match o.outcome {
                    Outcome::Reported(r) => (o.lane.name(), r.verdict),
                    _ => panic!("{} {id}: no report", o.lane.name()),
                })
                .collect::<Vec<_>>()
        };
        for (kind, text) in [
            ("right", &right),
            ("no check", &wrong[0]),
            ("wrong user", &wrong[1]),
        ] {
            for (lane, verdict) in measure(text) {
                answers.push(format!("{lane} {id} {kind}: {verdict:?}"));
            }
        }
    }
    let mut expected = Vec::new();
    for (lane, id) in [
        ("tree-sitter/typescript", "alias_c5"),
        ("oxc/typescript", "alias_c5"),
        ("tree-sitter/tsx", "alias_c5"),
        ("tree-sitter/javascript", "alias_c5"),
        ("tree-sitter/python", "sql_key_c5"),
        ("tree-sitter/python", "straight_c7"),
    ] {
        expected.push(format!("{lane} {id} right: EstablishedUnderModel"));
        let wrong = if id == "sql_key_c5" {
            "Unknown"
        } else {
            "StaticCandidate"
        };
        expected.push(format!("{lane} {id} no check: {wrong}"));
        expected.push(format!("{lane} {id} wrong user: {wrong}"));
    }
    answers.sort();
    expected.sort();
    assert_eq!(answers, expected);
}

#[test]
fn soundness_python_credible_floor() {
    let output = scores();
    let python = output
        .summary
        .s1
        .iter()
        .find(|lane| lane.lane == "tree-sitter/python")
        .expect("Python lane");
    let controls = measurement()
        .catalog
        .scenarios
        .iter()
        .map(|s| (s.id.clone(), s.controls.clone()))
        .collect();
    let mut per_context = [0usize; CONTEXTS.len()];
    let mut families = std::collections::BTreeSet::new();
    for (lane, id) in score::credible_negatives(&output.rows, &controls) {
        if lane == python.lane {
            let (family, k) = split_id(&id);
            families.insert(family.to_owned());
            per_context[k] += 1;
        }
    }
    eprintln!(
        "Python credible negatives: {per_context:?}, {} families, Wilson upper bound {:?}",
        families.len(),
        python.credible_wilson_high
    );
    assert_eq!(per_context.iter().sum::<usize>(), python.credible_n);
    assert!(
        python.credible_n >= 40,
        "only {} credible Python negatives",
        python.credible_n
    );
}

#[test]
fn soundness_python_c0_matches_conformance() {
    const DIFFERENCES: [(&str, &str, &str); 0] = [];
    fn python_rows(matrix: &str) -> BTreeMap<&str, (&str, &str)> {
        matrix
            .lines()
            .filter_map(|line| {
                let mut fields = line.strip_prefix("tree-sitter/python\t")?.splitn(3, '\t');
                Some((
                    fields.next().unwrap(),
                    (fields.next().unwrap(), fields.next().unwrap()),
                ))
            })
            .collect()
    }
    let conf = Conformance::load();
    let baseline = python_rows(std::str::from_utf8(&conf.corpus["matrix.tsv"]).unwrap());
    let measured = python_rows(&measurement().matrix);
    let mut differences = Vec::new();
    for family in &conf.catalog.scenarios {
        let id = &family.id;
        let expected = baseline[id.as_str()];
        let actual = measured[format!("{id}_c0").as_str()];
        if actual.0 != expected.0 {
            differences.push((id.as_str(), expected.0, actual.0));
        }
    }
    differences.sort_unstable();
    assert_eq!(
        differences, DIFFERENCES,
        "measured differences: {differences:?}"
    );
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
            match ty.split_once(" = ") {
                Some((_, value)) => format!("{name} = {value};"),
                None => {
                    assert!(!ty.contains('='));
                    format!("{name};")
                }
            }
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
