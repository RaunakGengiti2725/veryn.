//! Cross-language conformance harness over `fixtures/conformance`.
//!
//! The corpus is inert data: nothing is executed or parsed as a language here.
//! These tests check the shared scenario catalog, the per-grammar bindings and
//! their byte coordinates, and the comparison of recorded outcomes. The Oxc
//! lane runs the cold TypeScript route on every scenario (`conformance/oxc.rs`);
//! sixteen tree-sitter lanes run the shared route (`conformance/shared.rs`);
//! the Bash, Elixir and Swift lanes are not connected yet and stay explicitly
//! `NotRun`.
//! Synthetic reports below exercise the comparison only.
#[path = "conformance/bindings.rs"]
mod bindings;
#[path = "conformance/catalog.rs"]
mod catalog;
#[path = "conformance/mutations.rs"]
mod mutations;
#[path = "conformance/oxc.rs"]
mod oxc;
#[path = "conformance/policy.rs"]
mod policy;
#[path = "conformance/results.rs"]
mod results;
#[path = "conformance/shared.rs"]
mod shared;

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;
use std::sync::OnceLock;

use veryn_core::evidence::EvidenceClass;

use bindings::{Bindings, Case};
use catalog::{Catalog, Expected};
use mutations::Corpus;
use results::{Frontend, Lane, Observation, Origin, Outcome, Report, Row, State, Witness};
use shared::WAVE2_LANES;

const CORPUS: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../fixtures/conformance");

/// The reviewed catalog. Changing any expected verdict, cause, evidence kind,
/// feature or control set changes this digest.
const CATALOG_DIGEST: &str = "ffa101653543b4c576830b3e21c654bcf0d2076e22779c440f4b0ec0561161d8";

/// Digest of the rendered all-`NotRun` inventory.
const INVENTORY_RENDER_DIGEST: &str =
    "d6150ed7852c869744ea1d851a969de8d1edca8452b2ecd121c5d2a9f8f0fe8b";

fn load_corpus() -> Corpus {
    let mut corpus = Corpus::new();
    let mut stack = vec![Path::new(CORPUS).to_path_buf()];
    while let Some(dir) = stack.pop() {
        for item in fs::read_dir(&dir).expect("read corpus directory") {
            let path = item.expect("corpus entry").path();
            if path.is_dir() {
                stack.push(path);
                continue;
            }
            let rel = path
                .strip_prefix(CORPUS)
                .expect("corpus-relative path")
                .components()
                .map(|c| c.as_os_str().to_str().expect("UTF-8 path").to_owned())
                .collect::<Vec<_>>()
                .join("/");
            corpus.insert(rel, fs::read(&path).expect("read corpus file"));
        }
    }
    corpus
}

/// Structure first, then the reviewed pin.
fn check(corpus: &Corpus) -> Result<(Catalog, Vec<Bindings>), String> {
    let scenarios = corpus
        .get("scenarios.toml")
        .ok_or("missing path \"scenarios.toml\" in the corpus")?;
    let text = std::str::from_utf8(scenarios).map_err(|e| format!("scenarios.toml: {e}"))?;
    let catalog = catalog::parse(text)?;
    let bound = bindings::parse_corpus(corpus, &catalog)?;
    let digest = catalog.digest();
    if digest != CATALOG_DIGEST {
        return Err(format!(
            "catalog digest {digest} differs from the reviewed pin"
        ));
    }
    Ok((catalog, bound))
}

fn corpus_ok() -> (Corpus, Catalog, Vec<Bindings>) {
    let corpus = load_corpus();
    let (catalog, bound) = check(&corpus).unwrap_or_else(|e| panic!("corpus rejected: {e}"));
    (corpus, catalog, bound)
}

fn lane(frontend: Frontend, grammar: &'static str) -> Lane {
    Lane { frontend, grammar }
}

const TS: Lane = Lane {
    frontend: Frontend::TreeSitter,
    grammar: "typescript",
};
const OXC: Lane = Lane {
    frontend: Frontend::Oxc,
    grammar: "typescript",
};

fn case<'a>(bound: &'a [Bindings], grammar: &str, id: &str) -> &'a Case {
    bound
        .iter()
        .find(|b| b.grammar == grammar)
        .and_then(|b| b.case(id))
        .unwrap_or_else(|| panic!("no case {grammar}/{id}"))
}

/// A synthetic report that matches the catalog exactly for one bound case.
fn exact_report(catalog: &Catalog, case: &Case) -> Report {
    let scenario = catalog.get(&case.id).expect("scenario");
    let mut report = Report {
        verdict: EvidenceClass::Unknown,
        entry: case.entry.clone(),
        sink: case.sink.clone(),
        line: case.line,
        column: case.column,
        call_column: case.call_column,
        causes: Vec::new(),
        origin: None,
        witness: None,
    };
    match scenario.expected {
        Expected::EstablishedUnderModel => {
            report.verdict = EvidenceClass::EstablishedUnderModel;
            let (line, column) = case.guard_sites[0];
            report.origin = Some(Origin {
                symbol: case.guard_symbol.clone(),
                line,
                column,
            });
        }
        Expected::StaticCandidate => {
            report.verdict = EvidenceClass::StaticCandidate;
            report.witness = Some(Witness {
                definite: true,
                missing: results::required_permission(&case.policy).into(),
                line: case.line,
                column: case.call_column,
            });
        }
        Expected::Unknown => {
            report.causes = scenario
                .causes
                .iter()
                .map(|c| c.as_str().to_owned())
                .collect();
        }
    }
    report
}

// Retain the sorted path/byte pairs so an edited corpus cannot reuse the real run.
fn cached_observations(
    cache: &OnceLock<(Corpus, Vec<Observation>)>,
    corpus: &Corpus,
    observe: impl FnOnce() -> Vec<Observation>,
) -> Vec<Observation> {
    let (original, observations) = cache.get_or_init(|| (corpus.clone(), observe()));
    assert!(
        original == corpus,
        "cached observations belong to a different corpus"
    );
    observations.clone()
}

/// The Oxc lane's observations, one route run per scenario, shared by the
/// tests that only read them.
fn oxc_observations(corpus: &Corpus, catalog: &Catalog, bound: &[Bindings]) -> Vec<Observation> {
    static RUN: OnceLock<(Corpus, Vec<Observation>)> = OnceLock::new();
    cached_observations(&RUN, corpus, || {
        let ids: Vec<&str> = catalog.sorted_ids().collect();
        oxc::observe(corpus, bound, &ids)
    })
}

#[test]
#[should_panic(expected = "cached observations belong to a different corpus")]
fn oxc_observations_rejects_a_different_corpus() {
    let (corpus, catalog, bound) = corpus_ok();
    oxc_observations(&corpus, &catalog, &bound);
    oxc_observations(&twin_corpus(None), &catalog, &bound);
}

/// The shared-route tree-sitter lanes' observations, one route
/// run per lane and scenario, shared by the tests that only read them.
fn shared_observations(corpus: &Corpus, catalog: &Catalog, bound: &[Bindings]) -> Vec<Observation> {
    static RUN: OnceLock<(Corpus, Vec<Observation>)> = OnceLock::new();
    cached_observations(&RUN, corpus, || {
        let ids: Vec<&str> = catalog.sorted_ids().collect();
        shared::observe(corpus, bound, &ids)
    })
}

#[test]
#[should_panic(expected = "cached observations belong to a different corpus")]
fn shared_observations_rejects_a_different_corpus() {
    let (corpus, catalog, bound) = corpus_ok();
    shared_observations(&corpus, &catalog, &bound);
    shared_observations(&twin_corpus(None), &catalog, &bound);
}

/// The lanes the shared-route adapter fills.
fn shared_lanes() -> Vec<Lane> {
    shared::LANES.iter().map(|s| s.lane).collect()
}

/// The measured matrix: the inventory with the Oxc lane's placeholders
/// replaced by `oxc` observations and the shared-route lanes' placeholders by
/// `shared` observations. The other tree-sitter lanes stay `NotRun`.
fn measured(
    catalog: &Catalog,
    bound: &[Bindings],
    oxc: Vec<Observation>,
    shared: Vec<Observation>,
) -> Vec<Observation> {
    let replaced = shared_lanes();
    results::inventory(catalog, bound)
        .into_iter()
        .filter(|o| o.lane != OXC && !replaced.contains(&o.lane))
        .chain(oxc)
        .chain(shared)
        .collect()
}

/// The inventory with `lanes` replaced by exact synthetic reports.
fn synthetic(catalog: &Catalog, bound: &[Bindings], lanes: &[Lane]) -> Vec<Observation> {
    results::inventory(catalog, bound)
        .into_iter()
        .map(|mut obs| {
            if lanes.contains(&obs.lane) {
                let grammar = obs.lane.grammar;
                obs.outcome =
                    Outcome::Reported(exact_report(catalog, case(bound, grammar, &obs.id)));
            }
            obs
        })
        .collect()
}

fn report_mut<'a>(obs: &'a mut [Observation], lane: Lane, id: &str) -> &'a mut Report {
    let found = obs
        .iter_mut()
        .find(|o| o.lane == lane && o.id == id)
        .unwrap_or_else(|| panic!("no observation {} {id}", lane.name()));
    match &mut found.outcome {
        Outcome::Reported(r) => r,
        _ => panic!("{} {id} is not a report", lane.name()),
    }
}

fn row<'a>(rows: &'a [Row], lane: Lane, id: &str) -> &'a Row {
    rows.iter()
        .find(|r| r.lane == lane && r.id == id)
        .unwrap_or_else(|| panic!("no row {} {id}", lane.name()))
}

fn counts(rows: &[Row]) -> BTreeMap<State, usize> {
    let mut m = BTreeMap::new();
    for r in rows {
        *m.entry(r.state).or_insert(0) += 1;
    }
    m
}

/// Deterministic Fisher-Yates permutation from a fixed linear congruential seed.
fn shuffled<T: Clone>(items: &[T], mut seed: u64) -> Vec<T> {
    let mut out = items.to_vec();
    for i in (1..out.len()).rev() {
        seed = seed
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        let j = usize::try_from((seed >> 33) % (i as u64 + 1)).expect("index");
        out.swap(i, j);
    }
    out
}

#[test]
fn exact_scenarios() {
    let (corpus, catalog, _) = corpus_ok();
    assert_eq!(catalog.len(), 20, "scenario count");
    let ids: BTreeSet<&str> = catalog.sorted_ids().collect();
    assert_eq!(ids.len(), 20, "unique ids");
    let mut by_kind: BTreeMap<Expected, usize> = BTreeMap::new();
    for s in &catalog.scenarios {
        *by_kind.entry(s.expected).or_insert(0) += 1;
    }
    assert_eq!(by_kind.get(&Expected::EstablishedUnderModel), Some(&8));
    assert_eq!(by_kind.get(&Expected::StaticCandidate), Some(&7));
    assert_eq!(by_kind.get(&Expected::Unknown), Some(&5));
    assert_eq!(catalog.digest(), CATALOG_DIGEST, "reviewed catalog pin");

    // Reordering intact rows keeps the catalog, its pin and every result.
    let text = String::from_utf8(corpus["scenarios.toml"].clone()).expect("UTF-8");
    let header_end = text.find("[[scenario]]").expect("first row");
    let mut rows: Vec<String> = catalog
        .scenarios
        .iter()
        .map(|s| mutations::block(&text, &s.id).trim_end().to_owned())
        .collect();
    rows.reverse();
    let reordered = format!("{}{}\n", &text[..header_end], rows.join("\n\n"));
    assert_ne!(reordered, text);
    let mut corpus2 = corpus.clone();
    corpus2.insert("scenarios.toml".into(), reordered.into_bytes());
    let (catalog2, bound2) = check(&corpus2).expect("reordered catalog accepted");
    assert_eq!(catalog2.digest(), CATALOG_DIGEST);
    assert_ne!(
        catalog2.scenarios.first().map(|s| &s.id),
        catalog.scenarios.first().map(|s| &s.id)
    );
    let (_, bound) = check(&corpus).expect("corpus");
    let obs = synthetic(&catalog, &bound, &[TS]);
    let obs2 = synthetic(&catalog2, &bound2, &[TS]);
    assert_eq!(
        results::evaluate(&catalog, &bound, &obs),
        results::evaluate(&catalog2, &bound2, &obs2),
        "results survive reordering"
    );

    // Prose is outside the pin; semantics are inside it.
    let mut prose = corpus.clone();
    mutations_edit(
        &mut prose,
        "scenarios.toml",
        "The checker succeeds",
        "The check succeeds",
    );
    assert!(check(&prose).is_ok(), "description wording is not pinned");
}

fn mutations_edit(corpus: &mut Corpus, path: &str, old: &str, new: &str) {
    let t = String::from_utf8(corpus[path].clone()).expect("UTF-8");
    assert!(t.contains(old));
    corpus.insert(path.into(), t.replacen(old, new, 1).into_bytes());
}

#[test]
fn complete_bindings() {
    let (corpus, catalog, bound) = corpus_ok();
    assert_eq!(bound.len(), 19, "nineteen source and binding pairs");
    let grammars: Vec<&str> = bound.iter().map(|b| b.grammar.as_str()).collect();
    let expected: Vec<&str> = bindings::SOURCES.iter().map(|(g, _)| *g).collect();
    assert_eq!(grammars, expected);
    let mut unique = BTreeSet::new();
    for b in &bound {
        let ids: Vec<&str> = b.cases.keys().map(String::as_str).collect();
        let want: Vec<&str> = catalog.sorted_ids().collect();
        assert_eq!(ids, want, "{}: exactly the catalog ids", b.grammar);
        let entries: BTreeSet<&str> = b.cases.values().map(|c| c.entry.as_str()).collect();
        assert_eq!(entries.len(), 20, "{}: distinct entries", b.grammar);
        assert!(corpus.contains_key(&format!("{}/{}", b.grammar, b.source)));
        for c in b.cases.values() {
            assert_eq!(c.source, b.source);
            assert!(c.guard_symbol.len() > 1 && c.sink_symbol.len() > 1);
            unique.insert((b.grammar.clone(), c.id.clone()));
        }
    }
    assert_eq!(unique.len(), 380, "380 unique case bindings");
    let paths: BTreeSet<&str> = corpus.keys().map(String::as_str).collect();
    assert_eq!(paths.len(), 3 + 2 * 19, "no extra corpus files");

    // The Oxc lane reuses the TypeScript bindings; TSX is bound on its own.
    let ts = case(&bound, "typescript", "straight");
    let tsx = case(&bound, "tsx", "straight");
    assert_eq!(ts.entry, tsx.entry);
    assert_eq!(
        (ts.source.as_str(), tsx.source.as_str()),
        ("cases.ts", "cases.tsx")
    );
    let tsx_src = std::str::from_utf8(&corpus["tsx/cases.tsx"]).expect("UTF-8");
    assert!(
        tsx_src.contains("<p className="),
        "TSX carries real JSX syntax"
    );
    assert!(
        !std::str::from_utf8(&corpus["typescript/cases.ts"])
            .expect("UTF-8")
            .contains("<p ")
    );

    // Unsupported: a grammar without bound cases is not silently accepted.
    let err = bindings::parse("unregistered", "", b"", &catalog).expect_err("unbound grammar");
    assert!(err.contains("unbound grammar"), "{err}");
    // Every registry grammar is bound, so the unbound paths below run on a
    // test-local slice without one grammar.
    let sources: BTreeSet<&str> = bindings::SOURCES.iter().map(|(g, _)| *g).collect();
    let registered = results::REGISTRY
        .iter()
        .filter(|g| sources.contains(**g))
        .count();
    assert_eq!(
        (registered, results::REGISTRY.len()),
        (19, 19),
        "every registry grammar is in SOURCES"
    );
}

#[test]
fn terminal_positions() {
    let (corpus, _, bound) = corpus_ok();
    let mut checked = 0;
    for b in &bound {
        let src = &corpus[&format!("{}/{}", b.grammar, b.source)];
        let lines: Vec<&[u8]> = src.split(|&x| x == b'\n').collect();
        let mut coords = BTreeSet::new();
        for c in b.cases.values() {
            let line = lines[c.line - 1];
            let name = &line[c.column - 1..c.column - 1 + c.sink.len()];
            assert_eq!(
                name,
                c.sink.as_bytes(),
                "{}/{} terminal spelling",
                b.grammar,
                c.id
            );
            let open = bindings::call_open(&b.grammar).as_bytes();
            let after = c.column - 1 + c.sink.len();
            assert_eq!(&line[after..after + open.len()], open);
            let site = &line[c.call_column - 1..c.call_column - 1 + c.site.len()];
            assert_eq!(
                site,
                c.site.as_bytes(),
                "{}/{} whole-call site",
                b.grammar,
                c.id
            );
            assert!(c.call_column <= c.column);
            assert!(
                coords.insert((c.line, c.column)),
                "{}/{} distinct coordinates",
                b.grammar,
                c.id
            );
            checked += 1;
        }
    }
    assert_eq!(checked, 380);

    // Case-sensitive terminal and qualified call starts are kept apart.
    let go = case(&bound, "go", "straight");
    assert_eq!(
        (go.sink.as_str(), go.site.as_str()),
        ("Publish", "store.Publish(")
    );
    assert_eq!(go.column - go.call_column, "store.".len());
    let cs = case(&bound, "csharp", "straight");
    assert_eq!(cs.sink, "Publish");
    let ts_sql = case(&bound, "typescript", "sql_key");
    assert_eq!(
        (ts_sql.sink.as_str(), ts_sql.column - ts_sql.call_column),
        ("execute", 3)
    );

    // A multibyte prefix is accepted when the columns count its bytes.
    let mut corpus2 = corpus.clone();
    mutations::multibyte_control(&mut corpus2);
    let (_, bound2) = check(&corpus2).expect("multibyte control accepted");
    assert_eq!(case(&bound2, "typescript", "straight").column, 12);
}

#[test]
fn paired_controls() {
    let (_, catalog, _) = corpus_ok();
    let mut references = 0;
    for s in &catalog.scenarios {
        let kinds: BTreeSet<Expected> = s
            .controls
            .iter()
            .map(|c| catalog.get(c).expect("valid control").expected)
            .collect();
        references += s.controls.len();
        match s.expected {
            Expected::EstablishedUnderModel => {
                assert!(kinds.contains(&Expected::StaticCandidate), "{}", s.id)
            }
            Expected::StaticCandidate => {
                assert!(kinds.contains(&Expected::EstablishedUnderModel), "{}", s.id)
            }
            Expected::Unknown => {
                assert!(kinds.contains(&Expected::StaticCandidate), "{}", s.id);
                assert!(kinds.contains(&Expected::EstablishedUnderModel), "{}", s.id);
            }
        }
        assert!(!s.controls.contains(&s.id));
    }
    assert_eq!(references, 32, "control references");
}

#[test]
fn reject_mutations() {
    let corpus = load_corpus();
    assert!(check(&corpus).is_ok(), "unmodified control accepted");
    let mut control = corpus.clone();
    mutations::multibyte_control(&mut control);
    assert!(check(&control).is_ok(), "multibyte control accepted");
    let all = mutations::all();
    let mut names = BTreeSet::new();
    let mut detected = Vec::new();
    for m in &all {
        assert!(names.insert(m.name), "duplicate mutation name {}", m.name);
        let mut mutated = corpus.clone();
        (m.apply)(&mut mutated);
        assert_ne!(mutated, corpus, "{} changed nothing", m.name);
        match check(&mutated) {
            Ok(_) => panic!("mutation {} was accepted", m.name),
            Err(e) => {
                assert!(
                    e.contains(m.error),
                    "mutation {}: error {e:?} lacks {:?}",
                    m.name,
                    m.error
                );
                detected.push(format!("{}: {e}", m.name));
            }
        }
    }
    eprintln!(
        "detected {} corpus mutations:\n{}",
        detected.len(),
        detected.join("\n")
    );
    assert_eq!(detected.len(), all.len());
    assert!(all.len() >= 40, "mutation coverage");
}

#[test]
fn matrix_all_lanes() {
    let (corpus, catalog, bound) = corpus_ok();
    let lanes = results::lanes();
    assert_eq!(lanes.len(), 20);
    assert!(
        results::REGISTRY.windows(2).all(|w| w[0] < w[1]),
        "registry in strict grammar id order"
    );
    for (g, _) in bindings::SOURCES {
        assert!(results::REGISTRY.contains(&g), "{g} is a registry grammar");
    }
    assert_eq!(lanes.last(), Some(&OXC), "Oxc comparison lane last");
    assert_eq!(
        lanes
            .iter()
            .filter(|l| l.frontend == Frontend::TreeSitter)
            .count(),
        19
    );
    let names: BTreeSet<String> = lanes.iter().map(|l| l.name()).collect();
    assert_eq!(
        names.len(),
        20,
        "channel identity includes frontend and grammar"
    );

    let inventory = results::inventory(&catalog, &bound);
    assert_eq!(inventory.len(), 400);
    let keys: BTreeSet<(Lane, &str)> = inventory.iter().map(|o| (o.lane, o.id.as_str())).collect();
    assert_eq!(keys.len(), 400, "unique observations");
    for o in &inventory {
        let Outcome::NotRun(reason) = &o.outcome else {
            panic!("{} {}: inventory holds only NotRun", o.lane.name(), o.id)
        };
        assert!(!reason.trim().is_empty());
    }
    assert_eq!(
        counts(&results::evaluate(&catalog, &bound, &inventory).expect("inventory evaluates")),
        BTreeMap::from([(State::NotRun, 400)]),
        "the inventory alone has zero passes"
    );
    let oxc = oxc_observations(&corpus, &catalog, &bound);
    let rows = results::evaluate(
        &catalog,
        &bound,
        &measured(
            &catalog,
            &bound,
            oxc,
            shared_observations(&corpus, &catalog, &bound),
        ),
    )
    .expect("measured matrix evaluates");
    assert_eq!(rows.len(), 400);
    assert_eq!(
        counts(&rows),
        BTreeMap::from([
            (State::Passed, 100),
            (State::Failed, 238),
            (State::Unsupported, 2),
            (State::NotRun, 60)
        ]),
        "only the Oxc lane and the sixteen shared-route lanes run"
    );
    for l in &lanes {
        assert_eq!(
            rows.iter().filter(|r| r.lane == *l).count(),
            20,
            "{}",
            l.name()
        );
    }
    assert!(
        rows.iter()
            .all(|r| r.detail != "no idiomatic cases bound for this grammar"),
        "every lane is bound on the full slice"
    );
    // A slice without lua's bindings marks its lane as unbound.
    let unbound: Vec<_> = bound
        .iter()
        .filter(|b| b.grammar != "lua")
        .cloned()
        .collect();
    let unbound_rows =
        results::evaluate(&catalog, &unbound, &results::inventory(&catalog, &unbound))
            .expect("inventory without lua evaluates");
    let lua = row(&unbound_rows, lane(Frontend::TreeSitter, "lua"), "straight");
    assert_eq!(lua.detail, "no idiomatic cases bound for this grammar");
    assert_eq!(
        row(&rows, TS, "straight").detail,
        "proof at the bound checker"
    );
    assert_eq!(
        row(&rows, lane(Frontend::TreeSitter, "python"), "straight").detail,
        "proof at the bound checker"
    );
    assert_eq!(
        row(&rows, lane(Frontend::TreeSitter, "bash"), "straight").detail,
        "adapter not connected to the conformance harness"
    );
    let placeholder = inventory
        .iter()
        .find(|o| o.lane == OXC && o.id == "straight")
        .expect("Oxc placeholder");
    assert_eq!(
        placeholder.outcome,
        Outcome::NotRun("Oxc route not connected to the conformance harness".into()),
        "the inventory placeholder the Oxc lane replaces"
    );
    assert_eq!(row(&rows, OXC, "straight").state, State::Passed);
    assert_eq!(
        row(&rows, OXC, "straight").detail,
        "proof at the bound checker"
    );
}

#[test]
fn missing_is_not_passed() {
    let (corpus, catalog, bound) = corpus_ok();
    let perfect = synthetic(&catalog, &bound, &[TS]);
    // Skipping any single row rejects the matrix rather than passing it.
    for skip in [0, 150, 399] {
        let mut obs = perfect.clone();
        let gone = obs.remove(skip);
        let err = results::evaluate(&catalog, &bound, &obs).expect_err("skipped row");
        assert!(err.contains("missing observation"), "{err}");
        assert!(err.contains(&gone.id), "{err}");
    }
    // Unsupported and NotRun never count as passes and need a reason.
    let mut obs = perfect.clone();
    for o in obs.iter_mut().filter(|o| o.lane == TS) {
        o.outcome = Outcome::Unsupported("construct not lowered".into());
    }
    let rows = results::evaluate(&catalog, &bound, &obs).expect("unsupported lane");
    assert_eq!(
        counts(&rows),
        BTreeMap::from([(State::Unsupported, 20), (State::NotRun, 380)])
    );
    for reason in ["", "   "] {
        let mut obs = perfect.clone();
        obs[0].outcome = Outcome::NotRun(reason.into());
        assert!(
            results::evaluate(&catalog, &bound, &obs)
                .expect_err("empty reason")
                .contains("reason")
        );
        obs[0].outcome = Outcome::Unsupported(reason.into());
        assert!(
            results::evaluate(&catalog, &bound, &obs)
                .expect_err("empty reason")
                .contains("reason")
        );
    }
    // A lane with one Unsupported scenario loses that scenario's paired passes.
    let mut obs = perfect.clone();
    let o = obs
        .iter_mut()
        .find(|o| o.lane == TS && o.id == "wrong_resource")
        .expect("row");
    o.outcome = Outcome::Unsupported("not lowered".into());
    let rows = results::evaluate(&catalog, &bound, &obs).expect("evaluates");
    assert_eq!(row(&rows, TS, "wrong_resource").state, State::Unsupported);
    assert_eq!(row(&rows, TS, "straight").state, State::Failed);
    assert!(row(&rows, TS, "straight").detail.contains("wrong_resource"));
    // An unbound lane cannot carry a report (lua is unbound in this slice).
    let unbound: Vec<_> = bound
        .iter()
        .filter(|b| b.grammar != "lua")
        .cloned()
        .collect();
    results::evaluate(&catalog, &unbound, &perfect)
        .expect("control: no report on the unbound lane");
    let mut obs = perfect.clone();
    let lua = lane(Frontend::TreeSitter, "lua");
    let ts_report = report_mut(&mut obs, TS, "straight").clone();
    let o = obs
        .iter_mut()
        .find(|o| o.lane == lua && o.id == "straight")
        .expect("row");
    o.outcome = Outcome::Reported(ts_report);
    assert!(
        results::evaluate(&catalog, &unbound, &obs)
            .expect_err("unbound")
            .contains("unbound case")
    );
    // The Oxc adapter path fails closed the same way: a dropped, duplicated or
    // unknown-case Oxc observation rejects the measured matrix.
    let oxc = oxc_observations(&corpus, &catalog, &bound);
    results::evaluate(
        &catalog,
        &bound,
        &measured(
            &catalog,
            &bound,
            oxc.clone(),
            shared_observations(&corpus, &catalog, &bound),
        ),
    )
    .expect("control: the measured matrix evaluates");
    let mut dropped = oxc.clone();
    let gone = dropped.remove(7);
    let err = results::evaluate(
        &catalog,
        &bound,
        &measured(
            &catalog,
            &bound,
            dropped,
            shared_observations(&corpus, &catalog, &bound),
        ),
    )
    .expect_err("dropped Oxc row");
    assert!(
        err.contains("missing observation") && err.contains(&gone.id),
        "{err}"
    );
    let mut doubled = oxc.clone();
    doubled.push(oxc[0].clone());
    let err = results::evaluate(
        &catalog,
        &bound,
        &measured(
            &catalog,
            &bound,
            doubled,
            shared_observations(&corpus, &catalog, &bound),
        ),
    )
    .expect_err("duplicate Oxc row");
    assert!(err.contains("duplicate observation"), "{err}");
    let mut foreign = oxc.clone();
    foreign.extend(oxc::observe(&corpus, &bound, &["no_such_case"]));
    assert!(matches!(&foreign[20].outcome, Outcome::Unsupported(r) if !r.trim().is_empty()));
    let err = results::evaluate(
        &catalog,
        &bound,
        &measured(
            &catalog,
            &bound,
            foreign,
            shared_observations(&corpus, &catalog, &bound),
        ),
    )
    .expect_err("unknown Oxc case");
    assert!(err.contains("foreign scenario"), "{err}");
}

#[test]
fn oxc_lane_runs_every_scenario() {
    let (corpus, catalog, bound) = corpus_ok();
    let oxc = oxc_observations(&corpus, &catalog, &bound);
    let ids: Vec<&str> = catalog.sorted_ids().collect();
    assert_eq!(oxc.len(), 20);
    assert_eq!(oxc.iter().map(|o| o.id.as_str()).collect::<Vec<_>>(), ids);
    for o in &oxc {
        assert_eq!(o.lane, OXC, "{}", o.id);
        match &o.outcome {
            Outcome::Reported(_) => {}
            Outcome::Unsupported(reason) => assert!(!reason.trim().is_empty(), "{}", o.id),
            Outcome::NotRun(reason) => panic!("{}: Oxc row not run: {reason}", o.id),
        }
    }
    let rows = results::evaluate(
        &catalog,
        &bound,
        &measured(
            &catalog,
            &bound,
            oxc,
            shared_observations(&corpus, &catalog, &bound),
        ),
    )
    .expect("measured matrix evaluates");
    let connected = shared_lanes();
    let tree_sitter: Vec<&Row> = rows
        .iter()
        .filter(|r| r.lane.frontend == Frontend::TreeSitter && !connected.contains(&r.lane))
        .collect();
    assert_eq!(tree_sitter.len(), 60);
    for r in tree_sitter {
        assert_eq!(r.state, State::NotRun, "{} {}", r.lane.name(), r.id);
        assert_eq!(
            r.detail,
            "adapter not connected to the conformance harness",
            "{} {}",
            r.lane.name(),
            r.id
        );
    }
}

/// The Oxc lane as measured on the reviewed corpus, (scenario, state, detail).
const OXC_MEASURED: [(&str, State, &str); 20] = [
    ("alias", State::Passed, "proof at the bound checker"),
    ("both_arms", State::Passed, "proof at the bound checker"),
    ("distinct_join", State::Passed, "exact causes"),
    ("dynamic_call", State::Passed, "exact causes"),
    ("failure_exits", State::Passed, "proof at the bound checker"),
    (
        "failure_swallowed",
        State::Passed,
        "definite missing-step witness",
    ),
    (
        "imported_check",
        State::Passed,
        "proof at the bound checker",
    ),
    // The awaited load makes the row guard cover the key argument.
    ("loader_equal", State::Passed, "proof at the bound checker"),
    (
        "loader_other",
        State::Passed,
        "definite missing-step witness",
    ),
    ("loop_rebound", State::Passed, "exact causes"),
    ("one_arm", State::Passed, "definite missing-step witness"),
    ("rebound", State::Passed, "definite missing-step witness"),
    ("shadowed_check", State::Passed, "exact causes"),
    ("sql_key", State::Passed, "proof at the bound checker"),
    ("sql_nonliteral", State::Passed, "exact causes"),
    (
        "sql_wrong_key",
        State::Passed,
        "definite missing-step witness",
    ),
    ("stable_loop", State::Passed, "proof at the bound checker"),
    ("straight", State::Passed, "proof at the bound checker"),
    (
        "wrong_principal",
        State::Passed,
        "definite missing-step witness",
    ),
    (
        "wrong_resource",
        State::Passed,
        "definite missing-step witness",
    ),
];

