use super::{
    Dialect, Error, Kind, Parsed,
    parse::{components, ident},
};
use Error::{MissingKey, UnsupportedMarker, UnsupportedSql};
use sqlparser::{
    ast::{
        AssignmentTarget, BinaryOperator as Op, CastKind, DataType, Expr, FunctionArg,
        FunctionArgExpr, FunctionArguments, GroupByExpr, InTarget, Insert, LimitClause, LockClause,
        LockType, ObjectName, OrderBy, OrderByKind, OrderBySort, Query, SelectItem, SetExpr,
        Statement, UnaryOperator, Value, Values,
    },
    tokenizer::{Span, Token, TokenWithSpan},
};
use std::collections::BTreeMap;

/// Return the zero-based parameter slot of the sole direct key equality.
/// An INSERT has no existing row to key, so it never binds here; see
/// [`extract_parent`].
pub fn extract(parsed: &Parsed, key: &str) -> Result<usize, Error> {
    if parsed.kind == Kind::Insert {
        return Err(UnsupportedSql);
    }
    sole(parsed, key)
}

/// Return the zero-based parameter slot of the value an INSERT writes into
/// the parent-key column. Any other statement kind is unsupported here.
pub fn extract_parent(parsed: &Parsed, column: &str) -> Result<usize, Error> {
    if parsed.kind != Kind::Insert {
        return Err(UnsupportedSql);
    }
    sole(parsed, column)
}

fn sole(parsed: &Parsed, key: &str) -> Result<usize, Error> {
    let pairs = parsed.equalities.as_ref().map_err(|e| *e)?;
    let mut matches = pairs.iter().filter(|(column, _)| column == key);
    let (_, slot) = matches.next().ok_or(MissingKey)?;
    if matches.next().is_some() {
        return Err(UnsupportedSql);
    }
    slot.ok_or(MissingKey)
}

/// Lexical order includes every marker, independently of AST traversal order.
/// Remove each matched span exactly once so skipped or synthetic markers fail.
pub(super) struct Markers {
    by_span: BTreeMap<Span, (String, usize)>,
    dialect: Dialect,
    pub slots: usize,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Style {
    Dollar,
    Bare,
    Numbered,
    Named(char),
}

fn style(token: &Token) -> Option<Style> {
    match token {
        Token::Question => Some(Style::Bare),
        Token::Colon => Some(Style::Named(':')),
        Token::AtSign => Some(Style::Named('@')),
        Token::Placeholder(s) if s == "?" => Some(Style::Bare),
        Token::Placeholder(s) if s.starts_with('?') => Some(Style::Numbered),
        Token::Placeholder(s)
            if s.strip_prefix('$')
                .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())) =>
        {
            Some(Style::Dollar)
        }
        Token::Placeholder(s) => Some(Style::Named(s.chars().next()?)),
        _ => None,
    }
}

impl Markers {
    pub fn new(dialect: Dialect, tokens: &[TokenWithSpan]) -> Result<Self, Error> {
        let mut styles = tokens.iter().filter_map(|t| style(&t.token));
        if let Some(first) = styles.next() {
            if styles.any(|other| first != other) {
                return Err(UnsupportedSql);
            }
            match (dialect, first) {
                (Dialect::Sqlite, Style::Bare) | (Dialect::Postgres, Style::Dollar) => {}
                (_, Style::Named(_)) | (Dialect::Sqlite, Style::Numbered) => {
                    return Err(UnsupportedMarker);
                }
                _ => return Err(UnsupportedSql),
            }
        }
        let mut by_span: BTreeMap<Span, (String, usize)> = BTreeMap::new();
        let mut slots = 0;
        for token in tokens {
            let Token::Placeholder(text) = &token.token else {
                continue;
            };
            let slot = match dialect {
                Dialect::Sqlite if text == "?" => by_span.len(),
                Dialect::Sqlite => return Err(UnsupportedMarker),
                Dialect::Postgres => text
                    .strip_prefix('$')
                    .filter(|s| s.bytes().all(|b| b.is_ascii_digit()))
                    .and_then(|s| s.parse::<usize>().ok())
                    .and_then(|n| n.checked_sub(1))
                    .ok_or(UnsupportedMarker)?,
            };
            let span = token.span;
            if span.start.line == 0
                || span.start.column == 0
                || span.start >= span.end
                || by_span
                    .last_key_value()
                    .is_some_and(|(prior, _)| prior.end > span.start)
            {
                return Err(UnsupportedSql);
            }
            by_span.insert(span, (text.clone(), slot));
            slots = slots.max(slot + 1);
        }
        Ok(Self {
            by_span,
            dialect,
            slots,
        })
    }
}

