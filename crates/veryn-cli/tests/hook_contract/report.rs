use super::events::Reason;
use serde::Deserialize;
use serde_json::Value;
use std::collections::BTreeSet;
use veryn_core::id::{ContentDigest, RepoPath};

// Read only the cold wire fields used for identity, relevance and coverage.
#[derive(Deserialize)]
struct Report {
    schema: String,
    analyzer: Analyzer,
    inputs: Inputs,
    obligations: Vec<Obligation>,
    functions: Vec<Function>,
    coverage: Inventory,
    unknowns: Vec<Unknown>,
}

#[derive(Deserialize)]
struct Analyzer {
    name: String,
    ir_version: u32,
}

#[derive(Deserialize)]
struct Inputs {
    snapshot: Option<String>,
    parser_ir_version: u32,
}

#[derive(Deserialize, PartialEq, Eq, PartialOrd, Ord)]
struct Key {
    repo_path: String,
    qualified_symbol: String,
    disambiguator: u32,
}

#[derive(Deserialize)]
struct Function {
    key: Key,
    coverage: String,
}

#[derive(Deserialize)]
struct Inventory {
    files: Vec<String>,
    skipped_files: Vec<Skip>,
    excluded_dirs: Vec<String>,
    unknown_functions: Vec<Key>,
    unmodeled_sinks: Vec<Sink>,
}

#[derive(Deserialize)]
struct Skip {
    path: String,
    #[serde(rename = "reason")]
    _reason: String,
}

#[derive(Deserialize)]
struct Sink {
    site: SinkSite,
    at: String,
}

#[derive(Deserialize)]
struct SinkSite {
    function: Key,
}

#[derive(Deserialize)]
struct Unknown {
    path: String,
    cause: String,
    function: Option<Key>,
    at: Option<String>,
}

#[derive(Deserialize)]
struct Obligation {
    slice_root: Key,
    site: Site,
    state: State,
}

#[derive(Deserialize)]
struct Site {
    at: String,
}

#[derive(Deserialize)]
enum State {
    Resolved(String),
    Unknown(Vec<String>),
}

// Derived struct readers also accept positional arrays. Check only consumed
// records here; the typed read of the original bytes rejects duplicate fields.
fn object_records(bytes: &[u8]) -> Result<(), Reason> {
    let root: Value = serde_json::from_slice(bytes).map_err(|_| Reason::Malformed)?;
    let coverage = &root["coverage"];
    if !root.is_object()
        || !root["analyzer"].is_object()
        || !root["inputs"].is_object()
        || !coverage.is_object()
    {
        return Err(Reason::Malformed);
    }
    for (rows, nested) in [
        (&root["functions"], &["/key"][..]),
        (&root["obligations"], &["/slice_root", "/site", "/state"]),
        (&coverage["skipped_files"], &[]),
        (&coverage["unknown_functions"], &[]),
        (&coverage["unmodeled_sinks"], &["/site", "/site/function"]),
    ] {
        for row in rows.as_array().ok_or(Reason::Malformed)? {
            if !row.is_object()
                || !nested
                    .iter()
                    .all(|p| row.pointer(p).is_some_and(Value::is_object))
            {
                return Err(Reason::Malformed);
            }
        }
    }
    for row in root["unknowns"].as_array().ok_or(Reason::Malformed)? {
        if !row.is_object() || !(row["function"].is_null() || row["function"].is_object()) {
            return Err(Reason::Malformed);
        }
    }
    Ok(())
}

fn position(at: &str, path: &str) -> Result<(u32, u32), Reason> {
    let (prefix, column) = at.rsplit_once(':').ok_or(Reason::Malformed)?;
    let (file, line) = prefix.rsplit_once(':').ok_or(Reason::Malformed)?;
    let coordinate = |s: &str| {
        s.parse::<u32>()
            .ok()
            .filter(|n| *n > 0 && n.to_string() == s)
            .ok_or(Reason::Malformed)
    };
    if file != path {
        return Err(Reason::Malformed);
    }
    Ok((coordinate(line)?, coordinate(column)?))
}

#[derive(Default)]
struct Count {
    total: usize,
    first: Option<(u32, u32)>,
}

impl Count {
    fn add(&mut self, pos: (u32, u32)) {
        self.total += 1;
        self.first = Some(self.first.map_or(pos, |first| first.min(pos)));
    }

    fn render(&self) -> String {
        match self.first {
            Some((line, column)) => format!("{}@{line}:{column}", self.total),
            None => "0".to_owned(),
        }
    }
}