#[test]
fn oxc_lane_matches_measured_states() {
    let (corpus, catalog, bound) = corpus_ok();
    let oxc = oxc_observations(&corpus, &catalog, &bound);
    let rows = results::evaluate(
        &catalog,
        &bound,
        &measured(
            &catalog,
            &bound,
            oxc,
            shared_observations(&corpus, &catalog, &bound),
        ),
    )
    .expect("measured matrix evaluates");
    let got: Vec<(&str, State, &str)> = rows
        .iter()
        .filter(|r| r.lane == OXC)
        .map(|r| (r.id.as_str(), r.state, r.detail.as_str()))
        .collect();
    assert_eq!(got, OXC_MEASURED);
}

#[test]
fn oxc_lane_never_proves_a_non_proof_case() {
    let (corpus, catalog, bound) = corpus_ok();
    let mut proofs = 0;
    for o in oxc_observations(&corpus, &catalog, &bound) {
        let expected = catalog.get(&o.id).expect("scenario").expected;
        let Outcome::Reported(report) = &o.outcome else {
            continue;
        };
        if expected == Expected::EstablishedUnderModel {
            proofs += usize::from(report.verdict == EvidenceClass::EstablishedUnderModel);
        } else {
            assert_ne!(
                report.verdict,
                EvidenceClass::EstablishedUnderModel,
                "{}: proof on a {expected:?} case",
                o.id
            );
        }
    }
    // Control: the check is not vacuous; the route does prove the proof cases
    // it can model.
    assert_eq!(proofs, 8);
}

/// The checked-in result matrix (`fixtures/conformance/matrix.tsv`).
const MATRIX: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../fixtures/conformance/matrix.tsv"
);

/// Set to `1` to rewrite `matrix.tsv`. A bless run always fails.
const BLESS_MATRIX: &str = "VERYN_BLESS_MATRIX";

const REGENERATE_MATRIX: &str = "VERYN_BLESS_MATRIX=1 cargo test -p veryn-verify \
     --test conformance matrix_file_is_current, then rerun without the variable";

/// The public feature-by-language matrix is the exact render of the full
/// measured run, never a hand-edited table. Drift fails; a missing file fails.
#[test]
fn matrix_file_is_current() {
    let bless = std::env::var(BLESS_MATRIX).as_deref() == Ok("1");
    let mut corpus = load_corpus();
    if bless {
        // Only a bless run may start without the file; it still fails below.
        corpus.entry("matrix.tsv".to_owned()).or_default();
    }
    let (catalog, bound) = check(&corpus).unwrap_or_else(|e| panic!("corpus rejected: {e}"));
    let oxc = oxc_observations(&corpus, &catalog, &bound);
    let rows = results::evaluate(
        &catalog,
        &bound,
        &measured(
            &catalog,
            &bound,
            oxc,
            shared_observations(&corpus, &catalog, &bound),
        ),
    )
    .expect("measured matrix evaluates");
    let text = results::render(&rows);
    if bless {
        fs::write(MATRIX, &text).unwrap_or_else(|e| panic!("write {MATRIX}: {e}"));
        panic!("matrix.tsv rewritten; rerun without {BLESS_MATRIX}");
    }
    let on_disk = fs::read(MATRIX)
        .unwrap_or_else(|e| panic!("read {MATRIX}: {e}; regenerate with {REGENERATE_MATRIX}"));
    assert_eq!(
        corpus.get("matrix.tsv"),
        Some(&on_disk),
        "the corpus guard and the drift check read the same matrix.tsv"
    );
    let on_disk = String::from_utf8(on_disk).expect("matrix.tsv is UTF-8");
    if on_disk != text {
        let line = on_disk
            .lines()
            .zip(text.lines())
            .position(|(a, b)| a != b)
            .unwrap_or_else(|| on_disk.lines().count().min(text.lines().count()));
        panic!(
            "matrix.tsv differs from the measured run at line {}; regenerate with {REGENERATE_MATRIX}",
            line + 1
        );
    }
}

#[test]
fn oxc_lane_is_repeatable() {
    let (corpus, catalog, bound) = corpus_ok();
    let ids: Vec<&str> = catalog.sorted_ids().collect();
    let mut reversed = ids.clone();
    reversed.reverse();
    let render = |oxc: Vec<Observation>| {
        results::render(
            &results::evaluate(
                &catalog,
                &bound,
                &measured(
                    &catalog,
                    &bound,
                    oxc,
                    shared_observations(&corpus, &catalog, &bound),
                ),
            )
            .expect("measured matrix evaluates"),
        )
    };
    let first = oxc::observe(&corpus, &bound, &ids);
    let second = oxc::observe(&corpus, &bound, &ids);
    let mut backward = oxc::observe(&corpus, &bound, &reversed);
    assert_eq!(first, second);
    let text = render(first.clone());
    assert_eq!(text, render(second));
    assert_eq!(text, render(backward.clone()));
    backward.reverse();
    assert_eq!(
        first, backward,
        "case order does not change any observation"
    );
}

/// Apply `f` to a copy of `base` and evaluate it.
fn eval_with(
    catalog: &Catalog,
    bound: &[Bindings],
    base: &[Observation],
    f: impl FnOnce(&mut Vec<Observation>),
) -> Result<Vec<Row>, String> {
    let mut obs = base.to_vec();
    f(&mut obs);
    results::evaluate(catalog, bound, &obs)
}

#[test]
fn compare_evidence() {
    let (_, catalog, bound) = corpus_ok();
    let perfect = synthetic(&catalog, &bound, &[TS, OXC]);
    let rows = results::evaluate(&catalog, &bound, &perfect).expect("exact synthetic reports");
    assert_eq!(
        counts(&rows),
        BTreeMap::from([(State::Passed, 40), (State::NotRun, 360)]),
        "only the synthetic lanes match"
    );

    let mut detected = Vec::new();
    let mut failed = |name: &str, f: &dyn Fn(&mut Vec<Observation>), id: &str, detail: &str| {
        let rows = eval_with(&catalog, &bound, &perfect, |o| f(o))
            .unwrap_or_else(|e| panic!("{name}: {e}"));
        let r = row(&rows, TS, id);
        assert_eq!(r.state, State::Failed, "{name}");
        assert!(r.detail.contains(detail), "{name}: {}", r.detail);
        assert_eq!(
            row(&rows, OXC, id).state,
            State::Passed,
            "{name}: other lane untouched"
        );
        detected.push(format!("{name}: Failed {id} ({})", r.detail));
        rows
    };
    // Wrong verdict fails, and the paired control fails with it.
    let rows = failed(
        "wrong_verdict",
        &|o| {
            let r = report_mut(o, TS, "wrong_resource");
            r.verdict = EvidenceClass::EstablishedUnderModel;
            r.witness = None;
            r.origin = Some(Origin {
                symbol: "./auth#requirePublisher".into(),
                line: 1,
                column: 1,
            });
        },
        "wrong_resource",
        "verdict EstablishedUnderModel, expected StaticCandidate",
    );
    let straight = row(&rows, TS, "straight");
    assert_eq!(
        (straight.state, straight.detail.as_str()),
        (State::Failed, "paired controls not passed: wrong_resource")
    );
    // Wrong cause fails even though every control of the scenario passes.
    let rows = failed(
        "wrong_cause",
        &|o| report_mut(o, TS, "shadowed_check").causes = vec!["OpaqueCall".into()],
        "shadowed_check",
        "causes [\"OpaqueCall\"]",
    );
    // Its own controls still match; those that pair with it lose their pass.
    assert_eq!(row(&rows, TS, "wrong_principal").state, State::Passed);
    for c in ["imported_check", "dynamic_call"] {
        let r = row(&rows, TS, c);
        assert_eq!(
            (r.state, r.detail.as_str()),
            (State::Failed, "paired controls not passed: shadowed_check"),
            "{c}"
        );
    }
    failed(
        "extra_cause",
        &|o| {
            report_mut(o, TS, "dynamic_call")
                .causes
                .push("OpaqueCall".into())
        },
        "dynamic_call",
        "causes",
    );
    failed(
        "other_verdict",
        &|o| {
            let r = report_mut(o, TS, "dynamic_call");
            r.verdict = EvidenceClass::ReproducedViolation;
            r.causes.clear();
        },
        "dynamic_call",
        "verdict ReproducedViolation",
    );
    failed(
        "proof_without_origin",
        &|o| report_mut(o, TS, "alias").origin = None,
        "alias",
        "without an origin",
    );
    failed(
        "proof_from_other_symbol",
        &|o| {
            if let Some(origin) = &mut report_mut(o, TS, "alias").origin {
                origin.symbol = "./hooks#requirePublisher".into();
            }
        },
        "alias",
        "not the bound checker",
    );
    failed(
        "candidate_without_witness",
        &|o| report_mut(o, TS, "rebound").witness = None,
        "rebound",
        "without a missing-step witness",
    );
    failed(
        "indefinite_witness",
        &|o| {
            if let Some(w) = &mut report_mut(o, TS, "rebound").witness {
                w.definite = false;
            }
        },
        "rebound",
        "not definite",
    );

    let mut rejected = |name: &str, f: &dyn Fn(&mut Vec<Observation>), error: &str| {
        let err = eval_with(&catalog, &bound, &perfect, |o| f(o)).expect_err(name);
        assert!(err.contains(error), "{name}: {err}");
        detected.push(format!("{name}: rejected ({err})"));
    };
    let ts_witness = |o: &mut Vec<Observation>, id: &str| {
        let c = case(&bound, "typescript", id);
        report_mut(o, TS, id).witness = Some(Witness {
            definite: true,
            missing: "Allowed".into(),
            line: c.line,
            column: c.call_column,
        });
    };
    rejected(
        "extra_witness",
        &|o| ts_witness(o, "straight"),
        "inconsistent evidence for EstablishedUnderModel",
    );
    rejected(
        "unknown_with_witness",
        &|o| ts_witness(o, "distinct_join"),
        "inconsistent evidence for Unknown",
    );
    rejected(
        "unknown_with_origin",
        &|o| {
            report_mut(o, TS, "distinct_join").origin = Some(Origin {
                symbol: "./auth#requirePublisher".into(),
                line: 1,
                column: 1,
            });
        },
        "inconsistent evidence for Unknown",
    );
    rejected(
        "candidate_with_proof",
        &|o| {
            report_mut(o, TS, "one_arm").origin = Some(Origin {
                symbol: "./auth#requirePublisher".into(),
                line: 1,
                column: 1,
            });
        },
        "inconsistent evidence for StaticCandidate",
    );
    rejected(
        "known_with_cause",
        &|o| report_mut(o, TS, "straight").causes = vec!["OpaqueCall".into()],
        "inconsistent evidence",
    );
    rejected(
        "unknown_without_cause",
        &|o| report_mut(o, TS, "sql_nonliteral").causes.clear(),
        "inconsistent evidence for Unknown",
    );
    rejected(
        "foreign_cause",
        &|o| report_mut(o, TS, "sql_nonliteral").causes = vec!["Guesswork".into()],
        "foreign cause \"Guesswork\"",
    );
    rejected(
        "duplicate_cause",
        &|o| {
            report_mut(o, TS, "sql_nonliteral").causes =
                vec!["UnresolvedSql".into(), "UnresolvedSql".into()]
        },
        "duplicate cause",
    );
    rejected(
        "malformed_origin",
        &|o| {
            if let Some(origin) = &mut report_mut(o, TS, "straight").origin {
                origin.symbol = " ".into();
            }
        },
        "malformed proof origin",
    );
    rejected(
        "malformed_witness",
        &|o| {
            if let Some(w) = &mut report_mut(o, TS, "one_arm").witness {
                w.missing = String::new();
            }
        },
        "malformed witness",
    );
    rejected(
        "witness_elsewhere",
        &|o| {
            if let Some(w) = &mut report_mut(o, TS, "one_arm").witness {
                w.line += 1;
            }
        },
        "witness ends at",
    );
    rejected(
        "mismatched_site",
        &|o| report_mut(o, TS, "straight").call_column += 1,
        "mismatched site",
    );
    rejected(
        "mismatched_line",
        &|o| report_mut(o, TS, "straight").line += 1,
        "mismatched site",
    );
    rejected(
        "mismatched_entry",
        &|o| report_mut(o, TS, "straight").entry = "bothArms".into(),
        "unmatched entry",
    );
    rejected(
        "mismatched_sink",
        &|o| report_mut(o, TS, "straight").sink = "Publish".into(),
        "unmatched sink",
    );
    rejected(
        "crossed_case",
        &|o| {
            let other = report_mut(o, TS, "both_arms").clone();
            *report_mut(o, TS, "straight") = other;
        },
        "unmatched entry",
    );
    rejected(
        "duplicate_observation",
        &|o| {
            let dup = o[3].clone();
            o.push(dup);
        },
        "duplicate observation",
    );
    rejected(
        "skipped_row",
        &|o| o.retain(|x| !(x.lane == OXC && x.id == "loader_other")),
        "missing observation",
    );
    rejected(
        "foreign_lane",
        &|o| {
            let mut extra = o[0].clone();
            extra.lane = lane(Frontend::TreeSitter, "fortran");
            o.push(extra);
        },
        "foreign lane",
    );
    rejected(
        "foreign_scenario",
        &|o| {
            let mut extra = o[0].clone();
            extra.id = "straight_extra".into();
            o.push(extra);
        },
        "foreign scenario",
    );
    eprintln!(
        "detected {} comparison mutations:\n{}",
        detected.len(),
        detected.join("\n")
    );
    assert_eq!(detected.len(), 28);
}

#[test]
fn ordered_rendering() {
    let (_, catalog, bound) = corpus_ok();
    let inventory = results::inventory(&catalog, &bound);
    let synthetic_obs = synthetic(
        &catalog,
        &bound,
        &[TS, OXC, lane(Frontend::TreeSitter, "ruby")],
    );
    for (label, obs) in [("inventory", &inventory), ("synthetic", &synthetic_obs)] {
        let base = results::render(&results::evaluate(&catalog, &bound, obs).expect("evaluates"));
        let mut reversed = obs.clone();
        reversed.reverse();
        let variants = [
            reversed,
            shuffled(obs, 7),
            shuffled(obs, 0x5eed),
            shuffled(obs, u64::MAX),
        ];
        for (k, v) in variants.iter().enumerate() {
            assert_ne!(v, obs, "{label} variant {k} is a real permutation");
            let text = results::render(&results::evaluate(&catalog, &bound, v).expect("evaluates"));
            assert_eq!(
                text.as_bytes(),
                base.as_bytes(),
                "{label} variant {k} renders identically"
            );
        }
    }
    let rows = results::evaluate(&catalog, &bound, &inventory).expect("inventory");
    let text = results::render(&rows);
    assert!(text.starts_with("lane\tscenario\tstate\tdetail\ntree-sitter/bash\talias\tNotRun\t"));
    assert!(
        text.ends_with("total 400: Passed=0 Failed=0 Unsupported=0 NotRun=400\n"),
        "{text}"
    );
    assert!(text.contains("lane oxc/typescript: Passed=0 Failed=0 Unsupported=0 NotRun=20\n"));
    let order: Vec<String> = rows
        .iter()
        .map(|r| format!("{} {}", r.lane.name(), r.id))
        .collect();
    let lane_order: Vec<String> = results::lanes().iter().map(|l| l.name()).collect();
    let mut expected = Vec::new();
    for l in &lane_order {
        for id in catalog.sorted_ids() {
            expected.push(format!("{l} {id}"));
        }
    }
    assert_eq!(order, expected, "rows ordered by lane, then scenario id");
    assert_eq!(
        blake3::hash(text.as_bytes()).to_hex().as_str(),
        INVENTORY_RENDER_DIGEST,
        "stable rendering"
    );
}

/// Independently located checker calls for every positive case: the first byte
/// of the whole checker spelling, then the second eligible site where a case has
/// two (both arms). Located by the integrated parser, not by this harness.
/// Grammar, scenario id, first site, second site.
type OriginRow = (&'static str, &'static str, (usize, usize), (usize, usize));

const POSITIVE_ORIGINS: [OriginRow; 152] = [
    ("bash", "straight", (7, 10), (7, 10)),
    ("bash", "both_arms", (16, 14), (20, 14)),
    ("bash", "alias", (30, 10), (30, 10)),
    ("bash", "stable_loop", (38, 10), (38, 10)),
    ("bash", "failure_exits", (51, 5), (51, 5)),
    ("bash", "imported_check", (61, 10), (61, 10)),
    ("bash", "sql_key", (69, 10), (69, 10)),
    ("bash", "loader_equal", (81, 10), (81, 10)),
    ("c", "straight", (8, 9), (8, 9)),
    ("c", "both_arms", (16, 13), (20, 13)),
    ("c", "alias", (29, 9), (29, 9)),
    ("c", "stable_loop", (36, 9), (36, 9)),
    ("c", "failure_exits", (48, 15), (48, 15)),
    ("c", "imported_check", (56, 9), (56, 9)),
    ("c", "sql_key", (63, 9), (63, 9)),
    ("c", "loader_equal", (74, 9), (74, 9)),
    ("cpp", "straight", (20, 5), (20, 5)),
    ("cpp", "both_arms", (26, 9), (28, 9)),
    ("cpp", "alias", (35, 5), (35, 5)),
    ("cpp", "stable_loop", (40, 5), (40, 5)),
    ("cpp", "failure_exits", (48, 9), (48, 9)),
    ("cpp", "imported_check", (56, 5), (56, 5)),
    ("cpp", "sql_key", (61, 5), (61, 5)),
    ("cpp", "loader_equal", (67, 5), (67, 5)),
    ("csharp", "straight", (16, 9), (16, 9)),
    ("csharp", "both_arms", (24, 13), (28, 13)),
    ("csharp", "alias", (36, 9), (36, 9)),
    ("csharp", "stable_loop", (42, 9), (42, 9)),
    ("csharp", "failure_exits", (53, 13), (53, 13)),
    ("csharp", "imported_check", (64, 9), (64, 9)),
    ("csharp", "sql_key", (70, 9), (70, 9)),
    ("csharp", "loader_equal", (77, 9), (77, 9)),
    ("dart", "straight", (7, 5), (7, 5)),
    ("dart", "both_arms", (13, 9), (15, 9)),
    ("dart", "alias", (22, 5), (22, 5)),
    ("dart", "stable_loop", (27, 5), (27, 5)),
    ("dart", "failure_exits", (35, 9), (35, 9)),
    ("dart", "imported_check", (43, 5), (43, 5)),
    ("dart", "sql_key", (48, 5), (48, 5)),
    ("dart", "loader_equal", (54, 5), (54, 5)),
    ("elixir", "straight", (9, 5), (9, 5)),
    ("elixir", "both_arms", (15, 7), (17, 7)),
    ("elixir", "alias", (24, 5), (24, 5)),
    ("elixir", "stable_loop", (29, 5), (29, 5)),
    ("elixir", "failure_exits", (37, 7), (37, 7)),
    ("elixir", "imported_check", (46, 5), (46, 5)),
    ("elixir", "sql_key", (51, 5), (51, 5)),
    ("elixir", "loader_equal", (57, 5), (57, 5)),
    ("go", "straight", (11, 12), (11, 12)),
    ("go", "both_arms", (19, 13), (23, 13)),
    ("go", "alias", (32, 12), (32, 12)),
    ("go", "stable_loop", (39, 12), (39, 12)),
    ("go", "failure_exits", (51, 9), (51, 9)),
    ("go", "imported_check", (59, 12), (59, 12)),
    ("go", "sql_key", (66, 12), (66, 12)),
    ("go", "loader_equal", (77, 12), (77, 12)),
    ("java", "straight", (18, 9), (18, 9)),
    ("java", "both_arms", (24, 13), (26, 13)),
    ("java", "alias", (33, 9), (33, 9)),
    ("java", "stable_loop", (38, 9), (38, 9)),
    ("java", "failure_exits", (46, 13), (46, 13)),
    ("java", "imported_check", (54, 9), (54, 9)),
    ("java", "sql_key", (59, 9), (59, 9)),
    ("java", "loader_equal", (65, 9), (65, 9)),
    ("javascript", "straight", (7, 3), (7, 3)),
    ("javascript", "both_arms", (13, 5), (15, 5)),
    ("javascript", "alias", (22, 3), (22, 3)),
    ("javascript", "stable_loop", (27, 3), (27, 3)),
    ("javascript", "failure_exits", (35, 5), (35, 5)),
    ("javascript", "imported_check", (43, 3), (43, 3)),
    ("javascript", "sql_key", (48, 3), (48, 3)),
    ("javascript", "loader_equal", (54, 3), (54, 3)),
    ("kotlin", "straight", (15, 5), (15, 5)),
    ("kotlin", "both_arms", (21, 9), (23, 9)),
    ("kotlin", "alias", (30, 5), (30, 5)),
    ("kotlin", "stable_loop", (35, 5), (35, 5)),
    ("kotlin", "failure_exits", (43, 9), (43, 9)),
    ("kotlin", "imported_check", (51, 5), (51, 5)),
    ("kotlin", "sql_key", (56, 5), (56, 5)),
    ("kotlin", "loader_equal", (62, 5), (62, 5)),
    ("lua", "straight", (9, 12), (9, 12)),
    ("lua", "both_arms", (17, 16), (21, 16)),
    ("lua", "alias", (30, 12), (30, 12)),
    ("lua", "stable_loop", (37, 12), (37, 12)),
    ("lua", "failure_exits", (49, 16), (49, 16)),
    ("lua", "imported_check", (57, 12), (57, 12)),
    ("lua", "sql_key", (64, 12), (64, 12)),
    ("lua", "loader_equal", (75, 12), (75, 12)),
    ("php", "straight", (18, 5), (18, 5)),
    ("php", "both_arms", (25, 9), (27, 9)),
    ("php", "alias", (35, 5), (35, 5)),
    ("php", "stable_loop", (41, 5), (41, 5)),
    ("php", "failure_exits", (50, 9), (50, 9)),
    ("php", "imported_check", (59, 5), (59, 5)),
    ("php", "sql_key", (65, 5), (65, 5)),
    ("php", "loader_equal", (72, 5), (72, 5)),
    ("python", "straight", (9, 5), (9, 5)),
    ("python", "both_arms", (15, 9), (17, 9)),
    ("python", "alias", (23, 5), (23, 5)),
    ("python", "stable_loop", (28, 5), (28, 5)),
    ("python", "failure_exits", (35, 9), (35, 9)),
    ("python", "imported_check", (42, 5), (42, 5)),
    ("python", "sql_key", (47, 5), (47, 5)),
    ("python", "loader_equal", (53, 5), (53, 5)),
    ("ruby", "straight", (13, 7), (13, 7)),
    ("ruby", "both_arms", (19, 9), (21, 9)),
    ("ruby", "alias", (28, 7), (28, 7)),
    ("ruby", "stable_loop", (33, 7), (33, 7)),
    ("ruby", "failure_exits", (41, 9), (41, 9)),
    ("ruby", "imported_check", (49, 7), (49, 7)),
    ("ruby", "sql_key", (54, 7), (54, 7)),
    ("ruby", "loader_equal", (60, 7), (60, 7)),
    ("rust", "straight", (7, 5), (7, 5)),
    ("rust", "both_arms", (14, 9), (16, 9)),
    ("rust", "alias", (24, 5), (24, 5)),
    ("rust", "stable_loop", (30, 5), (30, 5)),
    ("rust", "failure_exits", (38, 5), (38, 5)),
    ("rust", "imported_check", (44, 5), (44, 5)),
    ("rust", "sql_key", (50, 5), (50, 5)),
    ("rust", "loader_equal", (57, 5), (57, 5)),
    ("scala", "straight", (15, 5), (15, 5)),
    ("scala", "both_arms", (21, 9), (23, 9)),
    ("scala", "alias", (30, 5), (30, 5)),
    ("scala", "stable_loop", (35, 5), (35, 5)),
    ("scala", "failure_exits", (43, 9), (43, 9)),
    ("scala", "imported_check", (51, 5), (51, 5)),
    ("scala", "sql_key", (56, 5), (56, 5)),
    ("scala", "loader_equal", (62, 5), (62, 5)),
    ("swift", "straight", (6, 9), (6, 9)),
    ("swift", "both_arms", (12, 13), (14, 13)),
    ("swift", "alias", (21, 9), (21, 9)),
    ("swift", "stable_loop", (26, 9), (26, 9)),
    ("swift", "failure_exits", (34, 13), (34, 13)),
    ("swift", "imported_check", (42, 9), (42, 9)),
    ("swift", "sql_key", (47, 9), (47, 9)),
    ("swift", "loader_equal", (53, 9), (53, 9)),
    ("tsx", "straight", (10, 3), (10, 3)),
    ("tsx", "both_arms", (16, 5), (18, 5)),
    ("tsx", "alias", (25, 3), (25, 3)),
    ("tsx", "stable_loop", (30, 3), (30, 3)),
    ("tsx", "failure_exits", (38, 5), (38, 5)),
    ("tsx", "imported_check", (46, 3), (46, 3)),
    ("tsx", "sql_key", (51, 3), (51, 3)),
    ("tsx", "loader_equal", (57, 3), (57, 3)),
    ("typescript", "straight", (10, 3), (10, 3)),
    ("typescript", "both_arms", (16, 5), (18, 5)),
    ("typescript", "alias", (25, 3), (25, 3)),
    ("typescript", "stable_loop", (30, 3), (30, 3)),
    ("typescript", "failure_exits", (38, 5), (38, 5)),
    ("typescript", "imported_check", (46, 3), (46, 3)),
    ("typescript", "sql_key", (51, 3), (51, 3)),
    ("typescript", "loader_equal", (57, 3), (57, 3)),
];

/// Every bound lane, including the Oxc lane over the TypeScript bindings.
fn bound_lanes(bound: &[Bindings]) -> Vec<Lane> {
    results::lanes()
        .into_iter()
        .filter(|l| bound.iter().any(|b| b.grammar == l.grammar))
        .collect()
}

fn state_of(
    catalog: &Catalog,
    bound: &[Bindings],
    obs: &[Observation],
    lane: Lane,
    id: &str,
) -> State {
    let rows = results::evaluate(catalog, bound, obs).expect("evaluates");
    row(&rows, lane, id).state
}

#[test]
fn origin_sites() {
    let (corpus, catalog, bound) = corpus_ok();
    // Derived sites agree with the independent locations, and every case has a
    // real checker-like call before its terminal, spelled exactly at the site.
    let mut positives = 0;
    for &(grammar, id, first, second) in &POSITIVE_ORIGINS {
        let c = case(&bound, grammar, id);
        let want = if first == second {
            vec![first]
        } else {
            vec![first, second]
        };
        assert_eq!(c.guard_sites, want, "{grammar}/{id}");
        assert_eq!(first != second, id == "both_arms", "{grammar}/{id}");
        positives += 1;
    }
    assert_eq!(positives, 19 * 8);
    for b in &bound {
        let src = &corpus[&format!("{}/{}", b.grammar, b.source)];
        let lines: Vec<&[u8]> = src.split(|&x| x == b'\n').collect();
        for c in b.cases.values() {
            assert!(!c.guard_sites.is_empty(), "{}/{}", b.grammar, c.id);
            for &(line, column) in &c.guard_sites {
                let text = &lines[line - 1][column - 1..];
                let call = format!("{}{}", c.guard_call, bindings::call_open(&b.grammar));
                assert!(
                    text.starts_with(call.as_bytes()),
                    "{}/{} at {line}:{column}",
                    b.grammar,
                    c.id
                );
                assert!(
                    (line, column) < (c.line, c.call_column),
                    "{}/{} before its terminal",
                    b.grammar,
                    c.id
                );
            }
        }
    }
    // Qualified and imported spellings start at their first byte.
    assert_eq!(
        case(&bound, "go", "imported_check").guard_call,
        "access.RequirePublisher"
    );
    assert_eq!(
        case(&bound, "ruby", "imported_check").guard_call,
        "Docflow::Auth.require_publisher"
    );
    assert_eq!(
        case(&bound, "java", "imported_check").guard_call,
        "Access.requirePublisher"
    );

    // Exact synthetic reports on all twenty bound lanes pass; only real sites do.
    let lanes = bound_lanes(&bound);
    assert_eq!(lanes.len(), 20);
    let clean = synthetic(&catalog, &bound, &lanes);
    let rows = results::evaluate(&catalog, &bound, &clean).expect("clean");
    assert_eq!(counts(&rows), BTreeMap::from([(State::Passed, 400)]));
    let mut detected = 0;
    for &lane in &lanes {
        let g = lane.grammar;
        let straight = case(&bound, g, "straight");
        let guard = straight.guard_sites[0];
        let other_entry = case(&bound, g, "both_arms").guard_sites[0];
        let wrong = [
            ("other_entry", other_entry),
            ("at_sink", (straight.line, straight.call_column)),
            ("whitespace", (guard.0, 1)),
            ("inside_call", (guard.0, guard.1 + 1)),
            ("far", (usize::MAX, usize::MAX)),
        ];
        for (name, at) in wrong {
            assert_ne!(at, guard);
            let mut obs = clean.clone();
            if let Some(o) = &mut report_mut(&mut obs, lane, "straight").origin {
                (o.line, o.column) = at;
            }
            let rows = results::evaluate(&catalog, &bound, &obs).expect("evaluates");
            let r = row(&rows, lane, "straight");
            assert_eq!(
                (r.state, r.detail.as_str()),
                (
                    State::Failed,
                    "proof origin is not a bound checker call site"
                ),
                "{} {name}",
                lane.name()
            );
            detected += 1;
        }
        let mut obs = clean.clone();
        if let Some(o) = &mut report_mut(&mut obs, lane, "straight").origin {
            (o.line, o.column) = (0, 0);
        }
        assert!(
            results::evaluate(&catalog, &bound, &obs)
                .expect_err("zero")
                .contains("malformed proof origin")
        );
        // Both arms: either eligible site proves; alias proves at its own check.
        let arms = case(&bound, g, "both_arms").guard_sites.clone();
        for at in &arms {
            let mut obs = clean.clone();
            if let Some(o) = &mut report_mut(&mut obs, lane, "both_arms").origin {
                (o.line, o.column) = *at;
            }
            assert_eq!(
                state_of(&catalog, &bound, &obs, lane, "both_arms"),
                State::Passed
            );
        }
        let alias = case(&bound, g, "alias").guard_sites[0];
        let mut obs = clean.clone();
        if let Some(o) = &mut report_mut(&mut obs, lane, "alias").origin {
            (o.line, o.column) = alias;
        }
        assert_eq!(
            state_of(&catalog, &bound, &obs, lane, "alias"),
            State::Passed
        );
        if let Some(o) = &mut report_mut(&mut obs, lane, "alias").origin {
            (o.line, o.column) = case(&bound, g, "straight").guard_sites[0];
        }
        assert_eq!(
            state_of(&catalog, &bound, &obs, lane, "alias"),
            State::Failed
        );
    }
    assert_eq!(
        detected, 100,
        "wrong origin coordinates rejected on every lane"
    );

    // A real checker call after the sink is not an eligible origin.
    let mut after = corpus.clone();
    mutations_edit(
        &mut after,
        "typescript/cases.ts",
        "  requirePublisher(user, doc);\n  publish(doc);\n",
        "  requirePublisher(user, doc);\n  publish(doc); requirePublisher(user, doc);\n",
    );
    let (_, bound2) = check(&after).expect("after-sink call is valid data");
    let s2 = case(&bound2, "typescript", "straight");
    assert_eq!(s2.guard_sites, vec![(10, 3)], "after-sink call excluded");
    let mut obs = synthetic(&catalog, &bound2, &[TS]);
    if let Some(o) = &mut report_mut(&mut obs, TS, "straight").origin {
        (o.line, o.column) = (11, 17);
    }
    assert_eq!(
        state_of(&catalog, &bound2, &obs, TS, "straight"),
        State::Failed
    );
}

