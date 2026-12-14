//! SQL-form sinks. Only a known, unmapped target or statement kind can
//! leave discovery without a task. Preserve the action and slot as soon
//! as each is known, including on a subsequent binding failure.

use veryn_core::{
    evidence::UnknownCause as Cause,
    ir::{AllocKind, ConstValue, FunctionIr, Instr, InstrRef, Operand},
};
use veryn_lang::{sql, ts::lower::LiteralKind};

use super::{Scope, input::CallRecord};
use crate::{
    perm::compile::{self, Evaluation, Resource, Sink},
    policy::{Dialect, PolicyRule, SqlSink, StatementKind},
};

fn cause(error: sql::Error) -> Cause {
    match error {
        sql::Error::MissingKey | sql::Error::UnsupportedMarker => Cause::UnboundResource,
        sql::Error::Syntax | sql::Error::UnsupportedSql => Cause::UnsupportedSql,
    }
}

/// `pyformat` is true only for a Python host with a parameters argument:
/// psycopg rewrites `%s` only when parameters are passed, and no other host
/// driver in scope uses the style, so everywhere else `%s` stays unsupported.
fn parse(dialect: Dialect, value: Option<&Operand>, pyformat: bool) -> Result<sql::Parsed, Cause> {
    let Some(Operand::Const(ConstValue::Str(text))) = value else {
        return Err(Cause::UnresolvedSql);
    };
    let dialect = match dialect {
        Dialect::Postgres => sql::Dialect::Postgres,
        Dialect::Sqlite => sql::Dialect::Sqlite,
        Dialect::Generic | Dialect::MySql => return Err(Cause::UnsupportedSql),
    };
    if pyformat && dialect == sql::Dialect::Postgres && sql::pyformat::uses_pyformat(text) {
        let normalized = sql::pyformat::normalize(text).map_err(cause)?;
        return sql::parse(dialect, &normalized.text).map_err(cause);
    }
    sql::parse(dialect, text).map_err(cause)
}

/// Decided from the call site's file, the only host signal the binder has.
/// Anything not named as a Python source is not Python (fail closed).
fn python_host(call: &CallRecord<'_>) -> bool {
    let path = call.site.function().repo_path().as_str();
    path.ends_with(".py") || path.ends_with(".pyi")
}

fn kind(parsed: &sql::Parsed) -> StatementKind {
    match parsed.kind() {
        sql::Kind::Update => StatementKind::Update,
        sql::Kind::Delete => StatementKind::Delete,
        sql::Kind::Select => StatementKind::Select,
        sql::Kind::Insert => StatementKind::Insert,
    }
}

fn placeholder(parsed: &sql::Parsed, key: &str) -> Result<u32, Cause> {
    let slot = match parsed.kind() {
        sql::Kind::Insert => sql::extract_parent(parsed, key),
        _ => sql::extract(parsed, key),
    }
    .map_err(cause)?;
    u32::try_from(slot)
        .ok()
        .and_then(|n| n.checked_add(1))
        .ok_or(Cause::UnsupportedSql)
}

fn instruction(f: &FunctionIr, at: InstrRef) -> Option<&Instr> {
    f.block(at.block)?.instrs().get(at.index as usize)
}

fn params(
    f: &FunctionIr,
    value: Option<&Operand>,
    literal: Option<LiteralKind>,
    slots: usize,
) -> Result<InstrRef, Cause> {
    let (Some(Operand::Local(local)), Some(LiteralKind::DenseArray(at))) = (value, literal) else {
        return Err(Cause::UnboundResource);
    };
    let Some(Instr::Alloc {
        dst,
        kind: AllocKind::Array(elements),
    }) = instruction(f, at)
    else {
        return Err(Cause::UnboundResource);
    };
    if dst != local {
        return Err(Cause::UnboundResource);
    }
    if elements.len() != slots {
        return Err(Cause::UnsupportedSql);
    }
    Ok(at)
}

