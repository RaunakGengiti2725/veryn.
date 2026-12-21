//! Read-only views of a saved analysis. Presentation limits never change the report.
use crate::summary::{escape, is_hidden};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    ffi::OsString,
    fmt::Write as _,
    fs,
    io::{self, Write},
    path::Path,
    process::ExitCode,
};

pub const USAGE: &str = "usage: veryn receipts <report.json> [--max-groups <n>]\nusage: veryn explain <report.json> <obligation-id-or-prefix>\nusage: veryn witness <report.json> <obligation-id-or-prefix> [--format text|json]";

#[derive(Clone, Copy, Eq, PartialEq)]
enum WitnessFormat {
    Text,
    Json,
}

enum View<'a> {
    Groups(usize),
    Explain(&'a str),
    Witness { id: &'a str, format: WitnessFormat },
}

fn parse(args: &[OsString]) -> Option<(&Path, View<'_>)> {
    let [command, path, rest @ ..] = args else {
        return None;
    };
    if path.as_encoded_bytes().starts_with(b"-") {
        return None;
    }
    let view = match (command.to_str()?, rest) {
        ("receipts", []) => View::Groups(7),
        ("receipts", [flag, n]) if flag == "--max-groups" => {
            let limit = n.to_str()?.parse().ok()?;
            if !(1..=50).contains(&limit) {
                return None;
            }
            View::Groups(limit)
        }
        ("explain", [id]) if !id.as_encoded_bytes().starts_with(b"-") => {
            View::Explain(id.to_str()?)
        }
        ("witness", [id]) if !id.as_encoded_bytes().starts_with(b"-") => View::Witness {
            id: id.to_str()?,
            format: WitnessFormat::Text,
        },
        ("witness", [id, flag, fmt])
            if !id.as_encoded_bytes().starts_with(b"-") && flag == "--format" =>
        {
            let format = match fmt.to_str()? {
                "text" => WitnessFormat::Text,
                "json" => WitnessFormat::Json,
                _ => return None,
            };
            View::Witness {
                id: id.to_str()?,
                format,
            }
        }
        ("witness", [id, flag]) if !id.as_encoded_bytes().starts_with(b"-") => {
            let format = match flag.to_str()? {
                "--format=text" => WitnessFormat::Text,
                "--format=json" => WitnessFormat::Json,
                _ => return None,
            };
            View::Witness {
                id: id.to_str()?,
                format,
            }
        }
        _ => return None,
    };
    Some((Path::new(path), view))
}

pub fn main(args: &[OsString]) -> ExitCode {
    let Some((path, view)) = parse(args) else {
        eprintln!("{USAGE}");
        return ExitCode::from(64);
    };
    let result = fs::read(path)
        .map_err(|e| format!("cannot read {}: {e}", path.display()))
        .and_then(|bytes| {
            serde_json::from_slice(&bytes)
                .map_err(|e| format!("{}: invalid report: {e}", path.display()))
        })
        .and_then(|doc| render(&doc, path, view))
        .and_then(|text| {
            io::stdout()
                .lock()
                .write_all(text.as_bytes())
                .map_err(|e| e.to_string())
        });
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            crate::summary::print_error(escape(&error));
            ExitCode::from(2)
        }
    }
}

fn invalid(field: &str) -> String {
    format!("report is missing or has an invalid {field}")
}

fn text<'a>(value: &'a Value, field: &str) -> Result<&'a str, String> {
    value.as_str().ok_or_else(|| invalid(field))
}

fn array<'a>(value: &'a Value, field: &str) -> Result<&'a [Value], String> {
    value
        .as_array()
        .map(Vec::as_slice)
        .ok_or_else(|| invalid(field))
}

// Rank is separate from the label: group size breaks ties between Unknown causes.
#[derive(Clone, Copy, Eq, Ord, PartialEq, PartialOrd)]
enum Rank {
    Unrecognized,
    Regression,
    Violation,
    Conflict,
    Candidate,
    Unknown,
    Unresolved,
    Established,
    Bounded,
}

