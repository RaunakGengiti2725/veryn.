//! The paired soundness corpus (fixtures/soundness): its generated sources,
//! its catalog rules and its measured matrix.
//!
//! Every case is one conformance family body (context C0) with exactly one
//! context rule applied. The three corpus sources are generated from the
//! conformance TypeScript corpus by [`generate`]; a committed file that differs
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
const S1_CATALOG_DIGEST: &str = "4d780eff3711f7484d27b1efeb901d5939d7cf096eae4791b1a9d2997ed5207d";

const BLESS_SOURCES: &str = "VERYN_BLESS_SOUNDNESS";
const REGENERATE_SOURCES: &str = "VERYN_BLESS_SOUNDNESS=1 cargo test -p veryn-verify \
     --test soundness_corpus soundness_sources_are_generated, then rerun without the variable";

/// The generated corpus files, relative to [`SOUNDNESS`].
const GENERATED: [&str; 3] = [
    "scenarios.toml",
    "typescript/cases.ts",
    "typescript/bindings.toml",
];

/// Contexts of this batch, in output order.
const CONTEXTS: [usize; 5] = [0, 1, 2, 3, 4];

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
        _ => panic!("no context C{k} in this batch"),
    }
}

/// Families a context leaves out. C4 rewrites a `publish(<expr>);` sink, so the
/// SQL and loader families (fixed sink forms) and `distinct_join` (which
/// already declares `target`) are excluded.
fn excluded(family: &str, k: usize) -> bool {
    k == 4
        && matches!(
            family,
            "sql_key"
                | "sql_wrong_key"
                | "sql_nonliteral"
                | "loader_equal"
                | "loader_other"
                | "distinct_join"
        )
}

/// One family's C0 function in the conformance TypeScript source.
struct Family<'a> {
    id: &'a str,
    entry: &'a str,
    params: &'a str,
    body: Vec<&'a str>,
    /// Index of the sink line in `body`.
    sink: usize,
}

fn family<'a>(src: &'a str, case: &'a Case) -> Family<'a> {
    let lines: Vec<&str> = src.lines().collect();
    let head = format!("export function {}(", case.entry);
    let defs: Vec<usize> = (0..lines.len())
        .filter(|&i| lines[i].starts_with(&head) && lines[i].ends_with("): void {"))
        .collect();
    let [def] = defs[..] else {
        panic!("{}: {} definition lines", case.id, defs.len());
    };
    let params = &lines[def][head.len()..lines[def].len() - "): void {".len()];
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
        _ => panic!("no context C{k} in this batch"),
    }
    let entry = format!("{}C{k}", fam.entry);
    let mut block = vec![format!("export function {entry}({params}): void {{")];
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
        .take_while(|l| !l.starts_with("export function "))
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
        "# Paired soundness corpus (S1), batch 1: TypeScript, contexts C0 to C4.".to_owned(),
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
            .filter(|c| !excluded(c, case.k))
            .map(|c| format!("{c}_c{}", case.k))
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
    for case in &cases {
        let b = &ts.cases[&case.family];
        assert!(b.owner.is_none(), "{}: owner is not generated", b.id);
        let shift = if matches!(case.k, 1 | 2) { 2 } else { 0 };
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
            format!("guard_call = {}", quote(&b.guard_call)),
        ]);
        if let Some(origin) = &b.guard_origin {
            bt.push(format!("guard_origin = {}", quote(origin)));
        }
        if let Some(loader) = &b.loader_symbol {
            bt.push(format!("loader_symbol = {}", quote(loader)));
        }
    }
    let bindings_toml = bt.join("\n") + "\n";

    let files = BTreeMap::from([
        ("scenarios.toml", scenarios_toml),
        ("typescript/cases.ts", cases_ts),
        ("typescript/bindings.toml", bindings_toml),
    ]);
    Output { files }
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
    let head = format!("export function {entry}(");
    let defs: Vec<usize> = (0..lines.len())
        .filter(|&i| lines[i].starts_with(&head))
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
    assert_eq!(s1.len(), 94, "C0 to C3 hold 20 cases each and C4 holds 14");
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
            .filter(|c| !excluded(c, k))
            .map(|c| format!("{c}_c{k}"))
            .collect();
        assert_eq!(scenario.controls, want, "{}: controls", scenario.id);
        let suffix = format!("_c{k}");
        assert!(
            scenario.controls.iter().all(|c| c.ends_with(&suffix)),
            "{}: a control leaves its context",
            scenario.id
        );
    }
    assert_eq!(
        per_context,
        BTreeMap::from([(0, 20), (1, 20), (2, 20), (3, 20), (4, 14)])
    );
    for family in [
        "sql_key",
        "sql_wrong_key",
        "sql_nonliteral",
        "loader_equal",
        "loader_other",
        "distinct_join",
    ] {
        assert!(s1.get(&format!("{family}_c4")).is_none(), "{family}_c4");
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
    assert_eq!((positives, s1.len() - positives), (38, 56));
    assert_eq!(s1.digest(), S1_CATALOG_DIGEST, "reviewed soundness catalog");
}

