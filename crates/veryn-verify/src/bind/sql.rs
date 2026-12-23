//! SQL-form sinks. Only a known, unmapped target or statement kind can
//! leave discovery without a task. Preserve the action and slot as soon
//! as each is known, including on a subsequent binding failure.

use veryn_core::{
    evidence::UnknownCause as Cause,
    id::SiteKey,
    ir::{AllocKind, ConstValue, FunctionIr, Instr, InstrRef, Operand},
};
use veryn_lang::{sql, ts::lower::LiteralKind};

use super::{Scope, input::CallRecord};
use crate::{
    perm::compile::{self, Evaluation, Resource, Sink},
    policy::{Dialect, PolicyRule, SinkTable, SqlSink, StatementKind},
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
fn python_host(site: &SiteKey) -> bool {
    let path = site.function().repo_path().as_str();
    path.ends_with(".py") || path.ends_with(".pyi")
}

/// The table of the rule that the call reads with a plain `SELECT`, so that its result holds
/// stored rows of this table, or `None`. A statement that is not a literal here is not known to.
/// Every returned column must be a plain column too: `$1 AS owner_id` puts a value of the
/// caller into the row.
pub(crate) fn selects_rows(rule: &SqlSink, site: &SiteKey, args: &[Operand]) -> Option<String> {
    let has_params = match (rule.params_arg, rule.params_from_arg) {
        (Some(index), None) | (None, Some(index)) => args.len() > index as usize,
        _ => false,
    };
    let sql = args.get(rule.sql_arg as usize);
    let parsed = parse(rule.dialect, sql, has_params && python_host(site)).ok()?;
    let table = parsed.table().join(".");
    (parsed.plain_read()
        && rule.tables.contains_key(&table)
        && matches!(sql, Some(Operand::Const(ConstValue::Str(text))) if plain_columns(text)))
    .then_some(table)
}

/// Whether the text between `SELECT` and the first `FROM` is a list of `*` and unquoted
/// column names. Anything else, also an alias or a comment, is refused without a closer look.
fn plain_columns(text: &str) -> bool {
    let mut words = text.split_ascii_whitespace();
    if !words
        .next()
        .is_some_and(|word| word.eq_ignore_ascii_case("select"))
    {
        return false;
    }
    let list: Vec<&str> = words
        .take_while(|word| !word.eq_ignore_ascii_case("from"))
        .collect();
    list.join(" ").split(',').map(str::trim).all(|column| {
        let name = column.strip_suffix(".*").unwrap_or(column);
        column == "*"
            || name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
                && name
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.'))
    })
}

fn kind(parsed: &sql::Parsed) -> StatementKind {
    match parsed.kind() {
        sql::Kind::Update => StatementKind::Update,
        sql::Kind::Delete => StatementKind::Delete,
        sql::Kind::Select => StatementKind::Select,
        sql::Kind::Insert => StatementKind::Insert,
    }
}

// Only a missing usable equality allows fallback. In particular, an
// ambiguous key or unsupported marker must not be hidden by another key.
fn binding(parsed: &sql::Parsed, target: &SinkTable) -> Result<(String, u32, bool), Cause> {
    if parsed.kind() == sql::Kind::Insert {
        let parent = target.parent_key.as_ref().ok_or(Cause::UnsupportedSql)?;
        let slot = sql::extract_parent(parsed, parent).map_err(cause)?;
        return Ok((parent.clone(), placeholder(slot)?, false));
    }
    for column in std::iter::once(&target.key).chain(&target.alternate_keys) {
        match sql::extract(parsed, column) {
            Ok(slot) => return Ok((column.clone(), placeholder(slot)?, column != &target.key)),
            Err(sql::Error::MissingKey) => continue,
            Err(error) => return Err(cause(error)),
        }
    }
    Err(Cause::UnboundResource)
}

/// Whether an UPDATE assigns a column that says which row this is or who owns
/// it. The guard covers the row the WHERE clause selects, not the new value.
/// SQLite also writes an `INTEGER PRIMARY KEY` under its row id names. The
/// reverse holds too: if the policy names a key by a row id name, any column
/// of the UPDATE may be that `INTEGER PRIMARY KEY`, and nothing here says which.
fn moves_row(parsed: &sql::Parsed, target: &SinkTable, dialect: Dialect) -> bool {
    let roles = || {
        std::iter::once(&target.key)
            .chain(&target.parent_key)
            .chain(&target.alternate_keys)
    };
    let row_id = |name: &str| {
        dialect == Dialect::Sqlite
            && (parsed.assigns(name) || roles().any(|column| column.eq_ignore_ascii_case(name)))
    };
    parsed.kind() == sql::Kind::Update
        && (roles().any(|column| parsed.assigns(column))
            || ["rowid", "_rowid_", "oid"].into_iter().any(row_id))
}

/// Whether two table names can mean the same table: their parts are equal from
/// the right as far as both have parts, ignoring ASCII case. Without a schema
/// veryn cannot tell whether they do mean the same one.
fn may_be_same(a: &str, b: &str) -> bool {
    a.rsplit('.')
        .zip(b.rsplit('.'))
        .all(|(a, b)| a.eq_ignore_ascii_case(b))
}

/// The action of the first policy table, in name order, that `table` may mean
/// under another spelling and that has an action for `kind`.
fn respelled_action<'r>(rule: &'r SqlSink, table: &str, kind: StatementKind) -> Option<&'r String> {
    rule.tables
        .iter()
        .filter(|(name, _)| may_be_same(name, table))
        .find_map(|(_, target)| target.action_for.get(&kind))
}