impl Scope<'_> {
    pub(super) fn sql(
        &self,
        call: &CallRecord<'_>,
        rule: &SqlSink,
    ) -> Result<Option<Evaluation>, compile::Error> {
        let site = call.site;
        let mut causes = self.entry.causes.clone();
        causes.extend(rule.unsupported_cause());
        if call.optional_import.is_some() {
            causes.insert(Cause::UnsupportedConstruct);
        }

        // A failed lowering can retain the site without any of its operands.
        let (Some(f), Some(&(at, callee, _))) = (self.function, self.calls.get(site)) else {
            if causes.is_empty() {
                causes.insert(Cause::UnsupportedConstruct);
            }
            return self
                .unknown(site, "?".into(), "sql-unbound".into(), causes)
                .map(Some);
        };
        let Some(Instr::Call { args, .. }) = instruction(f, at) else {
            return Err(compile::Error::InvalidSink);
        };
        let spread = self.func.spread.get(site);
        let shifted = |i: u32| spread.is_some_and(|s| s.iter().any(|&n| n <= i as usize));
        let literal = |i: u32| {
            let arg = self.func.literals.get(site)?.get(&(i as usize))?;
            (arg.call == at && !shifted(i)).then_some(arg.kind)
        };
        let sql = args
            .get(rule.sql_arg as usize)
            .filter(|_| literal(rule.sql_arg) == Some(LiteralKind::String));
        // The parameter values: one array argument, or (varargs) every
        // argument from `params_from_arg` on, which a spread anywhere makes
        // uncountable.
        let any_spread = spread.is_some_and(|s| !s.is_empty());
        let (values, params_shifted) = match (rule.params_arg, rule.params_from_arg) {
            (Some(index), None) => (
                args.get(index as usize).filter(|_| !shifted(index)),
                shifted(index),
            ),
            (None, Some(from)) => (args.get(from as usize).filter(|_| !any_spread), any_spread),
            _ => return Err(compile::Error::InvalidSink),
        };
        if values.is_none() {
            causes.insert(Cause::UnboundResource);
        }
        causes.extend(super::callee_issue(
            call,
            callee,
            shifted(rule.sql_arg) || params_shifted,
        ));

        let pyformat = values.is_some() && python_host(call);
        let parsed = match parse(rule.dialect, sql, pyformat) {
            Ok(parsed) => parsed,
            Err(error) => {
                causes.insert(error);
                return self
                    .unknown(site, "?".into(), "sql-unbound".into(), causes)
                    .map(Some);
            }
        };
        let table = parsed.table().join(".");
        let Some(target) = rule.tables.get(&table) else {
            return Ok(None);
        };
        let Some(action) = target.action_for.get(&kind(&parsed)) else {
            return Ok(None);
        };

        // An INSERT creates the row, so it is checked on the declared parent
        // key, never on the row key. Without one it stays unsupported.
        let column = match parsed.kind() {
            sql::Kind::Insert => target.parent_key.as_ref().ok_or(Cause::UnsupportedSql),
            _ => Ok(&target.key),
        };
        let bound = column.and_then(|column| Ok((column.clone(), placeholder(&parsed, column)?)));
        let (column, placeholder) = match bound {
            Ok(bound) => bound,
            Err(error) => {
                causes.insert(error);
                return self
                    .unknown(site, action.clone(), "sql-unbound".into(), causes)
                    .map(Some);
            }
        };
        if let Some(from) = rule.params_from_arg {
            // Varargs: marker `$k` is argument `from + k - 1`, and the call
            // passes exactly one argument per parameter slot.
            let Some(index) = from.checked_add(placeholder - 1) else {
                causes.insert(Cause::UnboundResource);
                return self
                    .unknown(site, action.clone(), "sql-unbound".into(), causes)
                    .map(Some);
            };
            let resource = Resource::SqlKey {
                index,
                table,
                column,
                placeholder,
            };
            if args.len() != from as usize + parsed.slots() {
                causes.insert(Cause::UnboundResource);
            }
            if causes.is_empty() {
                let principal = self
                    .entry
                    .principal
                    .clone()
                    .ok_or(compile::Error::InvalidSink)?;
                let sink = Sink {
                    at,
                    site: site.clone(),
                    action: action.clone(),
                    principal,
                    resource,
                };
                return self.check(f, &sink, None).map(Some);
            }
            return self
                .unknown(site, action.clone(), resource.binding(), causes)
                .map(Some);
        }
        let params_arg = rule.params_arg.ok_or(compile::Error::InvalidSink)?;
        let resource = Resource::SqlKey {
            index: params_arg,
            table,
            column,
            placeholder,
        };
        match params(f, values, literal(params_arg), parsed.slots()) {
            Ok(array) if causes.is_empty() => {
                let principal = self
                    .entry
                    .principal
                    .clone()
                    .ok_or(compile::Error::InvalidSink)?;
                let sink = Sink {
                    at,
                    site: site.clone(),
                    action: action.clone(),
                    principal,
                    resource,
                };
                return self.check(f, &sink, Some(array)).map(Some);
            }
            Ok(array) => causes.extend(resource.diagnose_array(f, self.policy, at, array).err()),
            Err(error) => {
                causes.insert(error);
            }
        }
        self.unknown(site, action.clone(), resource.binding(), causes)
            .map(Some)
    }
}