/// A table joined onto a SELECT's primary table. Its columns are readable,
/// but never a key, and its `ON` condition never binds.
pub(super) struct Joined<'a> {
    pub table: Vec<String>,
    pub alias: Option<&'a str>,
    pub on: &'a Expr,
}

struct Scope<'a> {
    table: &'a [String],
    alias: Option<&'a str>,
    joined: &'a [Joined<'a>],
    markers: Markers,
    /// No row lock, and no call or cast outside the built-in lists so far.
    plain: bool,
    /// A call or cast outside the built-in lists was accepted.
    opaque: bool,
}

/// Whether `prefix` names a relation with this table and alias.
fn sees(table: &[String], alias: Option<&str>, prefix: &[String]) -> bool {
    match alias {
        Some(alias) => prefix == [alias],
        None => prefix == table || (prefix.len() == 1 && prefix.last() == table.last()),
    }
}

/// Built-in functions that compute only from their arguments: they read no
/// table, run no SQL text and write nothing. Each with the fewest and the most
/// arguments that count as the built-in: with another number the name can be a
/// function that the database or the application defines. `length` with an
/// encoding, which PostgreSQL has for `bytea`, is left out.
const PLAIN_FUNCTIONS: [(&str, usize, usize); 12] = [
    ("abs", 1, 1),
    ("avg", 1, 1),
    ("ceil", 1, 1),
    ("concat", 1, usize::MAX),
    ("count", 1, 1),
    ("floor", 1, 1),
    ("length", 1, 1),
    ("lower", 1, 1),
    ("nullif", 2, 2),
    ("round", 1, 2),
    ("sum", 1, 1),
    ("upper", 1, 1),
];

/// The same for PostgreSQL only.
const POSTGRES_FUNCTIONS: [(&str, usize, usize); 3] =
    [("coalesce", 1, usize::MAX), ("max", 1, 1), ("min", 1, 1)];

/// The same for SQLite only, where `max` and `min` also compare values of one
/// row and `coalesce` needs two arguments.
const SQLITE_FUNCTIONS: [(&str, usize, usize); 3] = [
    ("coalesce", 2, usize::MAX),
    ("max", 1, usize::MAX),
    ("min", 1, usize::MAX),
];

/// Whether a built-in function of this unquoted name takes `count` arguments.
fn listed_function(dialect: Dialect, name: &str, count: usize) -> bool {
    let own: &[(&str, usize, usize)] = match dialect {
        Dialect::Postgres => &POSTGRES_FUNCTIONS,
        Dialect::Sqlite => &SQLITE_FUNCTIONS,
    };
    PLAIN_FUNCTIONS
        .iter()
        .chain(own)
        .any(|(listed, least, most)| {
            name.eq_ignore_ascii_case(listed) && (*least..=*most).contains(&count)
        })
}

/// Whether a call is one of a built-in function: one unquoted name on the list,
/// with a number of arguments that the built-in takes. A qualified or quoted
/// name can denote a user-defined function.
fn plain_function(dialect: Dialect, name: &ObjectName, args: &[FunctionArg]) -> bool {
    let [part] = name.0.as_slice() else {
        return false;
    };
    // `f(*)` has no argument, and only `count` is a built-in of that form.
    let star = args
        .iter()
        .any(|arg| matches!(arg, FunctionArg::Unnamed(FunctionArgExpr::Wildcard)));
    part.as_ident().is_some_and(|id| {
        id.quote_style.is_none()
            && listed_function(dialect, &id.value, args.len())
            && (!star || id.value.eq_ignore_ascii_case("count"))
    })
}