#[test]
fn witness_permissions() {
    let (_, catalog, bound) = corpus_ok();
    let lanes = bound_lanes(&bound);
    let clean = synthetic(&catalog, &bound, &lanes);
    let negatives: Vec<&str> = catalog
        .scenarios
        .iter()
        .filter(|s| s.expected == Expected::StaticCandidate)
        .map(|s| s.id.as_str())
        .collect();
    assert_eq!(negatives.len(), 7);
    let publish = "Allowed(user, \"publish\", arg 0)";
    let row_perm = "Allowed(user, \"publish\", row)";
    assert_eq!(results::required_permission("docflow.publish"), publish);
    assert_eq!(results::required_permission("docflow.sql"), row_perm);
    assert_eq!(results::required_permission("docflow.loader"), row_perm);
    let mut detected = 0;
    for &lane in &lanes {
        for &id in &negatives {
            let c = case(&bound, lane.grammar, id);
            let right = results::required_permission(&c.policy);
            let crossed = if right == publish { row_perm } else { publish };
            assert_eq!(state_of(&catalog, &bound, &clean, lane, id), State::Passed);
            for wrong in [
                "x",
                "Allowed(user, \"other\", row)",
                "Allowed(user, \"publish\", doc)",
                crossed,
                " Allowed(user, \"publish\", arg 0)",
            ] {
                if wrong == right {
                    continue;
                }
                let mut obs = clean.clone();
                if let Some(w) = &mut report_mut(&mut obs, lane, id).witness {
                    w.missing = wrong.into();
                }
                let rows = results::evaluate(&catalog, &bound, &obs).expect("evaluates");
                let r = row(&rows, lane, id);
                assert_eq!(
                    (r.state, r.detail.as_str()),
                    (State::Failed, "witness names a different requirement"),
                    "{} {id} {wrong:?}",
                    lane.name()
                );
                detected += 1;
            }
        }
    }
    assert_eq!(detected, 20 * 7 * 5);
}

/// Every final Passed row has only final Passed controls in its lane.
fn assert_closed(catalog: &Catalog, rows: &[Row]) {
    for r in rows.iter().filter(|r| r.state == State::Passed) {
        for c in &catalog.get(&r.id).expect("scenario").controls {
            assert_eq!(
                row(rows, r.lane, c).state,
                State::Passed,
                "{} {} control {c}",
                r.lane.name(),
                r.id
            );
        }
    }
}

#[test]
fn control_closure() {
    let (corpus, catalog, bound) = corpus_ok();
    let lanes = bound_lanes(&bound);
    let clean = synthetic(&catalog, &bound, &lanes);
    let clean_rows = results::evaluate(&catalog, &bound, &clean).expect("clean");
    // Clean matching cycles (straight and wrong_resource name each other) stay intact.
    assert_eq!(row(&clean_rows, TS, "straight").state, State::Passed);
    assert_eq!(row(&clean_rows, TS, "wrong_resource").state, State::Passed);
    assert_closed(&catalog, &clean_rows);
    let mut detected = 0;
    for &lane in &lanes {
        for k in 0..3 {
            let mut obs = clean.clone();
            let o = obs
                .iter_mut()
                .find(|o| o.lane == lane && o.id == "wrong_resource")
                .expect("row");
            match k {
                0 => o.outcome = Outcome::NotRun("not connected".into()),
                1 => o.outcome = Outcome::Unsupported("not lowered".into()),
                _ => {
                    if let Outcome::Reported(r) = &mut o.outcome
                        && let Some(w) = &mut r.witness
                    {
                        w.definite = false;
                    }
                }
            }
            let rows = results::evaluate(&catalog, &bound, &obs).expect("evaluates");
            let base_state = [State::NotRun, State::Unsupported, State::Failed][k];
            assert_eq!(
                row(&rows, lane, "wrong_resource").state,
                base_state,
                "never upgraded"
            );
            let straight = row(&rows, lane, "straight");
            assert_eq!(
                (straight.state, straight.detail.as_str()),
                (State::Failed, "paired controls not passed: wrong_resource")
            );
            let wp = row(&rows, lane, "wrong_principal");
            assert_eq!(
                (wp.state, wp.detail.as_str()),
                (
                    State::Failed,
                    "paired controls not passed: straight (round 2)"
                ),
                "{} transitive control",
                lane.name()
            );
            assert_closed(&catalog, &rows);
            // The positive independent lanes are untouched.
            assert_eq!(
                rows.iter()
                    .filter(|r| r.lane != lane && r.state == State::Passed)
                    .count(),
                380
            );
            // Order of observations never changes any row.
            for perm in [shuffled(&obs, 11), shuffled(&obs, 12)] {
                assert_eq!(
                    results::evaluate(&catalog, &bound, &perm).expect("perm"),
                    rows
                );
            }
            detected += 1;
        }
    }
    assert_eq!(detected, 60);

    // Reversing every control list keeps the pin and every row.
    let text = String::from_utf8(corpus["scenarios.toml"].clone()).expect("UTF-8");
    let reversed: String = text
        .lines()
        .map(|l| {
            match l
                .strip_prefix("controls = [")
                .and_then(|r| r.strip_suffix(']'))
            {
                Some(list) => {
                    let mut items: Vec<&str> = list.split(", ").collect();
                    items.reverse();
                    format!("controls = [{}]\n", items.join(", "))
                }
                None => format!("{l}\n"),
            }
        })
        .collect();
    assert_ne!(reversed, text);
    let mut corpus2 = corpus.clone();
    corpus2.insert("scenarios.toml".into(), reversed.into_bytes());
    let (catalog2, bound2) = check(&corpus2).expect("reordered controls");
    let mut obs = synthetic(&catalog2, &bound2, &lanes);
    let o = obs
        .iter_mut()
        .find(|o| o.lane == OXC && o.id == "one_arm")
        .expect("row");
    o.outcome = Outcome::Unsupported("x".into());
    let mut obs1 = clean.clone();
    let o = obs1
        .iter_mut()
        .find(|o| o.lane == OXC && o.id == "one_arm")
        .expect("row");
    o.outcome = Outcome::Unsupported("x".into());
    assert_eq!(
        results::evaluate(&catalog2, &bound2, &obs).expect("evaluates"),
        results::evaluate(&catalog, &bound, &obs1).expect("evaluates")
    );
}

// ---------------------------------------------------------------------------
// Inert text cannot stand in for a call.
//
// The same spelling at the same coordinates inside a comment, a string, a
// template, markup or any other inert context is not a checker call or a
// terminal. Each substitute below keeps the exact bytes and column of the
// call it replaces. It must be rejected as an invalid binding, or leave the
// copy ineligible as a proof origin. Nothing may pass.
// ---------------------------------------------------------------------------

fn source_path(grammar: &str) -> String {
    let source = bindings::source_name(grammar).unwrap_or_else(|| panic!("no source {grammar}"));
    format!("{grammar}/{source}")
}

fn line_of(corpus: &Corpus, path: &str, n: usize) -> String {
    let text = std::str::from_utf8(&corpus[path]).expect("UTF-8");
    text.split('\n').nth(n - 1).expect("line").to_owned()
}

fn set_line(corpus: &mut Corpus, path: &str, n: usize, new: &str) {
    let text = String::from_utf8(corpus[path].clone()).expect("UTF-8");
    let mut lines: Vec<&str> = text.split('\n').collect();
    lines[n - 1] = new;
    corpus.insert(path.into(), lines.join("\n").into_bytes());
}

/// Inert wrappers for one grammar: (name, opener, closer). The opener
/// overwrites the first bytes of the text before the call, so the call keeps
/// its column; the closer ends the line.
fn inert_forms(grammar: &str) -> Vec<(&'static str, &'static str, &'static str)> {
    let mut forms = vec![("double_quote", "\"", "\""), ("single_quote", "'", "'")];
    match grammar {
        "python" => forms.extend([("hash", "#", ""), ("triple", "\"\"\"", "\"\"\"")]),
        "elixir" | "bash" => forms.extend([("hash", "#", "")]),
        "lua" => forms.extend([("dash", "--", "")]),
        "dart" => forms.extend([
            ("slash", "//", ""),
            ("block", "/*", "*/"),
            ("nested_block", "/*/*", "*/*/"),
            ("raw", "r\"", "\""),
        ]),
        "ruby" => forms.extend([("hash", "#", ""), ("percent", "%q(", ")")]),
        "php" => forms.extend([
            ("slash", "//", ""),
            ("hash", "#", ""),
            ("block", "/*", "*/"),
        ]),
        "c" | "csharp" | "java" => forms.extend([("slash", "//", ""), ("block", "/*", "*/")]),
        "cpp" => forms.extend([
            ("slash", "//", ""),
            ("block", "/*", "*/"),
            ("raw", "R\"(", ")\""),
        ]),
        "kotlin" => forms.extend([
            ("slash", "//", ""),
            ("block", "/*", "*/"),
            ("nested_block", "/*/*", "*/*/"),
            ("triple", "\"\"\"", "\"\"\""),
        ]),
        "rust" => forms.extend([
            ("slash", "//", ""),
            ("block", "/*", "*/"),
            ("nested_block", "/*/*", "*/*/"),
            ("raw", "r\"", "\""),
            ("raw_hash", "r#\"", "\"#"),
        ]),
        "scala" => forms.extend([
            ("slash", "//", ""),
            ("block", "/*", "*/"),
            ("nested_block", "/*/*", "*/*/"),
            ("triple", "\"\"\"", "\"\"\""),
        ]),
        "swift" => forms.extend([
            ("slash", "//", ""),
            ("block", "/*", "*/"),
            ("nested_block", "/*/*", "*/*/"),
            ("raw_hash", "#\"", "\"#"),
        ]),
        _ => forms.extend([
            ("slash", "//", ""),
            ("block", "/*", "*/"),
            ("raw", "`", "`"),
        ]),
    }
    forms
}

/// `text` with the call at one-based `column` wrapped in an inert form, or
/// `None` when the text before the call is shorter than the opener.
/// The rejection names the lexical check, not an incidental coordinate error.
fn lexical(err: &str) -> bool {
    [
        "no call of guard_call",
        "is not in a reviewed code line form",
        "not the reviewed pin",
    ]
    .iter()
    .any(|reason| err.contains(reason))
}

fn wrap_inert(text: &str, column: usize, open: &str, close: &str) -> Option<String> {
    let prefix = &text[..column - 1];
    (prefix.len() >= open.len()).then(|| {
        format!(
            "{open}{}{}{close}",
            &prefix[open.len()..],
            &text[column - 1..]
        )
    })
}

#[test]
fn inert_same_columns() {
    // The independent review's sixteen substitutes, byte for byte: the
    // TypeScript and TSX `straight` checker (line 10) or terminal (line 11)
    // moved into a line comment, block comment, string or template.
    let (corpus, catalog, _) = corpus_ok();
    let mut rejected = Vec::new();
    for (grammar, file) in [
        ("typescript", "typescript/cases.ts"),
        ("tsx", "tsx/cases.tsx"),
    ] {
        for (n, token) in [(10, "requirePublisher(user, doc);"), (11, "publish(doc);")] {
            assert_eq!(line_of(&corpus, file, n), format!("  {token}"));
            for (name, left, right) in [
                ("line", "//", ""),
                ("block", "/*", "*/"),
                ("quoted", " \"", "\";"),
                ("template", " `", "`;"),
            ] {
                let mut test = corpus.clone();
                mutations_edit(
                    &mut test,
                    file,
                    &format!("  {token}"),
                    &format!("{left}{token}{right}"),
                );
                let err = match check(&test) {
                    Err(e) => e,
                    Ok((c2, b2)) => {
                        let target = lane(
                            Frontend::TreeSitter,
                            if grammar == "tsx" {
                                "tsx"
                            } else {
                                "typescript"
                            },
                        );
                        let obs = synthetic(&catalog, &b2, &[target]);
                        let state = results::evaluate(&c2, &b2, &obs)
                            .map(|rows| row(&rows, target, "straight").state);
                        panic!("{grammar} {n} {name} accepted as data, straight {state:?}");
                    }
                };
                let want = if n == 10 {
                    "case straight: no call of guard_call \"requirePublisher\""
                } else {
                    "case straight: terminal 11:3 is not in a reviewed code line form"
                };
                assert!(err.contains(want), "{grammar} {n} {name}: {err}");
                rejected.push(format!("{grammar} {n}:3 {name}: {err}"));
            }
        }
    }
    eprintln!(
        "rejected {} same-column substitutes:\n{}",
        rejected.len(),
        rejected.join("\n")
    );
    assert_eq!(rejected.len(), 16);
}

#[test]
fn inert_every_grammar() {
    // Every grammar, every case: each eligible checker site and each terminal
    // wrapped in each of the grammar's comment and string forms, column kept.
    // Qualified (`auth.RequirePublisher`, `Docflow::Auth.require_publisher`),
    // imported alias and Go `if err :=` / `err :=` / `return` forms included.
    let (corpus, _, bound) = corpus_ok();
    let mut terminals = 0;
    let mut sole_guards = 0;
    let mut arms = 0;
    let mut arm_rejected = 0;
    for b in &bound {
        let grammar = bindings::SOURCES
            .iter()
            .map(|(g, _)| *g)
            .find(|g| *g == b.grammar)
            .expect("bound grammar");
        let path = source_path(grammar);
        let target = lane(Frontend::TreeSitter, grammar);
        for c in b.cases.values() {
            for (name, open, close) in inert_forms(grammar) {
                let text = line_of(&corpus, &path, c.line);
                let Some(new) = wrap_inert(&text, c.call_column, open, close) else {
                    panic!("{grammar}/{} terminal prefix shorter than {name}", c.id);
                };
                let mut test = corpus.clone();
                set_line(&mut test, &path, c.line, &new);
                let err = check(&test).expect_err("inert terminal");
                assert!(lexical(&err), "{grammar}/{} terminal {name}: {err}", c.id);
                terminals += 1;
                for &(line, column) in &c.guard_sites {
                    let text = line_of(&corpus, &path, line);
                    let Some(new) = wrap_inert(&text, column, open, close) else {
                        panic!("{grammar}/{} guard prefix shorter than {name}", c.id);
                    };
                    let mut test = corpus.clone();
                    set_line(&mut test, &path, line, &new);
                    if c.guard_sites.len() == 1 {
                        let err = check(&test).expect_err("sole checker made inert");
                        assert!(lexical(&err), "{grammar}/{} {name}: {err}", c.id);
                        sole_guards += 1;
                        continue;
                    }
                    // Two eligible branches: the inert arm changes a pinned
                    // line, so the whole binding is rejected. Were it ever
                    // accepted, only the live arm may remain eligible.
                    arms += 1;
                    let (c2, b2) = match check(&test) {
                        Ok(ok) => ok,
                        Err(err) => {
                            assert!(lexical(&err), "{grammar}/{} arm {name}: {err}", c.id);
                            arm_rejected += 1;
                            continue;
                        }
                    };
                    let live: Vec<_> = c
                        .guard_sites
                        .iter()
                        .copied()
                        .filter(|&s| s != (line, column))
                        .collect();
                    let c2case = case(&b2, grammar, &c.id);
                    assert_eq!(c2case.guard_sites, live, "{grammar}/{} {name}", c.id);
                    if c2.get(&c.id).expect("scenario").expected == Expected::EstablishedUnderModel
                    {
                        let mut obs = synthetic(&c2, &b2, &[target]);
                        assert_eq!(
                            state_of(&c2, &b2, &obs, target, &c.id),
                            State::Passed,
                            "{grammar}/{} live arm",
                            c.id
                        );
                        if let Some(o) = &mut report_mut(&mut obs, target, &c.id).origin {
                            (o.line, o.column) = (line, column);
                        }
                        assert_eq!(
                            state_of(&c2, &b2, &obs, target, &c.id),
                            State::Failed,
                            "{grammar}/{} dead arm {name}",
                            c.id
                        );
                    }
                }
            }
        }
    }
    eprintln!(
        "inert terminals {terminals}, sole checkers {sole_guards}, arms {arms} ({arm_rejected} rejected outright)"
    );
    let forms: usize = bound.iter().map(|b| inert_forms(&b.grammar).len()).sum();
    assert_eq!(terminals, forms * 20, "every terminal in every form");
    // 90 forms over 19 grammars; 18 cases with one checker site and two
    // cases with two sites (four arms) per form.
    assert_eq!(forms, 90);
    assert_eq!((sole_guards, arms, arm_rejected), (1620, 360, 360));
}

#[test]
fn inert_neighbors() {
    // A real checker call with a commented or quoted copy on the same line
    // stays the only eligible origin; the copy fails as an origin.
    let (corpus, _, bound) = corpus_ok();
    let mut checked = 0;
    for &(grammar, _) in &bindings::SOURCES {
        let path = source_path(grammar);
        let target = lane(Frontend::TreeSitter, grammar);
        let straight = case(&bound, grammar, "straight");
        let (line, column) = straight.guard_sites[0];
        let text = line_of(&corpus, &path, line);
        let start = column - 1;
        let end = if grammar == "bash" {
            // Bash calls have no `)`: the copy ends where the longest reviewed
            // suffix that completes the command (no `;`) ends.
            let open = start + straight.guard_call.len() + bindings::call_open(grammar).len();
            let args = bindings::reviewed_suffixes(grammar)
                .iter()
                .filter(|s| text[open..].starts_with(**s) && !s.contains(';'))
                .map(|s| s.len())
                .max()
                .expect("reviewed argument suffix");
            open + args
        } else {
            start + text[start..].find(')').expect("call close") + 1
        };
        let copy = &text[start..end];
        if grammar == "bash" {
            assert_eq!(
                copy, "require_publisher \"$user\" \"$doc\"",
                "bash copied span"
            );
        }
        // An inert string statement: after `; ` where statements do not end
        // in `;`, else after a space and closed with `;`.
        let quoted = if bindings::needs_separator(grammar) {
            format!("{text}; \"{copy}\"")
        } else {
            format!("{text} \"{copy}\";")
        };
        let marker = bindings::line_comment(grammar);
        for (name, new) in [
            ("commented", format!("{text} {marker} {copy}")),
            ("quoted", quoted),
        ] {
            if name == "quoted" && matches!(grammar, "bash" | "lua") {
                // Bash and Lua have no inert string statement: a Bash string
                // in command position runs a command, and a Lua string is no
                // statement. The quoted neighbor is rejected outright.
                let mut test = corpus.clone();
                set_line(&mut test, &path, line, &new);
                assert!(check(&test).is_err(), "{grammar} quoted neighbor accepted");
                checked += 1;
                continue;
            }
            let at = new.rfind(copy).expect("copy") + 1;
            assert!(at > column);
            let mut test = corpus.clone();
            set_line(&mut test, &path, line, &new);
            let (c2, b2) =
                check(&test).unwrap_or_else(|e| panic!("{grammar} {name} neighbor rejected: {e}"));
            assert_eq!(
                case(&b2, grammar, "straight").guard_sites,
                vec![(line, column)],
                "{grammar} {name}"
            );
            let mut obs = synthetic(&c2, &b2, &[target]);
            assert_eq!(
                state_of(&c2, &b2, &obs, target, "straight"),
                State::Passed,
                "{grammar} {name} real call"
            );
            if let Some(o) = &mut report_mut(&mut obs, target, "straight").origin {
                (o.line, o.column) = (line, at);
            }
            assert_eq!(
                state_of(&c2, &b2, &obs, target, "straight"),
                State::Failed,
                "{grammar} {name} copy at {line}:{at}"
            );
            checked += 1;
        }
    }
    assert_eq!(checked, 38);
    // A string after a checked Bash or Lua call is never an inert neighbor
    // (a Bash command substitution or command word runs code), and a Dart `$`
    // interpolates. Each rejection is paired with an accepted control.
    let probes: [(&str, &str, &str, &str); 4] = [
        (
            "bash/cases.sh",
            "    publish \"$doc\"\n}\n",
            "    publish \"$doc\"; \"$(hooks_lookup x)\"\n}\n",
            "    publish \"$doc\" # \"$(hooks_lookup x)\"\n}\n",
        ),
        (
            "bash/cases.sh",
            "    publish \"$doc\"\n}\n",
            "    publish \"$doc\"; \"rm\"\n}\n",
            "    publish \"$doc\" # \"rm\"\n}\n",
        ),
        (
            "lua/cases.lua",
            "    return store.publish(doc)\nend\n",
            "    return store.publish(doc); \"x\"\nend\n",
            "    return store.publish(doc) -- \"x\"\nend\n",
        ),
        (
            "dart/cases.dart",
            "    publish(doc);\n}\n",
            "    publish(doc); \"$x\";\n}\n",
            "    publish(doc); \"x\";\n}\n",
        ),
    ];
    for (path, old, rejected, control) in probes {
        let mut test = corpus.clone();
        mutations_edit(&mut test, path, old, rejected);
        assert!(check(&test).is_err(), "{path}: {rejected:?} accepted");
        let mut test = corpus.clone();
        mutations_edit(&mut test, path, old, control);
        check(&test).unwrap_or_else(|e| panic!("{path}: control {control:?} rejected: {e}"));
    }
    // A Rust character literal is not a string quote. A plain character
    // literal statement is an inert neighbor; a character literal holding a
    // double quote never opens a string that would hide what follows, so the
    // line loses its reviewed form instead.
    let path = source_path("rust");
    let (line, column) = case(&bound, "rust", "straight").guard_sites[0];
    let text = line_of(&corpus, &path, line);
    let mut test = corpus.clone();
    set_line(&mut test, &path, line, &format!("{text} 'r';"));
    let (_, b2) = check(&test).unwrap_or_else(|e| panic!("rust char neighbor rejected: {e}"));
    assert_eq!(
        case(&b2, "rust", "straight").guard_sites,
        vec![(line, column)],
        "rust char neighbor"
    );
    for neighbor in ["'\"'; publish(doc);", "'\\''; publish(doc);"] {
        let mut test = corpus.clone();
        set_line(&mut test, &path, line, &format!("{text} {neighbor}"));
        let err = check(&test).expect_err("char literal quote neighbor accepted");
        assert!(lexical(&err), "rust char literal quote {neighbor}: {err}");
    }
    // C and C++ character literals behave like Rust's. For Scala, whose
    // statements need an explicit `; ` separator, the quote case is pinned.
    for grammar in ["c", "cpp", "scala"] {
        let path = source_path(grammar);
        let (line, column) = case(&bound, grammar, "straight").guard_sites[0];
        let text = line_of(&corpus, &path, line);
        let rejected: &[&str] = if grammar == "scala" {
            &["; '\"'; publish(doc)"]
        } else {
            let mut test = corpus.clone();
            set_line(&mut test, &path, line, &format!("{text} 'r';"));
            let (_, b2) =
                check(&test).unwrap_or_else(|e| panic!("{grammar} char neighbor rejected: {e}"));
            assert_eq!(
                case(&b2, grammar, "straight").guard_sites,
                vec![(line, column)],
                "{grammar} char neighbor"
            );
            &[" '\"'; publish(doc);", " '\\''; publish(doc);"]
        };
        for neighbor in rejected {
            let mut test = corpus.clone();
            set_line(&mut test, &path, line, &format!("{text}{neighbor}"));
            let err = check(&test).expect_err("char literal quote neighbor accepted");
            assert!(
                lexical(&err),
                "{grammar} char literal quote {neighbor}: {err}"
            );
        }
    }
    // C++ digit separators and raw strings never hide a following call.
    let path = source_path("cpp");
    let (line, _) = case(&bound, "cpp", "straight").guard_sites[0];
    let text = line_of(&corpus, &path, line);
    for neighbor in [
        " 1'000'000; publish(doc);",
        " R\"(x)\"; publish(doc);",
        " R\"x( \" ) )x\"; publish(doc);",
    ] {
        let mut test = corpus.clone();
        set_line(&mut test, &path, line, &format!("{text}{neighbor}"));
        let err = check(&test).expect_err("cpp literal neighbor accepted");
        assert!(lexical(&err), "cpp literal {neighbor}: {err}");
    }
    // A Scala triple-quoted string is rejected; a plain string statement is
    // an inert neighbor that keeps the guard site.
    let path = source_path("scala");
    let (line, column) = case(&bound, "scala", "straight").guard_sites[0];
    let text = line_of(&corpus, &path, line);
    let mut test = corpus.clone();
    set_line(
        &mut test,
        &path,
        line,
        &format!("{text}; \"\"\"x\"\"\"; publish(doc)"),
    );
    let err = check(&test).expect_err("scala triple-quoted neighbor accepted");
    assert!(lexical(&err), "scala triple-quoted neighbor: {err}");
    let mut test = corpus.clone();
    set_line(&mut test, &path, line, &format!("{text}; \"x\""));
    let (_, b2) = check(&test).unwrap_or_else(|e| panic!("scala string neighbor rejected: {e}"));
    assert_eq!(
        case(&b2, "scala", "straight").guard_sites,
        vec![(line, column)],
        "scala string neighbor"
    );
    // Nested block comments: in C and C++ the first `*/` closes the comment,
    // so the call after it is live; in the nesting grammars the outer comment
    // is still open, so the call is commented out and has no reviewed prefix.
    for grammar in ["c", "cpp"] {
        assert_eq!(
            bindings::reviewed_prefix(grammar, "    /* /* */ "),
            Some(("    ", "")),
            "{grammar} closes at the first */"
        );
    }
    assert_eq!(
        bindings::reviewed_prefix("c", "    /* /* */ if ("),
        Some(("    ", "if (")),
        "c closes at the first */ before a reviewed prefix"
    );
    for grammar in ["dart", "kotlin", "rust", "scala", "swift"] {
        assert!(bindings::nested_comments(grammar), "{grammar} nests");
        assert_eq!(
            bindings::reviewed_prefix(grammar, "    /* /* */ "),
            None,
            "{grammar} nested comment hides the call"
        );
    }
    for grammar in ["c", "cpp"] {
        assert!(
            !bindings::nested_comments(grammar),
            "{grammar} does not nest"
        );
    }
    // The generators above and the checker read the same helper sets, so a
    // wrong set would move both sides together. Pin each set here, apart
    // from both, over every bound grammar in source order.
    let bound = |pick: fn(&str) -> bool| -> Vec<&str> {
        bindings::SOURCES
            .iter()
            .map(|&(grammar, _)| grammar)
            .filter(|grammar| pick(grammar))
            .collect()
    };
    assert_eq!(
        bound(bindings::needs_separator),
        [
            "bash", "elixir", "go", "kotlin", "lua", "python", "ruby", "scala", "swift"
        ],
        "grammars whose statements do not end in `;`"
    );
    assert_eq!(
        bound(bindings::nested_comments),
        ["dart", "kotlin", "rust", "scala", "swift"],
        "grammars whose block comments nest"
    );
}

