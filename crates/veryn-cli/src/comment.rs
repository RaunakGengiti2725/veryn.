//! `veryn comment <diff.json> [--out <path>]`: deterministic Markdown PR-comment
//! renderer for a `veryn.diff/0` document.

use serde_json::Value;
use std::{
    cmp::Reverse,
    collections::BTreeMap,
    ffi::OsString,
    fs,
    io::{self, Write},
    path::Path,
    process::ExitCode,
};

pub const USAGE: &str = "usage: veryn comment <diff.json> [--out <path>] [--map-url <url>]";

const SCHEMA: &str = "veryn.diff/0";
const MARKER: &str = "<!-- veryn-comment v1 -->";
const MARKER_BROKEN: &str = "<! -- veryn-comment v1 -->";
const CLEAN_SENTENCE: &str =
    "no lost protections and no new unknowns between these two cold analyses";
const POLICY_CHANGED_SENTENCE: &str =
    "policy changed: base and head were analyzed under different policies";
const EUM: &str = "EstablishedUnderModel";
const MAX_BYTES: usize = 60_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Class {
    Removed,
    Added,
    Lost,
    Gained,
    NewUnknown,
    Changed,
    Unchanged,
}

const CLASSES: [Class; 7] = [
    Class::Removed,
    Class::Added,
    Class::Lost,
    Class::Gained,
    Class::NewUnknown,
    Class::Changed,
    Class::Unchanged,
];

impl Class {
    fn parse(name: &str) -> Option<Self> {
        match name {
            "removed" => Some(Self::Removed),
            "added" => Some(Self::Added),
            "lost" => Some(Self::Lost),
            "gained" => Some(Self::Gained),
            "new_unknown" => Some(Self::NewUnknown),
            "changed" => Some(Self::Changed),
            "unchanged" => Some(Self::Unchanged),
            _ => None,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Removed => "removed",
            Self::Added => "added",
            Self::Lost => "lost",
            Self::Gained => "gained",
            Self::NewUnknown => "new_unknown",
            Self::Changed => "changed",
            Self::Unchanged => "unchanged",
        }
    }