/// Built-in scalar types. A cast to any other type can run user-defined code
/// (a cast function, a type input function or a domain check).
fn plain_type(data_type: &DataType) -> bool {
    matches!(
        data_type,
        DataType::Text
            | DataType::Varchar(_)
            | DataType::Uuid
            | DataType::SmallInt(_)
            | DataType::Int(_)
            | DataType::Integer(_)
            | DataType::BigInt(_)
            | DataType::Numeric(_)
            | DataType::Real
            | DataType::DoublePrecision
            | DataType::Boolean
            | DataType::Date
            | DataType::Timestamp(..)
    )
}

enum Operand<'a> {
    Column(&'a str),
    Marker(usize),
    Other,
}

fn inner(mut e: &Expr) -> &Expr {
    while let Expr::Nested(x) = e {
        e = x;
    }
    e
}

impl Scope<'_> {
    /// Record an accepted call or cast, which is on its built-in list or not.
    fn built_in(&mut self, listed: bool) {
        self.plain &= listed;
        self.opaque |= !listed;
    }

    fn visible(&self, prefix: &[String]) -> bool {
        sees(self.table, self.alias, prefix)
    }

    /// Whether `prefix` names a joined relation.
    fn joined_visible(&self, prefix: &[String]) -> bool {
        self.joined.iter().any(|j| sees(&j.table, j.alias, prefix))
    }

    // Only a bare column and a bare marker can form the binding. Other
    // supported expressions still need validation, including their markers.
    fn operand<'a>(&mut self, e: &'a Expr) -> Result<Operand<'a>, Error> {
        match inner(e) {
            // Under a join a bare column can resolve to either side, so it is
            // readable but never a key.
            Expr::Identifier(id) => {
                let column = ident(id)?;
                if !self.joined.is_empty() {
                    return Ok(Operand::Other);
                }
                return Ok(Operand::Column(column));
            }
            Expr::CompoundIdentifier(ids) => {
                let (id, prefix) = ids.split_last().ok_or(UnsupportedSql)?;
                let parts = prefix
                    .iter()
                    .map(|i| ident(i).map(str::to_owned))
                    .collect::<Result<Vec<_>, _>>()?;
                let column = ident(id)?;
                if self.visible(&parts) {
                    return Ok(Operand::Column(column));
                }
                // A joined table's column is readable but never a key.
                if self.joined_visible(&parts) {
                    return Ok(Operand::Other);
                }
                return Err(UnsupportedSql);
            }
            Expr::Value(v) => {
                if let Value::Placeholder(text) = &v.value {
                    let (original, slot) = self
                        .markers
                        .by_span
                        .remove(&v.span)
                        .ok_or(UnsupportedMarker)?;
                    if original != *text {
                        return Err(UnsupportedSql);
                    }
                    return Ok(Operand::Marker(slot));
                }
            }
            Expr::IsNull(x)
            | Expr::IsNotNull(x)
            | Expr::IsTrue(x)
            | Expr::IsNotTrue(x)
            | Expr::IsFalse(x)
            | Expr::IsNotFalse(x)
            | Expr::UnaryOp {
                op: UnaryOperator::Not,
                expr: x,
            } => {
                self.operand(x)?;
            }
            // A cast is never a binding, not even of a bare marker: its
            // marker is consumed here and the result is `Other`.
            Expr::Cast {
                kind: CastKind::Cast | CastKind::DoubleColon,
                expr,
                data_type,
                format: None,
                ..
            } => {
                self.built_in(plain_type(data_type));
                self.operand(expr)?;
            }
            Expr::In {
                expr,
                target: InTarget::List(list),
                negated: _,
                global: false,
            } => {
                self.operand(expr)?;
                for item in list {
                    self.operand(item)?;
                }
            }
            Expr::Between {
                expr,
                negated: _,
                low,
                high,
            } => {
                self.operand(expr)?;
                self.operand(low)?;
                self.operand(high)?;
            }
            Expr::Like {
                negated: _,
                any: false,
                expr,
                pattern,
                escape_char: None,
            }
            | Expr::ILike {
                negated: _,
                any: false,
                expr,
                pattern,
                escape_char: None,
            } => {
                self.operand(expr)?;
                self.operand(pattern)?;
            }
            // `Eq` here is a nested equality, such as `NOT (deleted = true)`.
            // It never yields a (column, slot) pair: only the top-level
            // conjunct loop in `equalities` extracts pairs.
            Expr::BinaryOp {
                left,
                op:
                    Op::Eq
                    | Op::Plus
                    | Op::Minus
                    | Op::Multiply
                    | Op::Divide
                    | Op::Modulo
                    | Op::StringConcat
                    | Op::Gt
                    | Op::GtEq
                    | Op::Lt
                    | Op::LtEq
                    | Op::NotEq,
                right,
            } => {
                self.operand(left)?;
                self.operand(right)?;
            }
            Expr::Function(f)
                if f.filter.is_none()
                    && f.over.is_none()
                    && f.within_group.is_empty()
                    && matches!(f.parameters, FunctionArguments::None) =>
            {
                let FunctionArguments::List(args) = &f.args else {
                    return Err(UnsupportedSql);
                };
                if !args.clauses.is_empty() {
                    return Err(UnsupportedSql);
                }
                self.built_in(plain_function(self.markers.dialect, &f.name, &args.args));
                for arg in &args.args {
                    let FunctionArg::Unnamed(FunctionArgExpr::Expr(expr)) = arg else {
                        return Err(UnsupportedSql);
                    };
                    self.operand(expr)?;
                }
            }
            _ => return Err(UnsupportedSql),
        }
        Ok(Operand::Other)
    }

    fn projection(&mut self, items: &[SelectItem]) -> Result<(), Error> {
        for item in items {
            match item {
                SelectItem::UnnamedExpr(e) | SelectItem::ExprWithAlias { expr: e, .. } => {
                    self.operand(e)?;
                }
                SelectItem::Wildcard(opts) if opts == &Default::default() => {}
                _ => return Err(UnsupportedSql),
            }
        }
        Ok(())
    }

    /// `ORDER BY` with plain expressions only. Each expression is validated
    /// like a predicate operand, so its columns must be visible and its
    /// markers are consumed. Ordering never changes which rows match.
    fn order_by(&mut self, order_by: Option<&OrderBy>) -> Result<(), Error> {
        let Some(order_by) = order_by else {
            return Ok(());
        };
        let OrderBy {
            kind: OrderByKind::Expressions(exprs),
            interpolate: None,
        } = order_by
        else {
            return Err(UnsupportedSql);
        };
        for e in exprs {
            if e.with_fill.is_some() || matches!(e.options.sort, Some(OrderBySort::Using(_))) {
                return Err(UnsupportedSql);
            }
            self.operand(&e.expr)?;
        }
        Ok(())
    }

    /// `LIMIT` and `OFFSET` (and SQLite's `LIMIT offset, limit`). They only
    /// narrow the selected rows; each expression is validated as an operand.
    /// `LIMIT ALL` is rejected by the parser's token scan, and `LIMIT BY`
    /// here.
    fn limit(&mut self, clause: Option<&LimitClause>) -> Result<(), Error> {
        match clause {
            None => {}
            Some(LimitClause::LimitOffset {
                limit,
                offset,
                limit_by,
            }) => {
                if !limit_by.is_empty() {
                    return Err(UnsupportedSql);
                }
                if let Some(limit) = limit {
                    self.operand(limit)?;
                }
                if let Some(offset) = offset {
                    self.operand(&offset.value)?;
                }
            }
            Some(LimitClause::OffsetCommaLimit { offset, limit }) => {
                self.operand(offset)?;
                self.operand(limit)?;
            }
        }
        Ok(())
    }
}