const CAUSE_MEANINGS: [(&str, &str); 20] = [
    ("BudgetExceeded", "A count-based work limit ran out."),
    (
        "ContextUnsupported",
        "The rule needs a context predicate the analyzer does not support.",
    ),
    (
        "DepthCap",
        "The byte scan or semantic nesting exceeded a depth limit.",
    ),
    (
        "DynamicCall",
        "A dynamic or computed call reaches the principal or a resource.",
    ),
    (
        "FrontendPanic",
        "The language frontend panicked while processing the file.",
    ),
    (
        "GuardActionMismatch",
        "A guard call carries a literal action that differs from the obligation's action.",
    ),
    (
        "InterproceduralNotSupported",
        "The sink lies outside the entrypoint and requires unsupported cross-function analysis.",
    ),
    (
        "JoinApproximation",
        "Joining paths lost a fact without identifying a path where it is definitely missing.",
    ),
    (
        "MayMutation",
        "A call not modeled as pure may change a guarded value.",
    ),
    (
        "OpaqueCall",
        "A call whose behavior is opaque reaches the principal or a resource.",
    ),
    ("ParseError", "Parsing produced diagnostics or failed."),
    (
        "PromiseChain",
        "A promise chain goes beyond direct await handling.",
    ),
    (
        "SkippedFile",
        "The obligation involves a file skipped during capture.",
    ),
    (
        "Timeout",
        "A deep analysis job exceeded its wall-clock limit.",
    ),
    (
        "UnboundResource",
        "The analyzer could not bind the sink's resource to a value.",
    ),
    (
        "UnmodeledDecorator",
        "The policy does not model an entrypoint decorator.",
    ),
    ("UnresolvedSql", "The SQL text is not a literal."),
    (
        "UnsupportedConstruct",
        "A construct that lowering cannot handle reaches the obligation.",
    ),
    (
        "UnsupportedResolution",
        "The resolver cannot resolve the module within the snapshot.",
    ),
    (
        "UnsupportedSql",
        "The SQL extractor does not support the statement.",
    ),
];

fn cause_meaning(name: &str) -> &'static str {
    CAUSE_MEANINGS
        .binary_search_by_key(&name, |(cause, _)| *cause)
        .map_or("(unrecognized cause; no meaning recorded)", |i| {
            CAUSE_MEANINGS[i].1
        })
}

fn state(value: &Value) -> (Rank, String, Vec<&str>) {
    let other = || (Rank::Unrecognized, "Unrecognized".to_owned(), Vec::new());
    if value == "Unresolved" {
        return (Rank::Unresolved, "Unresolved".into(), Vec::new());
    }
    if value.as_object().is_none_or(|obj| obj.len() != 1) {
        return other();
    }
    if let Some(class) = value["Resolved"].as_str() {
        let rank = match class {
            "ReproducedRegression" => Rank::Regression,
            "ReproducedViolation" => Rank::Violation,
            "StaticCandidate" => Rank::Candidate,
            "EstablishedUnderModel" => Rank::Established,
            "BoundedCheckCompleted" => Rank::Bounded,
            _ => return other(),
        };
        return (rank, format!("Resolved:{class}"), Vec::new());
    }
    if let Some(causes) = value["Unknown"].as_array() {
        let Some(names) = causes.iter().map(Value::as_str).collect::<Option<Vec<_>>>() else {
            return other();
        };
        let label = format!("Unknown:{}", names.join("+"));
        return (Rank::Unknown, label, names);
    }
    if value["Conflict"]
        .as_array()
        .is_some_and(|ids| ids.iter().all(Value::is_string))
    {
        return (Rank::Conflict, "Conflict".into(), Vec::new());
    }
    other()
}

#[derive(Eq, Ord, PartialEq, PartialOrd)]
struct Key<'a> {
    rank: Rank,
    label: String,
    action: &'a str,
    callee: Option<&'a str>,
}

#[derive(Eq, Ord, PartialEq, PartialOrd)]
struct Example<'a> {
    at: &'a str,
    id: &'a str,
    symbol: &'a str,
}

#[derive(Default)]
struct Group<'a> {
    causes: Vec<&'a str>,
    examples: Vec<Example<'a>>,
}