    fn index(self) -> usize {
        match self {
            Self::Removed => 0,
            Self::Added => 1,
            Self::Lost => 2,
            Self::Gained => 3,
            Self::NewUnknown => 4,
            Self::Changed => 5,
            Self::Unchanged => 6,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct SliceDoc {
    repo_path: String,
    qualified_symbol: String,
    disambiguator: u32,
}

struct StateDoc {
    state: String,
    causes: Vec<String>,
    at: String,
    missing: Vec<String>,
    slice: Option<SliceDoc>,
}

impl StateDoc {
    fn established(&self) -> bool {
        self.state == EUM
    }

    fn unknown(&self) -> bool {
        self.state == "Unknown"
    }

    fn label(&self) -> String {
        if self.unknown() {
            format!("Unknown({})", self.causes.join(","))
        } else {
            self.state.clone()
        }
    }
}

/// Label for an entry whose sink the analysis could not match to a task.
pub(crate) const NO_REQUIREMENT: &str = "(no requirement recorded)";

struct RequirementDoc {
    pred: String,
    principal: Option<String>,
    action: String,
    resource: Option<String>,
}

struct EntryDoc {
    class: Class,
    id: String,
    callee_hint: String,
    /// None for a sink that the analysis could not match to a task.
    requirement: Option<RequirementDoc>,
    base: Option<StateDoc>,
    head: Option<StateDoc>,
}

impl EntryDoc {
    fn needs_attention(&self) -> bool {
        match self.class {
            Class::Removed | Class::Lost | Class::NewUnknown => true,
            Class::Added => !self.head.as_ref().is_some_and(StateDoc::established),
            Class::Changed => crate::diff::changed_candidate(
                self.base.as_ref().map(|s| s.state.as_str()),
                self.head.as_ref().map(|s| s.state.as_str()),
            ),
            Class::Gained | Class::Unchanged => false,
        }
    }

    fn unjudged(&self) -> bool {
        crate::diff::unjudged(
            self.base.as_ref().map(|s| s.state.as_str()),
            self.head.as_ref().map(|s| s.state.as_str()),
        )
    }

    fn site(&self) -> &str {
        self.head
            .as_ref()
            .or(self.base.as_ref())
            .map_or("?", |s| s.at.as_str())
    }
}

struct DiffDoc {
    comparison: String,
    comparable: bool,
    complete: bool,
    policy_changed: bool,
    policy_attention: bool,
    attention: u64,
    base_incomplete: Vec<String>,
    head_incomplete: Vec<String>,
    entries: Vec<EntryDoc>,
}

impl DiffDoc {
    fn clean(&self) -> bool {
        self.comparable
            && self.complete
            && !self.policy_attention
            && !self.policy_changed
            && self.attention == 0
            && !self.entries.iter().any(EntryDoc::needs_attention)
    }

    fn count(&self, class: Class) -> usize {
        self.entries.iter().filter(|e| e.class == class).count()
    }

    fn unjudged(&self) -> u64 {
        self.entries.iter().filter(|e| e.unjudged()).count() as u64
    }
}

const MAX_MAP_URL_BYTES: usize = 2_000;

struct Options<'a> {
    input: &'a Path,
    out: Option<&'a Path>,
    map_url: Option<&'a str>,
}

fn non_flag_path(arg: &OsString) -> Option<&Path> {
    (!arg.is_empty() && !arg.as_encoded_bytes().starts_with(b"-")).then(|| Path::new(arg))
}

fn map_url_ok(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("https://") else {
        return false;
    };
    !rest.is_empty()
        && url.len() <= MAX_MAP_URL_BYTES
        && rest.bytes().all(|b| {
            b.is_ascii_alphanumeric()
                || matches!(
                    b,
                    b'-' | b'.'
                        | b'_'
                        | b'~'
                        | b':'
                        | b'/'
                        | b'?'
                        | b'#'
                        | b'@'
                        | b'!'
                        | b'$'
                        | b'&'
                        | b'+'
                        | b','
                        | b';'
                        | b'='
                        | b'%'
                )
        })
}

fn parse_args(args: &[OsString]) -> Option<Options<'_>> {
    let [input, rest @ ..] = args else {
        return None;
    };
    let input = non_flag_path(input)?;
    let mut out = None;
    let mut map_url = None;
    let mut i = 0;
    while i < rest.len() {
        let flag = &rest[i];
        let val = rest.get(i + 1)?;
        if flag == "--out" {
            if out.is_some() {
                return None;
            }
            out = Some(non_flag_path(val)?);
        } else if flag == "--map-url" {
            if map_url.is_some() {
                return None;
            }
            let url = val.to_str()?;
            if !map_url_ok(url) {
                return None;
            }
            map_url = Some(url);
        } else {
            return None;
        }
        i += 2;
    }
    Some(Options {
        input,
        out,
        map_url,
    })
}

/// Runs `veryn comment`. `args` excludes the leading `comment`.
pub fn main(args: &[OsString]) -> ExitCode {
    let Some(options) = parse_args(args) else {
        eprintln!("{USAGE}");
        return ExitCode::from(64);
    };
    let bytes = match fs::read(options.input) {
        Ok(bytes) => bytes,
        Err(error) => {
            crate::summary::print_path_error(options.input, error);
            return ExitCode::from(65);
        }
    };
    let doc = match parse_diff(&bytes) {
        Ok(doc) => doc,
        Err(error) => {
            crate::summary::print_path_error(options.input, error);
            return ExitCode::from(65);
        }
    };
    let rendered = render(&doc, options.map_url);
    let write_result = match options.out {
        Some(path) => fs::write(path, rendered.as_bytes()),
        None => {
            let mut stdout = io::stdout().lock();
            stdout
                .write_all(rendered.as_bytes())
                .and_then(|()| stdout.flush())
        }
    };
    if let Err(error) = write_result {
        match options.out {
            Some(path) => crate::summary::print_path_error(path, error),
            None => crate::summary::print_error(error),
        }
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}

fn req_str<'a>(obj: &'a serde_json::Map<String, Value>, key: &str) -> Result<&'a str, String> {
    obj.get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| format!("missing or invalid string field `{key}`"))
}