#[test]
fn sql_literals_must_link_to_this_call_and_its_actual_array() {
    use crate::{
        bind,
        perm::transfer::{CallClass, CallModel},
        policy,
    };
    use veryn_core::{
        id::{ContentDigest, RepoPath},
        task::{ResolvedClass, TaskState},
    };
    use veryn_lang::ts::lower::{self, Lowered};

    let policy = policy::parse(
        r#"schema_version=0
[[entrypoint]]
match={file="a.ts",export="go"}
principal="param:0"
[[guard]]
callee={import="p",name="guard"}
kind="throws"
establishes={pred="Admin",args=["arg:0","arg:1"]}
[[implies]]
from="Admin(p,r)"
to="Allowed(p,'write',r)"
[[sink]]
callee={import="p",name="query"}
sql_arg=0
params_arg=1
dialect="sqlite"
[sink.tables.t]
key="id"
action_for={UPDATE="write"}
"#,
    )
    .unwrap();
    let model = CallModel::new(&policy);
    let src = br#"import {guard,query} from 'p';
export function go(u,x,y) { guard(u,x);query("UPDATE t SET v=1 WHERE id=?", [x], [x]); }"#;
    let file = lower::file(&RepoPath::new("a.ts").unwrap(), src, |call| {
        bind::classify(&model, call)
    })
    .unwrap();
    let call = file
        .symbols
        .calls
        .iter()
        .find(|c| c.site.callee_hint() == "query")
        .unwrap();
    let CallClass::Sink(rule) = model.classify(call.resolved.as_ref().unwrap()) else {
        panic!()
    };
    let key = call.site.function();
    let evaluate = |input: &Lowered| {
        let input = bind::input::BindingInput::from_oxc(input);
        let record = input.calls.iter().find(|c| c.site == &call.site).unwrap();
        let scope = Scope::new(&input, key, &policy, &model, ContentDigest::of_bytes(src)).unwrap();
        scope.sql(record, rule).unwrap().unwrap().task.state
    };
    assert_eq!(
        evaluate(&file),
        TaskState::Resolved(ResolvedClass::EstablishedUnderModel)
    );
    for (slot, cause) in [(0, Cause::UnresolvedSql), (1, Cause::UnboundResource)] {
        for missing in [false, true] {
            let mut copy = file.clone();
            let args = copy
                .locations
                .get_mut(key)
                .unwrap()
                .literals
                .get_mut(&call.site)
                .unwrap();
            if missing {
                args.remove(&slot).unwrap();
            } else {
                args.get_mut(&slot).unwrap().call.index += 1;
            }
            assert_eq!(evaluate(&copy), TaskState::Unknown(vec![cause]));
        }
    }
    let mut copy = file.clone();
    let args = copy
        .locations
        .get_mut(key)
        .unwrap()
        .literals
        .get_mut(&call.site)
        .unwrap();
    // The decoy is a real array holding the guarded key, but it is not this
    // argument's array, so the key is unbound (a proof here would be false).
    args.insert(1, args[&2]);
    assert_eq!(
        evaluate(&copy),
        TaskState::Unknown(vec![Cause::UnboundResource])
    );
}
