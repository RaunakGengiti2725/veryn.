//! Every base table a SELECT reads, also through WITH, subqueries and LATERAL.
//!
//! The list is complete or the statement is an error. A caller that saw only
//! part of it would treat the missing reads as absent, so nothing here is
//! skipped. The structs that can hold a table are destructured in full: every
//! field is walked or has to be empty, and `_` stands only for tokens, output
//! names and flags. An expression form that is not walked is unsupported.

use super::{
    Dialect, Error, extract,
    parse::{components, ident},
};
use Error::{MissingKey, UnsupportedMarker, UnsupportedSql};
use sqlparser::{
    ast::{
        BinaryOperator as Op, CaseWhen, CastKind, Cte, DataType, Distinct, Expr, Function,
        FunctionArg, FunctionArgExpr, FunctionArgumentList, FunctionArguments, GroupByExpr, Ident,
        InTarget, Interval, Join, JoinConstraint, JoinOperator, LimitClause, LockClause, LockType,
        ObjectName, Offset, OrderBy, OrderByExpr, OrderByKind, OrderByOptions, OrderBySort, Query,
        Select, SelectFlavor, SelectItem, SetExpr, SetOperator, SetQuantifier, Statement,
        TableAlias, TableFactor, TableWithJoins, UnaryOperator, Value, WindowSpec, WindowType,
        With,
    },
    dialect::{PostgreSqlDialect, SQLiteDialect},
    keywords::Keyword,
    parser::Parser,
    tokenizer::{Span, Token, TokenWithSpan, Tokenizer},
};
use std::collections::BTreeMap;

/// The innermost SELECT that names a table.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    Outer,
    Cte,
    Subquery,
    Lateral,
}

/// One reference to a base table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Read {
    table: Vec<String>,
    place: Place,
    joined: bool,
    equalities: Vec<(String, Option<usize>)>,
}

impl Read {
    /// Unquoted components as written. PostgreSQL folds the case of such names
    /// and SQLite ignores it, so compare them without ASCII case: `Docs` reads
    /// the table `docs`.
    pub fn table(&self) -> &[String] {
        &self.table
    }

    pub fn place(&self) -> Place {
        self.place
    }

    /// Whether the table is joined onto the first FROM item of its SELECT.
    pub fn joined(&self) -> bool {
        self.joined
    }

    /// The columns of this table that the WHERE of the same SELECT compares
    /// for equality in a top-level conjunct, each with the zero-based slot of
    /// the marker it equals, or `None` for any other value.
    pub fn equalities(&self) -> &[(String, Option<usize>)] {
        &self.equalities
    }

    /// The zero-based slot of the sole equality on `column`, by the same rule
    /// as [`extract`](super::extract()).
    pub fn key(&self, column: &str) -> Result<usize, Error> {
        let mut matches = self.equalities.iter().filter(|(name, _)| name == column);
        let (_, slot) = matches.next().ok_or(MissingKey)?;
        if matches.next().is_some() {
            return Err(UnsupportedSql);
        }
        slot.ok_or(MissingKey)
    }
}

/// The base tables of one supported SELECT.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Relations {
    reads: Vec<Read>,
    slots: usize,
    plain: bool,
}

impl Relations {
    /// One entry per reference, in written order. A function outside the
    /// built-in list can read any table, so an empty list means that nothing
    /// is read only when [`Self::plain`] is true.
    pub fn reads(&self) -> &[Read] {
        &self.reads
    }

    /// Required parameter count, including PostgreSQL index gaps.
    pub fn slots(&self) -> usize {
        self.slots
    }

    /// Whether the whole statement takes no row lock and calls or casts only
    /// through the built-in lists.
    pub fn plain(&self) -> bool {
        self.plain
    }
}