fn req_bool(obj: &serde_json::Map<String, Value>, key: &str) -> Result<bool, String> {
    obj.get(key)
        .and_then(Value::as_bool)
        .ok_or_else(|| format!("missing or invalid boolean field `{key}`"))
}

fn req_u64(obj: &serde_json::Map<String, Value>, key: &str) -> Result<u64, String> {
    obj.get(key)
        .and_then(Value::as_u64)
        .ok_or_else(|| format!("missing or invalid integer field `{key}`"))
}

fn req_str_array(obj: &serde_json::Map<String, Value>, key: &str) -> Result<Vec<String>, String> {
    let arr = obj
        .get(key)
        .and_then(Value::as_array)
        .ok_or_else(|| format!("missing or invalid array field `{key}`"))?;
    arr.iter()
        .map(|v| {
            v.as_str()
                .map(str::to_owned)
                .ok_or_else(|| format!("non-string item in `{key}`"))
        })
        .collect()
}

fn opt_str(obj: &serde_json::Map<String, Value>, key: &str) -> Result<Option<String>, String> {
    match obj.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => Ok(Some(s.clone())),
        Some(_) => Err(format!("invalid optional string field `{key}`")),
    }
}

fn parse_side_incomplete(
    obj: &serde_json::Map<String, Value>,
    key: &str,
) -> Result<Vec<String>, String> {
    let Some(side) = obj.get(key) else {
        return Ok(Vec::new());
    };
    let side_obj = side
        .as_object()
        .ok_or_else(|| format!("invalid object field `{key}`"))?;
    match side_obj.get("incomplete") {
        None | Some(Value::Null) => Ok(Vec::new()),
        Some(_) => req_str_array(side_obj, "incomplete"),
    }
}

fn parse_slice(value: Option<&Value>) -> Result<Option<SliceDoc>, String> {
    match value {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Object(obj)) => {
            if obj.len() != 3 {
                return Err(
                    "`slice` object must have exactly `repo_path`, `qualified_symbol`, and `disambiguator`"
                        .to_owned(),
                );
            }
            let repo_path = req_str(obj, "repo_path")?.to_owned();
            let qualified_symbol = req_str(obj, "qualified_symbol")?.to_owned();
            let disambiguator_u64 = req_u64(obj, "disambiguator")?;
            let disambiguator = u32::try_from(disambiguator_u64)
                .map_err(|_| "`slice.disambiguator` out of range".to_owned())?;
            Ok(Some(SliceDoc {
                repo_path,
                qualified_symbol,
                disambiguator,
            }))
        }
        Some(_) => Err("invalid `slice` field".to_owned()),
    }
}

fn parse_state(value: &Value, key: &str) -> Result<Option<StateDoc>, String> {
    match value {
        Value::Null => Ok(None),
        Value::Object(obj) => Ok(Some(StateDoc {
            state: req_str(obj, "state")?.to_owned(),
            causes: req_str_array(obj, "causes")?,
            at: req_str(obj, "at")?.to_owned(),
            missing: req_str_array(obj, "missing")?,
            slice: parse_slice(obj.get("slice"))?,
        })),
        _ => Err(format!("invalid state object `{key}`")),
    }
}