/// Whether a joined table may be the policy table `name`: the last parts are
/// equal, ignoring ASCII case. Wider than [`may_be_same`], so that a join under
/// another schema fails closed too.
fn joins(name: &str, joined: &[String]) -> bool {
    let written = joined.join(".");
    name.rsplit('.')
        .next()
        .zip(written.rsplit('.').next())
        .is_some_and(|(policy, last)| policy.eq_ignore_ascii_case(last))
}

/// The SELECT action of the first joined table that is a policy table. A
/// joined name matches a policy table by its last component, ignoring ASCII
/// case, so a join of a policy table under another spelling fails closed.
fn joined_policy_action<'r>(parsed: &sql::Parsed, rule: &'r SqlSink) -> Option<&'r String> {
    parsed.joined().iter().find_map(|joined| {
        rule.tables.iter().find_map(|(name, table)| {
            joins(name, joined)
                .then(|| table.action_for.get(&StatementKind::Select))
                .flatten()
        })
    })
}

/// Whether the policy declares this joined table `reference` for SELECT, under
/// exactly the name the statement writes. A joined name whose last component
/// also names another policy table, in any ASCII case, is ambiguous, so it does
/// not count.
fn joins_reference_table(joined: &[String], rule: &SqlSink) -> bool {
    let mut named = rule.tables.iter().filter(|(name, _)| joins(name, joined));
    let (Some((name, table)), None) = (named.next(), named.next()) else {
        return false;
    };
    name.split('.').eq(joined.iter().map(String::as_str))
        && table.action_for.contains_key(&StatementKind::Select)
        && declares_select(table)
}

/// Whether every joined policy table is declared `reference`. A joined table
/// that is not in the policy does not count here.
fn joins_only_references(parsed: &sql::Parsed, rule: &SqlSink) -> bool {
    parsed.joined().iter().all(|joined| {
        joins_reference_table(joined, rule) || !rule.tables.keys().any(|name| joins(name, joined))
    })
}

/// Whether the statement also reads a table that the policy does not declare
/// `reference`: one with no action for SELECT, or one that is not in the policy
/// at all. The guard covers the row of the first table only, and nothing says
/// who may read the rows of the other one.
fn joins_undeclared(parsed: &sql::Parsed, rule: &SqlSink) -> bool {
    !parsed
        .joined()
        .iter()
        .all(|joined| joins_reference_table(joined, rule))
}

fn declares_select(table: &SinkTable) -> bool {
    table
        .reference
        .as_ref()
        .is_some_and(|reference| reference.kinds.contains(&StatementKind::Select))
}

/// Whether the statement returns nothing but rows of `target` whose declared owner column
/// equals the bound parameter, and the owner may do `action` on them. Each condition
/// closes a hole of its own: an UPDATE or DELETE, a row lock or an unknown function, and a
/// second table can bind the owner column too. The joins are asked for themselves and not
/// through [`joined_policy_action`], which finds no table without a SELECT action.
fn reads_owned_rows(
    parsed: &sql::Parsed,
    target: &SinkTable,
    action: &str,
    column: &str,
    alternate: bool,
) -> bool {
    parsed.kind() == sql::Kind::Select
        && parsed.plain()
        && parsed.joined().is_empty()
        && !alternate
        && target
            .owner
            .as_ref()
            .is_some_and(|owner| owner.column == column && owner.actions.contains(action))
}