fn render(doc: &Value, path: &Path, view: View<'_>) -> Result<String, String> {
    let schema = &doc["schema"];
    if schema != "veryn.analysis/0" {
        let name = schema
            .as_str()
            .map_or_else(|| schema.to_string(), str::to_owned);
        return Err(format!(
            "{}: unsupported report schema {name}",
            path.display()
        ));
    }
    let rows = array(&doc["obligations"], "obligations")?;
    let coverage = doc["coverage"]
        .as_object()
        .ok_or_else(|| invalid("coverage"))?;
    let count = |name: &str| {
        coverage
            .get(name)
            .and_then(Value::as_array)
            .map(Vec::len)
            .ok_or_else(|| invalid(&format!("coverage.{name}")))
    };
    let skipped = count("skipped_files")?;
    let sinks = count("unmodeled_sinks")?;
    let functions = count("unknown_functions")?;
    let incomplete = array(&doc["functions"], "functions")?
        .iter()
        .filter(|function| function["coverage"] != "Complete")
        .count();
    let sites = array(&doc["unknowns"], "unknowns")?.len();
    let mut groups = BTreeMap::<Key, Group>::new();
    for row in rows {
        let (rank, label, causes) = state(&row["state"]);
        let site = &row["site"];
        let key = Key {
            rank,
            label,
            action: text(
                &row["stable_requirement"]["action"],
                "stable_requirement.action",
            )?,
            callee: match &site["callee_hint"] {
                Value::Null => None,
                hint => Some(text(hint, "site.callee_hint")?),
            },
        };
        let group = groups.entry(key).or_default();
        group.causes.extend(causes);
        group.examples.push(Example {
            at: text(&site["at"], "site.at")?,
            id: text(&row["id"], "id")?,
            symbol: text(
                &row["slice_root"]["qualified_symbol"],
                "slice_root.qualified_symbol",
            )?,
        });
    }
    let limit = match view {
        View::Explain(id) => return explain(rows, id),
        View::Witness { id, format } => return witness(rows, path, id, format),
        View::Groups(n) => n,
    };
    let mut sorted: Vec<_> = groups.into_iter().collect();
    sorted.sort_by(|(a, left), (b, right)| {
        a.rank
            .cmp(&b.rank)
            .then_with(|| right.examples.len().cmp(&left.examples.len()))
            .then_with(|| a.cmp(b))
    });
    let mut out = String::new();
    let group_count = sorted.len();
    let (shown, hidden) = sorted.split_at_mut(limit.min(group_count));
    for (index, (key, group)) in shown.iter_mut().enumerate() {
        writeln!(
            out,
            "{}. {} · {} · {} · {} obligation(s)",
            index + 1,
            escape(&key.label),
            escape(key.action),
            escape(key.callee.unwrap_or("(no callee)")),
            group.examples.len()
        )
        .unwrap();
        group.examples.sort_unstable();
        for example in group.examples.iter().take(3) {
            writeln!(
                out,
                "  {} in {}",
                escape(example.at),
                escape(example.symbol)
            )
            .unwrap();
        }
    }
    if !hidden.is_empty() {
        let total: usize = hidden.iter().map(|(_, group)| group.examples.len()).sum();
        let open: usize = hidden
            .iter()
            .filter(|(key, _)| key.rank < Rank::Established)
            .map(|(_, group)| group.examples.len())
            .sum();
        writeln!(out, "+ {} more group(s) with {total} obligation(s), {open} of them not passing; rerun with --max-groups {group_count} or read the JSON report", hidden.len()).unwrap();
    }
    let mut shown_causes = BTreeSet::new();
    for (key, group) in shown.iter() {
        if key.rank == Rank::Unknown {
            shown_causes.extend(group.causes.iter().copied());
        }
    }
    if !shown_causes.is_empty() {
        out.push_str("unknown causes in the groups above:\n");
        for cause in shown_causes {
            writeln!(out, "  {}: {}", escape(cause), cause_meaning(cause)).unwrap();
        }
    }
    if skipped + sinks + functions + incomplete + sites == 0 {
        out.push_str("coverage: no recorded gaps\n");
    } else {
        writeln!(out, "coverage: {skipped} skipped file(s), {sinks} unmodeled sink(s), {functions} unknown function(s), {incomplete} function(s) not complete, {sites} unknown site(s)").unwrap();
    }
    writeln!(
        out,
        "All {} obligations are in the JSON report.",
        rows.len()
    )
    .unwrap();
    Ok(out)
}