/// No lock, or exactly one bare `FOR UPDATE`. A lock does not change which
/// rows the WHERE clause selects; the variants with a table list or a
/// non-blocking mode stay unsupported.
fn row_lock(locks: &[LockClause]) -> bool {
    match locks {
        [] => true,
        [lock] => matches!(
            lock,
            LockClause {
                lock_type: LockType::Update,
                of: None,
                nonblock: None,
            }
        ),
        _ => false,
    }
}

/// The single-row `INSERT (columns) VALUES (values)` form, as one
/// (column, marker) pair per written column. Upserts, replacement, INSERT
/// SELECT, multi-row VALUES, DEFAULT VALUES, a missing column list and a
/// repeated column are unsupported: each can write a row other than the one
/// the column values describe.
fn inserted(scope: &mut Scope<'_>, insert: &Insert) -> Result<Vec<(String, Option<usize>)>, Error> {
    // Exhaustive on purpose: a new clause in a later sqlparser fails to
    // compile here instead of being ignored.
    let Insert {
        insert_token: _,
        optimizer_hints,
        or,
        ignore,
        into: _,
        table: _,
        table_alias,
        columns,
        by_name,
        overwrite,
        source,
        assignments,
        partitioned,
        after_columns,
        overriding,
        has_table_keyword,
        on,
        returning,
        output,
        replace_into,
        priority,
        insert_alias,
        settings,
        format_clause,
        multi_table_insert_type,
        multi_table_into_clauses,
        multi_table_when_clauses,
        multi_table_else_clause,
    } = insert;
    if !optimizer_hints.is_empty()
        || or.is_some()
        || *ignore
        || table_alias.is_some()
        || *by_name
        || *overwrite
        || !assignments.is_empty()
        || partitioned.is_some()
        || !after_columns.is_empty()
        || overriding.is_some()
        || *has_table_keyword
        || on.is_some()
        || output.is_some()
        || *replace_into
        || priority.is_some()
        || insert_alias.is_some()
        || settings.is_some()
        || format_clause.is_some()
        || multi_table_insert_type.is_some()
        || !multi_table_into_clauses.is_empty()
        || !multi_table_when_clauses.is_empty()
        || multi_table_else_clause.is_some()
        || columns.is_empty()
    {
        return Err(UnsupportedSql);
    }
    let Some(source) = source else {
        return Err(UnsupportedSql);
    };
    let Query {
        with: None,
        body,
        order_by: None,
        limit_clause: None,
        fetch: None,
        locks,
        for_clause: None,
        settings: None,
        format_clause: None,
        pipe_operators,
    } = source.as_ref()
    else {
        return Err(UnsupportedSql);
    };
    if !locks.is_empty() || !pipe_operators.is_empty() {
        return Err(UnsupportedSql);
    }
    let SetExpr::Values(Values {
        explicit_row: false,
        rows,
        ..
    }) = body.as_ref()
    else {
        return Err(UnsupportedSql);
    };
    let [row] = rows.as_slice() else {
        return Err(UnsupportedSql);
    };
    if row.content.len() != columns.len() {
        return Err(UnsupportedSql);
    }
    let mut pairs: Vec<(String, Option<usize>)> = Vec::new();
    for (name, value) in columns.iter().zip(&row.content) {
        let [column] = components(name)?.try_into().map_err(|_| UnsupportedSql)?;
        // SQLite matches column names ASCII-case-insensitively, accepts a
        // case-variant duplicate and stores the first occurrence, so any
        // case-variant repeat is unsupported in every dialect.
        if pairs
            .iter()
            .any(|(seen, _)| seen.eq_ignore_ascii_case(&column))
        {
            return Err(UnsupportedSql);
        }
        let slot = match scope.operand(value)? {
            Operand::Marker(i) => Some(i),
            Operand::Column(_) | Operand::Other => None,
        };
        pairs.push((column, slot));
    }
    if let Some(items) = returning {
        scope.projection(items)?;
    }
    Ok(pairs)
}

