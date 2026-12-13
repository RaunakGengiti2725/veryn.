//! The Oxc lane: the cold TypeScript route, run on each bound TypeScript case
//! with a policy for that case's shared model.
//!
//! Inputs are only the reviewed case text, its file name, its entry name and
//! its model id. Expected outcomes, other rows and other lanes are never read
//! here; every field of an observation comes from the route's own report.

use std::num::NonZeroU32;

use veryn_core::fact::PredicateKind;
use veryn_core::id::RepoPath;
use veryn_core::report::{Finding, Report as RouteReport};
use veryn_core::snapshot::{FileEntry, Language, PolicySource, Snapshot};
use veryn_core::task::{TaskState, VerificationTask};
use veryn_verify::cold;

use super::bindings::{Bindings, Case};
use super::mutations::Corpus;
use super::results::{Frontend, Lane, Observation, Origin, Outcome, Report, Witness};

/// The comparison lane this adapter fills.
pub(super) const LANE: Lane = Lane {
    frontend: Frontend::Oxc,
    grammar: "typescript",
};

/// The guard rules the adapter's policy declares, as (import, imported name).
/// The same list names the origin symbol of a proof.
const GUARDS: [(&str, &str); 1] = [("./auth", "requirePublisher")];

/// One Oxc observation per scenario id, in the given order.
pub(super) fn observe(corpus: &Corpus, bound: &[Bindings], ids: &[&str]) -> Vec<Observation> {
    let ts = bound.iter().find(|b| b.grammar == LANE.grammar);
    ids.iter()
        .map(|&id| {
            let outcome = match ts.and_then(|b| b.case(id).map(|c| (b, c))) {
                None => Outcome::Unsupported("no TypeScript case bound".into()),
                Some((b, case)) => match run(corpus, b, case) {
                    Err(e) => Outcome::Unsupported(format!("Oxc route error: {e}")),
                    Ok(report) => outcome(corpus, b, case, &report),
                },
            };
            Observation {
                lane: LANE,
                id: id.to_owned(),
                outcome,
            }
        })
        .collect()
}

/// The policy for one entry under one shared model, or `None` for a model
/// this adapter does not know.
pub(super) fn policy(file: &str, case: &Case) -> Option<String> {
    let mut text = format!(
        r#"schema_version = 0
[[entrypoint]]
match = {{ file = "{file}", export = "{entry}" }}
principal = "param:0"
"#,
        entry = case.entry
    );
    for (import, name) in GUARDS {
        text.push_str(&format!(
            r#"[[guard]]
callee = {{ import = "{import}", name = "{name}" }}
kind = "throws"
establishes = {{ pred = "CanPublish", args = ["arg:0", "arg:1"] }}
"#
        ));
    }
    text.push_str(
        r#"[[implies]]
from = "CanPublish(p,r)"
to = "Allowed(p,'publish',r)"
"#,
    );
    match case.policy.as_str() {
        "docflow.publish" => text.push_str(
            r#"[[sink]]
callee = { import = "./store", name = "publish" }
action = "publish"
resource = "arg:0"
"#,
        ),
        "docflow.sql" | "docflow.loader" => {
            if case.policy == "docflow.loader" {
                text.push_str(
                    r#"[[loader]]
callee = { import = "./store", name = "db", method = "loadDocument" }
returns_row = { table = "documents", key_arg = 0 }
"#,
                );
            }
            text.push_str(
                r#"[[sink]]
callee = { import = "./store", name = "db", method = "execute" }
sql_arg = 0
params_arg = 1
dialect = "postgres"
[sink.tables.documents]
key = "id"
action_for = { UPDATE = "publish" }
"#,
            );
        }
        _ => return None,
    }
    Some(text)
}

/// The case's reviewed source text.
fn source<'a>(corpus: &'a Corpus, b: &Bindings, case: &Case) -> Result<&'a str, String> {
    let rel = format!("{}/{}", b.grammar, case.source);
    let bytes = corpus
        .get(&rel)
        .ok_or_else(|| format!("missing source {rel}"))?;
    std::str::from_utf8(bytes).map_err(|e| format!("{rel}: {e}"))
}