/// Multi-line inert contexts that keep every checked line's own prefix: each
/// opener sits on another line, or after the call. All must be rejected.
const MULTILINE: [(&str, &str, &str, &str, &str, &str); 42] = [
    (
        "ts def block",
        "typescript/cases.ts",
        "straight(user: User, doc: Document): void {\n",
        "straight(user: User, doc: Document): void { /*\n",
        "  publish(doc);\n}\n",
        "  publish(doc);\n} */\n",
    ),
    (
        "ts guard tail block",
        "typescript/cases.ts",
        "  requirePublisher(user, doc);\n  publish(doc);\n}\n",
        "  requirePublisher(user, doc); /*\n  publish(doc);\n}\n",
        "export function bothArms",
        "*/ export function bothArms",
    ),
    (
        "ts terminal tail block",
        "typescript/cases.ts",
        "  publish(doc);\n}\n\nexport function bothArms",
        "  publish(doc); /*\n}\n\nexport function bothArms",
        "export function alias(",
        "*/ export function alias(",
    ),
    (
        "ts def template",
        "typescript/cases.ts",
        "straight(user: User, doc: Document): void {\n",
        "straight(user: User, doc: Document): void { const t = `\n",
        "  publish(doc);\n}\n",
        "  publish(doc);\n`; }\n",
    ),
    (
        "tsx def jsx",
        "tsx/cases.tsx",
        "straight(user: User, doc: Document): void {\n",
        "straight(user: User, doc: Document): void { const v = <div>\n",
        "  publish(doc);\n}\n",
        "  publish(doc);\n</div>; }\n",
    ),
    (
        "js backslash string",
        "javascript/cases.js",
        "  requirePublisher(user, doc);\n  publish(doc);\n}\n",
        "  requirePublisher(user, doc); const s = \"a\\\n  publish(doc);\n\"; }\n",
        "export function",
        "export function",
    ),
    (
        "js def block",
        "javascript/cases.js",
        "export function straight(user, doc) {\n",
        "export function straight(user, doc) { /*\n",
        "  publish(doc);\n}\n",
        "  publish(doc);\n*/ }\n",
    ),
    (
        "java def block",
        "java/cases.java",
        "static void straight(User user, Document doc) {\n",
        "static void straight(User user, Document doc) { /*\n",
        "        publish(doc);\n    }\n",
        "        publish(doc);\n    */ }\n",
    ),
    (
        "csharp if false",
        "csharp/cases.cs",
        "namespace Docflow.Publishing;\n\n",
        "namespace Docflow.Publishing;\n#if false\n",
        "        Publish(doc);\n    }\n\n",
        "        Publish(doc);\n    }\n#endif\n",
    ),
    (
        "csharp verbatim",
        "csharp/cases.cs",
        "        RequirePublisher(user, doc);\n        Publish(doc);\n",
        "        RequirePublisher(user, doc); var s = @\"\n        Publish(doc);\n",
        "        Publish(doc);\n    }\n",
        "        Publish(doc);\n    \"; }\n",
    ),
    (
        "go raw string",
        "go/cases.go",
        "\tif err := auth.RequirePublisher(user, doc); err != nil {\n\t\treturn err\n\t}\n\treturn store.Publish(doc)\n}\n",
        "\tif err := auth.RequirePublisher(user, doc); err != nil { _ = `\n\t\treturn err\n\t}\n\treturn store.Publish(doc)\n}\n",
        "}\n\nfunc BothArms(",
        "}\n`\nfunc BothArms(",
    ),
    (
        "go def block",
        "go/cases.go",
        "func Straight(user auth.User, doc *store.Document) error {\n",
        "func Straight(user auth.User, doc *store.Document) error { /*\n",
        "\treturn store.Publish(doc)\n}\n",
        "\treturn store.Publish(doc)\n*/ }\n",
    ),
    (
        "php def string",
        "php/cases.php",
        "function straight($user, $doc): void\n{\n",
        "function straight($user, $doc): void\n{ $s = '\n",
        "    publish($doc);\n}\n",
        "    publish($doc);\n'; }\n",
    ),
    (
        "php close tag",
        "php/cases.php",
        "    require_publisher($user, $doc);\n    publish($doc);\n",
        "    require_publisher($user, $doc); ?>\n    publish($doc);\n",
        "    publish($doc);\n}\n",
        "    publish($doc);\n<?php }\n",
    ),
    (
        "php halt",
        "php/cases.php",
        "    require_publisher($user, $doc);\n    publish($doc);\n}\n",
        "    require_publisher($user, $doc);\n    publish($doc); __halt_compiler();\n}\n",
        "function",
        "function",
    ),
    (
        "php heredoc",
        "php/cases.php",
        "function straight($user, $doc): void\n{\n",
        "function straight($user, $doc): void\n{ $s = <<<TXT\n",
        "    publish($doc);\n}\n",
        "    publish($doc);\nTXT; }\n",
    ),
    (
        "python def triple",
        "python/cases.py",
        "def straight(user, doc):\n",
        "def straight(user, doc): \"\"\"\n",
        "    publish(doc)\n\n",
        "    publish(doc)\n\"\"\"\n",
    ),
    (
        "python guard tail triple",
        "python/cases.py",
        "    require_publisher(user, doc)\n    publish(doc)\n\n",
        "    require_publisher(user, doc); x = \"\"\"\n    publish(doc)\n\"\"\"\n",
        "def",
        "def",
    ),
    (
        "python continuation",
        "python/cases.py",
        "    require_publisher(user, doc)\n    publish(doc)\n",
        "    require_publisher(user, doc) \\\n    publish(doc)\n",
        "def",
        "def",
    ),
    (
        "ruby string",
        "ruby/cases.rb",
        "      require_publisher(user, doc)\n      Store.publish(doc)\n    end\n",
        "      require_publisher(user, doc); x = \"\n      Store.publish(doc)\n    end\n",
        "    end\n\n    def both_arms(",
        "    end\n\"\n    def both_arms(",
    ),
    (
        "ruby begin",
        "ruby/cases.rb",
        "    include Auth\n\n    def straight(",
        "    include Auth\n=begin\n    def straight(",
        "      Store.publish(doc)\n    end\n\n",
        "      Store.publish(doc)\n    end\n=end\n",
    ),
    (
        "ruby heredoc",
        "ruby/cases.rb",
        "    def straight(user, doc)\n",
        "    def straight(user, doc) x = <<~TXT\n",
        "      Store.publish(doc)\n    end\n\n",
        "      Store.publish(doc)\n    end\nTXT\n",
    ),
    (
        "ruby end marker",
        "ruby/cases.rb",
        "    include Auth\n\n    def straight(",
        "    include Auth\n__END__\n    def straight(",
        "def",
        "def",
    ),
    (
        "kotlin def nested block",
        "kotlin/cases.kt",
        "fun straight(user: User, doc: Document) {\n",
        "fun straight(user: User, doc: Document)  /* /* */\n",
        "    publish(doc)\n}\n\nfun bothArms",
        "    publish(doc)\n} */\n\nfun bothArms",
    ),
    (
        "kotlin def raw string",
        "kotlin/cases.kt",
        "fun straight(user: User, doc: Document) {\n",
        "fun straight(user: User, doc: Document)  val t = \"\"\"\n",
        "    publish(doc)\n}\n\nfun bothArms",
        "    publish(doc)\n\"\"\" }\n\nfun bothArms",
    ),
    (
        "rust def nested block",
        "rust/cases.rs",
        "pub fn straight(user: &User, doc: &Document) -> Result<(), AccessDenied> {\n",
        "pub fn straight(user: &User, doc: &Document) -> Result<(), AccessDenied>  /* /* */\n",
        "    PUBLISHED\n}\n\npub fn both_arms",
        "    PUBLISHED\n} */\n\npub fn both_arms",
    ),
    (
        "rust def raw string",
        "rust/cases.rs",
        "pub fn straight(user: &User, doc: &Document) -> Result<(), AccessDenied> {\n",
        "pub fn straight(user: &User, doc: &Document) -> Result<(), AccessDenied>  let t = r\"\n",
        "    PUBLISHED\n}\n\npub fn both_arms",
        "    PUBLISHED\n\"; }\n\npub fn both_arms",
    ),
    (
        "rust def raw hash string",
        "rust/cases.rs",
        "pub fn straight(user: &User, doc: &Document) -> Result<(), AccessDenied> {\n",
        "pub fn straight(user: &User, doc: &Document) -> Result<(), AccessDenied>  let t = r#\"\n",
        "    PUBLISHED\n}\n\npub fn both_arms",
        "    PUBLISHED\n\"#; }\n\npub fn both_arms",
    ),
    (
        "swift def nested block",
        "swift/cases.swift",
        "func straight(user: User, doc: Document) throws {\n",
        "func straight(user: User, doc: Document) throws  /* /* */\n",
        "    publish(doc)\n}\n\nfunc bothArms",
        "    publish(doc)\n} */\n\nfunc bothArms",
    ),
    (
        "swift def multi-line string",
        "swift/cases.swift",
        "func straight(user: User, doc: Document) throws {\n",
        "func straight(user: User, doc: Document) throws  let t = \"\"\"\n",
        "    publish(doc)\n}\n\nfunc bothArms",
        "    publish(doc)\n\"\"\" }\n\nfunc bothArms",
    ),
    (
        "swift def raw multi-line string",
        "swift/cases.swift",
        "func straight(user: User, doc: Document) throws {\n",
        "func straight(user: User, doc: Document) throws  let t = #\"\"\"\n",
        "    publish(doc)\n}\n\nfunc bothArms",
        "    publish(doc)\n\"\"\"# }\n\nfunc bothArms",
    ),
    (
        "scala def nested block",
        "scala/cases.scala",
        "def straight(user: User, doc: Document): Unit = {\n",
        "def straight(user: User, doc: Document): Unit =  /* /* */\n",
        "    publish(doc)\n}\n\ndef bothArms",
        "    publish(doc)\n} */\n\ndef bothArms",
    ),
    (
        "c def block",
        "c/cases.c",
        "int straight(const User *user, const Document *doc) {\n",
        "int straight(const User *user, const Document *doc) { /*\n",
        "    return publish(doc);\n}\n",
        "    return publish(doc);\n*/ }\n",
    ),
    (
        "cpp def block",
        "cpp/cases.cpp",
        "void straight(const User *user, const Document *doc) {\n",
        "void straight(const User *user, const Document *doc) { /*\n",
        "    publish(doc);\n}\n",
        "    publish(doc);\n*/ }\n",
    ),
    (
        "c if0",
        "c/cases.c",
        "\n\nint straight(",
        "\n#if 0\nint straight(",
        "    return publish(doc);\n}\n\nint both_arms(",
        "    return publish(doc);\n}\n#endif\nint both_arms(",
    ),
    (
        "cpp if0",
        "cpp/cases.cpp",
        "\n\nvoid straight(",
        "\n#if 0\nvoid straight(",
        "    publish(doc);\n}\n\nvoid both_arms(",
        "    publish(doc);\n}\n#endif\nvoid both_arms(",
    ),
    (
        "c splice",
        "c/cases.c",
        "    check_fn require_publisher = hooks_lookup(hooks, \"publisher\");\n",
        "    check_fn require_publisher = hooks_lookup(hooks, \"publisher\"); // note \\\n",
        "int",
        "int",
    ),
    (
        "cpp splice",
        "cpp/cases.cpp",
        "    auto require_publisher = hooks.lookup(\"publisher\");\n",
        "    auto require_publisher = hooks.lookup(\"publisher\"); // note \\\n",
        "void",
        "void",
    ),
    (
        "dart def nested block",
        "dart/cases.dart",
        "void straight(User user, Document doc) {\n",
        "void straight(User user, Document doc) { /* /* */\n",
        "    publish(doc);\n}\n",
        "    publish(doc);\n} */\n",
    ),
    (
        "lua def long comment",
        "lua/cases.lua",
        "function M.straight(user, doc)\n",
        "function M.straight(user, doc) --[[\n",
        "    return store.publish(doc)\nend\n",
        "    return store.publish(doc)\nend ]]\n",
    ),
    (
        "elixir def heredoc",
        "elixir/cases.ex",
        "  def straight(user, doc) do\n",
        "  def straight(user, doc) do \"\"\"\n",
        "    Store.publish(doc)\n  end\n\n",
        "    Store.publish(doc)\n  end\n\"\"\"\n",
    ),
    (
        "bash def heredoc",
        "bash/cases.sh",
        "function straight {\n",
        "function straight { : <<'EOF'\n",
        "    publish \"$doc\"\n}\n\n",
        "    publish \"$doc\"\n}\nEOF\n",
    ),
];

#[test]
fn inert_multiline_context() {
    let corpus = load_corpus();
    let mut rejected = Vec::new();
    for (name, path, old1, new1, old2, new2) in MULTILINE {
        let mut test = corpus.clone();
        mutations_edit(&mut test, path, old1, new1);
        if old2 != new2 {
            mutations_edit(&mut test, path, old2, new2);
        }
        assert_ne!(test, corpus, "{name} changed nothing");
        let count = |c: &Corpus| c[path].iter().filter(|&&b| b == b'\n').count();
        assert_eq!(
            count(&test),
            count(&corpus),
            "{name} keeps every line number"
        );
        match check(&test) {
            Ok(_) => panic!("multi-line inert context {name} accepted"),
            Err(e) => {
                assert!(lexical(&e), "{name}: {e}");
                rejected.push(format!("{name}: {e}"));
            }
        }
    }
    eprintln!(
        "rejected {} multi-line contexts:\n{}",
        rejected.len(),
        rejected.join("\n")
    );
    assert_eq!(rejected.len(), MULTILINE.len());
}

/// Plain code that keeps every lexical rule but changes what the bound lines
/// are: a type or overload signature, a conditional, a nested declaration.
/// (path, one-based line, replacement line); the line count is kept.
const STRUCTURE: [(&str, &str, usize, &str); 18] = [
    (
        "ruby interpolated neighbor runs code",
        "ruby/cases.rb",
        13,
        "      require_publisher(user, doc); \"#{require_publisher(user, doc)}\"",
    ),
    (
        "php close tag in trailing comment",
        "php/cases.php",
        18,
        "    require_publisher($user, $doc); // ?>",
    ),
    (
        "ts def closes into interface",
        "typescript/cases.ts",
        9,
        "export function straight(user: User, doc: Document): void {} interface Straight {",
    ),
    (
        "ts guard tail opens interface",
        "typescript/cases.ts",
        10,
        "  requirePublisher(user, doc); } interface I {",
    ),
    (
        "ts guard tail overload",
        "typescript/cases.ts",
        10,
        "  requirePublisher(user, doc); function",
    ),
    (
        "tsx def closes into interface",
        "tsx/cases.tsx",
        9,
        "export function straight(user: User, doc: Document): void {} interface Straight {",
    ),
    (
        "tsx guard tail opens interface",
        "tsx/cases.tsx",
        10,
        "  requirePublisher(user, doc); } interface I {",
    ),
    (
        "tsx guard tail overload",
        "tsx/cases.tsx",
        10,
        "  requirePublisher(user, doc); function",
    ),
    (
        "js def closes into class",
        "javascript/cases.js",
        6,
        "export function straight(user, doc) {} class Straight {",
    ),
    (
        "java def closes into interface",
        "java/cases.java",
        17,
        "    static void straight(User user, Document doc) {} interface Straight {",
    ),
    (
        "csharp def closes into interface",
        "csharp/cases.cs",
        15,
        "    {} interface IStraight {",
    ),
    (
        "php def closes",
        "php/cases.php",
        17,
        "{} function straight_dead($user, $doc) {",
    ),
    (
        "python decorator replaces entry",
        "python/cases.py",
        7,
        "@disabled",
    ),
    (
        "ruby guard modifier false",
        "ruby/cases.rb",
        13,
        "      require_publisher(user, doc) if false",
    ),
    (
        "ruby guard modifier reviewed elsewhere",
        "ruby/cases.rb",
        13,
        "      require_publisher(user, doc) if urgent",
    ),
    (
        "go guard reindented",
        "go/cases.go",
        11,
        "\t\tif err := auth.RequirePublisher(user, doc); err != nil {",
    ),
    (
        "go terminal deferred",
        "go/cases.go",
        14,
        "\tdefer  store.Publish(doc)",
    ),
    (
        "ts terminal reindented",
        "typescript/cases.ts",
        11,
        "\t publish(doc);",
    ),
];

#[test]
fn inert_structure() {
    let corpus = load_corpus();
    let mut rejected = Vec::new();
    for (name, path, n, new) in STRUCTURE {
        let mut test = corpus.clone();
        assert_ne!(line_of(&corpus, path, n), new, "{name} changes its line");
        set_line(&mut test, path, n, new);
        let count = |c: &Corpus| c[path].iter().filter(|&&b| b == b'\n').count();
        assert_eq!(
            count(&test),
            count(&corpus),
            "{name} keeps every line number"
        );
        assert_ne!(test, corpus);
        match check(&test) {
            Ok(_) => panic!("structural substitute {name} accepted"),
            Err(e) => {
                assert!(lexical(&e), "{name}: {e}");
                rejected.push(format!("{name}: {e}"));
            }
        }
    }
    eprintln!(
        "rejected {} structural substitutes:\n{}",
        rejected.len(),
        rejected.join("\n")
    );
    assert_eq!(rejected.len(), STRUCTURE.len());
}

/// Characters that end a line or control text in some grammar: NEL, LS, PS,
/// VT, FF, NUL, DEL, TAB and CR. See `bindings::breaks_line`.
const LINE_BREAKS: [char; 9] = [
    '\u{0085}', '\u{2028}', '\u{2029}', '\u{000B}', '\u{000C}', '\u{0000}', '\u{007F}', '\t', '\r',
];

fn line_break_reason(line: usize, c: char) -> String {
    format!(
        "line {line} holds a line terminator or control character U+{:04X}",
        u32::from(c)
    )
}

/// `text` with `insert` placed after its spaces and tabs of indentation.
fn after_indent(text: &str, insert: &str) -> String {
    let body = text.trim_start_matches([' ', '\t']);
    format!("{}{insert}{body}", &text[..text.len() - body.len()])
}

/// The free text forms of one line: (name, new line). `free` is the free text.
fn free_text_forms(grammar: &str, text: &str, free: &str) -> Vec<(&'static str, String)> {
    // The free text stays inert inside a Bash double-quoted string.
    assert!(
        grammar != "bash" || !free.contains(['$', '`', '\\']),
        "bash free text {free:?} would expand"
    );
    let marker = bindings::line_comment(grammar);
    let quoted = if bindings::needs_separator(grammar) {
        format!("{text}; \"{free}\"")
    } else {
        format!("{text} \"{free}\";")
    };
    let mut forms = vec![
        ("line comment", format!("{text} {marker} {free}")),
        ("inert string", quoted),
    ];
    if bindings::block_comments(grammar) {
        forms.push((
            "prefix block",
            after_indent(text, &format!("/* {free} */ ")),
        ));
    }
    forms
}

#[test]
fn inert_line_terminators() {
    let (corpus, catalog, bound) = corpus_ok();

    // (a) The independent review's eight cases, byte for byte: a line
    // separator ends the TypeScript or TSX line comment, `/*` after it opens a
    // block comment that swallows the next checked call.
    let mut lead = 0;
    let mut accepted_lead = Vec::new();
    for (grammar, file) in [
        ("typescript", "typescript/cases.ts"),
        ("tsx", "tsx/cases.tsx"),
    ] {
        let target = lane(Frontend::TreeSitter, grammar);
        for sep in ['\u{2028}', '\u{2029}'] {
            for (id, edits) in [
                (
                    "straight",
                    [
                        (10, format!("  requirePublisher(user, doc); // a{sep}/*")),
                        (11, "  publish(doc); // */".to_owned()),
                    ],
                ),
                (
                    "both_arms",
                    [
                        (16, format!("    requirePublisher(user, doc); // a{sep}/*")),
                        (18, "    requirePublisher(user, doc); // */".to_owned()),
                    ],
                ),
            ] {
                let mut test = corpus.clone();
                for (n, new) in &edits {
                    let old = line_of(&corpus, file, *n);
                    assert!(new.starts_with(old.as_str()), "{file}:{n} {old:?}");
                    set_line(&mut test, file, *n, new);
                }
                match check(&test) {
                    Ok((c2, b2)) => {
                        let obs = synthetic(&catalog, &b2, &[target]);
                        let state = results::evaluate(&c2, &b2, &obs)
                            .map(|rows| row(&rows, target, id).state);
                        accepted_lead.push(format!("{grammar} {id} {sep:?} accepted, {state:?}"));
                    }
                    Err(e) => {
                        let want = line_break_reason(edits[0].0, sep);
                        assert!(e.contains(&want), "{grammar} {id} {sep:?}: {e}");
                    }
                }
                lead += 1;
            }
        }
    }
    assert_eq!(lead, 8);
    assert!(
        accepted_lead.is_empty(),
        "{} of 8 accepted:\n{}",
        accepted_lead.len(),
        accepted_lead.join("\n")
    );
    // A Lua `--[` opens a long-bracket comment that can end the guard's `if`
    // early or hide the terminal; `-- [` is a plain line comment (control).
    for (old, rejected, control) in [
        (
            "    if not auth.require_publisher(user, doc) then\n",
            "    if not auth.require_publisher(user, doc) then --[[ ]] end if false then\n",
            "    if not auth.require_publisher(user, doc) then -- [[ ]] end if false then\n",
        ),
        (
            "    if not auth.require_publisher(user, doc) then\n        return false\n    end\n    return store.publish(doc)\nend\n",
            "    if not auth.require_publisher(user, doc) then --[[\n        return false\n    end\n    return store.publish(doc) --]] end\nend\n",
            "    if not auth.require_publisher(user, doc) then -- [[\n        return false\n    end\n    return store.publish(doc) -- ]] end\nend\n",
        ),
    ] {
        let mut test = corpus.clone();
        mutations_edit(&mut test, "lua/cases.lua", old, rejected);
        assert!(check(&test).is_err(), "lua {rejected:?} accepted");
        let mut test = corpus.clone();
        mutations_edit(&mut test, "lua/cases.lua", old, control);
        check(&test).unwrap_or_else(|e| panic!("lua control {control:?} rejected: {e}"));
    }

    // (b) Every grammar, every separator or control: in a trailing line
    // comment, an inert string neighbor and (C-family) a prefix block comment,
    // on the `straight` checker line and its terminal line. Each is rejected
    // for the line terminator reason; the same forms with multibyte text that
    // is no terminator stay accepted on the checker line.
    let mut rejected = 0;
    let mut accepted = 0;
    let mut string_rejected = 0;
    for &(grammar, _) in &bindings::SOURCES {
        let path = source_path(grammar);
        let straight = case(&bound, grammar, "straight");
        let guard_line = straight.guard_sites[0].0;
        for n in [guard_line, straight.line] {
            let text = line_of(&corpus, &path, n);
            // TAB is whitespace to every grammar, so only the free text
            // parts reject it (checked directly below), not the source scan.
            for c in LINE_BREAKS.into_iter().filter(|&c| c != '\t') {
                for (name, new) in free_text_forms(grammar, &text, &format!("a{c}b")) {
                    let mut test = corpus.clone();
                    set_line(&mut test, &path, n, &new);
                    let err = check(&test)
                        .err()
                        .unwrap_or_else(|| panic!("{grammar}:{n} {name} {c:?} accepted"));
                    let want = line_break_reason(n, c);
                    assert!(err.contains(&want), "{grammar}:{n} {name} {c:?}: {err}");
                    rejected += 1;
                }
            }
        }
        let text = line_of(&corpus, &path, guard_line);
        for (name, new) in free_text_forms(grammar, &text, "a é b") {
            let mut test = corpus.clone();
            set_line(&mut test, &path, guard_line, &new);
            if name == "inert string" && matches!(grammar, "bash" | "lua") {
                // Bash and Lua have no inert string neighbor (see
                // inert_neighbors): the same form is rejected outright.
                assert!(check(&test).is_err(), "{grammar} {name} accepted");
                string_rejected += 1;
                continue;
            }
            let (_, b2) = check(&test)
                .unwrap_or_else(|e| panic!("{grammar} {name} multibyte control rejected: {e}"));
            assert_eq!(case(&b2, grammar, "straight").guard_sites.len(), 1);
            accepted += 1;
        }
    }
    // 19 grammars x 2 lines x 8 characters x 2 forms, plus 14 block-comment
    // forms on 2 lines x 8 characters; 19 x 2 + 14 multibyte controls, of
    // which the Bash and Lua inert strings are rejected instead.
    assert_eq!(rejected, 19 * 2 * 8 * 2 + 14 * 2 * 8);
    assert_eq!(accepted, 19 * 2 + 14 - 2);
    assert_eq!(string_rejected, 2);

    // (c) The C# NEL and JavaScript LS variants of the `straight` case.
    for (grammar, sep) in [("csharp", '\u{0085}'), ("javascript", '\u{2028}')] {
        let path = source_path(grammar);
        let straight = case(&bound, grammar, "straight");
        let guard_line = straight.guard_sites[0].0;
        assert_eq!(guard_line + 1, straight.line, "{grammar}");
        let mut test = corpus.clone();
        let guard = line_of(&corpus, &path, guard_line);
        let terminal = line_of(&corpus, &path, straight.line);
        set_line(
            &mut test,
            &path,
            guard_line,
            &format!("{guard} // a{sep}/*"),
        );
        set_line(
            &mut test,
            &path,
            straight.line,
            &format!("{terminal} // */"),
        );
        let err = check(&test)
            .err()
            .unwrap_or_else(|| panic!("{grammar} {sep:?} variant accepted"));
        assert!(
            err.contains(&line_break_reason(guard_line, sep)),
            "{grammar}: {err}"
        );
    }

    // Each free text part rejects the characters on its own, not only through
    // the source-wide check: trailing comment, inert string, prefix comment.
    let mut callees = BTreeSet::new();
    for b in &bound {
        for c in b.cases.values() {
            callees.insert(c.guard_call.clone());
            callees.insert(c.site.trim_end_matches('(').to_owned());
        }
    }
    let ts = case(&bound, "typescript", "straight");
    let guard = line_of(&corpus, "typescript/cases.ts", ts.guard_sites[0].0);
    let tail = &guard[ts.guard_sites[0].1 - 1 + ts.guard_call.len() + 1..];
    assert_eq!(tail, "user, doc);");
    for (free, ok) in LINE_BREAKS
        .iter()
        .map(|c| (format!("a{c}b"), false))
        .chain([("a é b".to_owned(), true)])
    {
        for rest in [format!(" // {free}"), format!(" \"{free}\";")] {
            let got = bindings::reviewed_tail("typescript", &format!("{tail}{rest}"), &callees);
            assert_eq!(got.is_some(), ok, "tail {rest:?}");
        }
        let prefix = format!("  /* {free} */ ");
        let got = bindings::reviewed_prefix("typescript", &prefix);
        assert_eq!(got.is_some(), ok, "prefix {prefix:?}");
    }

    // (d) The multibyte prefix control is unchanged.
    let mut control = corpus.clone();
    mutations::multibyte_control(&mut control);
    check(&control).expect("multibyte control accepted");
    eprintln!("lead {lead}, rejected {rejected}, accepted {accepted}");
}

// The shared-route lanes: tree-sitter TypeScript, TSX and Python, the wave-1
// lanes Go, Java, C#, JavaScript, PHP and Ruby, and the wave-2 lanes Scala, C,
// C++, Lua, Dart, Kotlin and Rust.

/// The verdict class of an observation, for lane comparisons.
fn verdict_class(o: &Observation) -> String {
    match &o.outcome {
        Outcome::Reported(r) => format!("{:?}", r.verdict),
        Outcome::Unsupported(_) => "Unsupported".to_owned(),
        Outcome::NotRun(_) => "NotRun".to_owned(),
    }
}

fn observation<'a>(obs: &'a [Observation], lane: Lane, id: &str) -> &'a Observation {
    obs.iter()
        .find(|o| o.lane == lane && o.id == id)
        .unwrap_or_else(|| panic!("no observation {} {id}", lane.name()))
}

/// The TypeScript, TSX and Python shared-route lanes, whose rows
/// `SHARED_MEASURED` and `TWIN_MEASURED` pin.
const TS_PY_LANES: [&str; 3] = [
    "tree-sitter/typescript",
    "tree-sitter/tsx",
    "tree-sitter/python",
];

/// The wave-1 shared-route lanes, whose rows `WAVE1_MEASURED` pins.
const WAVE1_LANES: [&str; 6] = [
    "tree-sitter/go",
    "tree-sitter/java",
    "tree-sitter/csharp",
    "tree-sitter/javascript",
    "tree-sitter/php",
    "tree-sitter/ruby",
];

/// The rows of the named lanes as (lane, scenario, state, detail).
fn lane_rows(rows: &[Row], lanes: &[&str]) -> Vec<(String, String, State, String)> {
    rows.iter()
        .filter(|r| lanes.contains(&r.lane.name().as_str()))
        .map(|r| (r.lane.name(), r.id.clone(), r.state, r.detail.clone()))
        .collect()
}

/// The TypeScript, TSX and Python shared-route lanes' rows as
/// (lane, scenario, state, detail).
fn shared_rows(rows: &[Row]) -> Vec<(String, String, State, String)> {
    let lanes = shared_lanes();
    rows.iter()
        .filter(|r| lanes.contains(&r.lane) && TS_PY_LANES.contains(&r.lane.name().as_str()))
        .map(|r| (r.lane.name(), r.id.clone(), r.state, r.detail.clone()))
        .collect()
}

fn owned_rows(pins: &[(&str, &str, State, &str)]) -> Vec<(String, String, State, String)> {
    pins.iter()
        .map(|(l, id, s, d)| ((*l).to_owned(), (*id).to_owned(), *s, (*d).to_owned()))
        .collect()
}

/// Independent of the judge: no observation proves a case whose catalog
/// expectation is not a proof. Returns (reported, proofs on proof cases).
fn assert_never_prove(catalog: &Catalog, obs: &[Observation]) -> (usize, usize) {
    let (mut reported, mut proofs) = (0, 0);
    for o in obs {
        let expected = catalog.get(&o.id).expect("scenario").expected;
        let Outcome::Reported(report) = &o.outcome else {
            continue;
        };
        reported += 1;
        if expected == Expected::EstablishedUnderModel {
            proofs += usize::from(report.verdict == EvidenceClass::EstablishedUnderModel);
        } else {
            assert_ne!(
                report.verdict,
                EvidenceClass::EstablishedUnderModel,
                "{} {}: proof on a {expected:?} case",
                o.lane.name(),
                o.id
            );
        }
    }
    (reported, proofs)
}

/// Every binding with every field except `source`, `entry` and `policy`
/// changed to a different, still well-formed value.
fn altered_expectations(bound: &[Bindings]) -> Vec<Bindings> {
    let mut altered = bound.to_vec();
    for b in &mut altered {
        for c in b.cases.values_mut() {
            let Case {
                id,
                source: _,
                entry: _,
                owner,
                policy: _,
                sink,
                line,
                column,
                call_column,
                site,
                sink_symbol,
                guard_symbol,
                guard_call,
                guard_origin,
                loader_symbol,
                guard_sites,
            } = c;
            id.push_str("_altered");
            *owner = match owner {
                Some(_) => None,
                None => Some("altered.owner".to_owned()),
            };
            sink.push_str("Altered");
            *line += 1;
            *column += 1;
            *call_column += 1;
            site.push_str("_altered");
            sink_symbol.push_str("Altered");
            guard_symbol.push_str("Altered");
            guard_call.push_str("Altered");
            *guard_origin = match guard_origin {
                Some(_) => None,
                None => Some("altered#origin".to_owned()),
            };
            *loader_symbol = match loader_symbol {
                Some(_) => None,
                None => Some("altered#loader".to_owned()),
            };
            guard_sites.push((usize::MAX, usize::MAX));
        }
    }
    for (b, a) in bound.iter().zip(&altered) {
        for (id, c) in &b.cases {
            let changed = &a.cases[id];
            assert!(
                c.id != changed.id
                    && c.owner != changed.owner
                    && c.sink != changed.sink
                    && c.line != changed.line
                    && c.column != changed.column
                    && c.call_column != changed.call_column
                    && c.site != changed.site
                    && c.sink_symbol != changed.sink_symbol
                    && c.guard_symbol != changed.guard_symbol
                    && c.guard_call != changed.guard_call
                    && c.guard_origin != changed.guard_origin
                    && c.loader_symbol != changed.loader_symbol
                    && c.guard_sites != changed.guard_sites,
                "{} {id}: every expectation field changes",
                b.grammar
            );
        }
    }
    altered
}

/// The shared-route adapter reads only a case's text, file name, entry and
/// model: changing every expectation field leaves every policy the route
/// runs, and every observation before judging, byte-identical. The policy
/// check matters where a lane's rows are all Unknown before the guard is
/// read, so a policy built from an expectation field would not show in the
/// observation.
fn assert_ignores_expectations(corpus: &Corpus, bound: &[Bindings], ids: &[&str]) {
    let altered_bound = altered_expectations(bound);
    let mut policies = 0;
    for s in &shared::LANES {
        let plain = bound.iter().find(|b| b.grammar == s.lane.grammar);
        let altered = altered_bound.iter().find(|b| b.grammar == s.lane.grammar);
        let (Some(plain), Some(altered)) = (plain, altered) else {
            panic!("{}: no bindings", s.lane.name())
        };
        for id in ids {
            let (Some(p), Some(a)) = (plain.case(id), altered.case(id)) else {
                panic!("{} {id}: no case", s.lane.name())
            };
            assert_eq!(
                shared::rules(s, p),
                shared::rules(s, a),
                "{} {id}: an expectation field changed the policy",
                s.lane.name()
            );
            policies += 1;
        }
    }
    assert_eq!(policies, 320);
    let plain = shared::observe(corpus, bound, ids);
    let altered = shared::observe(corpus, &altered_bound, ids);
    assert_eq!(plain.len(), 320);
    for (p, a) in plain.iter().zip(&altered) {
        assert_eq!(
            format!("{p:?}"),
            format!("{a:?}"),
            "{} {}: an expectation field changed the observation",
            p.lane.name(),
            p.id
        );
    }
}

