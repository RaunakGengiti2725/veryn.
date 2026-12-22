//! Inert Python, TypeScript and TSX inputs for the shared route. A name
//! declared inside one function, or a computed callee inside one function,
//! stays local to that function: it never degrades a different function.
//! Module-level writes, `global` writes and module-level computed calls keep
//! their file-wide effect. Nothing is executed.

use std::collections::BTreeMap;

use veryn_core::{
    evidence::{Location, UnknownCause as Cause},
    id::{RepoPath, SemanticKey},
    report::Unknown,
    snapshot::{FileEntry, Language, PolicySource, Snapshot},
    task::{ResolvedClass, TaskState},
};
use veryn_lang::universal::Grammar::{self, Python, Tsx, Typescript};
use veryn_verify::{bind::shared, cold, policy};

const PROOF: TaskState = TaskState::Resolved(ResolvedClass::EstablishedUnderModel);
const MISS: TaskState = TaskState::Resolved(ResolvedClass::StaticCandidate);
const ALL: [Grammar; 3] = [Python, Typescript, Tsx];

struct Out {
    /// Sink states by function, in source order of the sinks.
    states: BTreeMap<String, Vec<TaskState>>,
    unknowns: Vec<Unknown>,
    /// Every finding's owner and location, as reported.
    findings: Vec<(SemanticKey, Location)>,
    text: String,
}

impl Out {
    fn state(&self, function: &str) -> &TaskState {
        let states = &self.states[function];
        assert_eq!(states.len(), 1, "{function}: {states:?}");
        &states[0]
    }
    fn proves(&self, function: &str) -> bool {
        self.states[function].contains(&PROOF)
    }
}

fn file(g: Grammar) -> &'static str {
    match g {
        Python => "cases.py",
        Typescript => "cases.ts",
        _ => "cases.tsx",
    }
}

/// The shared conformance policy (guard, publish sink and SQL sink) with a
/// loader and an entrypoint for every named function.
fn policy_text(g: Grammar, entries: &[&str]) -> String {
    let (auth, guard, store, load) = if g == Python {
        (
            "docflow.auth",
            "require_publisher",
            "docflow.store",
            "load_doc",
        )
    } else {
        ("./auth", "requirePublisher", "./store", "loadDoc")
    };
    let mut text = String::from("schema_version = 0\n");
    for entry in entries {
        text.push_str(&format!(
            "[[entrypoint]]\nmatch = {{ file = \"{}\", export = \"{entry}\" }}\nprincipal = \"param:0\"\n",
            file(g)
        ));
    }
    text.push_str(&format!(
        r#"[[guard]]
callee = {{ import = "{auth}", name = "{guard}" }}
kind = "throws"
establishes = {{ pred = "CanPublish", args = ["arg:0", "arg:1"] }}
[[implies]]
from = "CanPublish(p,r)"
to = "Allowed(p,'publish',r)"
[[sink]]
callee = {{ import = "{store}", name = "publish" }}
action = "publish"
resource = "arg:0"
[[sink]]
callee = {{ import = "{store}", name = "db", method = "execute" }}
sql_arg = 0
params_arg = 1
dialect = "postgres"
[sink.tables.documents]
key = "id"
action_for = {{ UPDATE = "publish" }}
[[loader]]
callee = {{ import = "{store}", name = "{load}" }}
returns_row = {{ table = "documents", key_arg = 0 }}
"#
    ));
    text
}

/// The loader rule of the conformance policy. The cases of the corpus load their row.
const PY_LOADER: &str = r#"[[loader]]
callee = { import = "docflow.store", name = "db", method = "load_document" }
returns_row = { table = "documents", key_arg = 0 }
"#;

/// Runs the shared route exactly as the conformance adapter does.
fn run(g: Grammar, text: &str, entries: &[&str]) -> Out {
    run_with(g, text, entries, "")
}

fn run_with(g: Grammar, text: &str, entries: &[&str], loader: &str) -> Out {
    let rules = policy_text(g, entries) + loader;
    let parsed = policy::parse(&rules).expect("policy");
    let path = RepoPath::new(file(g)).unwrap();
    let policy_path = RepoPath::new("policy.toml").unwrap();
    let language = if g == Python {
        Language::Python
    } else {
        Language::TypeScript
    };
    let case = Snapshot::new(
        [(path.clone(), FileEntry::new(text, language))].into(),
        Default::default(),
        Default::default(),
        PolicySource::new(policy_path.clone(), rules.as_str()),
    );
    let configuration = Snapshot::new(
        Default::default(),
        Default::default(),
        Default::default(),
        PolicySource::new(policy_path, rules.as_str()),
    );
    let mut inputs = cold::analyze(&configuration).expect("configuration").inputs;
    inputs.snapshot = *case.digest();
    let report = shared::report(g, &path, text.as_bytes(), &parsed, inputs).expect("report");
    let mut states: BTreeMap<String, Vec<TaskState>> = BTreeMap::new();
    for f in &report.obligations {
        states
            .entry(
                f.task
                    .obligation
                    .site
                    .function()
                    .qualified_symbol()
                    .to_owned(),
            )
            .or_default()
            .push(f.task.state.clone());
    }
    Out {
        states,
        findings: report
            .obligations
            .iter()
            .map(|f| (f.task.obligation.site.function().clone(), f.at.clone()))
            .collect(),
        unknowns: report.unknowns.into_iter().collect(),
        text: text.to_owned(),
    }
}

/// The function name as each grammar spells it.
fn n(g: Grammar, snake: &str) -> String {
    if g == Python {
        return snake.to_owned();
    }
    let mut out = String::new();
    let mut upper = false;
    for c in snake.chars() {
        if c == '_' {
            upper = true;
        } else if upper {
            out.extend(c.to_uppercase());
            upper = false;
        } else {
            out.push(c);
        }
    }
    out
}

/// `straight` loads its row. An object of the caller that goes whole to the sink is
/// Unknown, because a caller can fill it in.
const PY_HEAD: &str = "from docflow.auth import require_publisher
from docflow.store import db, load_doc, publish, registry