/// List the base tables of exactly one SELECT statement.
pub fn relations(dialect: Dialect, text: &str) -> Result<Relations, Error> {
    let grammar: &dyn sqlparser::dialect::Dialect = match dialect {
        Dialect::Postgres => &PostgreSqlDialect {},
        Dialect::Sqlite => &SQLiteDialect {},
    };
    let tokens = Tokenizer::new(grammar, text)
        .tokenize_with_location()
        .map_err(|_| Error::Syntax)?;
    let dropped = drops_text(&tokens);
    let selects = tokens.iter().filter(|t| is(t, Keyword::SELECT)).count();
    let markers = extract::Markers::new(dialect, &tokens).map(|m| (m.slots, slots(&tokens)));
    let statements = Parser::new(grammar)
        .with_tokens_with_locations(tokens)
        .parse_statements()
        .map_err(|_| {
            if matches!(markers, Err(UnsupportedSql)) {
                UnsupportedSql
            } else {
                Error::Syntax
            }
        })?;
    let [Statement::Query(query)] = statements.as_slice() else {
        return Err(UnsupportedSql);
    };
    if dropped {
        return Err(UnsupportedSql);
    }
    let (slots, markers) = markers?;
    if markers
        .values()
        .map(|(_, slot)| slot + 1)
        .max()
        .unwrap_or(0)
        != slots
    {
        return Err(UnsupportedSql);
    }
    let mut walk = Walk {
        dialect,
        markers,
        ctes: Vec::new(),
        scopes: Vec::new(),
        reads: Vec::new(),
        selects: 0,
        bounded: true,
        combined: false,
        plain: true,
    };
    walk.query(query, Place::Outer)?;
    // A table that shares its name with a CTE may be that CTE: SQLite lets a
    // CTE refer to itself and to later ones.
    let shadowed = walk.reads.iter().any(|read| {
        read.table
            .last()
            .is_some_and(|last| walk.ctes.iter().any(|cte| cte.eq_ignore_ascii_case(last)))
    });
    let unbounded = dialect == Dialect::Postgres && !walk.bounded;
    if shadowed || unbounded || walk.selects != selects || !walk.markers.is_empty() {
        return Err(UnsupportedSql);
    }
    Ok(Relations {
        reads: walk.reads,
        slots,
        plain: walk.plain,
    })
}

fn is(token: &TokenWithSpan, keyword: Keyword) -> bool {
    matches!(&token.token, Token::Word(w) if w.keyword == keyword)
}

/// Whether the tokens hold text that the AST does not keep: `==`, which it
/// folds into `=`, and `LIMIT ALL`.
fn drops_text(tokens: &[TokenWithSpan]) -> bool {
    let words: Vec<_> = tokens
        .iter()
        .filter(|t| !matches!(t.token, Token::Whitespace(_)))
        .collect();
    words.iter().any(|t| t.token == Token::DoubleEq)
        || words
            .windows(2)
            .any(|w| is(w[0], Keyword::LIMIT) && is(w[1], Keyword::ALL))
}

/// Unconsumed markers by position, each with its text and zero-based slot.
type Slots = BTreeMap<Span, (String, usize)>;

/// The slot of every marker. `extract::Markers` has already checked that all
/// markers are `?`, or that all are `$n` with a positive `n`.
fn slots(tokens: &[TokenWithSpan]) -> Slots {
    let mut slots = Slots::new();
    for token in tokens {
        if let Token::Placeholder(text) = &token.token {
            let numbered = text.strip_prefix('$').and_then(|n| n.parse::<usize>().ok());
            let slot = numbered.map_or(slots.len(), |n| n.saturating_sub(1));
            slots.insert(token.span, (text.clone(), slot));
        }
    }
    slots
}

/// The built-in functions and types of `extract`, which keeps them private.
/// Each function with the fewest and the most arguments it takes.
/// A test holds both copies to the same answer.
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

fn walked_operator(op: &Op) -> bool {
    matches!(
        op,
        Op::And
            | Op::Or
            | Op::Eq
            | Op::NotEq
            | Op::Gt
            | Op::GtEq
            | Op::Lt
            | Op::LtEq
            | Op::Plus
            | Op::Minus
            | Op::Multiply
            | Op::Divide
            | Op::Modulo
            | Op::StringConcat
    )
}