fn parse_entry(value: &Value) -> Result<EntryDoc, String> {
    let obj = value
        .as_object()
        .ok_or_else(|| "entry must be a JSON object".to_owned())?;
    let class_str = req_str(obj, "class")?;
    let class = Class::parse(class_str).ok_or_else(|| format!("unknown class `{class_str}`"))?;
    let id = req_str(obj, "id")?.to_owned();
    let callee_hint = req_str(obj, "callee_hint")?.to_owned();
    let invalid_requirement = || "missing or invalid `requirement` object".to_owned();
    let requirement = match obj.get("requirement") {
        Some(Value::Null) => None,
        Some(Value::Object(req_obj)) => Some(RequirementDoc {
            pred: req_str(req_obj, "pred")?.to_owned(),
            principal: opt_str(req_obj, "principal")?,
            action: req_str(req_obj, "action")?.to_owned(),
            resource: opt_str(req_obj, "resource")?,
        }),
        _ => return Err(invalid_requirement()),
    };
    let base = match obj.get("base") {
        Some(v) => parse_state(v, "base")?,
        None => None,
    };
    let head = match obj.get("head") {
        Some(v) => parse_state(v, "head")?,
        None => None,
    };
    // Only an Unknown can lack a requirement. Any other state is a claim about one.
    if requirement.is_none() && ![&base, &head].into_iter().flatten().all(StateDoc::unknown) {
        return Err(invalid_requirement());
    }
    if crate::diff::stale_candidate(value) {
        return Err("outdated attention flag for a changed candidate. Regenerate the diff.".into());
    }
    Ok(EntryDoc {
        class,
        id,
        callee_hint,
        requirement,
        base,
        head,
    })
}

fn parse_diff(bytes: &[u8]) -> Result<DiffDoc, String> {
    let root: Value = serde_json::from_slice(bytes).map_err(|e| format!("invalid JSON: {e}"))?;
    let obj = root
        .as_object()
        .ok_or_else(|| "top-level JSON value must be an object".to_owned())?;
    let schema = req_str(obj, "schema")?;
    if schema != SCHEMA {
        return Err(format!("expected schema `{SCHEMA}`, got `{schema}`"));
    }
    let comparison = req_str(obj, "comparison")?.to_owned();
    let comparable = req_bool(obj, "comparable")?;
    let complete = req_bool(obj, "complete")?;
    let policy_changed = req_bool(obj, "policy_changed")?;
    let policy_attention = req_bool(obj, "policy_attention")?;
    let attention = req_u64(obj, "attention")?;
    let base_incomplete = parse_side_incomplete(obj, "base")?;
    let head_incomplete = parse_side_incomplete(obj, "head")?;
    let entries_arr = obj
        .get("entries")
        .and_then(Value::as_array)
        .ok_or_else(|| "missing or invalid array field `entries`".to_owned())?;
    let entries = entries_arr
        .iter()
        .map(parse_entry)
        .collect::<Result<Vec<_>, _>>()?;
    Ok(DiffDoc {
        comparison,
        comparable,
        complete,
        policy_changed,
        policy_attention,
        attention,
        base_incomplete,
        head_incomplete,
        entries,
    })
}

/// Replace each control character, Unicode line separator or bidirectional
/// formatting mark with one space before breaking up embedded markers.
fn sanitize_controls(raw: &str) -> String {
    let mut out = raw.replace(crate::summary::is_hidden, " ");
    while out.contains(MARKER) {
        out = out.replace(MARKER, MARKER_BROKEN);
    }
    out
}

/// Wraps untrusted report text in a Markdown inline code span whose backtick fence
/// is strictly longer than any backtick run inside the sanitized value, padded with
/// one space on each side when the value starts or ends with a backtick.
pub(crate) fn code_span(raw: &str) -> String {
    let clean = sanitize_controls(raw);
    let mut max_run = 0usize;
    let mut current = 0usize;
    for byte in clean.bytes() {
        if byte == b'`' {
            current += 1;
            if current > max_run {
                max_run = current;
            }
        } else {
            current = 0;
        }
    }
    let fence = "`".repeat(max_run + 1);
    let pad = clean.starts_with('`')
        || clean.ends_with('`')
        || (clean.starts_with(' ') && clean.ends_with(' ') && clean.bytes().any(|b| b != b' '));
    if pad {
        format!("{fence} {clean} {fence}")
    } else {
        format!("{fence}{clean}{fence}")
    }
}

fn site_path(at: &str) -> &str {
    if let Some((before_col, col)) = at.rsplit_once(':')
        && !col.is_empty()
        && col.bytes().all(|b| b.is_ascii_digit())
        && let Some((path, line)) = before_col.rsplit_once(':')
        && !line.is_empty()
        && line.bytes().all(|b| b.is_ascii_digit())
    {
        return path;
    }
    at
}