def straight(user, key):
    doc = load_doc(key)
    require_publisher(user, doc)
    publish(doc)
";

const TS_HEAD: &str = "// Inert input for static analysis only. Do not execute it.
import { requirePublisher } from \"./auth\";
import type { Document, Hooks, User } from \"./model\";
import { db, loadDoc, publish, registry } from \"./store\";
export function straight(user: User, key: string): void {
  const doc = loadDoc(key);
  requirePublisher(user, doc);
  publish(doc);
}
";

fn head(g: Grammar) -> &'static str {
    if g == Python { PY_HEAD } else { TS_HEAD }
}

/// One extra function or module-level statement in each grammar.
fn extra(g: Grammar, name: &str) -> &'static str {
    match (g == Python, name) {
        (true, "shadowed_check") => {
            "

def shadowed_check(user, doc, hooks):
    require_publisher = hooks.lookup(\"publisher\")
    require_publisher(user, doc)
    publish(doc)
"
        }
        (false, "shadowed_check") => {
            "export function shadowedCheck(user: User, doc: Document, hooks: Hooks): void {
  const requirePublisher = hooks.lookup(\"publisher\");
  requirePublisher(user, doc);
  publish(doc);
}
"
        }
        (true, "dynamic_call") => {
            "

def dynamic_call(user, key, checks, kind):
    doc = load_doc(key)
    checks[kind](user, doc)
    publish(doc)
"
        }
        (false, "dynamic_call") => {
            "export function dynamicCall(user: User, key: string, checks: Hooks, kind: string): void {
  const doc = loadDoc(key);
  checks[kind](user, doc);
  publish(doc);
}
"
        }
        (true, "global_write") => {
            "

def global_write(hooks):
    global require_publisher
    require_publisher = hooks.lookup(\"publisher\")
"
        }
        (true, "module_write") => {
            "

require_publisher = registry.lookup(\"publisher\")
"
        }
        (false, "module_write") => "requirePublisher = registry.lookup(\"publisher\");\n",
        (false, "function_write") => {
            "export function functionWrite(hooks: Hooks): void {
  requirePublisher = hooks.lookup(\"publisher\");
}
"
        }
        (true, "module_subscript") => {
            "

from docflow.hooks import checks
checks[\"publisher\"](None, None)
"
        }
        (false, "module_subscript") => {
            "import { checks } from \"./hooks\";\nchecks[\"publisher\"](null, null);\n"
        }
        (true, "nested_closure") => {
            "

def nested_closure(user, key, hooks):
    require_publisher = hooks.lookup(\"publisher\")
    doc = load_doc(key)

    def inner():
        require_publisher(user, doc)

    inner()
    check = lambda: require_publisher(user, doc)
    check()
    publish(doc)
"
        }
        (false, "nested_closure") => {
            "export function nestedClosure(user: User, key: string, hooks: Hooks): void {
  const requirePublisher = hooks.lookup(\"publisher\");
  const doc = loadDoc(key);
  const inner = () => requirePublisher(user, doc);
  inner();
  publish(doc);
}
"
        }
        (true, "read_before_local") => {
            "

def read_before_local(user, key, hooks):
    doc = load_doc(key)
    require_publisher(user, doc)
    require_publisher = hooks.lookup(\"publisher\")
    publish(doc)
"
        }
        (true, "read_before_plain_local") => {
            "

def read_before_plain_local(user, key, hooks):
    doc = load_doc(key)
    require_publisher(user, doc)
    require_publisher = hooks
    publish(doc)
"
        }
        (false, "read_before_local") => {
            "export function readBeforeLocal(user: User, key: string, hooks: Hooks): void {
  const doc = loadDoc(key);
  requirePublisher(user, doc);
  let requirePublisher = hooks.lookup(\"publisher\");
  publish(doc);
}
"
        }
        (false, "var_after_check") => {
            "export function varAfterCheck(user: User, key: string, hooks: Hooks): void {
  const doc = loadDoc(key);
  requirePublisher(user, doc);
  var requirePublisher = hooks;
  publish(doc);
}
"
        }
        (false, "nested_closure_sink") => {
            "export function nestedClosureSink(user: User, key: string, requirePublisher: Hooks): void {
  const inner = (user: User, key: string) => {
    const doc = loadDoc(key);
    requirePublisher(user, doc);
    publish(doc);
  };
  inner(user, key);
}
"
        }
        (false, "read_before_plain_local") => {
            "export function readBeforePlainLocal(user: User, key: string, hooks: Hooks): void {
  const doc = loadDoc(key);
  requirePublisher(user, doc);
  let requirePublisher = hooks;
  publish(doc);
}
"
        }
        (true, "parameter_shadow") => {
            "

def parameter_shadow(user, key, require_publisher):
    doc = load_doc(key)
    require_publisher(user, doc)
    publish(doc)
"
        }
        (false, "parameter_shadow") => {
            "export function parameterShadow(user: User, key: string, requirePublisher: Hooks): void {
  const doc = loadDoc(key);
  requirePublisher(user, doc);
  publish(doc);
}
"
        }
        (false, "var_in_block") => {
            "export function varInBlock(user: User, key: string, hooks: Hooks): void {
  {
    var requirePublisher = hooks.lookup(\"publisher\");
  }
  const doc = loadDoc(key);
  requirePublisher(user, doc);
  publish(doc);
}
"
        }
        (true, "wrong_resource") => {
            "

def wrong_resource(user, doc, draft):
    require_publisher(user, draft)
    publish(doc)
"
        }
        (false, "wrong_resource") => {
            "export function wrongResource(user: User, doc: Document, draft: Document): void {
  requirePublisher(user, draft);
  publish(doc);
}
"
        }
        (true, "one_arm") => {
            "

def one_arm(user, doc, urgent):
    if urgent:
        require_publisher(user, doc)
    publish(doc)
"
        }
        (false, "one_arm") => {
            "export function oneArm(user: User, doc: Document, urgent: boolean): void {
  if (urgent) {
    requirePublisher(user, doc);
  }
  publish(doc);
}
"
        }
        (true, "rebound") => {
            "

def rebound(user, doc, draft):
    require_publisher(user, doc)
    doc = draft
    publish(doc)
"
        }
        (false, "rebound") => {
            "export function rebound(user: User, doc: Document, draft: Document): void {
  requirePublisher(user, doc);
  doc = draft;
  publish(doc);
}
"
        }
        (true, "sql_wrong_key") => {
            "

def sql_wrong_key(user, doc, status, target_id):
    require_publisher(user, doc)
    db.execute(\"UPDATE documents SET status = $1 WHERE id = $2\", [status, target_id])
"
        }
        (false, "sql_wrong_key") => {
            "export function sqlWrongKey(user: User, doc: Document, status: string, targetId: string): void {
  requirePublisher(user, doc);
  db.execute(\"UPDATE documents SET status = $1 WHERE id = $2\", [status, targetId]);
}
"
        }
        (false, "block_shadow") => {
            "export function blockShadow(user: User, doc: Document, hooks: Hooks): void {
  {
    const requirePublisher = hooks.lookup(\"publisher\");
    requirePublisher(user, doc);
    publish(doc);
  }
}
"
        }
        (false, "typed_block_shadow") => {
            "export function typedBlockShadow(user: User, doc: Document, hooks: Hooks): void {
  {
    const requirePublisher: (u: User, d: Document) => void = hooks.lookup(\"publisher\");
    requirePublisher(user, doc);
    publish(doc);
  }
}
"
        }
        (false, "if_block_shadow") => {
            "export function ifBlockShadow(user: User, doc: Document, hooks: Hooks, flag: boolean): void {
  if (flag) {
    const requirePublisher = hooks.lookup(\"publisher\");
    requirePublisher(user, doc);
    publish(doc);
  }
}
"
        }
        (false, "unused_block_const") => {
            "export function unusedBlockConst(user: User, doc: Document): void {
  {
    const requirePublisher = 1;
  }
  publish(doc);
}
"
        }
        (false, "catch_param_shadow") => {
            "export function catchParamShadow(user: User, doc: Document): void {
  try {
    publish(doc);
  } catch (requirePublisher) {
  }
}
"
        }
        (false, "outside_call") => {
            "export function outsideCall(user: User, doc: Document, hooks: Hooks): void {
  {
    const requirePublisher = hooks.lookup(\"publisher\");
  }
  requirePublisher(user, doc);
  publish(doc);
}
"
        }
        (false, "module_block") => "{\n  const requirePublisher = 1;\n}\n",
        (false, "block_function") => {
            "export function blockFunction(user: User, doc: Document): void {
  {
    function requirePublisher(u: User, d: Document): void {}
  }
  publish(doc);
}
"
        }
        _ => panic!("no {name} in {g:?}"),
    }
}