fn placeholder(slot: usize) -> Result<u32, Cause> {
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

        let pyformat = values.is_some() && python_host(call.site);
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
        // A joined policy table's rows are read without a bound key, so the
        // site stays Unknown, even when the primary table is not a policy
        // table (the obligation must not vanish). Only joined tables that are
        // all declared `reference` leave the primary table's own rule to
        // decide, and a proof then also rests on that declaration.
        let mut joins_reference = false;
        if let Some(joined) = joined_policy_action(&parsed, rule) {
            let primary = rule
                .tables
                .get(&table)
                .and_then(|target| target.action_for.get(&kind(&parsed)));
            joins_reference = primary.is_some()
                && parsed.kind() == sql::Kind::Select
                && self.capture.is_none()
                && causes.is_empty()
                && parsed.plain()
                && joins_only_references(&parsed, rule);
            if !joins_reference {
                causes.insert(Cause::UnsupportedSql);
                return self
                    .unknown(
                        site,
                        primary.unwrap_or(joined).clone(),
                        "sql-unbound".into(),
                        causes,
                    )
                    .map(Some);
            }
        }
        let Some(target) = rule.tables.get(&table) else {
            // Another spelling of a policy table's name may mean that table,
            // so the call keeps an obligation and is never judged.
            let Some(action) = respelled_action(rule, &table, kind(&parsed)) else {
                return Ok(None);
            };
            causes.insert(Cause::UnsupportedSql);
            return self
                .unknown(site, action.clone(), "sql-unbound".into(), causes)
                .map(Some);
        };
        let Some(action) = target.action_for.get(&kind(&parsed)) else {
            return Ok(None);
        };

        // A declared reference table is readable by every principal, so a
        // SELECT that reads only this table needs no key. Only a call that would otherwise be fully
        // checkable qualifies; anything else takes the keyed path unchanged.
        let statement = kind(&parsed);
        let declared = target
            .reference
            .as_ref()
            .is_some_and(|reference| reference.kinds.contains(&statement));
        if declared
            && statement == StatementKind::Select
            && self.capture.is_none()
            && causes.is_empty()
            && parsed.plain_read()
        {
            let params_ok = match (rule.params_arg, rule.params_from_arg) {
                (Some(index), None) => params(f, values, literal(index), parsed.slots()).is_ok(),
                (None, Some(from)) => args.len() == from as usize + parsed.slots(),
                _ => false,
            };
            if params_ok {
                self.entry
                    .principal
                    .as_ref()
                    .ok_or(compile::Error::InvalidSink)?;
                return self
                    .declared_reference(site, action.clone(), &table)
                    .map(Some);
            }
        }

        let (column, placeholder, alternate) = match binding(&parsed, target) {
            Ok(bound) => bound,
            Err(error) => {
                causes.insert(error);
                return self
                    .unknown(site, action.clone(), "sql-unbound".into(), causes)
                    .map(Some);
            }
        };
        // The object a declared loader returns may be one that the caller supplied, the
        // principal included, and a write to it is not followed to the caller's name for
        // it. So no policy with a loader gets an owner proof.
        let owner = self.entry.principal_id.as_ref().filter(|_| {
            self.capture.is_none()
                && !self.policy.declares_loader()
                && reads_owned_rows(&parsed, target, action, &column, alternate)
        });
        // The guard on the key does not cover all that the statement does, so it is no
        // proof. A finding stays one: the key itself is not guarded then.
        let uncovered = parsed.opaque_call()
            || moves_row(&parsed, target, rule.dialect)
            || joins_undeclared(&parsed, rule);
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
                alternate,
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
                    opaque_sql: uncovered,
                };
                return self.check(f, &sink, None, joins_reference, owner).map(Some);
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
            alternate,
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
                    opaque_sql: uncovered,
                };
                return self
                    .check(f, &sink, Some(array), joins_reference, owner)
                    .map(Some);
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