#[test]
fn soundness_corpus_parses_under_s1_profile() {
    let conf = Conformance::load();
    let soundness = load_soundness();
    let (_, bound) = pipeline::check_with(&bindings::S1, &soundness)
        .unwrap_or_else(|e| panic!("soundness corpus: {e}"));
    let [ts] = &bound[..] else {
        panic!("{} bound grammars, want typescript only", bound.len());
    };
    assert_eq!(ts.grammar, "typescript");
    assert_eq!(ts.cases.len(), 94);
    let base = conf.typescript();
    for case in ts.cases.values() {
        let (family, _) = split_id(&case.id);
        assert_eq!(
            case.guard_sites.len(),
            base.cases[family].guard_sites.len(),
            "{}: guard sites",
            case.id
        );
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
    let one = |p: &bindings::Profile, toml: &[u8], src: &[u8], cat: &Catalog| {
        bindings::parse_with(
            p,
            "typescript",
            std::str::from_utf8(toml).expect("UTF-8"),
            src,
            cat,
        )
        .map(|b| vec![b])
    };
    let e = err(one(
        &bindings::CONFORMANCE,
        &soundness["typescript/bindings.toml"],
        &soundness["typescript/cases.ts"],
        &s1,
    ));
    assert!(e.contains("not the reviewed pin"), "(iii) {e}");
    let e = err(one(
        &bindings::S1,
        &conf.corpus["typescript/bindings.toml"],
        &conf.corpus["typescript/cases.ts"],
        &conf.catalog,
    ));
    assert!(e.contains("not the reviewed pin"), "(iv) {e}");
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
            "oxc/typescript" | "tree-sitter/typescript"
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

#[test]
fn soundness_oxc_credible_floor() {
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
    let output = pipeline::run_pipeline_with(&bindings::S1, &corpus, &corpus["matrix.tsv"], &meta)
        .expect("score soundness corpus");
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
    let entries: BTreeMap<String, String> = s1_bindings["case"]
        .as_array()
        .expect("case array")
        .iter()
        .map(|row| {
            let text = |k: &str| row[k].as_str().expect("string field").to_owned();
            (text("id"), text("entry"))
        })
        .collect();
    assert_eq!(entries.len(), s1.len(), "one binding per scenario");
    let base = conf.typescript();
    let mut bodies = BTreeMap::<Vec<&str>, &str>::new();
    for scenario in &s1.scenarios {
        let (family, _) = split_id(&scenario.id);
        let entry = &entries[&scenario.id];
        let (block, body) = entry_block(&cases_ts, entry);
        if let Some(twin) = bodies.insert(body, &scenario.id) {
            panic!("{} and {twin} have byte-equal bodies", scenario.id);
        }
        let fam = &base.cases[family];
        let needle = format!("{}(", fam.guard_call);
        let count = |lines: &[&str]| {
            lines
                .iter()
                .map(|l| l.matches(&needle).count())
                .sum::<usize>()
        };
        let (c0_block, _) = entry_block(conf.source(), &fam.entry);
        assert_eq!(
            count(&block),
            count(&c0_block),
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
    ];
    for example in examples {
        let head = example.lines().next().expect("definition line");
        assert!(
            cases_ts.contains(example),
            "{head}: block is not in cases.ts verbatim"
        );
    }
}