/// One extra whose local has another name, so that the guard of the module is read.
/// Nothing else differs, so a difference in the verdict comes from the shadowing.
fn renamed(g: Grammar, name: &str) -> Out {
    let body = extra(g, name);
    let guard = n(g, "require_publisher");
    let forms = [
        (format!("{guard} = hooks"), "other = hooks"),
        (format!("key, {guard})"), "key, other)"),
        (format!("{guard}: Hooks"), "other: Hooks"),
    ];
    let hits: usize = forms
        .iter()
        .map(|(from, _)| body.matches(from).count())
        .sum();
    assert_eq!(hits, 1, "{g:?} {name}");
    let text = forms
        .iter()
        .fold(body.to_owned(), |text, (from, to)| text.replace(from, to));
    let spelled = n(g, name);
    run(
        g,
        &format!("{}{text}", head(g)),
        &["straight", spelled.as_str()],
    )
}

/// The head plus the named extras, with an entrypoint for `straight` and
/// for every extra that is a function in this grammar.
fn file_with(g: Grammar, extras: &[&str]) -> Out {
    let mut text = head(g).to_owned();
    let mut entries = vec!["straight".to_owned()];
    for name in extras {
        let body = extra(g, name);
        text.push_str(body);
        let spelled = n(g, name);
        if body.contains(&format!("def {spelled}("))
            || body.contains(&format!("function {spelled}("))
        {
            entries.push(spelled);
        }
    }
    let entries: Vec<&str> = entries.iter().map(String::as_str).collect();
    run(g, &text, &entries)
}

fn causes(out: &Out, function: &str) -> Vec<Cause> {
    match out.state(function) {
        TaskState::Unknown(causes) => causes.to_vec(),
        other => panic!("{function}: {other:?}"),
    }
}

#[test]
fn taint_baseline_straight_proves() {
    for g in ALL {
        assert_eq!(file_with(g, &[]).state("straight"), &PROOF, "{g:?}");
    }
}

#[test]
fn taint_local_shadow_stays_local() {
    for g in ALL {
        let out = file_with(g, &["shadowed_check"]);
        assert_eq!(out.state("straight"), &PROOF, "{g:?}");
        let shadowed = n(g, "shadowed_check");
        assert!(!out.proves(&shadowed), "{g:?}");
        // `hooks.lookup` is an opaque call on a parameter, which may reach `doc`.
        assert_eq!(
            causes(&out, &shadowed),
            vec![Cause::DynamicCall, Cause::OpaqueCall],
            "{g:?}"
        );
    }
}

#[test]
fn taint_global_write_still_taints() {
    let out = file_with(Python, &["global_write"]);
    assert!(!out.proves("straight"));
    assert_eq!(causes(&out, "straight"), vec![Cause::UnsupportedConstruct]);
}

#[test]
fn taint_module_level_write_still_taints() {
    for g in ALL {
        let out = file_with(g, &["module_write"]);
        assert!(!out.proves("straight"), "{g:?}");
        assert!(
            matches!(out.state("straight"), TaskState::Unknown(_)),
            "{g:?}"
        );
    }
}

#[test]
fn taint_function_write_without_declaration_still_taints() {
    for g in [Typescript, Tsx] {
        let out = file_with(g, &["function_write"]);
        assert!(!out.proves("straight"), "{g:?}");
        assert!(
            matches!(out.state("straight"), TaskState::Unknown(_)),
            "{g:?}"
        );
    }
}