/// The requirement in parentheses, as plain text when the entry has none.
fn format_requirement(req: Option<&RequirementDoc>) -> String {
    let Some(req) = req else {
        return NO_REQUIREMENT.to_owned();
    };
    let mut parts = Vec::with_capacity(4);
    parts.push(code_span(&req.pred));
    if let Some(principal) = &req.principal {
        parts.push(code_span(principal));
    }
    parts.push(code_span(&req.action));
    if let Some(resource) = &req.resource {
        parts.push(code_span(resource));
    }
    format!("({})", parts.join(" "))
}

fn format_entry_line(entry: &EntryDoc) -> String {
    let base_state = entry
        .base
        .as_ref()
        .map_or_else(|| "absent".to_owned(), |s| code_span(&s.label()));
    let head_state = entry
        .head
        .as_ref()
        .map_or_else(|| "absent".to_owned(), |s| code_span(&s.label()));
    let mut line = format!(
        "- `{}` {} {} {}: {} -> {}",
        entry.class.name(),
        code_span(entry.site()),
        code_span(&entry.callee_hint),
        format_requirement(entry.requirement.as_ref()),
        base_state,
        head_state,
    );
    if let Some(head) = &entry.head
        && !head.missing.is_empty()
    {
        let missing: Vec<String> = head.missing.iter().map(|m| code_span(m)).collect();
        line.push_str(" missing: ");
        line.push_str(&missing.join("; "));
    }
    line.push_str(" (id: ");
    line.push_str(&code_span(&entry.id));
    line.push_str(")\n");
    line
}

fn format_attention_line(entry: &EntryDoc) -> String {
    let mut line = format_entry_line(entry);
    let advice = crate::recipe::advice(
        entry
            .head
            .as_ref()
            .map(|h| (h.state.as_str(), h.at.as_str())),
    );
    let text = match &entry.requirement {
        Some(req) => {
            let requirement = crate::recipe::Requirement {
                pred: &req.pred,
                principal: req.principal.as_deref(),
                action: &req.action,
                resource: req.resource.as_deref(),
            };
            crate::recipe::markdown(&advice, &requirement, code_span)
        }
        None => crate::recipe::without_requirement(&advice).to_owned(),
    };
    if line.ends_with('\n') {
        line.pop();
    }
    line.push_str(" recipe: ");
    line.push_str(&text);
    line.push('\n');
    line
}

fn format_unknown_line(entry: &EntryDoc, head: &StateDoc) -> String {
    format!(
        "- {} {}: {} (class: `{}`, id: {})\n",
        code_span(&head.at),
        code_span(&entry.callee_hint),
        code_span(&head.label()),
        entry.class.name(),
        code_span(&entry.id),
    )
}

struct BehaviorGroup<'a> {
    /// Action and resource, or None for the entries without a requirement.
    effect: Option<(&'a str, Option<&'a str>)>,
    attention: usize,
    total: usize,
    by_class: [usize; CLASSES.len()],
}

fn behavior_delta_lines(entries: &[EntryDoc]) -> Vec<String> {
    let mut grouped: BTreeMap<Option<(&str, Option<&str>)>, BehaviorGroup<'_>> = BTreeMap::new();
    for entry in entries {
        if entry.class == Class::Unchanged {
            continue;
        }
        let effect = entry
            .requirement
            .as_ref()
            .map(|req| (req.action.as_str(), req.resource.as_deref()));
        let group = grouped.entry(effect).or_insert_with(|| BehaviorGroup {
            effect,
            attention: 0,
            total: 0,
            by_class: [0; CLASSES.len()],
        });
        if entry.needs_attention() {
            group.attention += 1;
        }
        group.total += 1;
        group.by_class[entry.class.index()] += 1;
    }

    let mut groups: Vec<BehaviorGroup<'_>> = grouped.into_values().collect();
    groups.sort_by_key(|group| {
        (
            Reverse(group.attention),
            Reverse(group.total),
            group.effect.is_none(),
            group
                .effect
                .map(|(action, resource)| (action, resource.is_none(), resource)),
        )
    });

    groups
        .into_iter()
        .map(|group| {
            let label = match group.effect {
                Some((action, Some(res))) => format!("{} on {}", code_span(action), code_span(res)),
                Some((action, None)) => format!("{} on (no resource)", code_span(action)),
                None => NO_REQUIREMENT.to_owned(),
            };
            let counts: Vec<String> = CLASSES
                .iter()
                .filter_map(|&class| {
                    let count = group.by_class[class.index()];
                    (count > 0).then(|| format!("{} {count}", class.name()))
                })
                .collect();
            format!("- {label}: {}\n", counts.join(", "))
        })
        .collect()
}