fn lookup_obligation<'a>(rows: &'a [Value], query: &str) -> Result<&'a Value, String> {
    let exact = rows.iter().any(|row| row["id"] == query);
    let valid = query
        .strip_prefix("b3:")
        .is_some_and(|s| s.chars().count() >= 8);
    let mut matches: Vec<_> = rows
        .iter()
        .filter(|row| {
            let id = row["id"].as_str().unwrap();
            if exact {
                id == query
            } else {
                id.starts_with(query)
            }
        })
        .collect();
    if matches.len() != 1 || !(exact || valid) {
        let reason = if !(exact || valid) {
            "use at least eight characters after b3:"
        } else if matches.is_empty() {
            "no matching obligation"
        } else {
            "ambiguous obligation prefix"
        };
        if matches.is_empty() {
            matches.extend(rows);
        }
        let mut ids: Vec<_> = matches
            .iter()
            .map(|row| row["id"].as_str().unwrap())
            .collect();
        ids.sort_unstable();
        ids.truncate(10);
        return Err(format!("{reason}; candidate ids: {}", ids.join(", ")));
    }
    Ok(matches[0])
}

fn explain(rows: &[Value], query: &str) -> Result<String, String> {
    let row = lookup_obligation(rows, query)?;
    let (rank, label, causes) = state(&row["state"]);
    let mut out = format!(
        "id: {}\nstate: {}\n",
        escape(row["id"].as_str().unwrap()),
        escape(&label)
    );
    if rank == Rank::Unknown {
        for cause in causes {
            writeln!(out, "cause: {}: {}", escape(cause), cause_meaning(cause)).unwrap();
        }
    }
    for name in ["requirement", "stable_requirement", "slice_root", "site"] {
        let value = row
            .get(name)
            .filter(|v| v.is_object())
            .ok_or_else(|| invalid(name))?;
        writeln!(out, "{name}: {}", inline_json(value)).unwrap();
    }
    for item in array(&row["evidence"], "evidence")? {
        writeln!(
            out,
            "evidence: {} class: {} checker: {}",
            escape(text(&item["id"], "evidence.id")?),
            escape(text(&item["class"], "evidence.class")?),
            escape(text(&item["checker"], "evidence.checker")?)
        )
        .unwrap();
    }
    writeln!(
        out,
        "taints: {}",
        inline_json(row.get("taints").ok_or_else(|| invalid("taints"))?)
    )
    .unwrap();
    fix_hint(&mut out, row, rank)?;
    Ok(out)
}

// JSON strings and object keys need four-digit escapes to stay decodable.
fn inline_json(value: &Value) -> String {
    let mut out = String::new();
    for ch in value.to_string().chars() {
        if is_hidden(ch) {
            write!(out, "\\u{:04x}", ch as u32).unwrap();
        } else {
            out.push(ch);
        }
    }
    out
}

fn shown(value: &str) -> String {
    let mut out = String::from("\"");
    for ch in value.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            ' '..='~' => out.push(ch),
            _ => {
                for unit in ch.encode_utf16(&mut [0; 2]) {
                    write!(out, "\\u{unit:04x}").unwrap();
                }
            }
        }
    }
    out.push('"');
    out
}