#[test]
fn taint_subscript_call_owned_by_its_function() {
    for g in ALL {
        let out = file_with(g, &["dynamic_call"]);
        assert_eq!(out.state("straight"), &PROOF, "{g:?}");
        let dynamic = n(g, "dynamic_call");
        assert_eq!(causes(&out, &dynamic), vec![Cause::DynamicCall], "{g:?}");
        // The computed callee alone costs the proof: the same function proves with the guard.
        let checked = extra(g, "dynamic_call").replace("checks[kind]", &n(g, "require_publisher"));
        let checked = run(g, &format!("{}{checked}", head(g)), &[dynamic.as_str()]);
        assert_eq!(checked.state(&dynamic), &PROOF, "{g:?}");
        let first = out
            .text
            .lines()
            .position(|l| l.contains("dynamic_call(") || l.contains("dynamicCall("))
            .unwrap()
            + 1;
        let last = out
            .text
            .lines()
            .position(|l| l.contains("checks[kind]"))
            .unwrap()
            + 2;
        assert!(
            out.unknowns.iter().any(|u| u.cause == Cause::DynamicCall
                && u.function.as_ref().map(|f| f.qualified_symbol()) == Some(dynamic.as_str())),
            "{g:?}: {:?}",
            out.unknowns
        );
        // Nothing inside the function body is reported under the module.
        for u in &out.unknowns {
            let module = u
                .function
                .as_ref()
                .is_none_or(|f| f.qualified_symbol() == "<module>");
            let line = u.at.as_ref().map_or(0, |at| at.line().get() as usize);
            assert!(!(module && (first..=last).contains(&line)), "{g:?}: {u:?}");
        }
    }
}

#[test]
fn taint_module_level_subscript_still_taints() {
    for g in ALL {
        let out = file_with(g, &["module_subscript"]);
        assert!(!out.proves("straight"), "{g:?}");
        assert_eq!(
            causes(&out, "straight"),
            vec![Cause::UnsupportedConstruct],
            "{g:?}"
        );
    }
}

#[test]
fn taint_wrong_row_and_rebound_stay_negative() {
    let negatives = ["wrong_resource", "one_arm", "rebound", "sql_wrong_key"];
    for g in ALL {
        let mut extras = vec!["shadowed_check", "dynamic_call"];
        extras.extend(negatives);
        let out = file_with(g, &extras);
        // The controls are live: the file still proves `straight`.
        assert_eq!(out.state("straight"), &PROOF, "{g:?}");
        for name in negatives {
            let name = n(g, name);
            assert!(!out.states[&name].is_empty(), "{g:?} {name}");
            assert!(!out.proves(&name), "{g:?} {name}");
            assert_eq!(out.state(&name), &MISS, "{g:?} {name}");
        }
    }
}

/// A check inside a closure never proves, with or without a local of the guard's name,
/// so the first form pins its causes only. In the second form, which TypeScript
/// separates by cause, the local adds the unsupported construct.
#[test]
fn taint_nested_closure_under_local_stays_unproven() {
    for g in ALL {
        let out = file_with(g, &["nested_closure"]);
        assert_eq!(out.state("straight"), &PROOF, "{g:?}");
        assert_eq!(
            causes(&out, &n(g, "nested_closure")),
            vec![Cause::DynamicCall, Cause::OpaqueCall],
            "{g:?}"
        );
    }
    for g in TS_ONLY {
        let out = file_with(g, &["nested_closure_sink"]);
        assert_eq!(out.state("straight"), &PROOF, "{g:?}");
        assert_eq!(
            causes(&out, "nestedClosureSink::inner"),
            vec![
                Cause::InterproceduralNotSupported,
                Cause::UnsupportedConstruct
            ],
            "{g:?}"
        );
        assert_eq!(
            causes(
                &renamed(g, "nested_closure_sink"),
                "nestedClosureSink::inner"
            ),
            vec![Cause::InterproceduralNotSupported],
            "{g:?}"
        );
    }
}

#[test]
fn taint_read_before_local_stays_unproven() {
    for g in ALL {
        let out = file_with(g, &["read_before_local"]);
        assert_eq!(out.state("straight"), &PROOF, "{g:?}");
        let read = n(g, "read_before_local");
        assert_eq!(
            causes(&out, &read),
            vec![Cause::UnsupportedConstruct],
            "{g:?}"
        );
        // The opaque call after the check costs the proof under any name.
        assert_eq!(
            causes(&renamed(g, "read_before_local"), &read),
            vec![Cause::OpaqueCall],
            "{g:?}"
        );
        assert_only_the_name_costs(g, "read_before_plain_local", Cause::UnsupportedConstruct);
    }
}

/// `name` is Unknown with `cause`, and proves once its local has another name.
fn assert_only_the_name_costs(g: Grammar, name: &str, cause: Cause) {
    let out = file_with(g, &[name]);
    assert_eq!(out.state("straight"), &PROOF, "{g:?} {name}");
    assert_eq!(causes(&out, &n(g, name)), vec![cause], "{g:?} {name}");
    assert_eq!(
        renamed(g, name).state(&n(g, name)),
        &PROOF,
        "{g:?} {name} renamed"
    );
}

#[test]
fn taint_parameter_shadow_stays_local() {
    for g in ALL {
        assert_only_the_name_costs(g, "parameter_shadow", Cause::DynamicCall);
    }
}

#[test]
fn taint_var_in_nested_block_is_function_local() {
    for g in [Typescript, Tsx] {
        let out = file_with(g, &["var_in_block"]);
        assert_eq!(out.state("straight"), &PROOF, "{g:?}");
        // A `var` in a nested block is a gap under any name.
        assert_eq!(
            causes(&out, "varInBlock"),
            vec![Cause::UnsupportedConstruct],
            "{g:?}"
        );
        assert_only_the_name_costs(g, "var_after_check", Cause::UnsupportedConstruct);
    }
}

/// A TypeScript sink whose SQL text is a parameter, not a literal.
const TS_SQL_NONLITERAL: &str = "export function sqlNonliteral(user: User, doc: Document, status: string, statement: string): void {
  requirePublisher(user, doc);
  db.execute(statement, [status, doc.id]);
}
";