fn entrypoint_lines(entries: &[EntryDoc]) -> Vec<String> {
    let mut counts: BTreeMap<&SliceDoc, usize> = BTreeMap::new();
    let mut no_entrypoint = 0usize;
    for entry in entries.iter().filter(|e| e.needs_attention()) {
        let side = entry.head.as_ref().or(entry.base.as_ref());
        match side.and_then(|s| s.slice.as_ref()) {
            Some(slice) => *counts.entry(slice).or_insert(0) += 1,
            None => no_entrypoint += 1,
        }
    }
    let mut rows: Vec<(&SliceDoc, usize)> = counts.into_iter().collect();
    rows.sort_by(|a, b| (Reverse(a.1), a.0).cmp(&(Reverse(b.1), b.0)));

    let mut lines: Vec<String> = rows
        .into_iter()
        .map(|(slice, count)| {
            let noun = if count == 1 { "item" } else { "items" };
            let disambig = if slice.disambiguator == 0 {
                String::new()
            } else {
                format!(" #{}", slice.disambiguator)
            };
            format!(
                "- {} {}{} ({count} attention {noun})\n",
                code_span(&slice.repo_path),
                code_span(&slice.qualified_symbol),
                disambig,
            )
        })
        .collect();
    if no_entrypoint > 0 {
        let noun = if no_entrypoint == 1 { "item" } else { "items" };
        lines.push(format!(
            "- no entrypoint recorded ({no_entrypoint} attention {noun})\n"
        ));
    }
    lines
}

fn cut_line(remaining: usize) -> String {
    format!("… and {remaining} more (see the full veryn diff JSON)\n")
}

fn section_min_bytes(sec_header: &str, items: &[String]) -> usize {
    let min_body = if items.is_empty() {
        "None.\n".len()
    } else {
        cut_line(items.len()).len()
    };
    sec_header.len() + min_body
}