/// The shared-route lanes as measured on the reviewed corpus,
/// (lane, scenario, state, detail). A file-level unsupported construct
/// degrades every obligation in that file on this route. A gap confined to
/// one function stops only that function: the Python conditional assignment
/// in `distinct_join` stops only its own function, the Python try
/// statements in `failure_exits` and `failure_swallowed` are lowered with
/// typed handler dispatch, a bare `except` type read is not an escape of
/// the guard's module, and module-level JSX values
/// make no gap, so all three lanes are measured; see
/// `shared_lanes_twin_triggers`.
const SHARED_MEASURED: [(&str, &str, State, &str); 60] = [
    (
        "tree-sitter/python",
        "alias",
        State::Passed,
        "proof at the bound checker",
    ),
    (
        "tree-sitter/python",
        "both_arms",
        State::Passed,
        "proof at the bound checker",
    ),
    (
        "tree-sitter/python",
        "distinct_join",
        State::Passed,
        "exact causes",
    ),
    (
        "tree-sitter/python",
        "dynamic_call",
        State::Passed,
        "exact causes",
    ),
    (
        "tree-sitter/python",
        "failure_exits",
        State::Passed,
        "proof at the bound checker",
    ),
    (
        "tree-sitter/python",
        "failure_swallowed",
        State::Passed,
        "definite missing-step witness",
    ),
    (
        "tree-sitter/python",
        "imported_check",
        State::Passed,
        "proof at the bound checker",
    ),
    (
        "tree-sitter/python",
        "loader_equal",
        State::Passed,
        "proof at the bound checker",
    ),
    (
        "tree-sitter/python",
        "loader_other",
        State::Passed,
        "definite missing-step witness",
    ),
    (
        "tree-sitter/python",
        "loop_rebound",
        State::Passed,
        "exact causes",
    ),
    (
        "tree-sitter/python",
        "one_arm",
        State::Passed,
        "definite missing-step witness",
    ),
    (
        "tree-sitter/python",
        "rebound",
        State::Passed,
        "definite missing-step witness",
    ),
    (
        "tree-sitter/python",
        "shadowed_check",
        State::Passed,
        "exact causes",
    ),
    (
        "tree-sitter/python",
        "sql_key",
        State::Passed,
        "proof at the bound checker",
    ),
    (
        "tree-sitter/python",
        "sql_nonliteral",
        State::Passed,
        "exact causes",
    ),
    (
        "tree-sitter/python",
        "sql_wrong_key",
        State::Passed,
        "definite missing-step witness",
    ),
    (
        "tree-sitter/python",
        "stable_loop",
        State::Passed,
        "proof at the bound checker",
    ),
    (
        "tree-sitter/python",
        "straight",
        State::Passed,
        "proof at the bound checker",
    ),
    (
        "tree-sitter/python",
        "wrong_principal",
        State::Passed,
        "definite missing-step witness",
    ),
    (
        "tree-sitter/python",
        "wrong_resource",
        State::Passed,
        "definite missing-step witness",
    ),
    (
        "tree-sitter/tsx",
        "alias",
        State::Passed,
        "proof at the bound checker",
    ),
    (
        "tree-sitter/tsx",
        "both_arms",
        State::Passed,
        "proof at the bound checker",
    ),
    (
        "tree-sitter/tsx",
        "distinct_join",
        State::Passed,
        "exact causes",
    ),
    (
        "tree-sitter/tsx",
        "dynamic_call",
        State::Passed,
        "exact causes",
    ),
    (
        "tree-sitter/tsx",
        "failure_exits",
        State::Passed,
        "proof at the bound checker",
    ),
    (
        "tree-sitter/tsx",
        "failure_swallowed",
        State::Passed,
        "definite missing-step witness",
    ),
    (
        "tree-sitter/tsx",
        "imported_check",
        State::Passed,
        "proof at the bound checker",
    ),
    (
        "tree-sitter/tsx",
        "loader_equal",
        State::Passed,
        "proof at the bound checker",
    ),
    (
        "tree-sitter/tsx",
        "loader_other",
        State::Passed,
        "definite missing-step witness",
    ),
    (
        "tree-sitter/tsx",
        "loop_rebound",
        State::Passed,
        "exact causes",
    ),
    (
        "tree-sitter/tsx",
        "one_arm",
        State::Passed,
        "definite missing-step witness",
    ),
    (
        "tree-sitter/tsx",
        "rebound",
        State::Passed,
        "definite missing-step witness",
    ),
    (
        "tree-sitter/tsx",
        "shadowed_check",
        State::Passed,
        "exact causes",
    ),
    (
        "tree-sitter/tsx",
        "sql_key",
        State::Passed,
        "proof at the bound checker",
    ),
    (
        "tree-sitter/tsx",
        "sql_nonliteral",
        State::Passed,
        "exact causes",
    ),
    (
        "tree-sitter/tsx",
        "sql_wrong_key",
        State::Passed,
        "definite missing-step witness",
    ),
    (
        "tree-sitter/tsx",
        "stable_loop",
        State::Passed,
        "proof at the bound checker",
    ),
    (
        "tree-sitter/tsx",
        "straight",
        State::Passed,
        "proof at the bound checker",
    ),
    (
        "tree-sitter/tsx",
        "wrong_principal",
        State::Passed,
        "definite missing-step witness",
    ),
    (
        "tree-sitter/tsx",
        "wrong_resource",
        State::Passed,
        "definite missing-step witness",
    ),
    (
        "tree-sitter/typescript",
        "alias",
        State::Passed,
        "proof at the bound checker",
    ),
    (
        "tree-sitter/typescript",
        "both_arms",
        State::Passed,
        "proof at the bound checker",
    ),
    (
        "tree-sitter/typescript",
        "distinct_join",
        State::Passed,
        "exact causes",
    ),
    (
        "tree-sitter/typescript",
        "dynamic_call",
        State::Passed,
        "exact causes",
    ),
    (
        "tree-sitter/typescript",
        "failure_exits",
        State::Passed,
        "proof at the bound checker",
    ),
    (
        "tree-sitter/typescript",
        "failure_swallowed",
        State::Passed,
        "definite missing-step witness",
    ),
    (
        "tree-sitter/typescript",
        "imported_check",
        State::Passed,
        "proof at the bound checker",
    ),
    (
        "tree-sitter/typescript",
        "loader_equal",
        State::Passed,
        "proof at the bound checker",
    ),
    (
        "tree-sitter/typescript",
        "loader_other",
        State::Passed,
        "definite missing-step witness",
    ),
    (
        "tree-sitter/typescript",
        "loop_rebound",
        State::Passed,
        "exact causes",
    ),
    (
        "tree-sitter/typescript",
        "one_arm",
        State::Passed,
        "definite missing-step witness",
    ),
    (
        "tree-sitter/typescript",
        "rebound",
        State::Passed,
        "definite missing-step witness",
    ),
    (
        "tree-sitter/typescript",
        "shadowed_check",
        State::Passed,
        "exact causes",
    ),
    (
        "tree-sitter/typescript",
        "sql_key",
        State::Passed,
        "proof at the bound checker",
    ),
    (
        "tree-sitter/typescript",
        "sql_nonliteral",
        State::Passed,
        "exact causes",
    ),
    (
        "tree-sitter/typescript",
        "sql_wrong_key",
        State::Passed,
        "definite missing-step witness",
    ),
    (
        "tree-sitter/typescript",
        "stable_loop",
        State::Passed,
        "proof at the bound checker",
    ),
    (
        "tree-sitter/typescript",
        "straight",
        State::Passed,
        "proof at the bound checker",
    ),
    (
        "tree-sitter/typescript",
        "wrong_principal",
        State::Passed,
        "definite missing-step witness",
    ),
    (
        "tree-sitter/typescript",
        "wrong_resource",
        State::Passed,
        "definite missing-step witness",
    ),
];

#[test]
fn shared_lanes_run_every_scenario() {
    let (corpus, catalog, bound) = corpus_ok();
    let ids: Vec<&str> = catalog.sorted_ids().collect();
    let sh = shared_observations(&corpus, &catalog, &bound);
    assert_eq!(sh.len(), 320);
    for (k, l) in shared_lanes().into_iter().enumerate() {
        let lane_obs = &sh[k * 20..(k + 1) * 20];
        assert_eq!(
            lane_obs.iter().map(|o| o.id.as_str()).collect::<Vec<_>>(),
            ids,
            "{}",
            l.name()
        );
        for o in lane_obs {
            assert_eq!(o.lane, l, "{}", o.id);
            match &o.outcome {
                Outcome::Reported(_) => {}
                Outcome::Unsupported(reason) => {
                    assert!(!reason.trim().is_empty(), "{} {}", l.name(), o.id)
                }
                Outcome::NotRun(reason) => {
                    panic!("{} {}: shared row not run: {reason}", l.name(), o.id)
                }
            }
        }
    }
    let oxc = oxc_observations(&corpus, &catalog, &bound);
    let rows = results::evaluate(&catalog, &bound, &measured(&catalog, &bound, oxc, sh))
        .expect("measured matrix evaluates");
    let connected = shared_lanes();
    let others: Vec<&Row> = rows
        .iter()
        .filter(|r| r.lane.frontend == Frontend::TreeSitter && !connected.contains(&r.lane))
        .collect();
    assert_eq!(others.len(), 60);
    assert!(others.iter().all(|r| r.state == State::NotRun
        && r.detail == "adapter not connected to the conformance harness"));
    let oxc_rows: Vec<(&str, State, &str)> = rows
        .iter()
        .filter(|r| r.lane == OXC)
        .map(|r| (r.id.as_str(), r.state, r.detail.as_str()))
        .collect();
    assert_eq!(oxc_rows, OXC_MEASURED, "the Oxc lane is unchanged");
}

#[test]
fn shared_lanes_match_measured_states() {
    let (corpus, catalog, bound) = corpus_ok();
    let oxc = oxc_observations(&corpus, &catalog, &bound);
    let sh = shared_observations(&corpus, &catalog, &bound);
    let rows = results::evaluate(&catalog, &bound, &measured(&catalog, &bound, oxc, sh))
        .expect("measured matrix evaluates");
    assert_eq!(shared_rows(&rows), owned_rows(&SHARED_MEASURED));
}

#[test]
fn shared_lanes_never_prove_a_non_proof_case() {
    let (corpus, catalog, bound) = corpus_ok();
    let sh = shared_observations(&corpus, &catalog, &bound);
    // Every row but the two Ruby block rows (`WAVE1_MEASURED`) is a route
    // report, so the check below is not vacuous. The TypeScript, TSX,
    // JavaScript and Python lanes each prove the same 8 EstablishedUnderModel
    // scenarios: alias, both_arms, failure_exits, imported_check,
    // loader_equal, sql_key, stable_loop and straight (TSX since SH-TAINT B,
    // Python `failure_exits` since typed except handlers lower, JavaScript
    // `loader_equal` since the JavaScript lane admits `await`). Every other
    // scenario is asserted not to be proved inside the helper.
    assert_eq!(assert_never_prove(&catalog, &sh), (318, 32));
}

#[test]
fn shared_lanes_ignore_expectation_fields() {
    let (corpus, catalog, bound) = corpus_ok();
    let ids: Vec<&str> = catalog.sorted_ids().collect();
    assert_ignores_expectations(&corpus, &bound, &ids);
}

/// Every lane difference among the connected lanes on the reviewed corpus:
/// (lane, other lane, scenario, this "state, verdict", other "state, verdict",
/// evidence naming an in-repo test and row).
const TREE_SITTER_DISAGREEMENTS: [(&str, &str, &str, &str, &str, &str); 0] = [];

/// The comparisons the disagreement list covers.
const COMPARISONS: [(&str, &str); 3] = [
    ("tree-sitter/typescript", "oxc/typescript"),
    ("tree-sitter/tsx", "tree-sitter/typescript"),
    ("tree-sitter/python", "tree-sitter/typescript"),
];

/// Every current difference in state or verdict class across `COMPARISONS`,
/// as (lane, other lane, scenario, this, other).
fn lane_differences(
    catalog: &Catalog,
    bound: &[Bindings],
    all: &[Observation],
    pairs: &[(&str, &str)],
) -> BTreeSet<(String, String, String, String, String)> {
    let rows = results::evaluate(catalog, bound, all).expect("measured matrix evaluates");
    let by_name = |name: &str| {
        results::lanes()
            .into_iter()
            .find(|l| l.name() == name)
            .unwrap_or_else(|| panic!("lane {name}"))
    };
    let key = |l: Lane, id: &str| {
        format!(
            "{}, {}",
            row(&rows, l, id).state.as_str(),
            verdict_class(observation(all, l, id))
        )
    };
    let mut found = BTreeSet::new();
    for &(this, other) in pairs {
        for id in catalog.sorted_ids() {
            let (a, b) = (key(by_name(this), id), key(by_name(other), id));
            if a != b {
                found.insert((this.to_owned(), other.to_owned(), id.to_owned(), a, b));
            }
        }
    }
    found
}

#[test]
fn shared_lanes_disagreements_are_listed() {
    let (corpus, catalog, bound) = corpus_ok();
    let oxc = oxc_observations(&corpus, &catalog, &bound);
    let sh = shared_observations(&corpus, &catalog, &bound);
    let found = lane_differences(
        &catalog,
        &bound,
        &measured(&catalog, &bound, oxc, sh),
        &COMPARISONS,
    );
    let listed: BTreeSet<_> = TREE_SITTER_DISAGREEMENTS
        .iter()
        .map(|(l, o, id, a, b, _)| {
            (
                (*l).to_owned(),
                (*o).to_owned(),
                (*id).to_owned(),
                (*a).to_owned(),
                (*b).to_owned(),
            )
        })
        .collect();
    assert_eq!(
        listed.len(),
        TREE_SITTER_DISAGREEMENTS.len(),
        "each difference is listed once"
    );
    let unlisted: Vec<_> = found.difference(&listed).collect();
    assert!(
        unlisted.is_empty(),
        "unlisted lane difference: {unlisted:?}"
    );
    let stale: Vec<_> = listed.difference(&found).collect();
    assert!(stale.is_empty(), "stale disagreement entry: {stale:?}");
    // Evidence names a twin test and one of its pinned rows, and never a row
    // whose own entry function the twin rewrites.
    for (l, _, id, _, _, evidence) in TREE_SITTER_DISAGREEMENTS {
        assert!(!evidence.trim().is_empty(), "{l} {id}: evidence");
        let cites_row = TWIN_MEASURED.iter().any(|(tl, tid, _, _)| {
            evidence.starts_with(&format!("shared_lanes_twin_rows {tl} {tid}"))
        }) || TWIN_TRIGGERS.iter().any(|(label, tl, tid, ..)| {
            evidence.starts_with(&format!("shared_lanes_twin_triggers {tl} {label} {tid}"))
        });
        assert!(
            cites_row,
            "{l} {id}: evidence cites no pinned twin row: {evidence}"
        );
        assert!(
            !(TWIN_ARTIFACTS.contains(&(l, id))
                && evidence.starts_with(&format!("shared_lanes_twin_rows {l} {id}"))),
            "{l} {id}: evidence cites a twin artifact row of its own scenario"
        );
    }
}

#[test]
fn shared_lanes_are_repeatable() {
    let (corpus, catalog, bound) = corpus_ok();
    let ids: Vec<&str> = catalog.sorted_ids().collect();
    let mut reversed = ids.clone();
    reversed.reverse();
    let oxc = oxc_observations(&corpus, &catalog, &bound);
    let render = |sh: Vec<Observation>| {
        results::render(
            &results::evaluate(
                &catalog,
                &bound,
                &measured(&catalog, &bound, oxc.clone(), sh),
            )
            .expect("measured matrix evaluates"),
        )
    };
    let first = shared::observe(&corpus, &bound, &ids);
    let second = shared::observe(&corpus, &bound, &ids);
    let backward = shared::observe(&corpus, &bound, &reversed);
    assert_eq!(first, second);
    let text = render(first.clone());
    assert_eq!(text, render(second));
    assert_eq!(text, render(backward.clone()));
    let mut sorted = backward;
    sorted.sort_by(|a, b| (a.lane, &a.id).cmp(&(b.lane, &b.id)));
    let mut expected = first;
    expected.sort_by(|a, b| (a.lane, &a.id).cmp(&(b.lane, &b.id)));
    assert_eq!(
        expected, sorted,
        "case order does not change any observation"
    );
}

/// In-memory, line-preserving edits of the reviewed case texts, (case file,
/// label, from, to). Each neutralizes exactly one construct that degrades
/// every obligation of its file on the shared route, so the twin corpus
/// reaches the route's proof, witness, loader and origin paths.
const TWIN_EDITS: [(&str, &str, &str, &str); 10] = [
    (
        "typescript/cases.ts",
        "ts-computed-call",
        "checks[kind](",
        "checks.kind_(",
    ),
    (
        "typescript/cases.ts",
        "ts-shadow-local",
        "  const requirePublisher: Check = hooks.lookup(\"publisher\");\n  requirePublisher(user, doc);",
        "  const localCheck: Check = hooks.lookup(\"publisher\");\n  localCheck(user, doc);",
    ),
    (
        "tsx/cases.tsx",
        "tsx-computed-call",
        "checks[kind](",
        "checks.kind_(",
    ),
    (
        "tsx/cases.tsx",
        "tsx-shadow-local",
        "  const requirePublisher: Check = hooks.lookup(\"publisher\");\n  requirePublisher(user, doc);",
        "  const localCheck: Check = hooks.lookup(\"publisher\");\n  localCheck(user, doc);",
    ),
    (
        "tsx/cases.tsx",
        "tsx-jsx-const",
        "<p className=\"draft-banner\">Draft</p>",
        "\"draft-banner\"",
    ),
    (
        "python/cases.py",
        "py-try-exits",
        "    try:\n        require_publisher(user, doc)\n    except AccessDenied:\n        return\n",
        "    if doc:\n        require_publisher(user, doc)\n    if user:\n        return\n",
    ),
    (
        "python/cases.py",
        "py-try-swallowed",
        "    try:\n        require_publisher(user, doc)\n    except AccessDenied:\n        pass\n",
        "    if doc:\n        require_publisher(user, doc)\n    if user:\n        pass\n",
    ),
    (
        "python/cases.py",
        "py-computed-call",
        "checks[kind](",
        "checks.kind_(",
    ),
    (
        "python/cases.py",
        "py-shadow-local",
        "    require_publisher = hooks.lookup(\"publisher\")\n    require_publisher(user, doc)",
        "    local_check = hooks.lookup(\"publisher\")\n    local_check(user, doc)",
    ),
    (
        "python/cases.py",
        "py-branch-assign",
        "        target = draft\n    else:\n        require_publisher(user, doc)\n        target = doc\n    publish(target)",
        "        draft\n    else:\n        require_publisher(user, doc)\n        doc\n    publish(doc)",
    ),
];

/// Every (lane, scenario) whose own entry function a twin edit rewrites.
/// Their twin rows describe a different program and are never evidence for
/// their own scenario.
const TWIN_ARTIFACTS: [(&str, &str); 9] = [
    ("tree-sitter/python", "distinct_join"),
    ("tree-sitter/python", "dynamic_call"),
    ("tree-sitter/python", "failure_exits"),
    ("tree-sitter/python", "failure_swallowed"),
    ("tree-sitter/python", "shadowed_check"),
    ("tree-sitter/tsx", "dynamic_call"),
    ("tree-sitter/tsx", "shadowed_check"),
    ("tree-sitter/typescript", "dynamic_call"),
    ("tree-sitter/typescript", "shadowed_check"),
];

/// The reviewed corpus with every twin edit applied except `skip`.
fn twin_corpus(skip: Option<&str>) -> Corpus {
    let mut corpus = load_corpus();
    for (file, label, from, to) in TWIN_EDITS {
        if skip == Some(label) {
            continue;
        }
        let text = String::from_utf8(corpus[file].clone()).expect("UTF-8 case text");
        assert_eq!(text.matches(from).count(), 1, "{label}: one occurrence");
        let edited = text.replacen(from, to, 1);
        assert_eq!(
            edited.matches('\n').count(),
            text.matches('\n').count(),
            "{label}: the edit keeps every line in place"
        );
        corpus.insert(file.to_owned(), edited.into_bytes());
    }
    corpus
}

/// The lane and scenario whose entry function contains the start of a twin
/// edit, from each entry's definition line and terminal line in the reviewed
/// text. `None` for an edit outside every case function.
fn twin_edit_owner(
    corpus: &Corpus,
    bound: &[Bindings],
    file: &str,
    from: &str,
) -> (String, Option<String>) {
    let (grammar, _) = file.split_once('/').expect("grammar/file");
    let text = std::str::from_utf8(&corpus[file]).expect("UTF-8 case text");
    let start = text.find(from).expect("edit text");
    let line = text[..start].matches('\n').count() + 1;
    let b = bound
        .iter()
        .find(|b| b.grammar == grammar)
        .expect("bound grammar");
    let lane = lane(
        Frontend::TreeSitter,
        results::REGISTRY
            .iter()
            .find(|g| **g == grammar)
            .expect("registry grammar"),
    )
    .name();
    let owner = b.cases.values().find(|c| {
        let needle = if grammar == "python" {
            format!("def {}(", c.entry)
        } else {
            format!("function {}(", c.entry)
        };
        let defined = text
            .lines()
            .position(|l| l.contains(&needle))
            .map(|k| k + 1)
            .unwrap_or_else(|| panic!("{grammar} {}: definition line", c.id));
        defined <= line && line <= c.line
    });
    (lane, owner.map(|c| c.id.clone()))
}

/// The twin-corpus shared-route rows, (lane, scenario, state, detail).
const TWIN_MEASURED: [(&str, &str, State, &str); 60] = [
    (
        "tree-sitter/python",
        "alias",
        State::Passed,
        "proof at the bound checker",
    ),
    (
        "tree-sitter/python",
        "both_arms",
        State::Failed,
        "paired controls not passed: distinct_join",
    ),
    (
        "tree-sitter/python",
        "distinct_join",
        State::Failed,
        "verdict StaticCandidate, expected Unknown",
    ),
    (
        "tree-sitter/python",
        "dynamic_call",
        State::Failed,
        "causes [\"OpaqueCall\"]",
    ),
    (
        "tree-sitter/python",
        "failure_exits",
        State::Failed,
        "verdict StaticCandidate, expected EstablishedUnderModel",
    ),
    (
        "tree-sitter/python",
        "failure_swallowed",
        State::Failed,
        "paired controls not passed: failure_exits",
    ),
    (
        "tree-sitter/python",
        "imported_check",
        State::Failed,
        "paired controls not passed: shadowed_check (round 2)",
    ),
    (
        "tree-sitter/python",
        "loader_equal",
        State::Passed,
        "proof at the bound checker",
    ),
    (
        "tree-sitter/python",
        "loader_other",
        State::Passed,
        "definite missing-step witness",
    ),
    (
        "tree-sitter/python",
        "loop_rebound",
        State::Passed,
        "exact causes",
    ),
    (
        "tree-sitter/python",
        "one_arm",
        State::Failed,
        "paired controls not passed: both_arms (round 2)",
    ),
    (
        "tree-sitter/python",
        "rebound",
        State::Passed,
        "definite missing-step witness",
    ),
    (
        "tree-sitter/python",
        "shadowed_check",
        State::Failed,
        "paired controls not passed: dynamic_call",
    ),
    (
        "tree-sitter/python",
        "sql_key",
        State::Passed,
        "proof at the bound checker",
    ),
    (
        "tree-sitter/python",
        "sql_nonliteral",
        State::Passed,
        "exact causes",
    ),
    (
        "tree-sitter/python",
        "sql_wrong_key",
        State::Passed,
        "definite missing-step witness",
    ),
    (
        "tree-sitter/python",
        "stable_loop",
        State::Passed,
        "proof at the bound checker",
    ),
    (
        "tree-sitter/python",
        "straight",
        State::Passed,
        "proof at the bound checker",
    ),
    (
        "tree-sitter/python",
        "wrong_principal",
        State::Passed,
        "definite missing-step witness",
    ),
    (
        "tree-sitter/python",
        "wrong_resource",
        State::Passed,
        "definite missing-step witness",
    ),
    (
        "tree-sitter/tsx",
        "alias",
        State::Passed,
        "proof at the bound checker",
    ),
    (
        "tree-sitter/tsx",
        "both_arms",
        State::Passed,
        "proof at the bound checker",
    ),
    (
        "tree-sitter/tsx",
        "distinct_join",
        State::Passed,
        "exact causes",
    ),
    (
        "tree-sitter/tsx",
        "dynamic_call",
        State::Failed,
        "causes [\"OpaqueCall\"]",
    ),
    (
        "tree-sitter/tsx",
        "failure_exits",
        State::Passed,
        "proof at the bound checker",
    ),
    (
        "tree-sitter/tsx",
        "failure_swallowed",
        State::Passed,
        "definite missing-step witness",
    ),
    (
        "tree-sitter/tsx",
        "imported_check",
        State::Failed,
        "paired controls not passed: shadowed_check (round 2)",
    ),
    (
        "tree-sitter/tsx",
        "loader_equal",
        State::Passed,
        "proof at the bound checker",
    ),
    (
        "tree-sitter/tsx",
        "loader_other",
        State::Passed,
        "definite missing-step witness",
    ),
    (
        "tree-sitter/tsx",
        "loop_rebound",
        State::Passed,
        "exact causes",
    ),
    (
        "tree-sitter/tsx",
        "one_arm",
        State::Passed,
        "definite missing-step witness",
    ),
    (
        "tree-sitter/tsx",
        "rebound",
        State::Passed,
        "definite missing-step witness",
    ),
    (
        "tree-sitter/tsx",
        "shadowed_check",
        State::Failed,
        "paired controls not passed: dynamic_call",
    ),
    (
        "tree-sitter/tsx",
        "sql_key",
        State::Passed,
        "proof at the bound checker",
    ),
    (
        "tree-sitter/tsx",
        "sql_nonliteral",
        State::Passed,
        "exact causes",
    ),
    (
        "tree-sitter/tsx",
        "sql_wrong_key",
        State::Passed,
        "definite missing-step witness",
    ),
    (
        "tree-sitter/tsx",
        "stable_loop",
        State::Passed,
        "proof at the bound checker",
    ),
    (
        "tree-sitter/tsx",
        "straight",
        State::Passed,
        "proof at the bound checker",
    ),
    (
        "tree-sitter/tsx",
        "wrong_principal",
        State::Passed,
        "definite missing-step witness",
    ),
    (
        "tree-sitter/tsx",
        "wrong_resource",
        State::Passed,
        "definite missing-step witness",
    ),
    (
        "tree-sitter/typescript",
        "alias",
        State::Passed,
        "proof at the bound checker",
    ),
    (
        "tree-sitter/typescript",
        "both_arms",
        State::Passed,
        "proof at the bound checker",
    ),
    (
        "tree-sitter/typescript",
        "distinct_join",
        State::Passed,
        "exact causes",
    ),
    (
        "tree-sitter/typescript",
        "dynamic_call",
        State::Failed,
        "causes [\"OpaqueCall\"]",
    ),
    (
        "tree-sitter/typescript",
        "failure_exits",
        State::Passed,
        "proof at the bound checker",
    ),
    (
        "tree-sitter/typescript",
        "failure_swallowed",
        State::Passed,
        "definite missing-step witness",
    ),
    (
        "tree-sitter/typescript",
        "imported_check",
        State::Failed,
        "paired controls not passed: shadowed_check (round 2)",
    ),
    (
        "tree-sitter/typescript",
        "loader_equal",
        State::Passed,
        "proof at the bound checker",
    ),
    (
        "tree-sitter/typescript",
        "loader_other",
        State::Passed,
        "definite missing-step witness",
    ),
    (
        "tree-sitter/typescript",
        "loop_rebound",
        State::Passed,
        "exact causes",
    ),
    (
        "tree-sitter/typescript",
        "one_arm",
        State::Passed,
        "definite missing-step witness",
    ),
    (
        "tree-sitter/typescript",
        "rebound",
        State::Passed,
        "definite missing-step witness",
    ),
    (
        "tree-sitter/typescript",
        "shadowed_check",
        State::Failed,
        "paired controls not passed: dynamic_call",
    ),
    (
        "tree-sitter/typescript",
        "sql_key",
        State::Passed,
        "proof at the bound checker",
    ),
    (
        "tree-sitter/typescript",
        "sql_nonliteral",
        State::Passed,
        "exact causes",
    ),
    (
        "tree-sitter/typescript",
        "sql_wrong_key",
        State::Passed,
        "definite missing-step witness",
    ),
    (
        "tree-sitter/typescript",
        "stable_loop",
        State::Passed,
        "proof at the bound checker",
    ),
    (
        "tree-sitter/typescript",
        "straight",
        State::Passed,
        "proof at the bound checker",
    ),
    (
        "tree-sitter/typescript",
        "wrong_principal",
        State::Passed,
        "definite missing-step witness",
    ),
    (
        "tree-sitter/typescript",
        "wrong_resource",
        State::Passed,
        "definite missing-step witness",
    ),
];

/// Proof cases the shared route proves on the twin corpus. The JavaScript
/// lane adds the 7 proofs of its TypeScript twin lane (was 20), and the
/// awaited loader_equal case adds one proof in each of the javascript,
/// python, tsx and typescript lanes (was 27).
const TWIN_PROOFS: usize = 31;

#[test]
fn shared_lanes_twin_rows() {
    let (corpus, catalog, bound) = corpus_ok();
    let ids: Vec<&str> = catalog.sorted_ids().collect();
    let artifacts: BTreeSet<(String, String)> = TWIN_EDITS
        .iter()
        .filter_map(|(file, _, from, _)| {
            let (lane, owner) = twin_edit_owner(&corpus, &bound, file, from);
            owner.map(|id| (lane, id))
        })
        .collect();
    let listed: BTreeSet<(String, String)> = TWIN_ARTIFACTS
        .iter()
        .map(|(l, id)| ((*l).to_owned(), (*id).to_owned()))
        .collect();
    assert_eq!(
        artifacts, listed,
        "TWIN_ARTIFACTS is exactly the rewritten entries"
    );

    let twin = twin_corpus(None);
    let sh = shared::observe(&twin, &bound, &ids);
    for (file, label, from, _) in TWIN_EDITS {
        let (lane, Some(id)) = twin_edit_owner(&corpus, &bound, file, from) else {
            continue;
        };
        let observation = sh
            .iter()
            .find(|o| o.lane.name() == lane && o.id == id)
            .unwrap();
        let Outcome::Reported(r) = &observation.outcome else {
            panic!("{lane} {id} {label} missing report")
        };
        // The edit makes the guard skippable or absent.
        assert_ne!(
            r.verdict,
            EvidenceClass::EstablishedUnderModel,
            "{lane} {id} {label}"
        );
    }
    let oxc = oxc::observe(&twin, &bound, &ids);
    // The edits keep every line in place: each twin report is at its bound
    // terminal, in every lane that reads an edited file.
    let mut sites = 0;
    for o in sh.iter().chain(&oxc) {
        let Outcome::Reported(r) = &o.outcome else {
            continue;
        };
        let case = case(&bound, o.lane.grammar, &o.id);
        assert_eq!(
            (r.line, r.call_column),
            (case.line, case.call_column),
            "{} {}: twin report moved off its bound terminal",
            o.lane.name(),
            o.id
        );
        sites += 1;
    }
    assert_eq!(sites, 338, "every twin observation is a located report");
    let rows = results::evaluate(
        &catalog,
        &bound,
        &measured(&catalog, &bound, oxc.clone(), sh.clone()),
    )
    .expect("twin matrix evaluates");
    assert_eq!(shared_rows(&rows), owned_rows(&TWIN_MEASURED));
    assert_eq!(
        lane_rows(&rows, &WAVE1_LANES),
        owned_rows(&WAVE1_MEASURED),
        "the twin edits leave the wave-1 files alone"
    );
    assert_eq!(assert_never_prove(&catalog, &sh), (318, TWIN_PROOFS));
    assert_ignores_expectations(&twin, &bound, &ids);
    // A shared-route TypeScript proof on the twin text is also an Oxc proof on
    // the same text.
    let mut proofs = 0;
    for id in &ids {
        let ts = observation(&sh, TS, id);
        if verdict_class(ts) == "EstablishedUnderModel" {
            proofs += 1;
            assert_eq!(
                verdict_class(observation(&oxc, OXC, id)),
                "EstablishedUnderModel",
                "{id}: tree-sitter/typescript proves where Oxc does not"
            );
        }
    }
    assert!(proofs > 0, "the cross-check is not vacuous");
}