#[test]
fn located_binder_unknown_at_the_finding() {
    for g in [Typescript, Tsx] {
        let text = format!("{}{TS_SQL_NONLITERAL}", head(g));
        let out = run(g, &text, &["straight", "sqlNonliteral"]);
        assert_eq!(out.state("straight"), &PROOF, "{g:?}");
        assert_eq!(
            out.state("sqlNonliteral"),
            &TaskState::Unknown(vec![Cause::UnresolvedSql]),
            "{g:?}"
        );
        let finding = out
            .findings
            .iter()
            .find(|(key, _)| key.qualified_symbol() == "sqlNonliteral")
            .expect("sql finding");
        let records: Vec<&Unknown> = out
            .unknowns
            .iter()
            .filter(|u| u.cause == Cause::UnresolvedSql)
            .collect();
        assert_eq!(records.len(), 1, "{g:?}: {records:?}");
        assert_eq!(records[0].at.as_ref(), Some(&finding.1), "{g:?}");
        assert_eq!(records[0].function.as_ref(), Some(&finding.0), "{g:?}");
        // No other record is placed at a finding.
        let at_findings = out
            .unknowns
            .iter()
            .filter(|u| out.findings.iter().any(|(_, at)| u.at.as_ref() == Some(at)))
            .count();
        assert_eq!(at_findings, 1, "{g:?}");
    }
}

#[test]
fn lowering_gap_unknown_gets_no_finding_record() {
    // Each file-level gap degrades `straight` to UnsupportedConstruct. The
    // only UnsupportedConstruct records are the gap records, never one at a
    // finding, and the count is the gap record count measured with the
    // binder-record insert removed.
    for (g, extras, gaps) in [
        (Python, &["global_write"][..], 4),
        (Typescript, &["module_write"][..], 2),
        (Tsx, &["module_write"][..], 2),
    ] {
        let out = file_with(g, extras);
        assert!(
            matches!(out.state("straight"), TaskState::Unknown(c) if c.contains(&Cause::UnsupportedConstruct)),
            "{g:?}"
        );
        assert!(
            out.unknowns
                .iter()
                .all(|u| out.findings.iter().all(|(_, at)| u.at.as_ref() != Some(at))),
            "{g:?}: a record at a finding: {:?}",
            out.unknowns
        );
        let unsupported = out
            .unknowns
            .iter()
            .filter(|u| u.cause == Cause::UnsupportedConstruct)
            .count();
        assert_eq!(unsupported, gaps, "{g:?}: {:?}", out.unknowns);
    }
}

const PY_JOIN: &str = "

def distinct_join(user, doc, draft, use_draft):
    if use_draft:
        require_publisher(user, draft)
        target = draft
    else:
        require_publisher(user, doc)
        target = doc
    publish(target)
";

#[test]
fn reach_confined_python_gap_keeps_straight() {
    let out = run(
        Python,
        &format!("{PY_HEAD}{PY_JOIN}"),
        &["straight", "distinct_join"],
    );
    assert_eq!(out.state("straight"), &PROOF);
    // F itself stops at its gap and is never proved.
    assert!(!out.proves("distinct_join"));
    assert!(causes(&out, "distinct_join").contains(&Cause::UnsupportedConstruct));
}

#[test]
fn reach_python_escapes_keep_file() {
    for (why, text) in [
        (
            "module name in the gap",
            format!(
                "{PY_HEAD}{}",
                PY_JOIN.replace("target = draft", "target = publish")
            ),
        ),
        (
            "global in F",
            format!(
                "{PY_HEAD}{}",
                PY_JOIN.replace("    if use_draft:", "    global target\n    if use_draft:")
            ),
        ),
        (
            "module-level conditional assignment",
            format!("{PY_HEAD}\nif registry:\n    target = 1\n"),
        ),
    ] {
        let out = run(Python, &text, &["straight"]);
        assert!(!out.proves("straight"), "{why}");
        assert_eq!(
            causes(&out, "straight"),
            vec![Cause::UnsupportedConstruct],
            "{why}"
        );
    }
}

#[test]
fn reach_tsx_intrinsic_value_keeps_straight() {
    let out = run(
        Tsx,
        &format!("{TS_HEAD}export const banner = <p className=\"draft-banner\">Draft</p>;\n"),
        &["straight"],
    );
    assert_eq!(out.state("straight"), &PROOF);
    for value in ["<Banner />", "<p>{requirePublisher}</p>", "<ui.Banner />"] {
        let out = run(
            Tsx,
            &format!("{TS_HEAD}export const banner = {value};\n"),
            &["straight"],
        );
        assert!(!out.proves("straight"), "{value}");
        assert_eq!(
            causes(&out, "straight"),
            vec![Cause::UnsupportedConstruct],
            "{value}"
        );
    }
}

const PY_EXCEPT_HEAD: &str = "from docflow.auth import AccessDenied, require_publisher
from docflow.store import db, load_doc, pick, publish, registry


def straight(user, key):
    doc = load_doc(key)
    require_publisher(user, doc)
    publish(doc)
";

/// `failure_exits` as in the conformance corpus, with its except type
/// replaced by `ty`.
fn exits(ty: &str) -> String {
    format!(
        "

def failure_exits(user, key):
    doc = load_doc(key)
    try:
        require_publisher(user, doc)
    except {ty}:
        return
    publish(doc)
"
    )
}

/// The head plus `body`, with `straight` and every function named in
/// `entries` as entrypoints.
fn except_run(body: &str, entries: &[&str]) -> Out {
    let mut all = vec!["straight"];
    all.extend_from_slice(entries);
    run(Python, &format!("{PY_EXCEPT_HEAD}{body}"), &all)
}

/// A Python try statement whose handler type is not a plain name (a tuple
/// or a parenthesized type) is still a gap confined to its own function.
fn assert_try_gap(out: &Out, function: &str) {
    assert!(!out.proves(function), "{function}");
    assert_eq!(
        causes(out, function),
        vec![Cause::UnsupportedConstruct],
        "{function}"
    );
}