/// The expression of one ORDER BY entry.
fn ordered(e: &OrderByExpr) -> Result<&Expr, Error> {
    let OrderByExpr {
        expr,
        options:
            OrderByOptions {
                sort: None | Some(OrderBySort::Asc | OrderBySort::Desc),
                nulls_first: _,
            },
        with_fill: None,
    } = e
    else {
        return Err(UnsupportedSql);
    };
    Ok(expr)
}

fn inner(mut e: &Expr) -> &Expr {
    while let Expr::Nested(x) = e {
        e = x;
    }
    e
}

/// Unquoted names are the same whatever their ASCII case: PostgreSQL folds
/// them and SQLite ignores it.
fn same_name(a: &[String], b: &[String]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(a, b)| a.eq_ignore_ascii_case(b))
}

enum Source<'q> {
    Table(Vec<String>),
    Cte,
    Lateral(&'q Query),
}

/// One FROM item of a SELECT.
struct Relation<'q> {
    source: Source<'q>,
    on: Option<&'q Expr>,
    /// Every name a column qualifier can use for it.
    names: Vec<Vec<String>>,
    /// Its entry in the list, once a base table has been listed.
    read: Option<usize>,
}

struct Scope<'q> {
    place: Place,
    items: Vec<Relation<'q>>,
}

/// Only a bare column and a bare marker can form a key equality.
enum Operand {
    /// A column of the FROM item with this index in the current SELECT.
    Column(usize, String),
    Marker(usize),
    Other,
}

struct Walk<'q> {
    dialect: Dialect,
    markers: Slots,
    /// The CTEs defined so far.
    ctes: Vec<String>,
    /// The enclosing SELECTs, the current one last.
    scopes: Vec<Scope<'q>>,
    reads: Vec<Read>,
    selects: usize,
    /// Whether PostgreSQL surely keeps every table, alias and CTE name as
    /// written, apart from ASCII case. It cuts names after 63 bytes, and how
    /// it folds other letters depends on the database.
    bounded: bool,
    /// Inside a UNION, or in LIMIT or OFFSET.
    combined: bool,
    plain: bool,
}

impl<'q> Walk<'q> {
    fn query(&mut self, query: &'q Query, place: Place) -> Result<(), Error> {
        let Query {
            with,
            body,
            order_by,
            limit_clause,
            fetch: None,
            locks,
            for_clause: None,
            settings: None,
            format_clause: None,
            pipe_operators,
        } = query
        else {
            return Err(UnsupportedSql);
        };
        let lock = match locks.as_slice() {
            [] => false,
            [
                LockClause {
                    lock_type: LockType::Update,
                    of: None,
                    nonblock: None,
                },
            ] => true,
            _ => return Err(UnsupportedSql),
        };
        let nested = place != Place::Outer;
        if !pipe_operators.is_empty() || nested && (lock || with.is_some()) {
            return Err(UnsupportedSql);
        }
        self.plain &= !lock;
        if let Some(with) = with {
            self.with(with)?;
        }
        let order_by = match order_by {
            None => [].as_slice(),
            Some(OrderBy {
                kind: OrderByKind::Expressions(exprs),
                interpolate: None,
            }) => exprs,
            Some(_) => return Err(UnsupportedSql),
        };
        if let SetExpr::Select(select) = body.as_ref() {
            return self.select(select, order_by, limit_clause.as_ref(), place);
        }
        if !matches!(place, Place::Outer | Place::Cte) {
            return Err(UnsupportedSql);
        }
        self.union(body, place)?;
        // An output column or its position. Anything else could read a table.
        for e in order_by {
            match ordered(e)? {
                Expr::Identifier(id) => {
                    ident(id)?;
                }
                Expr::Value(v) if matches!(v.value, Value::Number(..)) => {}
                _ => return Err(UnsupportedSql),
            }
        }
        self.limit(limit_clause.as_ref())
    }