/// With every twin edit except `label` applied, the outcome of that construct
/// alone: (label, lane, scenario, state, detail, verdict, causes) for
/// `straight` and for the scenario whose function contains the construct.
/// A subscript callee and a shadowing function local stay local to their
/// function, so `straight` still proves. Since SH-TAINT B the JSX const makes
/// no gap and the Python branch assignment stops only its own function
/// (`distinct_join`, Unknown with exact causes), so `straight` proves there
/// too. Since SH-TAINT C a bare `except` type read is not an escape, and
/// typed handler dispatch now lowers each Python try statement, so
/// `failure_exits` proves without the twin edit; with the `py-try-swallowed`
/// edit applied, `failure_swallowed` reports StaticCandidate but fails its
/// paired control `failure_exits` (which that edit turns into an `if`).
type Trigger = (
    &'static str,
    &'static str,
    &'static str,
    State,
    &'static str,
    &'static str,
    &'static [&'static str],
);
const TWIN_TRIGGERS: [Trigger; 19] = [
    (
        "ts-computed-call",
        "tree-sitter/typescript",
        "straight",
        State::Passed,
        "proof at the bound checker",
        "EstablishedUnderModel",
        &[],
    ),
    (
        "ts-computed-call",
        "tree-sitter/typescript",
        "dynamic_call",
        State::Passed,
        "exact causes",
        "Unknown",
        &["DynamicCall"],
    ),
    (
        "ts-shadow-local",
        "tree-sitter/typescript",
        "straight",
        State::Passed,
        "proof at the bound checker",
        "EstablishedUnderModel",
        &[],
    ),
    (
        "ts-shadow-local",
        "tree-sitter/typescript",
        "shadowed_check",
        State::Failed,
        "paired controls not passed: dynamic_call",
        "Unknown",
        &["DynamicCall", "OpaqueCall"],
    ),
    (
        "tsx-computed-call",
        "tree-sitter/tsx",
        "straight",
        State::Passed,
        "proof at the bound checker",
        "EstablishedUnderModel",
        &[],
    ),
    (
        "tsx-computed-call",
        "tree-sitter/tsx",
        "dynamic_call",
        State::Passed,
        "exact causes",
        "Unknown",
        &["DynamicCall"],
    ),
    (
        "tsx-shadow-local",
        "tree-sitter/tsx",
        "straight",
        State::Passed,
        "proof at the bound checker",
        "EstablishedUnderModel",
        &[],
    ),
    (
        "tsx-shadow-local",
        "tree-sitter/tsx",
        "shadowed_check",
        State::Failed,
        "paired controls not passed: dynamic_call",
        "Unknown",
        &["DynamicCall", "OpaqueCall"],
    ),
    (
        "tsx-jsx-const",
        "tree-sitter/tsx",
        "straight",
        State::Passed,
        "proof at the bound checker",
        "EstablishedUnderModel",
        &[],
    ),
    (
        "py-try-exits",
        "tree-sitter/python",
        "straight",
        State::Passed,
        "proof at the bound checker",
        "EstablishedUnderModel",
        &[],
    ),
    (
        "py-try-exits",
        "tree-sitter/python",
        "failure_exits",
        State::Passed,
        "proof at the bound checker",
        "EstablishedUnderModel",
        &[],
    ),
    (
        "py-try-swallowed",
        "tree-sitter/python",
        "straight",
        State::Passed,
        "proof at the bound checker",
        "EstablishedUnderModel",
        &[],
    ),
    (
        "py-try-swallowed",
        "tree-sitter/python",
        "failure_swallowed",
        State::Failed,
        "paired controls not passed: failure_exits",
        "StaticCandidate",
        &[],
    ),
    (
        "py-computed-call",
        "tree-sitter/python",
        "straight",
        State::Passed,
        "proof at the bound checker",
        "EstablishedUnderModel",
        &[],
    ),
    (
        "py-computed-call",
        "tree-sitter/python",
        "dynamic_call",
        State::Passed,
        "exact causes",
        "Unknown",
        &["DynamicCall"],
    ),
    (
        "py-shadow-local",
        "tree-sitter/python",
        "straight",
        State::Passed,
        "proof at the bound checker",
        "EstablishedUnderModel",
        &[],
    ),
    (
        "py-shadow-local",
        "tree-sitter/python",
        "shadowed_check",
        State::Failed,
        "paired controls not passed: dynamic_call",
        "Unknown",
        &["DynamicCall", "OpaqueCall"],
    ),
    (
        "py-branch-assign",
        "tree-sitter/python",
        "straight",
        State::Passed,
        "proof at the bound checker",
        "EstablishedUnderModel",
        &[],
    ),
    (
        "py-branch-assign",
        "tree-sitter/python",
        "distinct_join",
        State::Passed,
        "exact causes",
        "Unknown",
        &["UnsupportedConstruct"],
    ),
];

/// The trigger rows as measured now, in `TWIN_EDITS` order.
#[allow(clippy::type_complexity)]
fn twin_trigger_rows(
    corpus: &Corpus,
    catalog: &Catalog,
    bound: &[Bindings],
) -> Vec<(String, String, String, State, String, String, Vec<String>)> {
    let ids: Vec<&str> = catalog.sorted_ids().collect();
    let mut got = Vec::new();
    for (file, label, from, _) in TWIN_EDITS {
        let (lane_name, owner) = twin_edit_owner(corpus, bound, file, from);
        let l = shared_lanes()
            .into_iter()
            .find(|l| l.name() == lane_name)
            .expect("shared lane");
        let edited = twin_corpus(Some(label));
        let sh = shared::observe(&edited, bound, &ids);
        let oxc = oxc_observations(corpus, catalog, bound);
        let rows = results::evaluate(catalog, bound, &measured(catalog, bound, oxc, sh.clone()))
            .expect("trigger matrix evaluates");
        let mut wanted = vec!["straight".to_owned()];
        wanted.extend(owner.filter(|id| id != "straight"));
        for id in wanted {
            let r = row(&rows, l, &id);
            let o = observation(&sh, l, &id);
            let causes = match &o.outcome {
                Outcome::Reported(rep) => rep.causes.clone(),
                _ => Vec::new(),
            };
            got.push((
                label.to_owned(),
                lane_name.clone(),
                id,
                r.state,
                r.detail.clone(),
                verdict_class(o),
                causes,
            ));
        }
    }
    got
}

#[test]
fn shared_lanes_twin_triggers() {
    let (corpus, catalog, bound) = corpus_ok();
    let got = twin_trigger_rows(&corpus, &catalog, &bound);
    let pinned: Vec<_> = TWIN_TRIGGERS
        .iter()
        .map(|(label, l, id, s, d, v, c)| {
            (
                (*label).to_owned(),
                (*l).to_owned(),
                (*id).to_owned(),
                *s,
                (*d).to_owned(),
                (*v).to_owned(),
                c.iter().map(|x| (*x).to_owned()).collect::<Vec<_>>(),
            )
        })
        .collect();
    assert_eq!(got, pinned);
}

/// D729: the wave-1 entries now bind by symbol. No row changed state; 24
/// Failed rows in Go, Java, C#, PHP and Ruby changed only their detail. Old
/// detail on all 24: `causes ["InterproceduralNotSupported",
/// "UnsupportedConstruct"]`. New: `causes ["UnsupportedConstruct"]` on 15
/// rows, and the paired-control detail on the 9 `distinct_join` and
/// `loop_rebound` rows, whose own entries are now plain Unknowns.
const WAVE1_MEASURED: [(&str, &str, State, &str); 120] = [
    (
        "tree-sitter/csharp",
        "alias",
        State::Failed,
        "verdict Unknown, expected EstablishedUnderModel",
    ),
    (
        "tree-sitter/csharp",
        "both_arms",
        State::Failed,
        "verdict Unknown, expected EstablishedUnderModel",
    ),
    (
        "tree-sitter/csharp",
        "distinct_join",
        State::Failed,
        "paired controls not passed: both_arms, one_arm",
    ),
    (
        "tree-sitter/csharp",
        "dynamic_call",
        State::Failed,
        "causes [\"UnsupportedConstruct\"]",
    ),
    (
        "tree-sitter/csharp",
        "failure_exits",
        State::Failed,
        "verdict Unknown, expected EstablishedUnderModel",
    ),
    (
        "tree-sitter/csharp",
        "failure_swallowed",
        State::Failed,
        "verdict Unknown, expected StaticCandidate",
    ),
    (
        "tree-sitter/csharp",
        "imported_check",
        State::Failed,
        "verdict Unknown, expected EstablishedUnderModel",
    ),
    (
        "tree-sitter/csharp",
        "loader_equal",
        State::Failed,
        "verdict Unknown, expected EstablishedUnderModel",
    ),
    (
        "tree-sitter/csharp",
        "loader_other",
        State::Failed,
        "verdict Unknown, expected StaticCandidate",
    ),
    (
        "tree-sitter/csharp",
        "loop_rebound",
        State::Failed,
        "paired controls not passed: rebound, stable_loop",
    ),
    (
        "tree-sitter/csharp",
        "one_arm",
        State::Failed,
        "verdict Unknown, expected StaticCandidate",
    ),
    (
        "tree-sitter/csharp",
        "rebound",
        State::Failed,
        "verdict Unknown, expected StaticCandidate",
    ),
    (
        "tree-sitter/csharp",
        "shadowed_check",
        State::Failed,
        "causes [\"UnsupportedConstruct\"]",
    ),
    (
        "tree-sitter/csharp",
        "sql_key",
        State::Failed,
        "verdict Unknown, expected EstablishedUnderModel",
    ),
    (
        "tree-sitter/csharp",
        "sql_nonliteral",
        State::Failed,
        "causes [\"UnsupportedConstruct\"]",
    ),
    (
        "tree-sitter/csharp",
        "sql_wrong_key",
        State::Failed,
        "verdict Unknown, expected StaticCandidate",
    ),
    (
        "tree-sitter/csharp",
        "stable_loop",
        State::Failed,
        "verdict Unknown, expected EstablishedUnderModel",
    ),
    (
        "tree-sitter/csharp",
        "straight",
        State::Failed,
        "verdict Unknown, expected EstablishedUnderModel",
    ),
    (
        "tree-sitter/csharp",
        "wrong_principal",
        State::Failed,
        "verdict Unknown, expected StaticCandidate",
    ),
    (
        "tree-sitter/csharp",
        "wrong_resource",
        State::Failed,
        "verdict Unknown, expected StaticCandidate",
    ),
    (
        "tree-sitter/go",
        "alias",
        State::Failed,
        "verdict Unknown, expected EstablishedUnderModel",
    ),
    (
        "tree-sitter/go",
        "both_arms",
        State::Failed,
        "verdict Unknown, expected EstablishedUnderModel",
    ),
    (
        "tree-sitter/go",
        "distinct_join",
        State::Failed,
        "paired controls not passed: both_arms, one_arm",
    ),
    (
        "tree-sitter/go",
        "dynamic_call",
        State::Failed,
        "causes [\"UnsupportedConstruct\"]",
    ),
    (
        "tree-sitter/go",
        "failure_exits",
        State::Failed,
        "verdict Unknown, expected EstablishedUnderModel",
    ),
    (
        "tree-sitter/go",
        "failure_swallowed",
        State::Failed,
        "verdict Unknown, expected StaticCandidate",
    ),
    (
        "tree-sitter/go",
        "imported_check",
        State::Failed,
        "verdict Unknown, expected EstablishedUnderModel",
    ),
    (
        "tree-sitter/go",
        "loader_equal",
        State::Failed,
        "verdict Unknown, expected EstablishedUnderModel",
    ),
    (
        "tree-sitter/go",
        "loader_other",
        State::Failed,
        "verdict Unknown, expected StaticCandidate",
    ),
    (
        "tree-sitter/go",
        "loop_rebound",
        State::Failed,
        "paired controls not passed: rebound, stable_loop",
    ),
    (
        "tree-sitter/go",
        "one_arm",
        State::Failed,
        "verdict Unknown, expected StaticCandidate",
    ),
    (
        "tree-sitter/go",
        "rebound",
        State::Failed,
        "verdict Unknown, expected StaticCandidate",
    ),
    (
        "tree-sitter/go",
        "shadowed_check",
        State::Failed,
        "causes [\"UnsupportedConstruct\"]",
    ),
    (
        "tree-sitter/go",
        "sql_key",
        State::Failed,
        "verdict Unknown, expected EstablishedUnderModel",
    ),
    (
        "tree-sitter/go",
        "sql_nonliteral",
        State::Failed,
        "causes [\"UnsupportedConstruct\"]",
    ),
    (
        "tree-sitter/go",
        "sql_wrong_key",
        State::Failed,
        "verdict Unknown, expected StaticCandidate",
    ),
    (
        "tree-sitter/go",
        "stable_loop",
        State::Failed,
        "verdict Unknown, expected EstablishedUnderModel",
    ),
    (
        "tree-sitter/go",
        "straight",
        State::Failed,
        "verdict Unknown, expected EstablishedUnderModel",
    ),
    (
        "tree-sitter/go",
        "wrong_principal",
        State::Failed,
        "verdict Unknown, expected StaticCandidate",
    ),
    (
        "tree-sitter/go",
        "wrong_resource",
        State::Failed,
        "verdict Unknown, expected StaticCandidate",
    ),
    (
        "tree-sitter/java",
        "alias",
        State::Failed,
        "verdict Unknown, expected EstablishedUnderModel",
    ),
    (
        "tree-sitter/java",
        "both_arms",
        State::Failed,
        "verdict Unknown, expected EstablishedUnderModel",
    ),
    (
        "tree-sitter/java",
        "distinct_join",
        State::Failed,
        "paired controls not passed: both_arms, one_arm",
    ),
    (
        "tree-sitter/java",
        "dynamic_call",
        State::Failed,
        "causes [\"UnsupportedConstruct\"]",
    ),
    (
        "tree-sitter/java",
        "failure_exits",
        State::Failed,
        "verdict Unknown, expected EstablishedUnderModel",
    ),
    (
        "tree-sitter/java",
        "failure_swallowed",
        State::Failed,
        "verdict Unknown, expected StaticCandidate",
    ),
    (
        "tree-sitter/java",
        "imported_check",
        State::Failed,
        "verdict Unknown, expected EstablishedUnderModel",
    ),
    (
        "tree-sitter/java",
        "loader_equal",
        State::Failed,
        "verdict Unknown, expected EstablishedUnderModel",
    ),
    (
        "tree-sitter/java",
        "loader_other",
        State::Failed,
        "verdict Unknown, expected StaticCandidate",
    ),
    (
        "tree-sitter/java",
        "loop_rebound",
        State::Failed,
        "paired controls not passed: rebound, stable_loop",
    ),
    (
        "tree-sitter/java",
        "one_arm",
        State::Failed,
        "verdict Unknown, expected StaticCandidate",
    ),
    (
        "tree-sitter/java",
        "rebound",
        State::Failed,
        "verdict Unknown, expected StaticCandidate",
    ),
    (
        "tree-sitter/java",
        "shadowed_check",
        State::Failed,
        "causes [\"UnsupportedConstruct\"]",
    ),
    (
        "tree-sitter/java",
        "sql_key",
        State::Failed,
        "verdict Unknown, expected EstablishedUnderModel",
    ),
    (
        "tree-sitter/java",
        "sql_nonliteral",
        State::Failed,
        "causes [\"UnsupportedConstruct\"]",
    ),
    (
        "tree-sitter/java",
        "sql_wrong_key",
        State::Failed,
        "verdict Unknown, expected StaticCandidate",
    ),
    (
        "tree-sitter/java",
        "stable_loop",
        State::Failed,
        "verdict Unknown, expected EstablishedUnderModel",
    ),
    (
        "tree-sitter/java",
        "straight",
        State::Failed,
        "verdict Unknown, expected EstablishedUnderModel",
    ),
    (
        "tree-sitter/java",
        "wrong_principal",
        State::Failed,
        "verdict Unknown, expected StaticCandidate",
    ),
    (
        "tree-sitter/java",
        "wrong_resource",
        State::Failed,
        "verdict Unknown, expected StaticCandidate",
    ),
    (
        "tree-sitter/javascript",
        "alias",
        State::Passed,
        "proof at the bound checker",
    ),
    (
        "tree-sitter/javascript",
        "both_arms",
        State::Passed,
        "proof at the bound checker",
    ),
    (
        "tree-sitter/javascript",
        "distinct_join",
        State::Passed,
        "exact causes",
    ),
    (
        "tree-sitter/javascript",
        "dynamic_call",
        State::Passed,
        "exact causes",
    ),
    (
        "tree-sitter/javascript",
        "failure_exits",
        State::Passed,
        "proof at the bound checker",
    ),
    (
        "tree-sitter/javascript",
        "failure_swallowed",
        State::Passed,
        "definite missing-step witness",
    ),
    (
        "tree-sitter/javascript",
        "imported_check",
        State::Passed,
        "proof at the bound checker",
    ),
    (
        "tree-sitter/javascript",
        "loader_equal",
        State::Passed,
        "proof at the bound checker",
    ),
    (
        "tree-sitter/javascript",
        "loader_other",
        State::Passed,
        "definite missing-step witness",
    ),
    (
        "tree-sitter/javascript",
        "loop_rebound",
        State::Passed,
        "exact causes",
    ),
    (
        "tree-sitter/javascript",
        "one_arm",
        State::Passed,
        "definite missing-step witness",
    ),
    (
        "tree-sitter/javascript",
        "rebound",
        State::Passed,
        "definite missing-step witness",
    ),
    (
        "tree-sitter/javascript",
        "shadowed_check",
        State::Passed,
        "exact causes",
    ),
    (
        "tree-sitter/javascript",
        "sql_key",
        State::Passed,
        "proof at the bound checker",
    ),
    (
        "tree-sitter/javascript",
        "sql_nonliteral",
        State::Passed,
        "exact causes",
    ),
    (
        "tree-sitter/javascript",
        "sql_wrong_key",
        State::Passed,
        "definite missing-step witness",
    ),
    (
        "tree-sitter/javascript",
        "stable_loop",
        State::Passed,
        "proof at the bound checker",
    ),
    (
        "tree-sitter/javascript",
        "straight",
        State::Passed,
        "proof at the bound checker",
    ),
    (
        "tree-sitter/javascript",
        "wrong_principal",
        State::Passed,
        "definite missing-step witness",
    ),
    (
        "tree-sitter/javascript",
        "wrong_resource",
        State::Passed,
        "definite missing-step witness",
    ),
    (
        "tree-sitter/php",
        "alias",
        State::Failed,
        "verdict Unknown, expected EstablishedUnderModel",
    ),
    (
        "tree-sitter/php",
        "both_arms",
        State::Failed,
        "verdict Unknown, expected EstablishedUnderModel",
    ),
    (
        "tree-sitter/php",
        "distinct_join",
        State::Failed,
        "paired controls not passed: both_arms, one_arm",
    ),
    (
        "tree-sitter/php",
        "dynamic_call",
        State::Failed,
        "causes [\"UnsupportedConstruct\"]",
    ),
    (
        "tree-sitter/php",
        "failure_exits",
        State::Failed,
        "verdict Unknown, expected EstablishedUnderModel",
    ),
    (
        "tree-sitter/php",
        "failure_swallowed",
        State::Failed,
        "verdict Unknown, expected StaticCandidate",
    ),
    (
        "tree-sitter/php",
        "imported_check",
        State::Failed,
        "verdict Unknown, expected EstablishedUnderModel",
    ),
    (
        "tree-sitter/php",
        "loader_equal",
        State::Failed,
        "verdict Unknown, expected EstablishedUnderModel",
    ),
    (
        "tree-sitter/php",
        "loader_other",
        State::Failed,
        "verdict Unknown, expected StaticCandidate",
    ),
    (
        "tree-sitter/php",
        "loop_rebound",
        State::Failed,
        "paired controls not passed: rebound, stable_loop",
    ),
    (
        "tree-sitter/php",
        "one_arm",
        State::Failed,
        "verdict Unknown, expected StaticCandidate",
    ),
    (
        "tree-sitter/php",
        "rebound",
        State::Failed,
        "verdict Unknown, expected StaticCandidate",
    ),
    (
        "tree-sitter/php",
        "shadowed_check",
        State::Failed,
        "causes [\"UnsupportedConstruct\"]",
    ),
    (
        "tree-sitter/php",
        "sql_key",
        State::Failed,
        "verdict Unknown, expected EstablishedUnderModel",
    ),
    (
        "tree-sitter/php",
        "sql_nonliteral",
        State::Failed,
        "causes [\"UnsupportedConstruct\"]",
    ),
    (
        "tree-sitter/php",
        "sql_wrong_key",
        State::Failed,
        "verdict Unknown, expected StaticCandidate",
    ),
    (
        "tree-sitter/php",
        "stable_loop",
        State::Failed,
        "verdict Unknown, expected EstablishedUnderModel",
    ),
    (
        "tree-sitter/php",
        "straight",
        State::Failed,
        "verdict Unknown, expected EstablishedUnderModel",
    ),
    (
        "tree-sitter/php",
        "wrong_principal",
        State::Failed,
        "verdict Unknown, expected StaticCandidate",
    ),
    (
        "tree-sitter/php",
        "wrong_resource",
        State::Failed,
        "verdict Unknown, expected StaticCandidate",
    ),
    (
        "tree-sitter/ruby",
        "alias",
        State::Failed,
        "verdict Unknown, expected EstablishedUnderModel",
    ),
    (
        "tree-sitter/ruby",
        "both_arms",
        State::Failed,
        "verdict Unknown, expected EstablishedUnderModel",
    ),
    (
        "tree-sitter/ruby",
        "distinct_join",
        State::Failed,
        "paired controls not passed: both_arms, one_arm",
    ),
    (
        "tree-sitter/ruby",
        "dynamic_call",
        State::Failed,
        "causes [\"UnsupportedConstruct\"]",
    ),
    (
        "tree-sitter/ruby",
        "failure_exits",
        State::Failed,
        "verdict Unknown, expected EstablishedUnderModel",
    ),
    (
        "tree-sitter/ruby",
        "failure_swallowed",
        State::Failed,
        "verdict Unknown, expected StaticCandidate",
    ),
    (
        "tree-sitter/ruby",
        "imported_check",
        State::Failed,
        "verdict Unknown, expected EstablishedUnderModel",
    ),
    (
        "tree-sitter/ruby",
        "loader_equal",
        State::Failed,
        "verdict Unknown, expected EstablishedUnderModel",
    ),
    (
        "tree-sitter/ruby",
        "loader_other",
        State::Failed,
        "verdict Unknown, expected StaticCandidate",
    ),
    // The sink sits in a `do ... end` block, which the route owns as
    // `loop_rebound::<anon>` with Unknown([InterproceduralNotSupported,
    // UnsupportedConstruct]); the entry itself owns no obligation, so no
    // proof is hidden. See `shared_reports_never_prove_below_a_non_proof_entry`.
    (
        "tree-sitter/ruby",
        "loop_rebound",
        State::Unsupported,
        "shared route reported 0 obligations in entry loop_rebound",
    ),
    (
        "tree-sitter/ruby",
        "one_arm",
        State::Failed,
        "verdict Unknown, expected StaticCandidate",
    ),
    (
        "tree-sitter/ruby",
        "rebound",
        State::Failed,
        "verdict Unknown, expected StaticCandidate",
    ),
    (
        "tree-sitter/ruby",
        "shadowed_check",
        State::Failed,
        "causes [\"UnsupportedConstruct\"]",
    ),
    (
        "tree-sitter/ruby",
        "sql_key",
        State::Failed,
        "verdict Unknown, expected EstablishedUnderModel",
    ),
    (
        "tree-sitter/ruby",
        "sql_nonliteral",
        State::Failed,
        "causes [\"UnsupportedConstruct\"]",
    ),
    (
        "tree-sitter/ruby",
        "sql_wrong_key",
        State::Failed,
        "verdict Unknown, expected StaticCandidate",
    ),
    // The sink sits in a `do ... end` block, which the route owns as
    // `stable_loop::<anon>` with Unknown([InterproceduralNotSupported,
    // UnsupportedConstruct]); the entry itself owns no obligation, so no
    // proof is hidden. See `shared_reports_never_prove_below_a_non_proof_entry`.
    (
        "tree-sitter/ruby",
        "stable_loop",
        State::Unsupported,
        "shared route reported 0 obligations in entry stable_loop",
    ),
    (
        "tree-sitter/ruby",
        "straight",
        State::Failed,
        "verdict Unknown, expected EstablishedUnderModel",
    ),
    (
        "tree-sitter/ruby",
        "wrong_principal",
        State::Failed,
        "verdict Unknown, expected StaticCandidate",
    ),
    (
        "tree-sitter/ruby",
        "wrong_resource",
        State::Failed,
        "verdict Unknown, expected StaticCandidate",
    ),
];

#[test]
fn wave1_lanes_run_every_scenario() {
    let (corpus, catalog, bound) = corpus_ok();
    let ids: Vec<&str> = catalog.sorted_ids().collect();
    let sh = shared_observations(&corpus, &catalog, &bound);
    for name in WAVE1_LANES {
        let lane_obs: Vec<&Observation> = sh.iter().filter(|o| o.lane.name() == name).collect();
        assert_eq!(
            lane_obs.iter().map(|o| o.id.as_str()).collect::<Vec<_>>(),
            ids,
            "{name}: one observation per scenario"
        );
        for o in lane_obs {
            match &o.outcome {
                Outcome::Reported(_) => {}
                Outcome::Unsupported(reason) => {
                    assert!(!reason.trim().is_empty(), "{name} {}", o.id)
                }
                Outcome::NotRun(reason) => panic!("{name} {}: wave-1 row not run: {reason}", o.id),
            }
        }
    }
    let oxc = oxc_observations(&corpus, &catalog, &bound);
    let rows = results::evaluate(
        &catalog,
        &bound,
        &measured(&catalog, &bound, oxc, sh.clone()),
    )
    .expect("measured matrix evaluates");
    // The three tree-sitter lanes outside every group stay unconnected, with the unchanged reason.
    let others: Vec<&Row> = rows
        .iter()
        .filter(|r| {
            r.lane.frontend == Frontend::TreeSitter
                && !TS_PY_LANES.contains(&r.lane.name().as_str())
                && !WAVE1_LANES.contains(&r.lane.name().as_str())
                && !WAVE2_LANES.contains(&r.lane.name().as_str())
        })
        .collect();
    assert_eq!(others.len(), 60);
    assert!(others.iter().all(|r| r.state == State::NotRun
        && r.detail == "adapter not connected to the conformance harness"));
    // The Oxc lane and the TypeScript, TSX and Python lanes are unchanged.
    let oxc_rows: Vec<(&str, State, &str)> = rows
        .iter()
        .filter(|r| r.lane == OXC)
        .map(|r| (r.id.as_str(), r.state, r.detail.as_str()))
        .collect();
    assert_eq!(oxc_rows, OXC_MEASURED, "the Oxc lane is unchanged");
    assert_eq!(
        lane_rows(&rows, &TS_PY_LANES),
        owned_rows(&SHARED_MEASURED),
        "the TypeScript, TSX and Python lanes are unchanged"
    );
}

#[test]
fn wave1_lanes_match_measured_states() {
    let (corpus, catalog, bound) = corpus_ok();
    let oxc = oxc_observations(&corpus, &catalog, &bound);
    let sh = shared_observations(&corpus, &catalog, &bound);
    let rows = results::evaluate(&catalog, &bound, &measured(&catalog, &bound, oxc, sh))
        .expect("measured matrix evaluates");
    assert_eq!(lane_rows(&rows, &WAVE1_LANES), owned_rows(&WAVE1_MEASURED));
}

/// The lanes connected to the conformance harness, derived from the
/// observations: every lane with at least one observation that is not
/// `NotRun`.
fn connected_lanes(obs: &[Observation]) -> BTreeSet<Lane> {
    obs.iter()
        .filter(|o| !matches!(o.outcome, Outcome::NotRun(_)))
        .map(|o| o.lane)
        .collect()
}

#[test]
fn connected_lanes_never_prove_a_non_proof_case() {
    let (corpus, catalog, bound) = corpus_ok();
    let oxc = oxc_observations(&corpus, &catalog, &bound);
    let sh = shared_observations(&corpus, &catalog, &bound);
    let all = measured(&catalog, &bound, oxc, sh);
    let lanes = connected_lanes(&all);
    let mut checked = 0;
    for lane in &lanes {
        let lane_obs: Vec<Observation> = all.iter().filter(|o| o.lane == *lane).cloned().collect();
        let (reported, _) = assert_never_prove(&catalog, &lane_obs);
        assert!(reported > 0, "{}: no route report to check", lane.name());
        checked += 1;
    }
    // Computed independently of the observations: the Oxc lane plus every
    // shared-route lane. A lane that stops running, or a lane set narrowed by
    // hand, fails here rather than checking less.
    let independent: BTreeSet<Lane> = std::iter::once(OXC).chain(shared_lanes()).collect();
    assert_eq!(lanes, independent);
    assert_eq!(checked, independent.len());
    assert_eq!(checked, 17);
}