/// `straight` keeps the shared head's file-level outcome for a blocked
/// guard module.
fn assert_blocked(out: &Out, why: &str) {
    assert!(!out.proves("straight"), "{why}");
    assert_eq!(
        causes(out, "straight"),
        vec![Cause::UnsupportedConstruct],
        "{why}"
    );
}

#[test]
fn except_type_import_keeps_straight() {
    let out = except_run(&exits("AccessDenied"), &["failure_exits"]);
    assert_eq!(out.state("straight"), &PROOF);
    // The corpus verdict: typed handler dispatch lowers the try statement.
    assert_eq!(out.state("failure_exits"), &PROOF);
}

#[test]
fn except_type_as_binding_keeps_straight() {
    let out = except_run(&exits("AccessDenied as err"), &["failure_exits"]);
    assert_eq!(out.state("straight"), &PROOF);
    assert_eq!(out.state("failure_exits"), &PROOF);
}

#[test]
fn except_type_tuple_keeps_straight() {
    for ty in [
        "(AccessDenied, KeyError)",
        "(AccessDenied,)",
        "(AccessDenied)",
    ] {
        let out = except_run(&exits(ty), &["failure_exits"]);
        assert_eq!(out.state("straight"), &PROOF, "{ty}");
        assert_try_gap(&out, "failure_exits");
    }
}

/// The corpus verdict for `failure_swallowed`: typed handler dispatch lowers
/// the try statement, and the swallowed failure reaches the sink, so it is a
/// candidate and never proved.
#[test]
fn except_swallowed_never_proves() {
    let body = "

def failure_swallowed(user, doc):
    try:
        require_publisher(user, doc)
    except AccessDenied:
        pass
    publish(doc)
";
    let out = except_run(body, &["failure_swallowed"]);
    assert_eq!(out.state("straight"), &PROOF);
    assert!(!out.proves("failure_swallowed"));
    assert_eq!(
        out.state("failure_swallowed"),
        &TaskState::Resolved(ResolvedClass::StaticCandidate)
    );
}

#[test]
fn except_type_guard_name_still_blocks() {
    for ty in ["require_publisher", "(AccessDenied, require_publisher)"] {
        let out = except_run(&exits(ty), &["failure_exits"]);
        assert_blocked(&out, ty);
        assert_eq!(
            causes(&out, "failure_exits"),
            vec![Cause::UnsupportedConstruct],
            "{ty}"
        );
    }
}

#[test]
fn except_type_alias_still_blocks() {
    let body = format!("{}\n\nx = AccessDenied\n", exits("AccessDenied"));
    assert_blocked(&except_run(&body, &["failure_exits"]), "alias");
    // A call argument is a non-call reference too.
    let body = format!(
        "{}\n\ndef h(user):\n    db(AccessDenied)\n",
        exits("AccessDenied")
    );
    assert_blocked(&except_run(&body, &["failure_exits"]), "argument");
}

#[test]
fn except_type_attribute_still_blocks() {
    for (ty, tail) in [
        ("AccessDenied.Nested", ""),
        ("auth.AccessDenied", "\nimport docflow.auth as auth\n"),
    ] {
        let body = format!("{}{tail}", exits(ty));
        assert_blocked(&except_run(&body, &["failure_exits"]), ty);
    }
}

#[test]
fn except_type_call_still_blocks() {
    for ty in ["pick(AccessDenied)", "registry[AccessDenied]"] {
        assert_blocked(&except_run(&exits(ty), &["failure_exits"]), ty);
    }
}

/// `except*` parses as an `except_clause` with a `*` token, but its type has
/// no `ExceptionType` role and the try statement stays a gap whose text
/// names the import.
#[test]
fn except_group_still_blocks() {
    let out = except_run(&exits("AccessDenied").replace("except ", "except* "), &[]);
    assert_blocked(&out, "except*");
}

#[test]
fn except_type_rebind_still_blocks() {
    let body = format!("{}\nAccessDenied = registry\n", exits("AccessDenied"));
    assert_blocked(&except_run(&body, &["failure_exits"]), "rebind");
}

/// Controls: an unrelated except type, and the same import with no except
/// clause at all, leave `straight` proved.
#[test]
fn except_type_controls_keep_straight() {
    let out = except_run(&exits("ValueError"), &["failure_exits"]);
    assert_eq!(out.state("straight"), &PROOF);
    let out = except_run(
        &exits("X").replace(
            "    except X:\n        return\n",
            "    finally:\n        pass\n",
        ),
        &["failure_exits"],
    );
    assert!(!out.text.contains("except"));
    assert_eq!(out.state("straight"), &PROOF);
}

/// An except type bound to a parameter of the same spelling is not a read
/// of the import, so it keeps blocking as before.
#[test]
fn except_type_shadowed_name_still_blocks() {
    let body = exits("AccessDenied").replace(
        "def failure_exits(user, key):",
        "def failure_exits(user, key, AccessDenied):",
    );
    assert_blocked(&except_run(&body, &["failure_exits"]), "parameter");
}

/// `as require_publisher` binds a function-local name, so `straight` keeps
/// its module guard, and the handler's function is never proved.
#[test]
fn except_as_guard_name_never_proves() {
    for ty in ["Exception", "AccessDenied"] {
        let out = except_run(
            &exits(&format!("{ty} as require_publisher")),
            &["failure_exits"],
        );
        assert_eq!(
            causes(&out, "failure_exits"),
            vec![Cause::UnsupportedConstruct],
            "{ty}"
        );
        assert_eq!(out.state("straight"), &PROOF, "{ty}");
        // Only the name costs the proof.
        let out = except_run(&exits(&format!("{ty} as err")), &["failure_exits"]);
        assert_eq!(out.state("failure_exits"), &PROOF, "{ty}");
    }
}

// A block-scoped local in a function is confined to its top-level statement:
// it never degrades a different function. Module-level blocks and block
// functions keep their file-wide effect.
const TS_ONLY: [Grammar; 2] = [Typescript, Tsx];

