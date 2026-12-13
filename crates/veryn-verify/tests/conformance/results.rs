//! Conformance lanes, observations and the comparison of recorded outcomes
//! against the shared catalog.
//!
//! Nothing here runs a frontend. The inventory holds one explicit `NotRun`
//! placeholder per lane and scenario. The Oxc lane's placeholders are replaced
//! by the real Oxc route observations from `oxc.rs`; the tree-sitter lanes are
//! not connected yet and stay `NotRun`. Synthetic reports exercise the
//! comparison logic in tests only and are never conformance results.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use veryn_core::evidence::{EvidenceClass, UnknownCause};

use super::bindings::{Bindings, Case};
use super::catalog::{Catalog, Expected, Scenario};

/// Grammar ids of the universal syntax registry, in grammar id order.
pub(super) const REGISTRY: [&str; 19] = [
    "bash",
    "c",
    "cpp",
    "csharp",
    "dart",
    "elixir",
    "go",
    "java",
    "javascript",
    "kotlin",
    "lua",
    "php",
    "python",
    "ruby",
    "rust",
    "scala",
    "swift",
    "tsx",
    "typescript",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Frontend {
    /// The shared CST route over a registry grammar.
    TreeSitter,
    /// The incumbent Oxc TypeScript route.
    Oxc,
}

impl Frontend {
    pub(super) fn as_str(self) -> &'static str {
        match self {
            Self::TreeSitter => "tree-sitter",
            Self::Oxc => "oxc",
        }
    }
}

/// A conformance channel: one frontend over one grammar.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Lane {
    pub(super) frontend: Frontend,
    pub(super) grammar: &'static str,
}

impl Lane {
    pub(super) fn name(self) -> String {
        format!("{}/{}", self.frontend.as_str(), self.grammar)
    }
}

/// All lanes: every registry grammar in order, then the Oxc TypeScript lane,
/// which reuses the TypeScript bindings.
pub(super) fn lanes() -> Vec<Lane> {
    REGISTRY
        .iter()
        .map(|&grammar| Lane {
            frontend: Frontend::TreeSitter,
            grammar,
        })
        .chain([Lane {
            frontend: Frontend::Oxc,
            grammar: "typescript",
        }])
        .collect()
}

/// The checker call a proof rests on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Origin {
    /// Qualified symbol of the resolved checker.
    pub(super) symbol: String,
    pub(super) line: usize,
    pub(super) column: usize,
}

/// A path to the sink that definitely misses the required step.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Witness {
    pub(super) definite: bool,
    /// The missing requirement, as reported.
    pub(super) missing: String,
    /// Site the path ends at (the whole-call start of the terminal).
    pub(super) line: usize,
    pub(super) column: usize,
}