fn render(doc: &DiffDoc, map_url: Option<&str>) -> String {
    let mut header = String::new();
    header.push_str(MARKER);
    header.push('\n');

    let unjudged = doc.unjudged();
    if doc.clean() && unjudged > 0 {
        header.push_str("## veryn. diff: not everything could be judged\n");
    } else if doc.clean() {
        header.push_str("## veryn. diff: clean\n\n");
        header.push_str(CLEAN_SENTENCE);
        header.push('\n');
    } else if !doc.comparable {
        header.push_str("## veryn. diff: not comparable\n\n");
        header.push_str("Comparison is not comparable; review the full diff JSON.\n");
    } else if !doc.complete {
        header.push_str("## veryn. diff: incomplete comparison\n\n");
        header.push_str("Comparison is incomplete; review the full diff JSON.\n");
    } else {
        header.push_str("## veryn. diff: needs attention\n\n");
        header.push_str("Change needs attention.\n");
    }
    if unjudged > 0 {
        header.push('\n');
        header.push_str(&crate::diff::unjudged_text(unjudged));
        header.push('\n');
    }

    if doc.policy_changed {
        header.push_str("\n### Policy changed\n\n");
        header.push_str(POLICY_CHANGED_SENTENCE);
        header.push('\n');
    }

    let counts: Vec<String> = CLASSES
        .iter()
        .map(|&class| format!("{}={}", class.name(), doc.count(class)))
        .collect();
    header.push_str("\n### Counts\n\n");
    header.push_str(&counts.join(", "));
    header.push('\n');

    if !doc.base_incomplete.is_empty() {
        let reasons: Vec<String> = doc.base_incomplete.iter().map(|r| code_span(r)).collect();
        header.push_str("Incomplete base: ");
        header.push_str(&reasons.join(", "));
        header.push('\n');
    }
    if !doc.head_incomplete.is_empty() {
        let reasons: Vec<String> = doc.head_incomplete.iter().map(|r| code_span(r)).collect();
        header.push_str("Incomplete head: ");
        header.push_str(&reasons.join(", "));
        header.push('\n');
    }

    if let Some(url) = map_url {
        header.push_str("\n### Map\n\n[WhyFlow 3D map](");
        header.push_str(url);
        header.push_str(")\nThe map shows the same two reports; it is not extra evidence.\n");
    }

    header.push_str("\n### Behavior delta\n\n");

    let footer = format!("\n### Limits\n\n{}\n", code_span(&doc.comparison));

    let behavior_delta_items = behavior_delta_lines(&doc.entries);

    let attention_items: Vec<String> = doc
        .entries
        .iter()
        .filter(|e| e.needs_attention())
        .map(format_attention_line)
        .collect();

    let gained_items: Vec<String> = doc
        .entries
        .iter()
        .filter(|e| e.class == Class::Gained)
        .map(format_entry_line)
        .collect();

    let unknown_items: Vec<String> = doc
        .entries
        .iter()
        .filter_map(|e| {
            let head = e.head.as_ref()?;
            head.unknown().then(|| format_unknown_line(e, head))
        })
        .collect();

    let mut by_file: BTreeMap<String, usize> = BTreeMap::new();
    for entry in doc.entries.iter().filter(|e| e.needs_attention()) {
        *by_file
            .entry(site_path(entry.site()).to_owned())
            .or_insert(0) += 1;
    }
    let mut reading: Vec<(String, usize)> = by_file.into_iter().collect();
    reading.sort_by(|a, b| (Reverse(a.1), &a.0).cmp(&(Reverse(b.1), &b.0)));
    let reading_items: Vec<String> = reading
        .into_iter()
        .map(|(path, count)| {
            let noun = if count == 1 { "item" } else { "items" };
            format!("- {} ({count} attention {noun})\n", code_span(&path))
        })
        .collect();

    let entrypoint_items = entrypoint_lines(&doc.entries);

    let mut out = header;
    let mut remaining = MAX_BYTES.saturating_sub(out.len() + footer.len());

    let sections: [(&str, &[String]); 6] = [
        ("", &behavior_delta_items),
        ("\n### Needs attention\n\n", &attention_items),
        ("\n### Gained\n\n", &gained_items),
        ("\n### Open unknowns\n\n", &unknown_items),
        ("\n### Reading order\n\n", &reading_items),
        ("\n### Entrypoints\n\n", &entrypoint_items),
    ];
    let min_sizes: [usize; 6] = sections.map(|(h, items)| section_min_bytes(h, items));

    for (sec_idx, (sec_header, items)) in sections.into_iter().enumerate() {
        let reserve_after: usize = min_sizes[sec_idx + 1..].iter().sum();
        let budget = remaining.saturating_sub(reserve_after);

        if items.is_empty() {
            let empty_body = "None.\n";
            if sec_header.len() + empty_body.len() <= budget {
                out.push_str(sec_header);
                out.push_str(empty_body);
                remaining -= sec_header.len() + empty_body.len();
            }
            continue;
        }

        let total = items.len();
        let all_cut = cut_line(total);
        if sec_header.len() + all_cut.len() > budget {
            continue;
        }
        out.push_str(sec_header);
        remaining -= sec_header.len();
        let mut section_budget = budget - sec_header.len();

        for (idx, item) in items.iter().enumerate() {
            let left_after = total - (idx + 1);
            let needed = if left_after == 0 {
                item.len()
            } else {
                item.len() + cut_line(left_after).len()
            };
            if needed <= section_budget {
                out.push_str(item);
                remaining -= item.len();
                section_budget -= item.len();
            } else {
                let note = cut_line(total - idx);
                out.push_str(&note);
                remaining = remaining.saturating_sub(note.len());
                break;
            }
        }
    }

    out.push_str(&footer);
    out
}