fn assert_block_shadow(arm: &str) {
    for g in TS_ONLY {
        let out = file_with(g, &[arm]);
        assert_eq!(out.state("straight"), &PROOF, "{g:?}");
        let f = n(g, arm);
        assert!(!out.proves(&f), "{g:?}");
        assert_eq!(
            causes(&out, &f),
            vec![Cause::DynamicCall, Cause::OpaqueCall],
            "{g:?}"
        );
    }
}

#[test]
fn block_shadow_keeps_other_functions() {
    assert_block_shadow("block_shadow");
}

#[test]
fn typed_block_shadow_keeps_other_functions() {
    assert_block_shadow("typed_block_shadow");
}

#[test]
fn if_block_shadow_keeps_other_functions() {
    assert_block_shadow("if_block_shadow");
}

#[test]
fn unused_block_const_keeps_other_functions() {
    for g in TS_ONLY {
        let out = file_with(g, &["unused_block_const"]);
        assert_eq!(out.state("straight"), &PROOF, "{g:?}");
        assert!(!out.proves("unusedBlockConst"), "{g:?}");
        assert_eq!(out.state("unusedBlockConst"), &MISS, "{g:?}");
    }
}

#[test]
fn catch_param_shadow_keeps_other_functions() {
    for g in TS_ONLY {
        let out = file_with(g, &["catch_param_shadow"]);
        assert_eq!(out.state("straight"), &PROOF, "{g:?}");
        assert!(!out.proves("catchParamShadow"), "{g:?}");
        assert_eq!(out.state("catchParamShadow"), &MISS, "{g:?}");
    }
}

#[test]
fn block_shadow_outside_call_stays_unproven() {
    for g in TS_ONLY {
        let out = file_with(g, &["outside_call"]);
        assert_eq!(out.state("straight"), &PROOF, "{g:?}");
        assert!(!out.proves("outsideCall"), "{g:?}");
        assert_eq!(
            causes(&out, "outsideCall"),
            vec![Cause::UnsupportedConstruct],
            "{g:?}"
        );
    }
}

#[test]
fn module_block_shadow_stays_file_wide() {
    for g in TS_ONLY {
        let out = file_with(g, &["module_block"]);
        assert!(!out.proves("straight"), "{g:?}");
        assert_eq!(
            causes(&out, "straight"),
            vec![Cause::UnsupportedConstruct],
            "{g:?}"
        );
    }
}

#[test]
fn block_function_shadow_stays_file_wide() {
    for g in TS_ONLY {
        let out = file_with(g, &["block_function"]);
        assert!(!out.proves("straight"), "{g:?}");
        assert_eq!(
            causes(&out, "straight"),
            vec![Cause::UnsupportedConstruct],
            "{g:?}"
        );
    }
}

const PY_BLOCK_SHADOW_C1: &str = "