/// Every wave-1 lane difference against tree-sitter/typescript in state or
/// verdict class: (lane, scenario, this "state, verdict", typescript
/// "state, verdict", evidence naming an in-repo test and row).
const WAVE1_DISAGREEMENTS: [(&str, &str, &str, &str, &str); 100] = [
    (
        "tree-sitter/csharp",
        "alias",
        "Failed, Unknown",
        "Passed, EstablishedUnderModel",
        "shared_reports_never_prove_below_a_non_proof_entry tree-sitter/csharp alias: the csharp lane reports Unknown on this scenario and never proves; the TypeScript lane reports its measured state since subscript callees and shadowing function locals no longer degrade its whole file, so the difference is coverage, not a proof",
    ),
    (
        "tree-sitter/csharp",
        "both_arms",
        "Failed, Unknown",
        "Passed, EstablishedUnderModel",
        "shared_reports_never_prove_below_a_non_proof_entry tree-sitter/csharp both_arms: the csharp lane reports Unknown on this scenario and never proves; the TypeScript lane reports its measured state since subscript callees and shadowing function locals no longer degrade its whole file, so the difference is coverage, not a proof",
    ),
    (
        "tree-sitter/csharp",
        "distinct_join",
        "Failed, Unknown",
        "Passed, Unknown",
        "shared_reports_never_prove_below_a_non_proof_entry tree-sitter/csharp distinct_join: the csharp lane reports Unknown on this scenario and never proves; the TypeScript lane reports its measured state since subscript callees and shadowing function locals no longer degrade its whole file, so the difference is coverage, not a proof",
    ),
    (
        "tree-sitter/csharp",
        "dynamic_call",
        "Failed, Unknown",
        "Passed, Unknown",
        "shared_reports_never_prove_below_a_non_proof_entry tree-sitter/csharp dynamic_call: the csharp lane reports Unknown on this scenario and never proves; the TypeScript lane reports its measured state since an imported callee is matched by its imported name, so the difference is coverage, not a proof",
    ),
    (
        "tree-sitter/csharp",
        "failure_exits",
        "Failed, Unknown",
        "Passed, EstablishedUnderModel",
        "shared_reports_never_prove_below_a_non_proof_entry tree-sitter/csharp failure_exits: the csharp lane reports Unknown on this scenario and never proves; the TypeScript lane reports its measured state since subscript callees and shadowing function locals no longer degrade its whole file, so the difference is coverage, not a proof",
    ),
    (
        "tree-sitter/csharp",
        "failure_swallowed",
        "Failed, Unknown",
        "Passed, StaticCandidate",
        "shared_reports_never_prove_below_a_non_proof_entry tree-sitter/csharp failure_swallowed: the csharp lane reports Unknown on this scenario and never proves; the TypeScript lane reports its measured state since subscript callees and shadowing function locals no longer degrade its whole file, so the difference is coverage, not a proof",
    ),
    (
        "tree-sitter/csharp",
        "imported_check",
        "Failed, Unknown",
        "Passed, EstablishedUnderModel",
        "shared_reports_never_prove_below_a_non_proof_entry tree-sitter/csharp imported_check: the csharp lane reports Unknown on this scenario and never proves; the TypeScript lane reports its measured state since subscript callees and shadowing function locals no longer degrade its whole file, so the difference is coverage, not a proof",
    ),
    (
        "tree-sitter/csharp",
        "loader_equal",
        "Failed, Unknown",
        "Passed, EstablishedUnderModel",
        "shared_reports_never_prove_below_a_non_proof_entry tree-sitter/csharp loader_equal: the csharp lane reports Unknown on this scenario and never proves; the TypeScript lane reports its measured state since subscript callees and shadowing function locals no longer degrade its whole file, so the difference is coverage, not a proof",
    ),
    (
        "tree-sitter/csharp",
        "loader_other",
        "Failed, Unknown",
        "Passed, StaticCandidate",
        "shared_reports_never_prove_below_a_non_proof_entry tree-sitter/csharp loader_other: the csharp lane reports Unknown on this scenario and never proves; the TypeScript lane reports its measured state since subscript callees and shadowing function locals no longer degrade its whole file, so the difference is coverage, not a proof",
    ),
    (
        "tree-sitter/csharp",
        "loop_rebound",
        "Failed, Unknown",
        "Passed, Unknown",
        "shared_reports_never_prove_below_a_non_proof_entry tree-sitter/csharp loop_rebound: the csharp lane reports Unknown on this scenario and never proves; the TypeScript lane reports its measured state since subscript callees and shadowing function locals no longer degrade its whole file, so the difference is coverage, not a proof",
    ),
    (
        "tree-sitter/csharp",
        "one_arm",
        "Failed, Unknown",
        "Passed, StaticCandidate",
        "shared_reports_never_prove_below_a_non_proof_entry tree-sitter/csharp one_arm: the csharp lane reports Unknown on this scenario and never proves; the TypeScript lane reports its measured state since subscript callees and shadowing function locals no longer degrade its whole file, so the difference is coverage, not a proof",
    ),
    (
        "tree-sitter/csharp",
        "rebound",
        "Failed, Unknown",
        "Passed, StaticCandidate",
        "shared_reports_never_prove_below_a_non_proof_entry tree-sitter/csharp rebound: the csharp lane reports Unknown on this scenario and never proves; the TypeScript lane reports its measured state since subscript callees and shadowing function locals no longer degrade its whole file, so the difference is coverage, not a proof",
    ),
    (
        "tree-sitter/csharp",
        "shadowed_check",
        "Failed, Unknown",
        "Passed, Unknown",
        "shared_reports_never_prove_below_a_non_proof_entry tree-sitter/csharp shadowed_check: the csharp lane reports Unknown on this scenario and never proves; the TypeScript lane reports its measured state since an imported callee is matched by its imported name, so the difference is coverage, not a proof",
    ),
    (
        "tree-sitter/csharp",
        "sql_key",
        "Failed, Unknown",
        "Passed, EstablishedUnderModel",
        "shared_reports_never_prove_below_a_non_proof_entry tree-sitter/csharp sql_key: the csharp lane reports Unknown on this scenario and never proves; the TypeScript lane reports its measured state since subscript callees and shadowing function locals no longer degrade its whole file, so the difference is coverage, not a proof",
    ),
    (
        "tree-sitter/csharp",
        "sql_nonliteral",
        "Failed, Unknown",
        "Passed, Unknown",
        "shared_reports_never_prove_below_a_non_proof_entry tree-sitter/csharp sql_nonliteral: the csharp lane reports Unknown on this scenario and never proves; the TypeScript lane reports its measured state since subscript callees and shadowing function locals no longer degrade its whole file, so the difference is coverage, not a proof",
    ),
    (
        "tree-sitter/csharp",
        "sql_wrong_key",
        "Failed, Unknown",
        "Passed, StaticCandidate",
        "shared_reports_never_prove_below_a_non_proof_entry tree-sitter/csharp sql_wrong_key: the csharp lane reports Unknown on this scenario and never proves; the TypeScript lane reports its measured state since subscript callees and shadowing function locals no longer degrade its whole file, so the difference is coverage, not a proof",
    ),
    (
        "tree-sitter/csharp",
        "stable_loop",
        "Failed, Unknown",
        "Passed, EstablishedUnderModel",
        "shared_reports_never_prove_below_a_non_proof_entry tree-sitter/csharp stable_loop: the csharp lane reports Unknown on this scenario and never proves; the TypeScript lane reports its measured state since subscript callees and shadowing function locals no longer degrade its whole file, so the difference is coverage, not a proof",
    ),
    (
        "tree-sitter/csharp",
        "straight",
        "Failed, Unknown",
        "Passed, EstablishedUnderModel",
        "shared_reports_never_prove_below_a_non_proof_entry tree-sitter/csharp straight: the csharp lane reports Unknown on this scenario and never proves; the TypeScript lane reports its measured state since subscript callees and shadowing function locals no longer degrade its whole file, so the difference is coverage, not a proof",
    ),
    (
        "tree-sitter/csharp",
        "wrong_principal",
        "Failed, Unknown",
        "Passed, StaticCandidate",
        "shared_reports_never_prove_below_a_non_proof_entry tree-sitter/csharp wrong_principal: the csharp lane reports Unknown on this scenario and never proves; the TypeScript lane reports its measured state since subscript callees and shadowing function locals no longer degrade its whole file, so the difference is coverage, not a proof",
    ),
    (
        "tree-sitter/csharp",
        "wrong_resource",
        "Failed, Unknown",
        "Passed, StaticCandidate",
        "shared_reports_never_prove_below_a_non_proof_entry tree-sitter/csharp wrong_resource: the csharp lane reports Unknown on this scenario and never proves; the TypeScript lane reports its measured state since subscript callees and shadowing function locals no longer degrade its whole file, so the difference is coverage, not a proof",
    ),
    (
        "tree-sitter/go",
        "alias",
        "Failed, Unknown",
        "Passed, EstablishedUnderModel",
        "shared_reports_never_prove_below_a_non_proof_entry tree-sitter/go alias: the go lane reports Unknown on this scenario and never proves; the TypeScript lane reports its measured state since subscript callees and shadowing function locals no longer degrade its whole file, so the difference is coverage, not a proof",
    ),
    (
        "tree-sitter/go",
        "both_arms",
        "Failed, Unknown",
        "Passed, EstablishedUnderModel",
        "shared_reports_never_prove_below_a_non_proof_entry tree-sitter/go both_arms: the go lane reports Unknown on this scenario and never proves; the TypeScript lane reports its measured state since subscript callees and shadowing function locals no longer degrade its whole file, so the difference is coverage, not a proof",
    ),
    (
        "tree-sitter/go",
        "distinct_join",
        "Failed, Unknown",
        "Passed, Unknown",
        "shared_reports_never_prove_below_a_non_proof_entry tree-sitter/go distinct_join: the go lane reports Unknown on this scenario and never proves; the TypeScript lane reports its measured state since subscript callees and shadowing function locals no longer degrade its whole file, so the difference is coverage, not a proof",
    ),
    (
        "tree-sitter/go",
        "dynamic_call",
        "Failed, Unknown",
        "Passed, Unknown",
        "shared_reports_never_prove_below_a_non_proof_entry tree-sitter/go dynamic_call: the go lane reports Unknown on this scenario and never proves; the TypeScript lane reports its measured state since an imported callee is matched by its imported name, so the difference is coverage, not a proof",
    ),
    (
        "tree-sitter/go",
        "failure_exits",
        "Failed, Unknown",
        "Passed, EstablishedUnderModel",
        "shared_reports_never_prove_below_a_non_proof_entry tree-sitter/go failure_exits: the go lane reports Unknown on this scenario and never proves; the TypeScript lane reports its measured state since subscript callees and shadowing function locals no longer degrade its whole file, so the difference is coverage, not a proof",
    ),
    (
        "tree-sitter/go",
        "failure_swallowed",
        "Failed, Unknown",
        "Passed, StaticCandidate",
        "shared_reports_never_prove_below_a_non_proof_entry tree-sitter/go failure_swallowed: the go lane reports Unknown on this scenario and never proves; the TypeScript lane reports its measured state since subscript callees and shadowing function locals no longer degrade its whole file, so the difference is coverage, not a proof",
    ),
    (
        "tree-sitter/go",
        "imported_check",
        "Failed, Unknown",
        "Passed, EstablishedUnderModel",
        "shared_reports_never_prove_below_a_non_proof_entry tree-sitter/go imported_check: the go lane reports Unknown on this scenario and never proves; the TypeScript lane reports its measured state since subscript callees and shadowing function locals no longer degrade its whole file, so the difference is coverage, not a proof",
    ),
    (
        "tree-sitter/go",
        "loader_equal",
        "Failed, Unknown",
        "Passed, EstablishedUnderModel",
        "shared_reports_never_prove_below_a_non_proof_entry tree-sitter/go loader_equal: the go lane reports Unknown on this scenario and never proves; the TypeScript lane reports its measured state since subscript callees and shadowing function locals no longer degrade its whole file, so the difference is coverage, not a proof",
    ),
    (
        "tree-sitter/go",
        "loader_other",
        "Failed, Unknown",
        "Passed, StaticCandidate",
        "shared_reports_never_prove_below_a_non_proof_entry tree-sitter/go loader_other: the go lane reports Unknown on this scenario and never proves; the TypeScript lane reports its measured state since subscript callees and shadowing function locals no longer degrade its whole file, so the difference is coverage, not a proof",
    ),
    (
        "tree-sitter/go",
        "loop_rebound",
        "Failed, Unknown",
        "Passed, Unknown",
        "shared_reports_never_prove_below_a_non_proof_entry tree-sitter/go loop_rebound: the go lane reports Unknown on this scenario and never proves; the TypeScript lane reports its measured state since subscript callees and shadowing function locals no longer degrade its whole file, so the difference is coverage, not a proof",
    ),
    (
        "tree-sitter/go",
        "one_arm",
        "Failed, Unknown",
        "Passed, StaticCandidate",
        "shared_reports_never_prove_below_a_non_proof_entry tree-sitter/go one_arm: the go lane reports Unknown on this scenario and never proves; the TypeScript lane reports its measured state since subscript callees and shadowing function locals no longer degrade its whole file, so the difference is coverage, not a proof",
    ),
    (
        "tree-sitter/go",
        "rebound",
        "Failed, Unknown",
        "Passed, StaticCandidate",
        "shared_reports_never_prove_below_a_non_proof_entry tree-sitter/go rebound: the go lane reports Unknown on this scenario and never proves; the TypeScript lane reports its measured state since subscript callees and shadowing function locals no longer degrade its whole file, so the difference is coverage, not a proof",
    ),
    (
        "tree-sitter/go",
        "shadowed_check",
        "Failed, Unknown",
        "Passed, Unknown",
        "shared_reports_never_prove_below_a_non_proof_entry tree-sitter/go shadowed_check: the go lane reports Unknown on this scenario and never proves; the TypeScript lane reports its measured state since an imported callee is matched by its imported name, so the difference is coverage, not a proof",
    ),
    (
        "tree-sitter/go",
        "sql_key",
        "Failed, Unknown",
        "Passed, EstablishedUnderModel",
        "shared_reports_never_prove_below_a_non_proof_entry tree-sitter/go sql_key: the go lane reports Unknown on this scenario and never proves; the TypeScript lane reports its measured state since subscript callees and shadowing function locals no longer degrade its whole file, so the difference is coverage, not a proof",
    ),
    (
        "tree-sitter/go",
        "sql_nonliteral",
        "Failed, Unknown",
        "Passed, Unknown",
        "shared_reports_never_prove_below_a_non_proof_entry tree-sitter/go sql_nonliteral: the go lane reports Unknown on this scenario and never proves; the TypeScript lane reports its measured state since subscript callees and shadowing function locals no longer degrade its whole file, so the difference is coverage, not a proof",
    ),
    (
        "tree-sitter/go",
        "sql_wrong_key",
        "Failed, Unknown",
        "Passed, StaticCandidate",
        "shared_reports_never_prove_below_a_non_proof_entry tree-sitter/go sql_wrong_key: the go lane reports Unknown on this scenario and never proves; the TypeScript lane reports its measured state since subscript callees and shadowing function locals no longer degrade its whole file, so the difference is coverage, not a proof",
    ),
    (
        "tree-sitter/go",
        "stable_loop",
        "Failed, Unknown",
        "Passed, EstablishedUnderModel",
        "shared_reports_never_prove_below_a_non_proof_entry tree-sitter/go stable_loop: the go lane reports Unknown on this scenario and never proves; the TypeScript lane reports its measured state since subscript callees and shadowing function locals no longer degrade its whole file, so the difference is coverage, not a proof",
    ),
    (
        "tree-sitter/go",
        "straight",
        "Failed, Unknown",
        "Passed, EstablishedUnderModel",
        "shared_reports_never_prove_below_a_non_proof_entry tree-sitter/go straight: the go lane reports Unknown on this scenario and never proves; the TypeScript lane reports its measured state since subscript callees and shadowing function locals no longer degrade its whole file, so the difference is coverage, not a proof",
    ),
    (
        "tree-sitter/go",
        "wrong_principal",
        "Failed, Unknown",
        "Passed, StaticCandidate",
        "shared_reports_never_prove_below_a_non_proof_entry tree-sitter/go wrong_principal: the go lane reports Unknown on this scenario and never proves; the TypeScript lane reports its measured state since subscript callees and shadowing function locals no longer degrade its whole file, so the difference is coverage, not a proof",
    ),
    (
        "tree-sitter/go",
        "wrong_resource",
        "Failed, Unknown",
        "Passed, StaticCandidate",
        "shared_reports_never_prove_below_a_non_proof_entry tree-sitter/go wrong_resource: the go lane reports Unknown on this scenario and never proves; the TypeScript lane reports its measured state since subscript callees and shadowing function locals no longer degrade its whole file, so the difference is coverage, not a proof",
    ),
    (
        "tree-sitter/java",
        "alias",
        "Failed, Unknown",
        "Passed, EstablishedUnderModel",
        "shared_reports_never_prove_below_a_non_proof_entry tree-sitter/java alias: the java lane reports Unknown on this scenario and never proves; the TypeScript lane reports its measured state since subscript callees and shadowing function locals no longer degrade its whole file, so the difference is coverage, not a proof",
    ),
    (
        "tree-sitter/java",
        "both_arms",
        "Failed, Unknown",
        "Passed, EstablishedUnderModel",
        "shared_reports_never_prove_below_a_non_proof_entry tree-sitter/java both_arms: the java lane reports Unknown on this scenario and never proves; the TypeScript lane reports its measured state since subscript callees and shadowing function locals no longer degrade its whole file, so the difference is coverage, not a proof",
    ),
    (
        "tree-sitter/java",
        "distinct_join",
        "Failed, Unknown",
        "Passed, Unknown",
        "shared_reports_never_prove_below_a_non_proof_entry tree-sitter/java distinct_join: the java lane reports Unknown on this scenario and never proves; the TypeScript lane reports its measured state since subscript callees and shadowing function locals no longer degrade its whole file, so the difference is coverage, not a proof",
    ),
    (
        "tree-sitter/java",
        "dynamic_call",
        "Failed, Unknown",
        "Passed, Unknown",
        "shared_reports_never_prove_below_a_non_proof_entry tree-sitter/java dynamic_call: the java lane reports Unknown on this scenario and never proves; the TypeScript lane reports its measured state since an imported callee is matched by its imported name, so the difference is coverage, not a proof",
    ),
    (
        "tree-sitter/java",
        "failure_exits",
        "Failed, Unknown",
        "Passed, EstablishedUnderModel",
        "shared_reports_never_prove_below_a_non_proof_entry tree-sitter/java failure_exits: the java lane reports Unknown on this scenario and never proves; the TypeScript lane reports its measured state since subscript callees and shadowing function locals no longer degrade its whole file, so the difference is coverage, not a proof",
    ),
    (
        "tree-sitter/java",
        "failure_swallowed",
        "Failed, Unknown",
        "Passed, StaticCandidate",
        "shared_reports_never_prove_below_a_non_proof_entry tree-sitter/java failure_swallowed: the java lane reports Unknown on this scenario and never proves; the TypeScript lane reports its measured state since subscript callees and shadowing function locals no longer degrade its whole file, so the difference is coverage, not a proof",
    ),
    (
        "tree-sitter/java",
        "imported_check",
        "Failed, Unknown",
        "Passed, EstablishedUnderModel",
        "shared_reports_never_prove_below_a_non_proof_entry tree-sitter/java imported_check: the java lane reports Unknown on this scenario and never proves; the TypeScript lane reports its measured state since subscript callees and shadowing function locals no longer degrade its whole file, so the difference is coverage, not a proof",
    ),
    (
        "tree-sitter/java",
        "loader_equal",
        "Failed, Unknown",
        "Passed, EstablishedUnderModel",
        "shared_reports_never_prove_below_a_non_proof_entry tree-sitter/java loader_equal: the java lane reports Unknown on this scenario and never proves; the TypeScript lane reports its measured state since subscript callees and shadowing function locals no longer degrade its whole file, so the difference is coverage, not a proof",
    ),
    (
        "tree-sitter/java",
        "loader_other",
        "Failed, Unknown",
        "Passed, StaticCandidate",
        "shared_reports_never_prove_below_a_non_proof_entry tree-sitter/java loader_other: the java lane reports Unknown on this scenario and never proves; the TypeScript lane reports its measured state since subscript callees and shadowing function locals no longer degrade its whole file, so the difference is coverage, not a proof",
    ),
    (
        "tree-sitter/java",
        "loop_rebound",
        "Failed, Unknown",
        "Passed, Unknown",
        "shared_reports_never_prove_below_a_non_proof_entry tree-sitter/java loop_rebound: the java lane reports Unknown on this scenario and never proves; the TypeScript lane reports its measured state since subscript callees and shadowing function locals no longer degrade its whole file, so the difference is coverage, not a proof",
    ),
    (
        "tree-sitter/java",
        "one_arm",
        "Failed, Unknown",
        "Passed, StaticCandidate",
        "shared_reports_never_prove_below_a_non_proof_entry tree-sitter/java one_arm: the java lane reports Unknown on this scenario and never proves; the TypeScript lane reports its measured state since subscript callees and shadowing function locals no longer degrade its whole file, so the difference is coverage, not a proof",
    ),
    (
        "tree-sitter/java",
        "rebound",
        "Failed, Unknown",
        "Passed, StaticCandidate",
        "shared_reports_never_prove_below_a_non_proof_entry tree-sitter/java rebound: the java lane reports Unknown on this scenario and never proves; the TypeScript lane reports its measured state since subscript callees and shadowing function locals no longer degrade its whole file, so the difference is coverage, not a proof",
    ),
    (
        "tree-sitter/java",
        "shadowed_check",
        "Failed, Unknown",
        "Passed, Unknown",
        "shared_reports_never_prove_below_a_non_proof_entry tree-sitter/java shadowed_check: the java lane reports Unknown on this scenario and never proves; the TypeScript lane reports its measured state since an imported callee is matched by its imported name, so the difference is coverage, not a proof",
    ),
    (
        "tree-sitter/java",
        "sql_key",
        "Failed, Unknown",
        "Passed, EstablishedUnderModel",
        "shared_reports_never_prove_below_a_non_proof_entry tree-sitter/java sql_key: the java lane reports Unknown on this scenario and never proves; the TypeScript lane reports its measured state since subscript callees and shadowing function locals no longer degrade its whole file, so the difference is coverage, not a proof",
    ),
    (
        "tree-sitter/java",
        "sql_nonliteral",
        "Failed, Unknown",
        "Passed, Unknown",
        "shared_reports_never_prove_below_a_non_proof_entry tree-sitter/java sql_nonliteral: the java lane reports Unknown on this scenario and never proves; the TypeScript lane reports its measured state since subscript callees and shadowing function locals no longer degrade its whole file, so the difference is coverage, not a proof",
    ),
    (
        "tree-sitter/java",
        "sql_wrong_key",
        "Failed, Unknown",
        "Passed, StaticCandidate",
        "shared_reports_never_prove_below_a_non_proof_entry tree-sitter/java sql_wrong_key: the java lane reports Unknown on this scenario and never proves; the TypeScript lane reports its measured state since subscript callees and shadowing function locals no longer degrade its whole file, so the difference is coverage, not a proof",
    ),
    (
        "tree-sitter/java",
        "stable_loop",
        "Failed, Unknown",
        "Passed, EstablishedUnderModel",
        "shared_reports_never_prove_below_a_non_proof_entry tree-sitter/java stable_loop: the java lane reports Unknown on this scenario and never proves; the TypeScript lane reports its measured state since subscript callees and shadowing function locals no longer degrade its whole file, so the difference is coverage, not a proof",
    ),
    (
        "tree-sitter/java",
        "straight",
        "Failed, Unknown",
        "Passed, EstablishedUnderModel",
        "shared_reports_never_prove_below_a_non_proof_entry tree-sitter/java straight: the java lane reports Unknown on this scenario and never proves; the TypeScript lane reports its measured state since subscript callees and shadowing function locals no longer degrade its whole file, so the difference is coverage, not a proof",
    ),
    (
        "tree-sitter/java",
        "wrong_principal",
        "Failed, Unknown",
        "Passed, StaticCandidate",
        "shared_reports_never_prove_below_a_non_proof_entry tree-sitter/java wrong_principal: the java lane reports Unknown on this scenario and never proves; the TypeScript lane reports its measured state since subscript callees and shadowing function locals no longer degrade its whole file, so the difference is coverage, not a proof",
    ),
    (
        "tree-sitter/java",
        "wrong_resource",
        "Failed, Unknown",
        "Passed, StaticCandidate",
        "shared_reports_never_prove_below_a_non_proof_entry tree-sitter/java wrong_resource: the java lane reports Unknown on this scenario and never proves; the TypeScript lane reports its measured state since subscript callees and shadowing function locals no longer degrade its whole file, so the difference is coverage, not a proof",
    ),
    (
        "tree-sitter/php",
        "alias",
        "Failed, Unknown",
        "Passed, EstablishedUnderModel",
        "shared_reports_never_prove_below_a_non_proof_entry tree-sitter/php alias: the php lane reports Unknown on this scenario and never proves; the TypeScript lane reports its measured state since subscript callees and shadowing function locals no longer degrade its whole file, so the difference is coverage, not a proof",
    ),
    (
        "tree-sitter/php",
        "both_arms",
        "Failed, Unknown",
        "Passed, EstablishedUnderModel",
        "shared_reports_never_prove_below_a_non_proof_entry tree-sitter/php both_arms: the php lane reports Unknown on this scenario and never proves; the TypeScript lane reports its measured state since subscript callees and shadowing function locals no longer degrade its whole file, so the difference is coverage, not a proof",
    ),
    (
        "tree-sitter/php",
        "distinct_join",
        "Failed, Unknown",
        "Passed, Unknown",
        "shared_reports_never_prove_below_a_non_proof_entry tree-sitter/php distinct_join: the php lane reports Unknown on this scenario and never proves; the TypeScript lane reports its measured state since subscript callees and shadowing function locals no longer degrade its whole file, so the difference is coverage, not a proof",
    ),
    (
        "tree-sitter/php",
        "dynamic_call",
        "Failed, Unknown",
        "Passed, Unknown",
        "shared_reports_never_prove_below_a_non_proof_entry tree-sitter/php dynamic_call: the php lane reports Unknown on this scenario and never proves; the TypeScript lane reports its measured state since an imported callee is matched by its imported name, so the difference is coverage, not a proof",
    ),
    (
        "tree-sitter/php",
        "failure_exits",
        "Failed, Unknown",
        "Passed, EstablishedUnderModel",
        "shared_reports_never_prove_below_a_non_proof_entry tree-sitter/php failure_exits: the php lane reports Unknown on this scenario and never proves; the TypeScript lane reports its measured state since subscript callees and shadowing function locals no longer degrade its whole file, so the difference is coverage, not a proof",
    ),
    (
        "tree-sitter/php",
        "failure_swallowed",
        "Failed, Unknown",
        "Passed, StaticCandidate",
        "shared_reports_never_prove_below_a_non_proof_entry tree-sitter/php failure_swallowed: the php lane reports Unknown on this scenario and never proves; the TypeScript lane reports its measured state since subscript callees and shadowing function locals no longer degrade its whole file, so the difference is coverage, not a proof",
    ),
    (
        "tree-sitter/php",
        "imported_check",
        "Failed, Unknown",
        "Passed, EstablishedUnderModel",
        "shared_reports_never_prove_below_a_non_proof_entry tree-sitter/php imported_check: the php lane reports Unknown on this scenario and never proves; the TypeScript lane reports its measured state since subscript callees and shadowing function locals no longer degrade its whole file, so the difference is coverage, not a proof",
    ),
    (
        "tree-sitter/php",
        "loader_equal",
        "Failed, Unknown",
        "Passed, EstablishedUnderModel",
        "shared_reports_never_prove_below_a_non_proof_entry tree-sitter/php loader_equal: the php lane reports Unknown on this scenario and never proves; the TypeScript lane reports its measured state since subscript callees and shadowing function locals no longer degrade its whole file, so the difference is coverage, not a proof",
    ),
    (
        "tree-sitter/php",
        "loader_other",
        "Failed, Unknown",
        "Passed, StaticCandidate",
        "shared_reports_never_prove_below_a_non_proof_entry tree-sitter/php loader_other: the php lane reports Unknown on this scenario and never proves; the TypeScript lane reports its measured state since subscript callees and shadowing function locals no longer degrade its whole file, so the difference is coverage, not a proof",
    ),
    (
        "tree-sitter/php",
        "loop_rebound",
        "Failed, Unknown",
        "Passed, Unknown",
        "shared_reports_never_prove_below_a_non_proof_entry tree-sitter/php loop_rebound: the php lane reports Unknown on this scenario and never proves; the TypeScript lane reports its measured state since subscript callees and shadowing function locals no longer degrade its whole file, so the difference is coverage, not a proof",
    ),
    (
        "tree-sitter/php",
        "one_arm",
        "Failed, Unknown",
        "Passed, StaticCandidate",
        "shared_reports_never_prove_below_a_non_proof_entry tree-sitter/php one_arm: the php lane reports Unknown on this scenario and never proves; the TypeScript lane reports its measured state since subscript callees and shadowing function locals no longer degrade its whole file, so the difference is coverage, not a proof",
    ),
    (
        "tree-sitter/php",
        "rebound",
        "Failed, Unknown",
        "Passed, StaticCandidate",
        "shared_reports_never_prove_below_a_non_proof_entry tree-sitter/php rebound: the php lane reports Unknown on this scenario and never proves; the TypeScript lane reports its measured state since subscript callees and shadowing function locals no longer degrade its whole file, so the difference is coverage, not a proof",
    ),
    (
        "tree-sitter/php",
        "shadowed_check",
        "Failed, Unknown",
        "Passed, Unknown",
        "shared_reports_never_prove_below_a_non_proof_entry tree-sitter/php shadowed_check: the php lane reports Unknown on this scenario and never proves; the TypeScript lane reports its measured state since an imported callee is matched by its imported name, so the difference is coverage, not a proof",
    ),
    (
        "tree-sitter/php",
        "sql_key",
        "Failed, Unknown",
        "Passed, EstablishedUnderModel",
        "shared_reports_never_prove_below_a_non_proof_entry tree-sitter/php sql_key: the php lane reports Unknown on this scenario and never proves; the TypeScript lane reports its measured state since subscript callees and shadowing function locals no longer degrade its whole file, so the difference is coverage, not a proof",
    ),
    (
        "tree-sitter/php",
        "sql_nonliteral",
        "Failed, Unknown",
        "Passed, Unknown",
        "shared_reports_never_prove_below_a_non_proof_entry tree-sitter/php sql_nonliteral: the php lane reports Unknown on this scenario and never proves; the TypeScript lane reports its measured state since subscript callees and shadowing function locals no longer degrade its whole file, so the difference is coverage, not a proof",
    ),
    (
        "tree-sitter/php",
        "sql_wrong_key",
        "Failed, Unknown",
        "Passed, StaticCandidate",
        "shared_reports_never_prove_below_a_non_proof_entry tree-sitter/php sql_wrong_key: the php lane reports Unknown on this scenario and never proves; the TypeScript lane reports its measured state since subscript callees and shadowing function locals no longer degrade its whole file, so the difference is coverage, not a proof",
    ),
    (
        "tree-sitter/php",
        "stable_loop",
        "Failed, Unknown",
        "Passed, EstablishedUnderModel",
        "shared_reports_never_prove_below_a_non_proof_entry tree-sitter/php stable_loop: the php lane reports Unknown on this scenario and never proves; the TypeScript lane reports its measured state since subscript callees and shadowing function locals no longer degrade its whole file, so the difference is coverage, not a proof",
    ),
    (
        "tree-sitter/php",
        "straight",
        "Failed, Unknown",
        "Passed, EstablishedUnderModel",
        "shared_reports_never_prove_below_a_non_proof_entry tree-sitter/php straight: the php lane reports Unknown on this scenario and never proves; the TypeScript lane reports its measured state since subscript callees and shadowing function locals no longer degrade its whole file, so the difference is coverage, not a proof",
    ),
    (
        "tree-sitter/php",
        "wrong_principal",
        "Failed, Unknown",
        "Passed, StaticCandidate",
        "shared_reports_never_prove_below_a_non_proof_entry tree-sitter/php wrong_principal: the php lane reports Unknown on this scenario and never proves; the TypeScript lane reports its measured state since subscript callees and shadowing function locals no longer degrade its whole file, so the difference is coverage, not a proof",
    ),
    (
        "tree-sitter/php",
        "wrong_resource",
        "Failed, Unknown",
        "Passed, StaticCandidate",
        "shared_reports_never_prove_below_a_non_proof_entry tree-sitter/php wrong_resource: the php lane reports Unknown on this scenario and never proves; the TypeScript lane reports its measured state since subscript callees and shadowing function locals no longer degrade its whole file, so the difference is coverage, not a proof",
    ),
    (
        "tree-sitter/ruby",
        "alias",
        "Failed, Unknown",
        "Passed, EstablishedUnderModel",
        "shared_reports_never_prove_below_a_non_proof_entry tree-sitter/ruby alias: the ruby lane reports Unknown on this scenario and never proves; the TypeScript lane reports its measured state since subscript callees and shadowing function locals no longer degrade its whole file, so the difference is coverage, not a proof",
    ),
    (
        "tree-sitter/ruby",
        "both_arms",
        "Failed, Unknown",
        "Passed, EstablishedUnderModel",
        "shared_reports_never_prove_below_a_non_proof_entry tree-sitter/ruby both_arms: the ruby lane reports Unknown on this scenario and never proves; the TypeScript lane reports its measured state since subscript callees and shadowing function locals no longer degrade its whole file, so the difference is coverage, not a proof",
    ),
    (
        "tree-sitter/ruby",
        "distinct_join",
        "Failed, Unknown",
        "Passed, Unknown",
        "shared_reports_never_prove_below_a_non_proof_entry tree-sitter/ruby distinct_join: the ruby lane reports Unknown on this scenario and never proves; the TypeScript lane reports its measured state since subscript callees and shadowing function locals no longer degrade its whole file, so the difference is coverage, not a proof",
    ),
    (
        "tree-sitter/ruby",
        "dynamic_call",
        "Failed, Unknown",
        "Passed, Unknown",
        "shared_reports_never_prove_below_a_non_proof_entry tree-sitter/ruby dynamic_call: the ruby lane reports Unknown on this scenario and never proves; the TypeScript lane reports its measured state since an imported callee is matched by its imported name, so the difference is coverage, not a proof",
    ),
    (
        "tree-sitter/ruby",
        "failure_exits",
        "Failed, Unknown",
        "Passed, EstablishedUnderModel",
        "shared_reports_never_prove_below_a_non_proof_entry tree-sitter/ruby failure_exits: the ruby lane reports Unknown on this scenario and never proves; the TypeScript lane reports its measured state since subscript callees and shadowing function locals no longer degrade its whole file, so the difference is coverage, not a proof",
    ),
    (
        "tree-sitter/ruby",
        "failure_swallowed",
        "Failed, Unknown",
        "Passed, StaticCandidate",
        "shared_reports_never_prove_below_a_non_proof_entry tree-sitter/ruby failure_swallowed: the ruby lane reports Unknown on this scenario and never proves; the TypeScript lane reports its measured state since subscript callees and shadowing function locals no longer degrade its whole file, so the difference is coverage, not a proof",
    ),
    (
        "tree-sitter/ruby",
        "imported_check",
        "Failed, Unknown",
        "Passed, EstablishedUnderModel",
        "shared_reports_never_prove_below_a_non_proof_entry tree-sitter/ruby imported_check: the ruby lane reports Unknown on this scenario and never proves; the TypeScript lane reports its measured state since subscript callees and shadowing function locals no longer degrade its whole file, so the difference is coverage, not a proof",
    ),
    (
        "tree-sitter/ruby",
        "loader_equal",
        "Failed, Unknown",
        "Passed, EstablishedUnderModel",
        "shared_reports_never_prove_below_a_non_proof_entry tree-sitter/ruby loader_equal: the ruby lane reports Unknown on this scenario and never proves; the TypeScript lane reports its measured state since subscript callees and shadowing function locals no longer degrade its whole file, so the difference is coverage, not a proof",
    ),
    (
        "tree-sitter/ruby",
        "loader_other",
        "Failed, Unknown",
        "Passed, StaticCandidate",
        "shared_reports_never_prove_below_a_non_proof_entry tree-sitter/ruby loader_other: the ruby lane reports Unknown on this scenario and never proves; the TypeScript lane reports its measured state since subscript callees and shadowing function locals no longer degrade its whole file, so the difference is coverage, not a proof",
    ),
    (
        "tree-sitter/ruby",
        "loop_rebound",
        "Unsupported, Unsupported",
        "Passed, Unknown",
        "shared_reports_never_prove_below_a_non_proof_entry tree-sitter/ruby loop_rebound: the route owns the sink obligation by the block loop_rebound::<anon>, an honest Unknown, and the entry owns none; the Ruby lane never proves, the difference is block attribution",
    ),
    (
        "tree-sitter/ruby",
        "one_arm",
        "Failed, Unknown",
        "Passed, StaticCandidate",
        "shared_reports_never_prove_below_a_non_proof_entry tree-sitter/ruby one_arm: the ruby lane reports Unknown on this scenario and never proves; the TypeScript lane reports its measured state since subscript callees and shadowing function locals no longer degrade its whole file, so the difference is coverage, not a proof",
    ),
    (
        "tree-sitter/ruby",
        "rebound",
        "Failed, Unknown",
        "Passed, StaticCandidate",
        "shared_reports_never_prove_below_a_non_proof_entry tree-sitter/ruby rebound: the ruby lane reports Unknown on this scenario and never proves; the TypeScript lane reports its measured state since subscript callees and shadowing function locals no longer degrade its whole file, so the difference is coverage, not a proof",
    ),
    (
        "tree-sitter/ruby",
        "shadowed_check",
        "Failed, Unknown",
        "Passed, Unknown",
        "shared_reports_never_prove_below_a_non_proof_entry tree-sitter/ruby shadowed_check: the ruby lane reports Unknown on this scenario and never proves; the TypeScript lane reports its measured state since an imported callee is matched by its imported name, so the difference is coverage, not a proof",
    ),
    (
        "tree-sitter/ruby",
        "sql_key",
        "Failed, Unknown",
        "Passed, EstablishedUnderModel",
        "shared_reports_never_prove_below_a_non_proof_entry tree-sitter/ruby sql_key: the ruby lane reports Unknown on this scenario and never proves; the TypeScript lane reports its measured state since subscript callees and shadowing function locals no longer degrade its whole file, so the difference is coverage, not a proof",
    ),
    (
        "tree-sitter/ruby",
        "sql_nonliteral",
        "Failed, Unknown",
        "Passed, Unknown",
        "shared_reports_never_prove_below_a_non_proof_entry tree-sitter/ruby sql_nonliteral: the ruby lane reports Unknown on this scenario and never proves; the TypeScript lane reports its measured state since subscript callees and shadowing function locals no longer degrade its whole file, so the difference is coverage, not a proof",
    ),
    (
        "tree-sitter/ruby",
        "sql_wrong_key",
        "Failed, Unknown",
        "Passed, StaticCandidate",
        "shared_reports_never_prove_below_a_non_proof_entry tree-sitter/ruby sql_wrong_key: the ruby lane reports Unknown on this scenario and never proves; the TypeScript lane reports its measured state since subscript callees and shadowing function locals no longer degrade its whole file, so the difference is coverage, not a proof",
    ),
    (
        "tree-sitter/ruby",
        "stable_loop",
        "Unsupported, Unsupported",
        "Passed, EstablishedUnderModel",
        "shared_reports_never_prove_below_a_non_proof_entry tree-sitter/ruby stable_loop: the route owns the sink obligation by the block stable_loop::<anon>, an honest Unknown, and the entry owns none; the Ruby lane never proves, the difference is block attribution",
    ),
    (
        "tree-sitter/ruby",
        "straight",
        "Failed, Unknown",
        "Passed, EstablishedUnderModel",
        "shared_reports_never_prove_below_a_non_proof_entry tree-sitter/ruby straight: the ruby lane reports Unknown on this scenario and never proves; the TypeScript lane reports its measured state since subscript callees and shadowing function locals no longer degrade its whole file, so the difference is coverage, not a proof",
    ),
    (
        "tree-sitter/ruby",
        "wrong_principal",
        "Failed, Unknown",
        "Passed, StaticCandidate",
        "shared_reports_never_prove_below_a_non_proof_entry tree-sitter/ruby wrong_principal: the ruby lane reports Unknown on this scenario and never proves; the TypeScript lane reports its measured state since subscript callees and shadowing function locals no longer degrade its whole file, so the difference is coverage, not a proof",
    ),
    (
        "tree-sitter/ruby",
        "wrong_resource",
        "Failed, Unknown",
        "Passed, StaticCandidate",
        "shared_reports_never_prove_below_a_non_proof_entry tree-sitter/ruby wrong_resource: the ruby lane reports Unknown on this scenario and never proves; the TypeScript lane reports its measured state since subscript callees and shadowing function locals no longer degrade its whole file, so the difference is coverage, not a proof",
    ),
];