    /// Walk every arm of a UNION as a SELECT of its own.
    fn union(&mut self, body: &'q SetExpr, place: Place) -> Result<(), Error> {
        let combined = std::mem::replace(&mut self.combined, true);
        let mut pending = vec![body];
        while let Some(arm) = pending.pop() {
            match arm {
                SetExpr::Select(select) => self.select(select, &[], None, place)?,
                SetExpr::SetOperation {
                    left,
                    op: SetOperator::Union,
                    set_quantifier:
                        SetQuantifier::None | SetQuantifier::All | SetQuantifier::Distinct,
                    right,
                } => pending.extend([right.as_ref(), left.as_ref()]),
                _ => return Err(UnsupportedSql),
            }
        }
        self.combined = combined;
        Ok(())
    }

    fn with(&mut self, with: &'q With) -> Result<(), Error> {
        let With {
            with_token: _,
            recursive: false,
            cte_tables,
        } = with
        else {
            return Err(UnsupportedSql);
        };
        for cte in cte_tables {
            let Cte {
                alias,
                query,
                from: None,
                materialized: None,
                closing_paren_token: _,
            } = cte
            else {
                return Err(UnsupportedSql);
            };
            let name = self.alias(alias)?;
            self.query(query, Place::Cte)?;
            if self.ctes.iter().any(|c| c.eq_ignore_ascii_case(&name)) {
                return Err(UnsupportedSql);
            }
            self.ctes.push(name);
        }
        Ok(())
    }

    fn select(
        &mut self,
        select: &'q Select,
        order_by: &'q [OrderByExpr],
        limit: Option<&'q LimitClause>,
        place: Place,
    ) -> Result<(), Error> {
        let Select {
            select_token: _,
            optimizer_hints,
            distinct: None | Some(Distinct::Distinct),
            select_modifiers: None,
            top: None,
            top_before_distinct: false,
            projection,
            exclude: None,
            into: None,
            from,
            lateral_views,
            prewhere: None,
            selection,
            connect_by,
            group_by: GroupByExpr::Expressions(group_by, group_modifiers),
            cluster_by,
            distribute_by,
            sort_by,
            having,
            named_window,
            qualify: None,
            window_before_qualify: false,
            value_table_mode: None,
            flavor: SelectFlavor::Standard,
        } = select
        else {
            return Err(UnsupportedSql);
        };
        if !optimizer_hints.is_empty()
            || !lateral_views.is_empty()
            || !connect_by.is_empty()
            || !group_modifiers.is_empty()
            || !cluster_by.is_empty()
            || !distribute_by.is_empty()
            || !sort_by.is_empty()
            || !named_window.is_empty()
        {
            return Err(UnsupportedSql);
        }
        self.selects += 1;
        let items = self.from(from)?;
        self.scopes.push(Scope { place, items });
        for item in projection {
            match item {
                SelectItem::UnnamedExpr(e) | SelectItem::ExprWithAlias { expr: e, alias: _ } => {
                    self.operand(e)?;
                }
                SelectItem::Wildcard(options) if options == &Default::default() => {}
                _ => return Err(UnsupportedSql),
            }
        }
        self.list()?;
        if let Some(selection) = selection {
            self.filter(selection)?;
        }
        for e in group_by.iter().chain(having) {
            self.operand(e)?;
        }
        self.ordering(order_by)?;
        self.limit(limit)?;
        self.scopes.pop();
        Ok(())
    }