def shadowed_check_c1(user, doc, hooks):
    if True:
        require_publisher = hooks.lookup(\"publisher\")
        require_publisher(user, doc)
        publish(doc)
";

const PY_BLOCK_SHADOW_C2: &str = "

def shadowed_check_c2(user, doc, hooks, flag):
    if flag:
        require_publisher = hooks.lookup(\"publisher\")
        require_publisher(user, doc)
        publish(doc)
";

const PY_GLOBAL_IN_BLOCK: &str = "

def global_in_block(user, doc, hooks, flag):
    if flag:
        global require_publisher
        require_publisher = hooks
    publish(doc)
";

const PY_NONLOCAL_IN_BLOCK: &str = "

def nonlocal_in_block(user, doc, hooks, flag):
    require_publisher = hooks.lookup(\"publisher\")
    if flag:
        def inner():
            nonlocal require_publisher
            require_publisher = hooks
        inner()
    require_publisher(user, doc)
    publish(doc)
";

const PY_BLOCK_DEF: &str = "

def block_def(user, doc, flag):
    if flag:
        def require_publisher(u, d):
            pass
    publish(doc)
";

const PY_MODULE_BLOCK: &str = "

if registry:
    require_publisher = registry
";

const PY_NESTED_FUNCTION: &str = "

def nested_shadow(user, doc, hooks, flag):
    if flag:
        require_publisher = hooks.lookup(\"publisher\")

    def inner():
        require_publisher(user, doc)
        publish(doc)

    inner()
";

const PY_AFTER_SUITE: &str = "

def after_suite(user, doc, hooks, flag):
    if flag:
        require_publisher = hooks.lookup(\"publisher\")
    require_publisher(user, doc)
    publish(doc)
";

/// Six cascade triggers: a nested-suite assignment in one function.
const NESTED_SUITE_TRIGGERS: [&str; 6] = [
    PY_BLOCK_SHADOW_C1,
    PY_BLOCK_SHADOW_C2,
    "

def loader_equal_c1(user, doc_id, status):
    if True:
        doc = db.load_document(doc_id)
        require_publisher(user, doc)
        db.execute(\"UPDATE documents SET status = $1 WHERE id = $2\", [status, doc_id])
",
    "

def loader_equal_c2(user, doc_id, status, flag):
    if flag:
        doc = db.load_document(doc_id)
        require_publisher(user, doc)
        db.execute(\"UPDATE documents SET status = $1 WHERE id = $2\", [status, doc_id])
",
    "

def loader_other_c1(user, doc_id, other_id, status):
    if True:
        doc = db.load_document(doc_id)
        other = db.load_document(other_id)
        require_publisher(user, doc)
        db.execute(\"UPDATE documents SET status = $1 WHERE id = $2\", [status, other.id])
",
    "

def loader_other_c2(user, doc_id, other_id, status, flag):
    if flag:
        doc = db.load_document(doc_id)
        other = db.load_document(other_id)
        require_publisher(user, doc)
        db.execute(\"UPDATE documents SET status = $1 WHERE id = $2\", [status, other.id])
",
];

const PY_CONFORMANCE: &str = include_str!("../../../fixtures/conformance/python/cases.py");

fn py_defined(body: &str) -> Vec<&str> {
    body.lines()
        .filter_map(|l| l.strip_prefix("def "))
        .map(|l| &l[..l.find('(').unwrap()])
        .collect()
}

fn py_run(body: &str) -> Out {
    let mut entries = vec!["straight"];
    entries.extend(py_defined(body));
    run(Python, &format!("{PY_HEAD}{body}"), &entries)
}

/// Asserts `function` is Unknown with exactly the given causes.
fn py_unknown(out: &Out, function: &str, expected: &[Cause]) {
    assert!(!out.proves(function), "{function}");
    assert_eq!(causes(out, function), expected, "{function}");
}

#[test]
fn python_block_shadow_keeps_other_functions() {
    for (body, function) in [
        (PY_BLOCK_SHADOW_C1, "shadowed_check_c1"),
        (PY_BLOCK_SHADOW_C2, "shadowed_check_c2"),
    ] {
        let out = py_run(body);
        assert_eq!(out.state("straight"), &PROOF, "{function}");
        py_unknown(&out, function, &[Cause::UnsupportedConstruct]);
    }
}

#[test]
fn python_global_in_block_still_taints() {
    let out = py_run(PY_GLOBAL_IN_BLOCK);
    py_unknown(&out, "straight", &[Cause::UnsupportedConstruct]);
}

// Precision loss, recorded as a follow-up: a nonlocal statement keeps the
// file-wide gap scan, so `straight` is not proved either.
#[test]
fn python_nonlocal_in_block_stays_unproven() {
    let out = py_run(PY_NONLOCAL_IN_BLOCK);
    py_unknown(&out, "nonlocal_in_block", &[Cause::UnsupportedConstruct]);
    py_unknown(&out, "straight", &[Cause::UnsupportedConstruct]);
}

#[test]
fn python_block_def_stays_file_wide() {
    let out = py_run(PY_BLOCK_DEF);
    py_unknown(&out, "block_def", &[Cause::UnsupportedConstruct]);
    py_unknown(&out, "straight", &[Cause::UnsupportedConstruct]);
}

#[test]
fn python_module_level_block_assignment_stays_file_wide() {
    let out = py_run(PY_MODULE_BLOCK);
    py_unknown(&out, "straight", &[Cause::UnsupportedConstruct]);
}

#[test]
fn python_block_shadow_covers_nested_function() {
    let out = py_run(PY_NESTED_FUNCTION);
    assert_eq!(out.state("straight"), &PROOF);
    py_unknown(
        &out,
        "nested_shadow::inner",
        &[
            Cause::InterproceduralNotSupported,
            Cause::UnsupportedConstruct,
        ],
    );
}

#[test]
fn python_block_shadow_covers_calls_after_the_suite() {
    let out = py_run(PY_AFTER_SUITE);
    assert_eq!(out.state("straight"), &PROOF);
    py_unknown(&out, "after_suite", &[Cause::UnsupportedConstruct]);
}

fn conformance_with(trigger: &str) -> Out {
    let mut entries = vec!["straight", "wrong_resource"];
    entries.extend(py_defined(trigger));
    run_with(
        Python,
        &format!("{PY_CONFORMANCE}{trigger}"),
        &entries,
        PY_LOADER,
    )
}

// Each nested-suite shadow of the guard, appended alone to the conformance
// file, leaves the unrelated functions at their verdicts.
#[test]
fn python_block_shadow_kill_test() {
    let base = conformance_with("");
    assert_eq!(base.state("straight"), &PROOF);
    assert_eq!(base.state("wrong_resource"), &MISS);
    for trigger in &NESTED_SUITE_TRIGGERS[..2] {
        let out = conformance_with(trigger);
        for function in ["straight", "wrong_resource"] {
            assert_eq!(
                out.state(function),
                base.state(function),
                "{function} with {:?}",
                py_defined(trigger)
            );
        }
        py_unknown(&out, py_defined(trigger)[0], &[Cause::UnsupportedConstruct]);
    }
}

// A nested loader reads the imported receiver. Only its own function
// remains unsupported, even when the suite contains two loader calls.
#[test]
fn python_nested_loader_assignment_is_confined_to_its_function() {
    for trigger in &NESTED_SUITE_TRIGGERS[2..] {
        let out = conformance_with(trigger);
        assert_eq!(out.state("straight"), &PROOF, "{trigger}");
        assert_eq!(out.state("wrong_resource"), &MISS, "{trigger}");
        py_unknown(&out, py_defined(trigger)[0], &[Cause::UnsupportedConstruct]);
    }
}

const PY_BEFORE_SUITE: &str = "

def before_suite(user, doc, hooks, flag):
    require_publisher(user, doc)
    publish(doc)
    if flag:
        require_publisher = hooks.lookup(\"publisher\")
";

const PY_NESTED_BEFORE_SUITE: &str = "

def nested_before(user, doc, hooks, flag):
    def inner():
        require_publisher(user, doc)
        publish(doc)

    inner()
    if flag:
        require_publisher = hooks.lookup(\"publisher\")
";

// The assignment makes the name local to the whole function, so a call that
// precedes the suite does not reach the imported guard either.
#[test]
fn python_block_shadow_covers_calls_before_the_suite() {
    let out = py_run(PY_BEFORE_SUITE);
    assert_eq!(out.state("straight"), &PROOF);
    py_unknown(&out, "before_suite", &[Cause::UnsupportedConstruct]);
    let out = py_run(PY_NESTED_BEFORE_SUITE);
    assert_eq!(out.state("straight"), &PROOF);
    py_unknown(
        &out,
        "nested_before::inner",
        &[
            Cause::InterproceduralNotSupported,
            Cause::UnsupportedConstruct,
        ],
    );
}

const PY_SHADOW_IN_NESTED_DEF: &str = "

def outer_call(user, doc, hooks, flag):
    def inner(hooks, flag):
        if flag:
            require_publisher = hooks.lookup(\"publisher\")

    inner(hooks, flag)
    require_publisher(user, doc)
    publish(doc)
";

// The whole top-level statement of the gap fails closed,
// including the enclosing function of a nested def that holds the gap.
#[test]
fn python_block_shadow_covers_the_enclosing_function() {
    let out = py_run(PY_SHADOW_IN_NESTED_DEF);
    assert_eq!(out.state("straight"), &PROOF);
    py_unknown(&out, "outer_call", &[Cause::UnsupportedConstruct]);
}