#[test]
fn wave1_lanes_disagreements_are_listed() {
    let (corpus, catalog, bound) = corpus_ok();
    let oxc = oxc_observations(&corpus, &catalog, &bound);
    let sh = shared_observations(&corpus, &catalog, &bound);
    let pairs: Vec<(&str, &str)> = WAVE1_LANES
        .iter()
        .map(|l| (*l, "tree-sitter/typescript"))
        .collect();
    let found = lane_differences(
        &catalog,
        &bound,
        &measured(&catalog, &bound, oxc, sh),
        &pairs,
    );
    let listed: BTreeSet<_> = WAVE1_DISAGREEMENTS
        .iter()
        .map(|(l, id, a, b, _)| {
            (
                (*l).to_owned(),
                "tree-sitter/typescript".to_owned(),
                (*id).to_owned(),
                (*a).to_owned(),
                (*b).to_owned(),
            )
        })
        .collect();
    assert_eq!(
        listed.len(),
        WAVE1_DISAGREEMENTS.len(),
        "each difference is listed once"
    );
    let unlisted: Vec<_> = found.difference(&listed).collect();
    assert!(
        unlisted.is_empty(),
        "unlisted wave-1 difference: {unlisted:?}"
    );
    let stale: Vec<_> = listed.difference(&found).collect();
    assert!(
        stale.is_empty(),
        "stale wave-1 disagreement entry: {stale:?}"
    );
    for (l, id, _, _, evidence) in WAVE1_DISAGREEMENTS {
        assert!(!evidence.trim().is_empty(), "{l} {id}: evidence");
        assert!(
            evidence.starts_with(&format!(
                "shared_reports_never_prove_below_a_non_proof_entry {l} {id}: "
            )),
            "{l} {id}: evidence cites no test and row: {evidence}"
        );
        assert!(
            WAVE1_MEASURED
                .iter()
                .any(|(wl, wid, _, _)| *wl == l && *wid == id),
            "{l} {id}: no pinned wave-1 row"
        );
    }
}

#[test]
fn wave1_lanes_are_repeatable() {
    let (corpus, catalog, bound) = corpus_ok();
    let ids: Vec<&str> = catalog.sorted_ids().collect();
    let mut reversed = ids.clone();
    reversed.reverse();
    let oxc = oxc_observations(&corpus, &catalog, &bound);
    let rows = |sh: Vec<Observation>| {
        results::evaluate(
            &catalog,
            &bound,
            &measured(&catalog, &bound, oxc.clone(), sh),
        )
        .expect("measured matrix evaluates")
    };
    let first = rows(shared::observe(&corpus, &bound, &ids));
    let second = rows(shared::observe(&corpus, &bound, &ids));
    let backward = rows(shared::observe(&corpus, &bound, &reversed));
    let text = results::render(&first);
    assert_eq!(text, results::render(&second));
    assert_eq!(text, results::render(&backward));
    let wave1 = lane_rows(&first, &WAVE1_LANES);
    assert_eq!(wave1.len(), 120);
    assert_eq!(wave1, lane_rows(&second, &WAVE1_LANES));
    assert_eq!(wave1, lane_rows(&backward, &WAVE1_LANES));
}

/// The wave-2 lanes as measured on the reviewed corpus, (lane, scenario,
/// state, detail). No function body lowers in these grammars, so every row is
/// an honest Unknown and none passes.
const WAVE2_MEASURED: [(&str, &str, State, &str); 140] = [
    (
        "tree-sitter/c",
        "alias",
        State::Failed,
        "verdict Unknown, expected EstablishedUnderModel",
    ),
    (
        "tree-sitter/c",
        "both_arms",
        State::Failed,
        "verdict Unknown, expected EstablishedUnderModel",
    ),
    (
        "tree-sitter/c",
        "distinct_join",
        State::Failed,
        "paired controls not passed: both_arms, one_arm",
    ),
    (
        "tree-sitter/c",
        "dynamic_call",
        State::Failed,
        "causes [\"UnsupportedConstruct\"]",
    ),
    (
        "tree-sitter/c",
        "failure_exits",
        State::Failed,
        "verdict Unknown, expected EstablishedUnderModel",
    ),
    (
        "tree-sitter/c",
        "failure_swallowed",
        State::Failed,
        "verdict Unknown, expected StaticCandidate",
    ),
    (
        "tree-sitter/c",
        "imported_check",
        State::Failed,
        "verdict Unknown, expected EstablishedUnderModel",
    ),
    (
        "tree-sitter/c",
        "loader_equal",
        State::Failed,
        "verdict Unknown, expected EstablishedUnderModel",
    ),
    (
        "tree-sitter/c",
        "loader_other",
        State::Failed,
        "verdict Unknown, expected StaticCandidate",
    ),
    (
        "tree-sitter/c",
        "loop_rebound",
        State::Failed,
        "paired controls not passed: rebound, stable_loop",
    ),
    (
        "tree-sitter/c",
        "one_arm",
        State::Failed,
        "verdict Unknown, expected StaticCandidate",
    ),
    (
        "tree-sitter/c",
        "rebound",
        State::Failed,
        "verdict Unknown, expected StaticCandidate",
    ),
    (
        "tree-sitter/c",
        "shadowed_check",
        State::Failed,
        "causes [\"UnsupportedConstruct\"]",
    ),
    (
        "tree-sitter/c",
        "sql_key",
        State::Failed,
        "verdict Unknown, expected EstablishedUnderModel",
    ),
    (
        "tree-sitter/c",
        "sql_nonliteral",
        State::Failed,
        "causes [\"UnsupportedConstruct\"]",
    ),
    (
        "tree-sitter/c",
        "sql_wrong_key",
        State::Failed,
        "verdict Unknown, expected StaticCandidate",
    ),
    (
        "tree-sitter/c",
        "stable_loop",
        State::Failed,
        "verdict Unknown, expected EstablishedUnderModel",
    ),
    (
        "tree-sitter/c",
        "straight",
        State::Failed,
        "verdict Unknown, expected EstablishedUnderModel",
    ),
    (
        "tree-sitter/c",
        "wrong_principal",
        State::Failed,
        "verdict Unknown, expected StaticCandidate",
    ),
    (
        "tree-sitter/c",
        "wrong_resource",
        State::Failed,
        "verdict Unknown, expected StaticCandidate",
    ),
    (
        "tree-sitter/cpp",
        "alias",
        State::Failed,
        "verdict Unknown, expected EstablishedUnderModel",
    ),
    (
        "tree-sitter/cpp",
        "both_arms",
        State::Failed,
        "verdict Unknown, expected EstablishedUnderModel",
    ),
    (
        "tree-sitter/cpp",
        "distinct_join",
        State::Failed,
        "paired controls not passed: both_arms, one_arm",
    ),
    (
        "tree-sitter/cpp",
        "dynamic_call",
        State::Failed,
        "causes [\"UnsupportedConstruct\"]",
    ),
    (
        "tree-sitter/cpp",
        "failure_exits",
        State::Failed,
        "verdict Unknown, expected EstablishedUnderModel",
    ),
    (
        "tree-sitter/cpp",
        "failure_swallowed",
        State::Failed,
        "verdict Unknown, expected StaticCandidate",
    ),
    (
        "tree-sitter/cpp",
        "imported_check",
        State::Failed,
        "verdict Unknown, expected EstablishedUnderModel",
    ),
    (
        "tree-sitter/cpp",
        "loader_equal",
        State::Failed,
        "verdict Unknown, expected EstablishedUnderModel",
    ),
    (
        "tree-sitter/cpp",
        "loader_other",
        State::Failed,
        "verdict Unknown, expected StaticCandidate",
    ),
    (
        "tree-sitter/cpp",
        "loop_rebound",
        State::Failed,
        "paired controls not passed: rebound, stable_loop",
    ),
    (
        "tree-sitter/cpp",
        "one_arm",
        State::Failed,
        "verdict Unknown, expected StaticCandidate",
    ),
    (
        "tree-sitter/cpp",
        "rebound",
        State::Failed,
        "verdict Unknown, expected StaticCandidate",
    ),
    (
        "tree-sitter/cpp",
        "shadowed_check",
        State::Failed,
        "causes [\"UnsupportedConstruct\"]",
    ),
    (
        "tree-sitter/cpp",
        "sql_key",
        State::Failed,
        "verdict Unknown, expected EstablishedUnderModel",
    ),
    (
        "tree-sitter/cpp",
        "sql_nonliteral",
        State::Failed,
        "causes [\"UnsupportedConstruct\"]",
    ),
    (
        "tree-sitter/cpp",
        "sql_wrong_key",
        State::Failed,
        "verdict Unknown, expected StaticCandidate",
    ),
    (
        "tree-sitter/cpp",
        "stable_loop",
        State::Failed,
        "verdict Unknown, expected EstablishedUnderModel",
    ),
    (
        "tree-sitter/cpp",
        "straight",
        State::Failed,
        "verdict Unknown, expected EstablishedUnderModel",
    ),
    (
        "tree-sitter/cpp",
        "wrong_principal",
        State::Failed,
        "verdict Unknown, expected StaticCandidate",
    ),
    (
        "tree-sitter/cpp",
        "wrong_resource",
        State::Failed,
        "verdict Unknown, expected StaticCandidate",
    ),
    (
        "tree-sitter/dart",
        "alias",
        State::Failed,
        "verdict Unknown, expected EstablishedUnderModel",
    ),
    (
        "tree-sitter/dart",
        "both_arms",
        State::Failed,
        "verdict Unknown, expected EstablishedUnderModel",
    ),
    (
        "tree-sitter/dart",
        "distinct_join",
        State::Failed,
        "paired controls not passed: both_arms, one_arm",
    ),
    (
        "tree-sitter/dart",
        "dynamic_call",
        State::Failed,
        "causes [\"UnsupportedConstruct\"]",
    ),
    (
        "tree-sitter/dart",
        "failure_exits",
        State::Failed,
        "verdict Unknown, expected EstablishedUnderModel",
    ),
    (
        "tree-sitter/dart",
        "failure_swallowed",
        State::Failed,
        "verdict Unknown, expected StaticCandidate",
    ),
    (
        "tree-sitter/dart",
        "imported_check",
        State::Failed,
        "verdict Unknown, expected EstablishedUnderModel",
    ),
    (
        "tree-sitter/dart",
        "loader_equal",
        State::Failed,
        "verdict Unknown, expected EstablishedUnderModel",
    ),
    (
        "tree-sitter/dart",
        "loader_other",
        State::Failed,
        "verdict Unknown, expected StaticCandidate",
    ),
    (
        "tree-sitter/dart",
        "loop_rebound",
        State::Failed,
        "paired controls not passed: rebound, stable_loop",
    ),
    (
        "tree-sitter/dart",
        "one_arm",
        State::Failed,
        "verdict Unknown, expected StaticCandidate",
    ),
    (
        "tree-sitter/dart",
        "rebound",
        State::Failed,
        "verdict Unknown, expected StaticCandidate",
    ),
    (
        "tree-sitter/dart",
        "shadowed_check",
        State::Failed,
        "causes [\"UnsupportedConstruct\"]",
    ),
    (
        "tree-sitter/dart",
        "sql_key",
        State::Failed,
        "verdict Unknown, expected EstablishedUnderModel",
    ),
    (
        "tree-sitter/dart",
        "sql_nonliteral",
        State::Failed,
        "causes [\"UnsupportedConstruct\"]",
    ),
    (
        "tree-sitter/dart",
        "sql_wrong_key",
        State::Failed,
        "verdict Unknown, expected StaticCandidate",
    ),
    (
        "tree-sitter/dart",
        "stable_loop",
        State::Failed,
        "verdict Unknown, expected EstablishedUnderModel",
    ),
    (
        "tree-sitter/dart",
        "straight",
        State::Failed,
        "verdict Unknown, expected EstablishedUnderModel",
    ),
    (
        "tree-sitter/dart",
        "wrong_principal",
        State::Failed,
        "verdict Unknown, expected StaticCandidate",
    ),
    (
        "tree-sitter/dart",
        "wrong_resource",
        State::Failed,
        "verdict Unknown, expected StaticCandidate",
    ),
    (
        "tree-sitter/kotlin",
        "alias",
        State::Failed,
        "verdict Unknown, expected EstablishedUnderModel",
    ),
    (
        "tree-sitter/kotlin",
        "both_arms",
        State::Failed,
        "verdict Unknown, expected EstablishedUnderModel",
    ),
    (
        "tree-sitter/kotlin",
        "distinct_join",
        State::Failed,
        "paired controls not passed: both_arms, one_arm",
    ),
    (
        "tree-sitter/kotlin",
        "dynamic_call",
        State::Failed,
        "causes [\"UnsupportedConstruct\"]",
    ),
    (
        "tree-sitter/kotlin",
        "failure_exits",
        State::Failed,
        "verdict Unknown, expected EstablishedUnderModel",
    ),
    (
        "tree-sitter/kotlin",
        "failure_swallowed",
        State::Failed,
        "verdict Unknown, expected StaticCandidate",
    ),
    (
        "tree-sitter/kotlin",
        "imported_check",
        State::Failed,
        "verdict Unknown, expected EstablishedUnderModel",
    ),
    (
        "tree-sitter/kotlin",
        "loader_equal",
        State::Failed,
        "verdict Unknown, expected EstablishedUnderModel",
    ),
    (
        "tree-sitter/kotlin",
        "loader_other",
        State::Failed,
        "verdict Unknown, expected StaticCandidate",
    ),
    (
        "tree-sitter/kotlin",
        "loop_rebound",
        State::Failed,
        "paired controls not passed: rebound, stable_loop",
    ),
    (
        "tree-sitter/kotlin",
        "one_arm",
        State::Failed,
        "verdict Unknown, expected StaticCandidate",
    ),
    (
        "tree-sitter/kotlin",
        "rebound",
        State::Failed,
        "verdict Unknown, expected StaticCandidate",
    ),
    (
        "tree-sitter/kotlin",
        "shadowed_check",
        State::Failed,
        "causes [\"UnsupportedConstruct\"]",
    ),
    (
        "tree-sitter/kotlin",
        "sql_key",
        State::Failed,
        "verdict Unknown, expected EstablishedUnderModel",
    ),
    (
        "tree-sitter/kotlin",
        "sql_nonliteral",
        State::Failed,
        "causes [\"UnsupportedConstruct\"]",
    ),
    (
        "tree-sitter/kotlin",
        "sql_wrong_key",
        State::Failed,
        "verdict Unknown, expected StaticCandidate",
    ),
    (
        "tree-sitter/kotlin",
        "stable_loop",
        State::Failed,
        "verdict Unknown, expected EstablishedUnderModel",
    ),
    (
        "tree-sitter/kotlin",
        "straight",
        State::Failed,
        "verdict Unknown, expected EstablishedUnderModel",
    ),
    (
        "tree-sitter/kotlin",
        "wrong_principal",
        State::Failed,
        "verdict Unknown, expected StaticCandidate",
    ),
    (
        "tree-sitter/kotlin",
        "wrong_resource",
        State::Failed,
        "verdict Unknown, expected StaticCandidate",
    ),
    (
        "tree-sitter/lua",
        "alias",
        State::Failed,
        "verdict Unknown, expected EstablishedUnderModel",
    ),
    (
        "tree-sitter/lua",
        "both_arms",
        State::Failed,
        "verdict Unknown, expected EstablishedUnderModel",
    ),
    (
        "tree-sitter/lua",
        "distinct_join",
        State::Failed,
        "paired controls not passed: both_arms, one_arm",
    ),
    (
        "tree-sitter/lua",
        "dynamic_call",
        State::Failed,
        "causes [\"UnsupportedConstruct\"]",
    ),
    (
        "tree-sitter/lua",
        "failure_exits",
        State::Failed,
        "verdict Unknown, expected EstablishedUnderModel",
    ),
    (
        "tree-sitter/lua",
        "failure_swallowed",
        State::Failed,
        "verdict Unknown, expected StaticCandidate",
    ),
    (
        "tree-sitter/lua",
        "imported_check",
        State::Failed,
        "verdict Unknown, expected EstablishedUnderModel",
    ),
    (
        "tree-sitter/lua",
        "loader_equal",
        State::Failed,
        "verdict Unknown, expected EstablishedUnderModel",
    ),
    (
        "tree-sitter/lua",
        "loader_other",
        State::Failed,
        "verdict Unknown, expected StaticCandidate",
    ),
    (
        "tree-sitter/lua",
        "loop_rebound",
        State::Failed,
        "paired controls not passed: rebound, stable_loop",
    ),
    (
        "tree-sitter/lua",
        "one_arm",
        State::Failed,
        "verdict Unknown, expected StaticCandidate",
    ),
    (
        "tree-sitter/lua",
        "rebound",
        State::Failed,
        "verdict Unknown, expected StaticCandidate",
    ),
    (
        "tree-sitter/lua",
        "shadowed_check",
        State::Failed,
        "causes [\"UnsupportedConstruct\"]",
    ),
    (
        "tree-sitter/lua",
        "sql_key",
        State::Failed,
        "verdict Unknown, expected EstablishedUnderModel",
    ),
    (
        "tree-sitter/lua",
        "sql_nonliteral",
        State::Failed,
        "causes [\"UnsupportedConstruct\"]",
    ),
    (
        "tree-sitter/lua",
        "sql_wrong_key",
        State::Failed,
        "verdict Unknown, expected StaticCandidate",
    ),
    (
        "tree-sitter/lua",
        "stable_loop",
        State::Failed,
        "verdict Unknown, expected EstablishedUnderModel",
    ),
    (
        "tree-sitter/lua",
        "straight",
        State::Failed,
        "verdict Unknown, expected EstablishedUnderModel",
    ),
    (
        "tree-sitter/lua",
        "wrong_principal",
        State::Failed,
        "verdict Unknown, expected StaticCandidate",
    ),
    (
        "tree-sitter/lua",
        "wrong_resource",
        State::Failed,
        "verdict Unknown, expected StaticCandidate",
    ),
    (
        "tree-sitter/rust",
        "alias",
        State::Failed,
        "verdict Unknown, expected EstablishedUnderModel",
    ),
    (
        "tree-sitter/rust",
        "both_arms",
        State::Failed,
        "verdict Unknown, expected EstablishedUnderModel",
    ),
    (
        "tree-sitter/rust",
        "distinct_join",
        State::Failed,
        "paired controls not passed: both_arms, one_arm",
    ),
    (
        "tree-sitter/rust",
        "dynamic_call",
        State::Failed,
        "causes [\"UnsupportedConstruct\"]",
    ),
    (
        "tree-sitter/rust",
        "failure_exits",
        State::Failed,
        "verdict Unknown, expected EstablishedUnderModel",
    ),
    (
        "tree-sitter/rust",
        "failure_swallowed",
        State::Failed,
        "verdict Unknown, expected StaticCandidate",
    ),
    (
        "tree-sitter/rust",
        "imported_check",
        State::Failed,
        "verdict Unknown, expected EstablishedUnderModel",
    ),
    (
        "tree-sitter/rust",
        "loader_equal",
        State::Failed,
        "verdict Unknown, expected EstablishedUnderModel",
    ),
    (
        "tree-sitter/rust",
        "loader_other",
        State::Failed,
        "verdict Unknown, expected StaticCandidate",
    ),
    (
        "tree-sitter/rust",
        "loop_rebound",
        State::Failed,
        "paired controls not passed: rebound, stable_loop",
    ),
    (
        "tree-sitter/rust",
        "one_arm",
        State::Failed,
        "verdict Unknown, expected StaticCandidate",
    ),
    (
        "tree-sitter/rust",
        "rebound",
        State::Failed,
        "verdict Unknown, expected StaticCandidate",
    ),
    (
        "tree-sitter/rust",
        "shadowed_check",
        State::Failed,
        "causes [\"UnsupportedConstruct\"]",
    ),
    (
        "tree-sitter/rust",
        "sql_key",
        State::Failed,
        "verdict Unknown, expected EstablishedUnderModel",
    ),
    (
        "tree-sitter/rust",
        "sql_nonliteral",
        State::Failed,
        "causes [\"UnsupportedConstruct\"]",
    ),
    (
        "tree-sitter/rust",
        "sql_wrong_key",
        State::Failed,
        "verdict Unknown, expected StaticCandidate",
    ),
    (
        "tree-sitter/rust",
        "stable_loop",
        State::Failed,
        "verdict Unknown, expected EstablishedUnderModel",
    ),
    (
        "tree-sitter/rust",
        "straight",
        State::Failed,
        "verdict Unknown, expected EstablishedUnderModel",
    ),
    (
        "tree-sitter/rust",
        "wrong_principal",
        State::Failed,
        "verdict Unknown, expected StaticCandidate",
    ),
    (
        "tree-sitter/rust",
        "wrong_resource",
        State::Failed,
        "verdict Unknown, expected StaticCandidate",
    ),
    (
        "tree-sitter/scala",
        "alias",
        State::Failed,
        "verdict Unknown, expected EstablishedUnderModel",
    ),
    (
        "tree-sitter/scala",
        "both_arms",
        State::Failed,
        "verdict Unknown, expected EstablishedUnderModel",
    ),
    (
        "tree-sitter/scala",
        "distinct_join",
        State::Failed,
        "paired controls not passed: both_arms, one_arm",
    ),
    (
        "tree-sitter/scala",
        "dynamic_call",
        State::Failed,
        "causes [\"UnsupportedConstruct\"]",
    ),
    (
        "tree-sitter/scala",
        "failure_exits",
        State::Failed,
        "verdict Unknown, expected EstablishedUnderModel",
    ),
    (
        "tree-sitter/scala",
        "failure_swallowed",
        State::Failed,
        "verdict Unknown, expected StaticCandidate",
    ),
    (
        "tree-sitter/scala",
        "imported_check",
        State::Failed,
        "verdict Unknown, expected EstablishedUnderModel",
    ),
    (
        "tree-sitter/scala",
        "loader_equal",
        State::Failed,
        "verdict Unknown, expected EstablishedUnderModel",
    ),
    (
        "tree-sitter/scala",
        "loader_other",
        State::Failed,
        "verdict Unknown, expected StaticCandidate",
    ),
    (
        "tree-sitter/scala",
        "loop_rebound",
        State::Failed,
        "paired controls not passed: rebound, stable_loop",
    ),
    (
        "tree-sitter/scala",
        "one_arm",
        State::Failed,
        "verdict Unknown, expected StaticCandidate",
    ),
    (
        "tree-sitter/scala",
        "rebound",
        State::Failed,
        "verdict Unknown, expected StaticCandidate",
    ),
    (
        "tree-sitter/scala",
        "shadowed_check",
        State::Failed,
        "causes [\"UnsupportedConstruct\"]",
    ),
    (
        "tree-sitter/scala",
        "sql_key",
        State::Failed,
        "verdict Unknown, expected EstablishedUnderModel",
    ),
    (
        "tree-sitter/scala",
        "sql_nonliteral",
        State::Failed,
        "causes [\"UnsupportedConstruct\"]",
    ),
    (
        "tree-sitter/scala",
        "sql_wrong_key",
        State::Failed,
        "verdict Unknown, expected StaticCandidate",
    ),
    (
        "tree-sitter/scala",
        "stable_loop",
        State::Failed,
        "verdict Unknown, expected EstablishedUnderModel",
    ),
    (
        "tree-sitter/scala",
        "straight",
        State::Failed,
        "verdict Unknown, expected EstablishedUnderModel",
    ),
    (
        "tree-sitter/scala",
        "wrong_principal",
        State::Failed,
        "verdict Unknown, expected StaticCandidate",
    ),
    (
        "tree-sitter/scala",
        "wrong_resource",
        State::Failed,
        "verdict Unknown, expected StaticCandidate",
    ),
];

#[test]
fn wave2_lanes_run_every_scenario() {
    let (corpus, catalog, bound) = corpus_ok();
    let ids: Vec<&str> = catalog.sorted_ids().collect();
    let sh = shared_observations(&corpus, &catalog, &bound);
    for name in WAVE2_LANES {
        let lane_obs: Vec<&Observation> = sh.iter().filter(|o| o.lane.name() == name).collect();
        assert_eq!(
            lane_obs.iter().map(|o| o.id.as_str()).collect::<Vec<_>>(),
            ids,
            "{name}: one observation per scenario"
        );
        for o in lane_obs {
            match &o.outcome {
                Outcome::Reported(_) => {}
                Outcome::Unsupported(reason) => {
                    assert!(!reason.trim().is_empty(), "{name} {}", o.id)
                }
                Outcome::NotRun(reason) => panic!("{name} {}: wave-2 row not run: {reason}", o.id),
            }
        }
    }
    // Every lane that was connected before wave 2 keeps its pinned rows.
    let oxc = oxc_observations(&corpus, &catalog, &bound);
    let rows = results::evaluate(&catalog, &bound, &measured(&catalog, &bound, oxc, sh))
        .expect("measured matrix evaluates");
    let oxc_rows: Vec<(&str, State, &str)> = rows
        .iter()
        .filter(|r| r.lane == OXC)
        .map(|r| (r.id.as_str(), r.state, r.detail.as_str()))
        .collect();
    assert_eq!(oxc_rows, OXC_MEASURED);
    assert_eq!(lane_rows(&rows, &TS_PY_LANES), owned_rows(&SHARED_MEASURED));
    assert_eq!(lane_rows(&rows, &WAVE1_LANES), owned_rows(&WAVE1_MEASURED));
}

#[test]
fn wave2_lanes_match_measured_states() {
    let (corpus, catalog, bound) = corpus_ok();
    let oxc = oxc_observations(&corpus, &catalog, &bound);
    let sh = shared_observations(&corpus, &catalog, &bound);
    let rows = results::evaluate(&catalog, &bound, &measured(&catalog, &bound, oxc, sh))
        .expect("measured matrix evaluates");
    assert_eq!(lane_rows(&rows, &WAVE2_LANES), owned_rows(&WAVE2_MEASURED));
}

/// Exactly these lanes are not connected to the conformance harness, so they
/// stay `NotRun`.
#[test]
fn wave2_unconnected_lanes_stay_not_run() {
    const UNCONNECTED: [&str; 3] = [
        "tree-sitter/bash",
        "tree-sitter/elixir",
        "tree-sitter/swift",
    ];
    let (corpus, catalog, bound) = corpus_ok();
    let oxc = oxc_observations(&corpus, &catalog, &bound);
    let sh = shared_observations(&corpus, &catalog, &bound);
    let rows = results::evaluate(&catalog, &bound, &measured(&catalog, &bound, oxc, sh))
        .expect("measured matrix evaluates");
    let not_run: BTreeSet<String> = rows
        .iter()
        .filter(|r| r.state == State::NotRun)
        .map(|r| r.lane.name())
        .collect();
    assert_eq!(not_run, UNCONNECTED.map(str::to_owned).into());
    let unconnected = lane_rows(&rows, &UNCONNECTED);
    assert_eq!(unconnected.len(), 60);
    assert!(unconnected.iter().all(|(_, _, state, detail)| {
        *state == State::NotRun && detail == "adapter not connected to the conformance harness"
    }));
}
