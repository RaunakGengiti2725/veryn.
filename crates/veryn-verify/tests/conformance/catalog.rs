//! The shared scenario catalog: the single list of expected outcomes.
//!
//! `parse` checks structure only. The reviewed catalog is pinned separately by
//! `Catalog::digest`, so a structurally valid but changed expectation is still
//! caught, and every structural rejection is proven on its own.

use std::collections::{BTreeMap, BTreeSet};

use toml::{Table, Value};
use veryn_core::evidence::UnknownCause;

/// Expected verdict of a scenario. Only these three are ever expected.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Expected {
    EstablishedUnderModel,
    StaticCandidate,
    Unknown,
}

impl Expected {
    pub(super) fn as_str(self) -> &'static str {
        match self {
            Self::EstablishedUnderModel => "EstablishedUnderModel",
            Self::StaticCandidate => "StaticCandidate",
            Self::Unknown => "Unknown",
        }
    }

    fn parse(text: &str) -> Option<Self> {
        [
            Self::EstablishedUnderModel,
            Self::StaticCandidate,
            Self::Unknown,
        ]
        .into_iter()
        .find(|e| e.as_str() == text)
    }
}

/// The evidence a matching result must carry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Evidence {
    Proof,
    Witness,
    None,
}

impl Evidence {
    pub(super) fn as_str(self) -> &'static str {
        match self {
            Self::Proof => "proof",
            Self::Witness => "witness",
            Self::None => "none",
        }
    }

    fn parse(text: &str) -> Option<Self> {
        [Self::Proof, Self::Witness, Self::None]
            .into_iter()
            .find(|e| e.as_str() == text)
    }

    /// The only evidence kind consistent with each verdict.
    fn for_expected(expected: Expected) -> Self {
        match expected {
            Expected::EstablishedUnderModel => Self::Proof,
            Expected::StaticCandidate => Self::Witness,
            Expected::Unknown => Self::None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Scenario {
    pub(super) id: String,
    pub(super) feature: String,
    pub(super) description: String,
    pub(super) expected: Expected,
    /// Exact unknown causes, sorted. Empty for known outcomes.
    pub(super) causes: Vec<UnknownCause>,
    pub(super) evidence: Evidence,
    /// Paired control ids, in file order.
    pub(super) controls: Vec<String>,
}

impl Scenario {
    /// Shared model id implied by the scenario's feature.
    pub(super) fn policy(&self) -> &'static str {
        match self.feature.as_str() {
            "sql" => "docflow.sql",
            "loader" => "docflow.loader",
            _ => "docflow.publish",
        }
    }

    /// Whether the checker-like call is a computed dispatch callee with no
    /// import origin (the dispatch feature). A shadowing local keeps its import
    /// anchor.
    pub(super) fn dynamic_guard(&self) -> bool {
        self.feature == "dispatch"
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Catalog {
    /// Scenarios in file order.
    pub(super) scenarios: Vec<Scenario>,
    by_id: BTreeMap<String, usize>,
}

impl Catalog {
    pub(super) fn get(&self, id: &str) -> Option<&Scenario> {
        self.by_id.get(id).and_then(|&i| self.scenarios.get(i))
    }

    pub(super) fn len(&self) -> usize {
        self.scenarios.len()
    }

    /// Ids in sorted order, independent of file order.
    pub(super) fn sorted_ids(&self) -> impl Iterator<Item = &str> {
        self.by_id.keys().map(String::as_str)
    }

    /// BLAKE3 digest of the canonical semantic records, sorted by id.
    ///
    /// Each record covers id, feature, expected, causes (sorted), evidence and
    /// controls (sorted). Descriptions are prose and are not part of the pin.
    /// Every field is length-prefixed so no two catalogs share an encoding.
    pub(super) fn digest(&self) -> String {
        let mut hasher = blake3::Hasher::new();
        put(&mut hasher, b"veryn.conformance.catalog/1");
        put_len(&mut hasher, self.scenarios.len());
        for id in self.sorted_ids() {
            let Some(s) = self.get(id) else { continue };
            put(&mut hasher, s.id.as_bytes());
            put(&mut hasher, s.feature.as_bytes());
            put(&mut hasher, s.expected.as_str().as_bytes());
            put_len(&mut hasher, s.causes.len());
            for cause in &s.causes {
                put(&mut hasher, cause.as_str().as_bytes());
            }
            put(&mut hasher, s.evidence.as_str().as_bytes());
            let controls: BTreeSet<&str> = s.controls.iter().map(String::as_str).collect();
            put_len(&mut hasher, controls.len());
            for control in controls {
                put(&mut hasher, control.as_bytes());
            }
        }
        hasher.finalize().to_hex().to_string()
    }
}

fn put_len(hasher: &mut blake3::Hasher, n: usize) {
    hasher.update(&(n as u64).to_le_bytes());
}

fn put(hasher: &mut blake3::Hasher, bytes: &[u8]) {
    put_len(hasher, bytes.len());
    hasher.update(bytes);
}

const SCENARIO_KEYS: [&str; 7] = [
    "causes",
    "controls",
    "description",
    "evidence",
    "expected",
    "feature",
    "id",
];

/// Parse and structurally validate `scenarios.toml`.
pub(super) fn parse(text: &str) -> Result<Catalog, String> {
    let doc: Table = text
        .parse()
        .map_err(|e| format!("scenarios.toml: invalid TOML: {e}"))?;
    let keys: Vec<&str> = doc.keys().map(String::as_str).collect();
    if keys != ["scenario", "schema_version"] {
        return Err(format!("scenarios.toml: top-level keys {keys:?}"));
    }
    match doc.get("schema_version") {
        Some(Value::Integer(1)) => {}
        other => return Err(format!("scenarios.toml: schema_version {other:?}, want 1")),
    }
    let Some(Value::Array(rows)) = doc.get("scenario") else {
        return Err("scenarios.toml: scenario must be an array of tables".into());
    };
    if rows.is_empty() {
        return Err("scenarios.toml: no scenarios".into());
    }
    let mut scenarios = Vec::with_capacity(rows.len());
    let mut by_id = BTreeMap::new();
    for (index, row) in rows.iter().enumerate() {
        let Value::Table(row) = row else {
            return Err(format!("scenario #{index}: not a table"));
        };
        let scenario = parse_row(index, row)?;
        if by_id.insert(scenario.id.clone(), scenarios.len()).is_some() {
            return Err(format!("scenario {}: duplicate id", scenario.id));
        }
        scenarios.push(scenario);
    }
    let catalog = Catalog { scenarios, by_id };
    check_controls(&catalog)?;
    Ok(catalog)
}

fn parse_row(index: usize, row: &Table) -> Result<Scenario, String> {
    let id = text(row, "id").map_err(|e| format!("scenario #{index}: {e}"))?;
    let at = |e: String| format!("scenario {id}: {e}");
    let keys: Vec<&str> = row.keys().map(String::as_str).collect();
    if keys != SCENARIO_KEYS {
        return Err(at(format!("keys {keys:?}, want {SCENARIO_KEYS:?}")));
    }
    if !is_slug(&id) {
        return Err(at("id must be lowercase ASCII letters, digits and _".into()));
    }
    let feature = text(row, "feature").map_err(at)?;
    if !is_slug(&feature) {
        return Err(at(format!("feature {feature:?} is not a slug")));
    }
    let description = text(row, "description").map_err(at)?;
    let expected_text = text(row, "expected").map_err(at)?;
    let expected = Expected::parse(&expected_text)
        .ok_or_else(|| at(format!("unknown expected verdict {expected_text:?}")))?;
    let evidence_text = text(row, "evidence").map_err(at)?;
    let evidence = Evidence::parse(&evidence_text)
        .ok_or_else(|| at(format!("unknown evidence {evidence_text:?}")))?;
    if evidence != Evidence::for_expected(expected) {
        return Err(at(format!(
            "inconsistent evidence {evidence_text:?} for {expected_text}"
        )));
    }
    let cause_names = texts(row, "causes").map_err(at)?;
    let mut causes = Vec::with_capacity(cause_names.len());
    for name in &cause_names {
        let cause = UnknownCause::ALL
            .iter()
            .copied()
            .find(|c| c.as_str() == name)
            .ok_or_else(|| at(format!("foreign cause {name:?}")))?;
        if causes.contains(&cause) {
            return Err(at(format!("duplicate cause {name:?}")));
        }
        causes.push(cause);
    }
    causes.sort();
    match (expected, causes.is_empty()) {
        (Expected::Unknown, true) => return Err(at("Unknown requires its exact causes".into())),
        (Expected::EstablishedUnderModel | Expected::StaticCandidate, false) => {
            return Err(at(format!("{expected_text} must have no causes")));
        }
        _ => {}
    }
    let controls = texts(row, "controls").map_err(at)?;
    Ok(Scenario {
        id,
        feature,
        description,
        expected,
        causes,
        evidence,
        controls,
    })
}

/// Every control names another existing scenario, once, and pairs the outcome
/// with its opposite: positives with a negative, negatives with a positive and
/// unknowns with one of each.
fn check_controls(catalog: &Catalog) -> Result<(), String> {
    for s in &catalog.scenarios {
        let at = |e: String| format!("scenario {}: {e}", s.id);
        if s.controls.is_empty() {
            return Err(at("controls must not be empty".into()));
        }
        let mut seen = BTreeSet::new();
        let mut kinds = BTreeSet::new();
        for control in &s.controls {
            if !seen.insert(control.as_str()) {
                return Err(at(format!("duplicate control {control:?}")));
            }
            if *control == s.id {
                return Err(at("a scenario cannot control itself".into()));
            }
            let other = catalog
                .get(control)
                .ok_or_else(|| at(format!("invalid control {control:?}")))?;
            kinds.insert(other.expected);
        }
        let needed: &[Expected] = match s.expected {
            Expected::EstablishedUnderModel => &[Expected::StaticCandidate],
            Expected::StaticCandidate => &[Expected::EstablishedUnderModel],
            Expected::Unknown => &[Expected::EstablishedUnderModel, Expected::StaticCandidate],
        };
        for need in needed {
            if !kinds.contains(need) {
                return Err(at(format!(
                    "unpaired controls: no {} control",
                    need.as_str()
                )));
            }
        }
    }
    Ok(())
}

fn is_slug(text: &str) -> bool {
    !text.is_empty()
        && text
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

/// A required, nonempty string field.
pub(super) fn text(row: &Table, key: &str) -> Result<String, String> {
    match row.get(key) {
        Some(Value::String(s)) if !s.trim().is_empty() => Ok(s.clone()),
        Some(Value::String(_)) => Err(format!("{key} must not be empty")),
        Some(other) => Err(format!(
            "{key} must be a string, found {}",
            other.type_str()
        )),
        None => Err(format!("missing {key}")),
    }
}

/// A required array of nonempty strings (the array itself may be empty).
fn texts(row: &Table, key: &str) -> Result<Vec<String>, String> {
    let Some(value) = row.get(key) else {
        return Err(format!("missing {key}"));
    };
    let Value::Array(items) = value else {
        return Err(format!(
            "{key} must be an array, found {}",
            value.type_str()
        ));
    };
    items
        .iter()
        .map(|item| match item {
            Value::String(s) if !s.trim().is_empty() => Ok(s.clone()),
            _ => Err(format!("{key} must hold nonempty strings")),
        })
        .collect()
}