fn fix_hint(out: &mut String, row: &Value, rank: Rank) -> Result<(), String> {
    let reason = match rank {
        Rank::Candidate | Rank::Regression | Rank::Violation => None,
        Rank::Established => Some("the state counts as passing for this display"),
        Rank::Bounded => {
            Some("the state counts as passing for this display only within its recorded bounds")
        }
        Rank::Unknown => {
            Some("the state is Unknown, which is not a pass; see the cause lines above")
        }
        Rank::Conflict => Some("the state is Conflict, which is not a pass"),
        Rank::Unresolved => Some("the state is Unresolved, which is not a pass"),
        Rank::Unrecognized => Some("the state is unrecognized, which is not a pass"),
    };
    if let Some(reason) = reason {
        writeln!(out, "fix hint: none; {reason}").unwrap();
        return Ok(());
    }
    out.push_str("fix hint: advisory, built only from fields in this report; rerun veryn analyze to decide\n");
    let requirement = &row["requirement"];
    let field = |key: &str, missing: &str| {
        requirement[key]
            .as_str()
            .or_else(|| row["stable_requirement"][key].as_str())
            .map(shown)
            .unwrap_or_else(|| missing.to_owned())
    };
    let predicate = field("pred", "(no predicate)");
    let action = field("action", "(no action)");
    let resource = requirement["resource"]
        .as_str()
        .map(shown)
        .unwrap_or_else(|| "(no resource)".into());
    let site = row["site"]["at"]
        .as_str()
        .map(shown)
        .unwrap_or_else(|| "(no site)".into());
    let mut seen = BTreeSet::new();
    let mut path = None;
    for item in array(&row["evidence"], "evidence")? {
        let id = text(&item["id"], "evidence.id")?;
        // Validate later witnesses too, even though only the first is displayed.
        let steps = path_steps(item, id)?;
        if path.is_none() {
            path = steps;
        }
        if item["near_misses"].is_null() {
            continue;
        }
        for miss in item["near_misses"]
            .as_array()
            .ok_or_else(|| bad_evidence(id, "near_misses"))?
        {
            let (at, callee, covers) = near_miss(miss, id)?;
            if seen.insert((at, callee, covers)) {
                let check = callee.map(shown).unwrap_or_else(|| "(unnamed)".into());
                writeln!(
                    out,
                    "  near miss: check {check} at {} covers {}, not {resource}",
                    shown(at),
                    shown(covers)
                )
                .unwrap();
            }
        }
    }
    if let Some(steps) = path {
        if steps.is_empty() {
            out.push_str("  path: entry to sink, no steps\n");
        }
        for (index, (at, note)) in steps.iter().enumerate() {
            writeln!(out, "  path {}: {} {}", index + 1, shown(at), shown(note)).unwrap();
        }
    } else {
        out.push_str("  path: none recorded\n");
    }
    let check = format!("add a check of {predicate} for {action} on {resource}");
    if seen.is_empty() {
        let symbol = row["slice_root"]["qualified_symbol"]
            .as_str()
            .map(shown)
            .unwrap_or_else(|| "(no symbol)".into());
        writeln!(
            out,
            "  try: {check} that runs on every path from {symbol} to {site}"
        )
        .unwrap();
    } else {
        let which = if seen.len() == 1 {
            "that check"
        } else {
            "one of those checks"
        };
        writeln!(
            out,
            "  try: make {which} cover {resource}, or {check} before {site}"
        )
        .unwrap();
    }
    Ok(())
}

fn bad_evidence(ev_id: &str, field: &str) -> String {
    format!("evidence {ev_id} has invalid {field}")
}

type PathSteps<'a> = Vec<(&'a str, &'a str)>;

fn path_steps<'a>(item: &'a Value, id: &str) -> Result<Option<PathSteps<'a>>, String> {
    let witness = &item["path_witness"];
    if witness.is_null() {
        return Ok(None);
    }
    if !witness.is_object() {
        return Err(bad_evidence(id, "path_witness"));
    }
    let steps = witness["steps"]
        .as_array()
        .ok_or_else(|| bad_evidence(id, "path_witness.steps"))?;
    let mut path = Vec::new();
    for step in steps {
        if !step.is_object() {
            return Err(bad_evidence(id, "path_witness.steps"));
        }
        let at = step["at"]
            .as_str()
            .ok_or_else(|| bad_evidence(id, "path_witness.steps.at"))?;
        let note = step["note"]
            .as_str()
            .ok_or_else(|| bad_evidence(id, "path_witness.steps.note"))?;
        path.push((at, note));
    }
    Ok(Some(path))
}