/// One recorded analyzer outcome for one bound case.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Report {
    pub(super) verdict: EvidenceClass,
    pub(super) entry: String,
    pub(super) sink: String,
    pub(super) line: usize,
    pub(super) column: usize,
    pub(super) call_column: usize,
    pub(super) causes: Vec<String>,
    pub(super) origin: Option<Origin>,
    pub(super) witness: Option<Witness>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Outcome {
    Reported(Report),
    Unsupported(String),
    NotRun(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Observation {
    pub(super) lane: Lane,
    pub(super) id: String,
    pub(super) outcome: Outcome,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum State {
    Passed,
    Failed,
    Unsupported,
    NotRun,
}

impl State {
    pub(super) const ALL: [Self; 4] = [Self::Passed, Self::Failed, Self::Unsupported, Self::NotRun];

    pub(super) fn as_str(self) -> &'static str {
        match self {
            Self::Passed => "Passed",
            Self::Failed => "Failed",
            Self::Unsupported => "Unsupported",
            Self::NotRun => "NotRun",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Row {
    pub(super) lane: Lane,
    pub(super) id: String,
    pub(super) state: State,
    pub(super) detail: String,
}

/// The bindings a lane is measured against, if any.
fn lane_bindings(lane: Lane, bindings: &[Bindings]) -> Option<&Bindings> {
    bindings.iter().find(|b| b.grammar == lane.grammar)
}

/// The placeholder inventory: one explicit `NotRun` per lane and scenario. The
/// harness replaces the Oxc lane's rows with real Oxc route observations; the
/// tree-sitter lanes have no connected adapter yet, so their rows stay `NotRun`.
pub(super) fn inventory(catalog: &Catalog, bindings: &[Bindings]) -> Vec<Observation> {
    let mut out = Vec::new();
    for lane in lanes() {
        let reason = match (lane.frontend, lane_bindings(lane, bindings).is_some()) {
            (Frontend::Oxc, _) => "Oxc route not connected to the conformance harness",
            (Frontend::TreeSitter, true) => "adapter not connected to the conformance harness",
            (Frontend::TreeSitter, false) => "no idiomatic cases bound for this grammar",
        };
        for id in catalog.sorted_ids() {
            out.push(Observation {
                lane,
                id: id.to_owned(),
                outcome: Outcome::NotRun(reason.to_owned()),
            });
        }
    }
    out
}

/// Compare observations with the catalog and the true bindings.
///
/// Errors reject the whole input: foreign, duplicate or missing rows, empty
/// reasons, malformed or self-contradictory reports, and reports that do not
/// match the bound case. A well-formed report with the wrong verdict, cause or
/// evidence is a `Failed` row. A row passes only when its own outcome matches
/// exactly and every paired control in the same lane matches too. Rows are
/// ordered by lane, then scenario id, regardless of input order.
pub(super) fn evaluate(
    catalog: &Catalog,
    bindings: &[Bindings],
    observations: &[Observation],
) -> Result<Vec<Row>, String> {
    let all_lanes = lanes();
    let mut seen: BTreeMap<(Lane, &str), (State, String)> = BTreeMap::new();
    for obs in observations {
        let key = format!("{} {}", obs.lane.name(), obs.id);
        if !all_lanes.contains(&obs.lane) {
            return Err(format!("{key}: foreign lane"));
        }
        let scenario = catalog
            .get(&obs.id)
            .ok_or_else(|| format!("{key}: foreign scenario"))?;
        let judged = match &obs.outcome {
            Outcome::NotRun(reason) => (State::NotRun, nonempty(reason, &key)?),
            Outcome::Unsupported(reason) => (State::Unsupported, nonempty(reason, &key)?),
            Outcome::Reported(report) => {
                let case = lane_bindings(obs.lane, bindings)
                    .and_then(|b| b.case(&obs.id))
                    .ok_or_else(|| format!("{key}: report for an unbound case"))?;
                judge(scenario, case, report).map_err(|e| format!("{key}: {e}"))?
            }
        };
        if seen.insert((obs.lane, obs.id.as_str()), judged).is_some() {
            return Err(format!("{key}: duplicate observation"));
        }
    }
    for lane in &all_lanes {
        for id in catalog.sorted_ids() {
            if !seen.contains_key(&(*lane, id)) {
                return Err(format!("{} {id}: missing observation", lane.name()));
            }
        }
    }
    // Control closure per lane, to a fixed point. Start from the directly
    // matched rows. In each synchronous round, drop every row with a control that
    // is not still passing. A row records the controls that caused its removal in
    // the first round it failed. Matching cycles stay intact, and no row is ever
    // upgraded.
    let mut passing: BTreeSet<(Lane, &str)> = seen
        .iter()
        .filter(|(_, (state, _))| *state == State::Passed)
        .map(|(key, _)| *key)
        .collect();
    let mut dropped: BTreeMap<(Lane, &str), (usize, Vec<&str>)> = BTreeMap::new();
    for round in 1.. {
        let mut removals = Vec::new();
        for &(lane, id) in &passing {
            let Some(scenario) = catalog.get(id) else {
                continue;
            };
            let mut causes: Vec<&str> = scenario
                .controls
                .iter()
                .map(String::as_str)
                .filter(|c| !passing.contains(&(lane, *c)))
                .collect();
            if !causes.is_empty() {
                causes.sort_unstable();
                removals.push(((lane, id), causes));
            }
        }
        if removals.is_empty() {
            break;
        }
        for (key, causes) in removals {
            passing.remove(&key);
            dropped.insert(key, (round, causes));
        }
    }
    let mut rows = Vec::with_capacity(seen.len());
    for (&(lane, id), (state, detail)) in &seen {
        let (state, detail) = match dropped.get(&(lane, id)) {
            Some((round, causes)) => {
                let mut why = format!("paired controls not passed: {}", causes.join(", "));
                if *round > 1 {
                    let _ = write!(why, " (round {round})");
                }
                (State::Failed, why)
            }
            None => (*state, detail.clone()),
        };
        rows.push(Row {
            lane,
            id: id.to_owned(),
            state,
            detail,
        });
    }
    Ok(rows)
}

fn nonempty(reason: &str, key: &str) -> Result<String, String> {
    if reason.trim().is_empty() {
        Err(format!("{key}: a reason is required"))
    } else {
        Ok(reason.to_owned())
    }
}

/// The canonical missing requirement for each shared model, as written in the
/// corpus README's model table. Test-side spelling only.
pub(super) fn required_permission(policy: &str) -> &'static str {
    match policy {
        "docflow.publish" => "Allowed(user, \"publish\", arg 0)",
        "docflow.sql" | "docflow.loader" => "Allowed(user, \"publish\", row)",
        _ => "",
    }
}

/// Validate one report against its bound case and judge it.
fn judge(scenario: &Scenario, case: &Case, report: &Report) -> Result<(State, String), String> {
    // The report must be about the bound case.
    if report.entry != case.entry {
        return Err(format!(
            "unmatched entry {:?}, bound {:?}",
            report.entry, case.entry
        ));
    }
    if report.sink != case.sink {
        return Err(format!(
            "unmatched sink {:?}, bound {:?}",
            report.sink, case.sink
        ));
    }
    let site = (report.line, report.column, report.call_column);
    if site != (case.line, case.column, case.call_column) {
        return Err(format!(
            "mismatched site {site:?}, bound {:?}",
            (case.line, case.column, case.call_column)
        ));
    }
    // Well-formed evidence.
    let mut causes = BTreeSet::new();
    for name in &report.causes {
        let cause = UnknownCause::ALL
            .iter()
            .copied()
            .find(|c| c.as_str() == name)
            .ok_or_else(|| format!("foreign cause {name:?}"))?;
        if !causes.insert(cause) {
            return Err(format!("duplicate cause {name:?}"));
        }
    }
    if let Some(origin) = &report.origin
        && (origin.symbol.trim().is_empty() || origin.line == 0 || origin.column == 0)
    {
        return Err("malformed proof origin".into());
    }
    if let Some(witness) = &report.witness {
        if witness.missing.trim().is_empty() || witness.line == 0 || witness.column == 0 {
            return Err("malformed witness".into());
        }
        if (witness.line, witness.column) != (case.line, case.call_column) {
            return Err(format!(
                "witness ends at {}:{}, not at the bound site {}:{}",
                witness.line, witness.column, case.line, case.call_column
            ));
        }
    }
    // Self-consistent evidence for the reported verdict.
    let (has_origin, has_witness, has_causes) = (
        report.origin.is_some(),
        report.witness.is_some(),
        !causes.is_empty(),
    );
    let consistent = match report.verdict {
        EvidenceClass::EstablishedUnderModel => !has_witness && !has_causes,
        EvidenceClass::StaticCandidate => !has_origin && !has_causes,
        EvidenceClass::Unknown => !has_origin && !has_witness && has_causes,
        _ => true,
    };
    if !consistent {
        return Err(format!(
            "inconsistent evidence for {}: origin {has_origin}, witness {has_witness}, causes {has_causes}",
            report.verdict
        ));
    }
    // Comparison with the expectation.
    let expected = scenario.expected;
    let got = report.verdict.as_str();
    if got != expected.as_str() {
        return Ok((
            State::Failed,
            format!("verdict {got}, expected {}", expected.as_str()),
        ));
    }
    let failed = |why: &str| Ok((State::Failed, why.to_owned()));
    match expected {
        Expected::EstablishedUnderModel => match &report.origin {
            None => failed("proof without an origin"),
            Some(origin) if origin.symbol != case.guard_symbol => {
                failed("proof origin is not the bound checker")
            }
            Some(origin) if !case.guard_sites.contains(&(origin.line, origin.column)) => {
                failed("proof origin is not a bound checker call site")
            }
            Some(_) => Ok((State::Passed, "proof at the bound checker".into())),
        },
        Expected::StaticCandidate => match &report.witness {
            None => failed("candidate without a missing-step witness"),
            Some(w) if !w.definite => failed("witness is not definite"),
            Some(w) if w.missing != required_permission(&case.policy) => {
                failed("witness names a different requirement")
            }
            Some(_) => Ok((State::Passed, "definite missing-step witness".into())),
        },
        Expected::Unknown => {
            let want: BTreeSet<UnknownCause> = scenario.causes.iter().copied().collect();
            if causes == want {
                Ok((State::Passed, "exact causes".into()))
            } else {
                let names: Vec<&str> = causes.iter().map(|c| c.as_str()).collect();
                Ok((State::Failed, format!("causes {names:?}")))
            }
        }
    }
}

/// Stable text rendering of evaluated rows, with per-lane and total counts.
pub(super) fn render(rows: &[Row]) -> String {
    let mut out = String::from("lane\tscenario\tstate\tdetail\n");
    let mut totals: BTreeMap<State, usize> = BTreeMap::new();
    let mut per_lane: BTreeMap<Lane, BTreeMap<State, usize>> = BTreeMap::new();
    for row in rows {
        let _ = writeln!(
            out,
            "{}\t{}\t{}\t{}",
            row.lane.name(),
            row.id,
            row.state.as_str(),
            row.detail
        );
        *totals.entry(row.state).or_default() += 1;
        *per_lane
            .entry(row.lane)
            .or_default()
            .entry(row.state)
            .or_default() += 1;
    }
    let count = |m: &BTreeMap<State, usize>| {
        State::ALL
            .iter()
            .map(|s| format!("{}={}", s.as_str(), m.get(s).copied().unwrap_or(0)))
            .collect::<Vec<_>>()
            .join(" ")
    };
    for (lane, m) in &per_lane {
        let _ = writeln!(out, "lane {}: {}", lane.name(), count(m));
    }
    let _ = writeln!(out, "total {}: {}", rows.len(), count(&totals));
    out
}