/// Top-level (column, marker slot) pairs.
type Pairs = Vec<(String, Option<usize>)>;

/// What a supported statement holds.
pub(super) struct Checked {
    pub pairs: Pairs,
    /// The column of every SET assignment of an UPDATE.
    pub assigned: Vec<String>,
    /// It takes no row lock and makes no call or cast outside the built-in
    /// lists.
    pub plain: bool,
    /// It makes such a call or cast.
    pub opaque: bool,
}

/// Validate the statement and collect its equalities and assignments.
pub(super) fn equalities(
    statement: &Statement,
    table: &[String],
    alias: Option<&str>,
    joined: &[Joined<'_>],
    markers: Markers,
) -> Result<Checked, Error> {
    let mut scope = Scope {
        table,
        alias,
        joined,
        markers,
        plain: true,
        opaque: false,
    };
    let mut assigned = Vec::new();
    let selection = match statement {
        Statement::Update(u)
            if u.on_cluster.is_none()
                && u.output.is_none()
                && u.or.is_none()
                && u.order_by.is_empty()
                && u.limit.is_none()
                && u.settings.is_none() =>
        {
            for assignment in &u.assignments {
                let AssignmentTarget::ColumnName(name) = &assignment.target else {
                    return Err(UnsupportedSql);
                };
                let [column] = components(name)?.try_into().map_err(|_| UnsupportedSql)?;
                assigned.push(column);
                scope.operand(&assignment.value)?;
            }
            if let Some(items) = &u.returning {
                scope.projection(items)?;
            }
            &u.selection
        }
        Statement::Delete(d)
            if d.on_cluster.is_none()
                && d.output.is_none()
                && d.order_by.is_empty()
                && d.limit.is_none()
                && d.settings.is_none() =>
        {
            if let Some(items) = &d.returning {
                scope.projection(items)?;
            }
            &d.selection
        }
        Statement::Insert(insert) => {
            let pairs = inserted(&mut scope, insert)?;
            if !scope.markers.by_span.is_empty() {
                return Err(UnsupportedSql);
            }
            return Ok(Checked {
                pairs,
                assigned,
                plain: scope.plain,
                opaque: scope.opaque,
            });
        }
        Statement::Query(q)
            if q.fetch.is_none()
                && row_lock(&q.locks)
                && q.for_clause.is_none()
                && q.settings.is_none()
                && q.format_clause.is_none() =>
        {
            let SetExpr::Select(s) = q.body.as_ref() else {
                return Err(UnsupportedSql);
            };
            if s.distinct.is_some()
                || s.top.is_some()
                || !s.lateral_views.is_empty()
                || s.prewhere.is_some()
                || !s.connect_by.is_empty()
                || s.having.is_some()
                || !s.named_window.is_empty()
                || s.qualify.is_some()
                || !s.cluster_by.is_empty()
                || !s.distribute_by.is_empty()
                || !s.sort_by.is_empty()
                || !matches!(&s.group_by,GroupByExpr::Expressions(a,b) if a.is_empty() && b.is_empty())
            {
                return Err(UnsupportedSql);
            }
            scope.plain &= q.locks.is_empty();
            scope.projection(&s.projection)?;
            // `ON` conditions are validated and their markers consumed, but
            // they never yield a binding, for any join kind.
            for join in joined {
                let mut pending = vec![join.on];
                while let Some(expr) = pending.pop() {
                    match inner(expr) {
                        Expr::BinaryOp {
                            left,
                            op: Op::And,
                            right,
                        } => {
                            pending.push(right);
                            pending.push(left);
                        }
                        other => {
                            scope.operand(other)?;
                        }
                    }
                }
            }
            scope.order_by(q.order_by.as_ref())?;
            scope.limit(q.limit_clause.as_ref())?;
            &s.selection
        }
        _ => return Err(UnsupportedSql),
    };
    let mut pairs = Vec::new();
    let mut pending: Vec<_> = selection.iter().collect();
    while let Some(expr) = pending.pop() {
        match inner(expr) {
            Expr::BinaryOp {
                left,
                op: Op::And,
                right,
            } => {
                pending.push(right);
                pending.push(left);
            }
            Expr::BinaryOp {
                left,
                op: Op::Eq,
                right,
            } => {
                let left = scope.operand(left)?;
                let right = scope.operand(right)?;
                for (column, value) in [(&left, &right), (&right, &left)] {
                    if let Operand::Column(id) = column {
                        let slot = if let Operand::Marker(i) = value {
                            Some(*i)
                        } else {
                            None
                        };
                        pairs.push(((*id).to_owned(), slot));
                    }
                }
            }
            other => {
                scope.operand(other)?;
            }
        }
    }
    if !scope.markers.by_span.is_empty() {
        return Err(UnsupportedSql);
    }
    Ok(Checked {
        pairs,
        assigned,
        plain: scope.plain,
        opaque: scope.opaque,
    })
}