fn near_miss<'a>(miss: &'a Value, id: &str) -> Result<(&'a str, Option<&'a str>, &'a str), String> {
    if !miss.is_object() {
        return Err(bad_evidence(id, "near_misses"));
    }
    let at = miss["at"]
        .as_str()
        .ok_or_else(|| bad_evidence(id, "near_misses.at"))?;
    let covers = miss["covers"]
        .as_str()
        .ok_or_else(|| bad_evidence(id, "near_misses.covers"))?;
    let callee = match miss.get("guard") {
        None => None,
        Some(Value::Object(guard)) => guard.get("callee_hint").and_then(Value::as_str),
        Some(_) => return Err(bad_evidence(id, "near_misses.guard")),
    };
    Ok((at, callee, covers))
}

fn witness(
    rows: &[Value],
    path: &Path,
    query: &str,
    format: WitnessFormat,
) -> Result<String, String> {
    let row = lookup_obligation(rows, query)?;
    let obligation_id = row["id"].as_str().unwrap();
    let evidence = array(&row["evidence"], "evidence")?;
    let mut out = format!(
        "id: {}\nstate: {}\n",
        escape(obligation_id),
        escape(&state(&row["state"]).1)
    );
    if evidence.is_empty() {
        out.push_str("evidence: none recorded\n");
    } else {
        for item in evidence {
            let obj = item.as_object().ok_or_else(|| invalid("evidence item"))?;
            let ev_id = text(obj.get("id").unwrap_or(&Value::Null), "evidence.id")?;
            let ev_class = text(obj.get("class").unwrap_or(&Value::Null), "evidence.class")?;
            let ev_checker = text(
                obj.get("checker").unwrap_or(&Value::Null),
                "evidence.checker",
            )?;
            writeln!(
                out,
                "evidence: {} class: {} checker: {}",
                escape(ev_id),
                escape(ev_class),
                escape(ev_checker)
            )
            .unwrap();

            out.push_str("path witness:\n");
            match path_steps(item, ev_id)? {
                None => out.push_str("  none recorded\n"),
                Some(steps) if steps.is_empty() => out.push_str("  (entry to sink, no steps)\n"),
                Some(steps) => {
                    for (index, (at, note)) in steps.iter().enumerate() {
                        writeln!(out, "  {}. {} {}", index + 1, escape(at), escape(note)).unwrap();
                    }
                }
            }

            out.push_str("fact origins:\n");
            match obj.get("fact_origins") {
                None => out.push_str("  none recorded\n"),
                Some(Value::Array(origins)) => {
                    if origins.is_empty() {
                        out.push_str("  none recorded\n");
                    } else {
                        for origin in origins {
                            let origin_obj = origin
                                .as_object()
                                .ok_or_else(|| bad_evidence(ev_id, "fact_origins"))?;
                            let at = origin_obj
                                .get("at")
                                .and_then(Value::as_str)
                                .ok_or_else(|| bad_evidence(ev_id, "fact_origins.at"))?;
                            let fact = origin_obj
                                .get("fact")
                                .and_then(Value::as_str)
                                .ok_or_else(|| bad_evidence(ev_id, "fact_origins.fact"))?;
                            if let Some(site) = origin_obj.get("site")
                                && !site.is_object()
                            {
                                return Err(bad_evidence(ev_id, "fact_origins.site"));
                            }
                            writeln!(out, "  {} {}", escape(at), escape(fact)).unwrap();
                        }
                    }
                }
                Some(_) => return Err(bad_evidence(ev_id, "fact_origins")),
            }

            out.push_str("near misses:\n");
            match obj.get("near_misses") {
                None => out.push_str("  none recorded\n"),
                Some(Value::Array(misses)) => {
                    if misses.is_empty() {
                        out.push_str("  none recorded\n");
                    } else {
                        for miss in misses {
                            let (at, callee, covers) = near_miss(miss, ev_id)?;
                            if let Some(callee) = callee {
                                writeln!(
                                    out,
                                    "  {} covers {} ({})",
                                    escape(at),
                                    escape(covers),
                                    escape(callee)
                                )
                                .unwrap();
                            } else {
                                writeln!(out, "  {} covers {}", escape(at), escape(covers))
                                    .unwrap();
                            }
                        }
                    }
                }
                Some(_) => return Err(bad_evidence(ev_id, "near_misses")),
            }

            out.push_str("unknown causes:\n");
            let causes = match obj.get("unknown_causes") {
                None => Vec::new(),
                Some(Value::Array(items)) => items
                    .iter()
                    .map(|c| {
                        c.as_str()
                            .ok_or_else(|| bad_evidence(ev_id, "unknown_causes"))
                    })
                    .collect::<Result<Vec<_>, _>>()?,
                Some(_) => return Err(bad_evidence(ev_id, "unknown_causes")),
            };
            if ev_class == "Unknown" && causes.is_empty() {
                return Err(format!(
                    "evidence {ev_id} has class Unknown with empty unknown_causes"
                ));
            }
            if causes.is_empty() {
                out.push_str("  none recorded\n");
            } else {
                for cause in causes {
                    writeln!(out, "  {}", escape(cause)).unwrap();
                }
            }

            out.push_str("reproduction:\n");
            let extent = match obj.get("witness_extent") {
                None | Some(Value::Null) => None,
                Some(val @ Value::Object(map)) => {
                    if !map.values().all(Value::is_u64) {
                        return Err(bad_evidence(ev_id, "witness_extent"));
                    }
                    Some(val)
                }
                Some(_) => return Err(bad_evidence(ev_id, "witness_extent")),
            };
            let trace_len = match obj.get("witness_trace") {
                None | Some(Value::Null) => None,
                Some(Value::Array(entries)) => Some(entries.len()),
                Some(_) => return Err(bad_evidence(ev_id, "witness_trace")),
            };
            if extent.is_none() && trace_len.is_none() {
                out.push_str("  none recorded\n");
            } else {
                if let Some(ext) = extent {
                    writeln!(out, "  witness_extent: {}", inline_json(ext)).unwrap();
                }
                if let Some(n) = trace_len {
                    writeln!(out, "  witness_trace: {n} entry(s)").unwrap();
                }
            }
        }
    }

    let source_note = format!(
        "{} (a report file; it is not checked against the current tree)",
        path.display()
    );
    match format {
        WitnessFormat::Text => {
            writeln!(out, "source: {}", escape(&source_note)).unwrap();
            Ok(out)
        }
        WitnessFormat::Json => {
            let payload = serde_json::json!({
                "obligation": obligation_id,
                "state": row["state"].clone(),
                "evidence": evidence.to_vec(),
                "source_note": source_note,
            });
            let mut json = serde_json::to_string_pretty(&payload).map_err(|e| e.to_string())?;
            json.push('\n');
            Ok(json)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cause_meanings_match_report_format_doc_and_enum() {
        let doc = fs::read_to_string(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../docs/report-format.md"
        ))
        .unwrap();
        let section = doc
            .split_once("\n## Unknown causes\n")
            .expect("missing ## Unknown causes section")
            .1;
        let section = section.split("\n## ").next().unwrap();
        let parsed: Vec<(&str, &str)> = section
            .lines()
            .filter_map(|line| {
                let rest = line.strip_prefix("| `")?;
                let (name, rest) = rest.split_once("` |")?;
                let meaning = rest.strip_suffix('|')?.trim();
                Some((name, meaning))
            })
            .collect();
        assert_eq!(parsed.len(), 20);
        assert_eq!(parsed.as_slice(), CAUSE_MEANINGS.as_slice());

        let mut enum_names: Vec<&str> = veryn_core::evidence::UnknownCause::ALL
            .iter()
            .map(|c| c.as_str())
            .collect();
        enum_names.sort_unstable();
        let table_names: Vec<&str> = CAUSE_MEANINGS.iter().map(|(name, _)| *name).collect();
        assert_eq!(table_names, enum_names);

        for (name, meaning) in CAUSE_MEANINGS {
            assert_eq!(cause_meaning(name), meaning);
        }
        assert_eq!(
            cause_meaning("FutureCause"),
            "(unrecognized cause; no meaning recorded)"
        );
    }
}