    /// The FROM items of one SELECT, each reachable by names that no other
    /// visible item has. A repeated name in an enclosing SELECT is refused
    /// too: SQLite resolves a qualified column there when the inner table has
    /// no such column.
    fn from(&mut self, from: &'q [TableWithJoins]) -> Result<Vec<Relation<'q>>, Error> {
        let (relation, joins) = match from {
            [] => return Ok(Vec::new()),
            [TableWithJoins { relation, joins }] => (relation, joins),
            _ => return Err(UnsupportedSql),
        };
        let mut scope = vec![self.relation(relation, None, false)?];
        for join in joins {
            let Join {
                relation,
                global: false,
                join_operator,
            } = join
            else {
                return Err(UnsupportedSql);
            };
            let on = match join_operator {
                JoinOperator::Join(JoinConstraint::On(on))
                | JoinOperator::Inner(JoinConstraint::On(on))
                | JoinOperator::Left(JoinConstraint::On(on))
                | JoinOperator::LeftOuter(JoinConstraint::On(on))
                | JoinOperator::Right(JoinConstraint::On(on))
                | JoinOperator::RightOuter(JoinConstraint::On(on))
                | JoinOperator::FullOuter(JoinConstraint::On(on)) => Some(on),
                JoinOperator::CrossJoin(JoinConstraint::None) => None,
                _ => return Err(UnsupportedSql),
            };
            scope.push(self.relation(relation, on, true)?);
        }
        let enclosing = self.scopes.iter().flat_map(|scope| &scope.items);
        let mut seen: Vec<_> = enclosing.flat_map(|item| &item.names).collect();
        for relation in &scope {
            if relation
                .names
                .iter()
                .any(|name| seen.iter().any(|other| same_name(other, name)))
            {
                return Err(UnsupportedSql);
            }
            seen.extend(&relation.names);
        }
        Ok(scope)
    }

    fn relation(
        &mut self,
        factor: &'q TableFactor,
        on: Option<&'q Expr>,
        joined: bool,
    ) -> Result<Relation<'q>, Error> {
        let (source, names) = match factor {
            TableFactor::Table {
                name,
                alias,
                args: None,
                with_hints,
                version: None,
                with_ordinality: false,
                partitions,
                json_path: None,
                sample: None,
                index_directives,
                inheritance: None,
            } if with_hints.is_empty() && partitions.is_empty() && index_directives.is_empty() => {
                let table = components(name)?;
                table.iter().for_each(|part| self.bound(part));
                let names = match alias {
                    Some(alias) => vec![vec![self.alias(alias)?]],
                    None if table.len() > 1 => {
                        vec![table.clone(), table[table.len() - 1..].to_vec()]
                    }
                    None => vec![table.clone()],
                };
                let cte = matches!(table.as_slice(), [name]
                    if self.ctes.iter().any(|cte| cte.eq_ignore_ascii_case(name)));
                let source = if cte {
                    Source::Cte
                } else {
                    Source::Table(table)
                };
                (source, names)
            }
            TableFactor::Derived {
                lateral: true,
                subquery,
                alias: Some(alias),
                sample: None,
            } if joined && self.dialect == Dialect::Postgres => {
                (Source::Lateral(subquery), vec![vec![self.alias(alias)?]])
            }
            _ => return Err(UnsupportedSql),
        };
        Ok(Relation {
            source,
            on,
            names,
            read: None,
        })
    }

    fn alias(&mut self, alias: &TableAlias) -> Result<String, Error> {
        let TableAlias {
            explicit: _,
            name,
            columns,
            at: None,
        } = alias
        else {
            return Err(UnsupportedSql);
        };
        if !columns.is_empty() {
            return Err(UnsupportedSql);
        }
        let name = ident(name)?;
        self.bound(name);
        Ok(name.to_owned())
    }

    fn bound(&mut self, name: &str) {
        self.bounded &= name.is_ascii() && name.len() <= 63;
    }

    /// List the FROM items of the current SELECT, and walk what they hold.
    fn list(&mut self) -> Result<(), Error> {
        let current = self.scopes.len() - 1;
        let place = self.scopes[current].place;
        for index in 0..self.scopes[current].items.len() {
            let relation = &mut self.scopes[current].items[index];
            let on = relation.on;
            match &relation.source {
                Source::Table(table) => {
                    relation.read = Some(self.reads.len());
                    self.reads.push(Read {
                        table: table.clone(),
                        place,
                        joined: index > 0,
                        equalities: Vec::new(),
                    });
                }
                Source::Cte => {}
                Source::Lateral(body) => {
                    let body = *body;
                    // The body sees the items to its left, not itself.
                    let hidden = self.scopes[current].items.split_off(index);
                    self.query(body, Place::Lateral)?;
                    self.scopes[current].items.extend(hidden);
                }
            }
            if let Some(on) = on {
                self.operand(on)?;
            }
        }
        Ok(())
    }