/// Run the cold Oxc route on one case.
pub(super) fn run(corpus: &Corpus, b: &Bindings, case: &Case) -> Result<RouteReport, String> {
    let text = source(corpus, b, case)?;
    let rules = policy(&case.source, case)
        .ok_or_else(|| format!("no Oxc policy for model {}", case.policy))?;
    let path = RepoPath::new(case.source.as_str()).map_err(|e| format!("{e:?}"))?;
    let policy_path = RepoPath::new("policy.toml").map_err(|e| format!("{e:?}"))?;
    let snapshot = Snapshot::new(
        [(path, FileEntry::new(text, Language::TypeScript))].into(),
        Default::default(),
        Default::default(),
        PolicySource::new(policy_path, rules),
    );
    cold::analyze(&snapshot).map_err(|e| e.to_string())
}

fn n(v: NonZeroU32) -> usize {
    usize::try_from(v.get()).expect("u32 fits in usize")
}

/// The route's finding in the case's entry, read into the harness shape.
fn outcome(corpus: &Corpus, b: &Bindings, case: &Case, report: &RouteReport) -> Outcome {
    let found: Vec<&Finding> = report
        .obligations
        .iter()
        .filter(|f| f.task.obligation.site.function().qualified_symbol() == case.entry)
        .collect();
    let [finding] = found.as_slice() else {
        return Outcome::Unsupported(format!(
            "Oxc route reported {} obligations in entry {}",
            found.len(),
            case.entry
        ));
    };
    let task = &finding.task;
    let site = &task.obligation.site;
    let Some(verdict) = task.state.class() else {
        return Outcome::Unsupported("Oxc route left the obligation unresolved".into());
    };
    let line = n(finding.at.line());
    let call_column = n(finding.at.column());
    let mut r = Report {
        verdict,
        entry: site.function().qualified_symbol().to_owned(),
        sink: site.callee_hint().to_owned(),
        line,
        column: name_column(
            source(corpus, b, case).unwrap_or(""),
            line,
            call_column,
            site.callee_hint(),
        ),
        call_column,
        causes: Vec::new(),
        origin: None,
        witness: None,
    };
    if let TaskState::Unknown(causes) = &task.state {
        r.causes = causes.iter().map(|c| c.as_str().to_owned()).collect();
    }
    for item in task.ledger.evidence_log() {
        let body = item.body();
        if body.class != r.verdict {
            continue;
        }
        if let (None, Some(o)) = (&r.origin, body.fact_origins.iter().next()) {
            let hint = o.site.callee_hint();
            let symbol = GUARDS.iter().find(|(_, name)| *name == hint).map_or_else(
                || hint.to_owned(),
                |(import, name)| format!("{import}#{name}"),
            );
            r.origin = Some(Origin {
                symbol,
                line: n(o.at.line()),
                column: n(o.at.column()),
            });
        }
        if r.witness.is_none() && body.path_witness.is_some() {
            // Oxc witness steps are intermediate events (a reassignment, a
            // kill); the path ends at the finding by construction.
            r.witness = Some(Witness {
                definite: true,
                missing: missing(task),
                line,
                column: call_column,
            });
        }
    }
    Outcome::Reported(r)
}

/// The column of the callee name: the report's call start plus the offset of
/// the reported callee name before the first `(` on that line. Zero when the
/// name is not there, which the judge rejects as a wrong location.
fn name_column(text: &str, line: usize, call: usize, hint: &str) -> usize {
    let Some(row) = text.lines().nth(line - 1) else {
        return 0;
    };
    let tail = row.get(call - 1..).unwrap_or("");
    let head = tail.split('(').next().unwrap_or("");
    match head.rfind(hint) {
        Some(i) if head[i..] == *hint => call + i,
        _ => 0,
    }
}

/// The requirement the report says is missing, spelled as in the corpus
/// README's model table.
fn missing(task: &VerificationTask) -> String {
    let s = &task.obligation.stable_requirement;
    let pred = match &s.pred {
        PredicateKind::Allowed => "Allowed".to_owned(),
        other => format!("{other:?}"),
    };
    let principal = task
        .requirement
        .principal
        .as_deref()
        .map_or("?", |p| p.split('#').next().unwrap_or(p));
    let resource = if let Some(arg) = s.resource_binding.strip_prefix("arg-role:arg:") {
        format!("arg {arg}")
    } else if s.resource_binding.starts_with("sql-key:") {
        "row".to_owned()
    } else {
        s.resource_binding.clone()
    };
    format!("{pred}({principal}, \"{}\", {resource})", s.action)
}