pub fn brief(
    bytes: &[u8],
    snapshot: ContentDigest,
    path: &RepoPath,
) -> Result<Option<Vec<u8>>, Reason> {
    let report: Report = serde_json::from_slice(bytes).map_err(|e| {
        if e.is_data() || e.is_eof() {
            Reason::Incomplete
        } else {
            Reason::Malformed
        }
    })?;
    object_records(bytes)?;
    if report.schema != "veryn.analysis/0" || report.analyzer.name != "veryn-cold" {
        return Err(Reason::Schema);
    }
    if report.analyzer.ir_version != report.inputs.parser_ir_version {
        return Err(Reason::Malformed);
    }
    let identity = report.inputs.snapshot.ok_or(Reason::MissingIdentity)?;
    if identity
        .parse::<ContentDigest>()
        .map_err(|_| Reason::MissingIdentity)?
        != snapshot
    {
        return Err(Reason::Stale);
    }
    let path = path.as_str();
    let inventory = report.coverage;
    if inventory.skipped_files.iter().any(|s| s.path == path)
        || inventory.excluded_dirs.iter().any(|dir| {
            path.strip_prefix(dir)
                .is_some_and(|suffix| suffix.starts_with('/'))
        })
    {
        return Err(Reason::Skipped);
    }
    if !inventory.files.iter().any(|p| p == path) {
        return Err(Reason::Unlisted);
    }
    // Validate against the entire inventory before deciding which rows are local.
    let mut files = BTreeSet::new();
    for file in &inventory.files {
        if RepoPath::new(file).is_err() || !files.insert(file) {
            return Err(Reason::Malformed);
        }
    }
    let mut functions = BTreeSet::new();
    let mut declared = false;
    let mut partial = false;
    for f in &report.functions {
        if !files.contains(&f.key.repo_path)
            || f.key.qualified_symbol.is_empty()
            || !functions.insert(&f.key)
            || !matches!(f.coverage.as_str(), "Complete" | "Partial" | "Unknown")
        {
            return Err(Reason::Malformed);
        }
        if f.key.repo_path == path {
            declared = true;
            partial |= f.coverage != "Complete";
        }
    }
    partial |= !declared;
    let check_owner = |key: &Key| {
        functions
            .contains(key)
            .then_some(())
            .ok_or(Reason::Incomplete)
    };
    for key in &inventory.unknown_functions {
        check_owner(key)?;
        partial |= key.repo_path == path;
    }
    for sink in inventory.unmodeled_sinks {
        check_owner(&sink.site.function)?;
        let file = &sink.site.function.repo_path;
        position(&sink.at, file)?;
        partial |= file == path;
    }
    for unknown in report.unknowns {
        if !files.contains(&unknown.path) || unknown.cause.trim().is_empty() {
            return Err(Reason::Malformed);
        }
        if let Some(key) = unknown.function {
            check_owner(&key)?;
            if key.repo_path != unknown.path {
                return Err(Reason::Malformed);
            }
        }
        if let Some(at) = unknown.at {
            position(&at, &unknown.path)?;
        }
        partial |= unknown.path == path;
    }

    let (mut established, mut candidates, mut unknown) =
        (Count::default(), Count::default(), Count::default());
    for obligation in report.obligations {
        check_owner(&obligation.slice_root)?;
        let file = &obligation.slice_root.repo_path;
        let pos = position(&obligation.site.at, file)?;
        let count = match obligation.state {
            State::Resolved(class) if class == "EstablishedUnderModel" => &mut established,
            State::Resolved(class) if class == "StaticCandidate" => &mut candidates,
            State::Unknown(causes)
                if !causes.is_empty() && causes.iter().all(|cause| !cause.trim().is_empty()) =>
            {
                &mut unknown
            }
            _ => return Err(Reason::Incomplete),
        };
        if file == path {
            count.add(pos);
        }
    }
    if established.total + candidates.total + unknown.total == 0 {
        return if partial {
            Err(Reason::InsufficientCoverage)
        } else {
            Ok(None)
        };
    }
    let coverage = if partial { "partial" } else { "complete" };
    let mut text = format!(
        "coverage={coverage} Unknown={} StaticCandidate={} EstablishedUnderModel={}",
        unknown.render(),
        candidates.render(),
        established.render()
    );
    // Drop the entire optional label rather than display a misleading path prefix.
    let label = serde_json::to_string(path).expect("a string is valid JSON");
    if text.len() + 1 + label.len() <= 400 {
        text.push(' ');
        text.push_str(&label);
    }
    Ok(Some(text.into_bytes()))
}