    /// Walk a WHERE condition and record the equalities among its top-level
    /// conjuncts.
    fn filter(&mut self, selection: &'q Expr) -> Result<(), Error> {
        let mut pending = vec![selection];
        while let Some(e) = pending.pop() {
            match inner(e) {
                Expr::BinaryOp {
                    left,
                    op: Op::And,
                    right,
                } => pending.extend([right.as_ref(), left.as_ref()]),
                Expr::BinaryOp {
                    left,
                    op: Op::Eq,
                    right,
                } => {
                    let left = self.operand(left)?;
                    let right = self.operand(right)?;
                    self.equality(&left, &right);
                    self.equality(&right, &left);
                }
                other => {
                    self.operand(other)?;
                }
            }
        }
        Ok(())
    }

    fn equality(&mut self, column: &Operand, value: &Operand) {
        let Operand::Column(index, column) = column else {
            return;
        };
        let slot = match value {
            Operand::Marker(slot) => Some(*slot),
            Operand::Column(..) | Operand::Other => None,
        };
        let relation = self.scopes.last().and_then(|scope| scope.items.get(*index));
        if let Some(read) = relation.and_then(|relation| relation.read) {
            self.reads[read].equalities.push((column.clone(), slot));
        }
    }

    /// Walk one expression and everything in it.
    fn operand(&mut self, e: &'q Expr) -> Result<Operand, Error> {
        match inner(e) {
            Expr::Identifier(id) => {
                let column = ident(id)?;
                if self.owns_bare_columns() {
                    return Ok(Operand::Column(0, column.to_owned()));
                }
            }
            Expr::CompoundIdentifier(ids) => return self.qualified(ids),
            Expr::Value(v) => {
                if let Value::Placeholder(text) = &v.value {
                    let (original, slot) = self.markers.remove(&v.span).ok_or(UnsupportedMarker)?;
                    if original != *text {
                        return Err(UnsupportedSql);
                    }
                    return Ok(Operand::Marker(slot));
                }
            }
            // A long chain nests to the left, so it is not walked recursively.
            Expr::BinaryOp { left, op, right } if walked_operator(op) => {
                let mut pending = vec![right.as_ref(), left.as_ref()];
                while let Some(e) = pending.pop() {
                    match inner(e) {
                        Expr::BinaryOp { left, op, right } if walked_operator(op) => {
                            pending.extend([right.as_ref(), left.as_ref()]);
                        }
                        other => {
                            self.operand(other)?;
                        }
                    }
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
            Expr::Cast {
                kind: CastKind::Cast | CastKind::DoubleColon,
                expr,
                data_type,
                format: None,
            } => {
                self.plain &= plain_type(data_type);
                self.operand(expr)?;
            }
            Expr::In {
                expr,
                target,
                negated: _,
                global: false,
            } => {
                self.operand(expr)?;
                match target {
                    InTarget::List(list) => self.all(list)?,
                    InTarget::Subquery(query) => self.query(query, Place::Subquery)?,
                    InTarget::Unnest(_) | InTarget::Table { .. } => return Err(UnsupportedSql),
                }
            }
            Expr::Exists {
                subquery,
                negated: _,
            }
            | Expr::Subquery(subquery) => self.query(subquery, Place::Subquery)?,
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
            Expr::Case {
                case_token: _,
                end_token: _,
                operand,
                conditions,
                else_result,
            } => {
                if let Some(operand) = operand {
                    self.operand(operand)?;
                }
                for CaseWhen { condition, result } in conditions {
                    self.operand(condition)?;
                    self.operand(result)?;
                }
                if let Some(result) = else_result {
                    self.operand(result)?;
                }
            }
            Expr::AtTimeZone {
                timestamp,
                time_zone,
            } => {
                self.operand(timestamp)?;
                self.operand(time_zone)?;
            }
            Expr::Interval(Interval {
                value,
                leading_field: None,
                leading_precision: None,
                last_field: None,
                fractional_seconds_precision: None,
            }) => {
                self.operand(value)?;
            }
            Expr::Function(function) => self.function(function)?,
            _ => return Err(UnsupportedSql),
        }
        Ok(Operand::Other)
    }

    /// Whether a bare column of the current SELECT can only belong to its one
    /// FROM item. A join or an enclosing SELECT with a FROM item offers it
    /// another. SQLite may also find it among the output names of an enclosing
    /// SELECT, so there a subquery never owns one.
    fn owns_bare_columns(&self) -> bool {
        let Some((current, enclosing)) = self.scopes.split_last() else {
            return false;
        };
        let alone = match current.place {
            Place::Outer | Place::Cte => true,
            Place::Subquery | Place::Lateral => {
                self.dialect == Dialect::Postgres
                    && !self.combined
                    && enclosing.iter().all(|scope| scope.items.is_empty())
            }
        };
        alone && current.items.len() == 1
    }

    /// Resolve a qualified column, innermost SELECT first.
    fn qualified(&mut self, ids: &[Ident]) -> Result<Operand, Error> {
        let (column, prefix) = ids.split_last().ok_or(UnsupportedSql)?;
        let column = ident(column)?;
        let prefix = prefix
            .iter()
            .map(|id| ident(id).map(str::to_owned))
            .collect::<Result<Vec<_>, _>>()?;
        for (depth, scope) in self.scopes.iter().rev().enumerate() {
            let found = scope
                .items
                .iter()
                .position(|r| r.names.iter().any(|name| same_name(name, &prefix)));
            match found {
                Some(index) if depth == 0 => {
                    return Ok(Operand::Column(index, column.to_owned()));
                }
                // A column of an enclosing SELECT does not key anything here.
                Some(_) => return Ok(Operand::Other),
                None => {}
            }
        }
        Err(UnsupportedSql)
    }

    fn function(&mut self, function: &'q Function) -> Result<(), Error> {
        let Function {
            name,
            uses_odbc_syntax: false,
            parameters: FunctionArguments::None,
            args:
                FunctionArguments::List(FunctionArgumentList {
                    duplicate_treatment: _,
                    args,
                    clauses,
                }),
            within_group,
            filter,
            null_treatment: None,
            over,
        } = function
        else {
            return Err(UnsupportedSql);
        };
        if !clauses.is_empty() || !within_group.is_empty() {
            return Err(UnsupportedSql);
        }
        self.plain &= plain_function(self.dialect, name, args);
        for arg in args {
            match arg {
                FunctionArg::Unnamed(FunctionArgExpr::Expr(e)) => {
                    self.operand(e)?;
                }
                FunctionArg::Unnamed(FunctionArgExpr::Wildcard) => {}
                _ => return Err(UnsupportedSql),
            }
        }
        if let Some(filter) = filter {
            self.operand(filter)?;
        }
        match over {
            None => Ok(()),
            Some(WindowType::WindowSpec(WindowSpec {
                window_name: None,
                partition_by,
                order_by,
                window_frame: None,
            })) => {
                self.all(partition_by)?;
                self.ordering(order_by)
            }
            Some(_) => Err(UnsupportedSql),
        }
    }

    fn all(&mut self, exprs: &'q [Expr]) -> Result<(), Error> {
        for e in exprs {
            self.operand(e)?;
        }
        Ok(())
    }

    fn ordering(&mut self, exprs: &'q [OrderByExpr]) -> Result<(), Error> {
        for e in exprs {
            self.operand(ordered(e)?)?;
        }
        Ok(())
    }

    fn limit(&mut self, clause: Option<&'q LimitClause>) -> Result<(), Error> {
        let combined = std::mem::replace(&mut self.combined, true);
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
                if let Some(Offset { value, rows: _ }) = offset {
                    self.operand(value)?;
                }
            }
            Some(LimitClause::OffsetCommaLimit { offset, limit }) => {
                self.operand(offset)?;
                self.operand(limit)?;
            }
        }
        self.combined = combined;
        Ok(())
    }
}
