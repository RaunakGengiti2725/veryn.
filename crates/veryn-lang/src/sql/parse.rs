use super::{Dialect, Error, Kind, Parsed, extract};
use Error::UnsupportedSql;
use sqlparser::{
    ast::{
        FromTable, Ident, JoinConstraint, JoinOperator, ObjectName, SetExpr, Statement,
        TableFactor, TableObject, TableWithJoins,
    },
    dialect::{PostgreSqlDialect, SQLiteDialect},
    keywords::Keyword,
    parser::Parser,
    tokenizer::{Token, Tokenizer},
};

/// Parse exactly one statement and identify its single target. Unsupported
/// predicates are reported by extract, after the caller checks the target.
pub fn parse(dialect: Dialect, text: &str) -> Result<Parsed, Error> {
    let grammar: &dyn sqlparser::dialect::Dialect = match dialect {
        Dialect::Postgres => &PostgreSqlDialect {},
        Dialect::Sqlite => &SQLiteDialect {},
    };
    let tokens = Tokenizer::new(grammar, text)
        .tokenize_with_location()
        .map_err(|_| Error::Syntax)?;
    // The AST folds both = and == into Eq. Preserve the distinction for
    // extraction without losing the statement's target during parsing.
    let double_eq = tokens.iter().any(|t| t.token == Token::DoubleEq);
    // The AST also drops a bare `LIMIT ALL`, which then reads like no LIMIT
    // at all. Keep it unsupported by spotting the keyword pair here.
    let limit_all = limit_all(&tokens);
    let markers = extract::Markers::new(dialect, &tokens);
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
    let [statement] = statements.as_slice() else {
        return Err(UnsupportedSql);
    };
    let mut joins = Vec::new();
    let (kind, name, alias) = match statement {
        Statement::Update(u) if u.from.is_none() => target(Kind::Update, &u.table)?,
        Statement::Delete(d) if d.tables.is_empty() && d.using.is_none() => {
            let FromTable::WithFromKeyword(tables) = &d.from else {
                return Err(UnsupportedSql);
            };
            let [table] = tables.as_slice() else {
                return Err(UnsupportedSql);
            };
            target(Kind::Delete, table)?
        }
        Statement::Query(q) if q.with.is_none() => {
            let SetExpr::Select(s) = q.body.as_ref() else {
                return Err(UnsupportedSql);
            };
            let [table] = s.from.as_slice() else {
                return Err(UnsupportedSql);
            };
            if s.into.is_some() || !q.pipe_operators.is_empty() {
                return Err(UnsupportedSql);
            }
            joins = joined(table)?;
            let (name, alias) = plain(&table.relation)?;
            (Kind::Select, name, alias)
        }
        Statement::Insert(i) => {
            let TableObject::TableName(name) = &i.table else {
                return Err(UnsupportedSql);
            };
            (Kind::Insert, name, None)
        }
        _ => return Err(UnsupportedSql),
    };
    let table = components(name)?;
    distinct_names(dialect, &table, alias, &joins)?;
    let slots = markers.as_ref().map_or(0, |m| m.slots);
    let checked = if double_eq || limit_all {
        Err(UnsupportedSql)
    } else {
        markers.and_then(|m| extract::equalities(statement, &table, alias, &joins, m))
    };
    let (equalities, assigned, plain, opaque) = match checked {
        Ok(checked) => (
            Ok(checked.pairs),
            checked.assigned,
            checked.plain,
            checked.opaque,
        ),
        Err(error) => (Err(error), Vec::new(), false, false),
    };
    Ok(Parsed {
        kind,
        table,
        joined: joins.into_iter().map(|j| j.table).collect(),
        slots,
        equalities,
        assigned,
        plain,
        opaque,
    })
}

/// UPDATE and DELETE name exactly one plain table and no join.
fn target(kind: Kind, table: &TableWithJoins) -> Result<(Kind, &ObjectName, Option<&str>), Error> {
    if !table.joins.is_empty() {
        return Err(UnsupportedSql);
    }
    let (name, alias) = plain(&table.relation)?;
    Ok((kind, name, alias))
}

/// The joins of a SELECT. Only `JOIN`, `INNER JOIN` and `LEFT [OUTER] JOIN`
/// with an `ON` condition onto a plain table are admitted. RIGHT, FULL,
/// CROSS, NATURAL, `USING`, a missing constraint, derived tables and LATERAL
/// stay unsupported.
fn joined(table: &TableWithJoins) -> Result<Vec<extract::Joined<'_>>, Error> {
    table
        .joins
        .iter()
        .map(|join| {
            let (JoinOperator::Join(JoinConstraint::On(on))
            | JoinOperator::Inner(JoinConstraint::On(on))
            | JoinOperator::Left(JoinConstraint::On(on))
            | JoinOperator::LeftOuter(JoinConstraint::On(on))) = &join.join_operator
            else {
                return Err(UnsupportedSql);
            };
            if join.global {
                return Err(UnsupportedSql);
            }
            let (name, alias) = plain(&join.relation)?;
            Ok(extract::Joined {
                table: components(name)?,
                alias,
                on,
            })
        })
        .collect()
}

/// The names a relation can be referred to by: its alias, or else its full
/// name and its last component.
fn names(table: &[String], alias: Option<&str>) -> Vec<Vec<String>> {
    match alias {
        Some(alias) => vec![vec![alias.to_owned()]],
        None => {
            let mut names = vec![table.to_vec()];
            if table.len() > 1 {
                names.extend(table.last().map(|last| vec![last.clone()]));
            }
            names
        }
    }
}

/// Whether two visible names are the same name. Only unquoted names get here:
/// PostgreSQL folds them and SQLite ignores their case, so `i` and `I` are one.
fn same_name(a: &[String], b: &[String]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(a, b)| a.eq_ignore_ascii_case(b))
}

/// Whether PostgreSQL surely keeps an unquoted name as written, apart from
/// ASCII letter case. It cuts a name after 63 bytes, and how it folds other
/// letters depends on the database.
fn bounded(name: &str) -> bool {
    name.is_ascii() && name.len() <= 63
}

/// Every relation of a join must be reachable by its own names only, so a
/// qualifier can never be attributed to the wrong side. In PostgreSQL a name
/// outside the bound could be another one, even a table's behind an alias.
fn distinct_names(
    dialect: Dialect,
    table: &[String],
    alias: Option<&str>,
    joins: &[extract::Joined<'_>],
) -> Result<(), Error> {
    if matches!(dialect, Dialect::Postgres) && !joins.is_empty() {
        let joined = joins.iter().map(|join| (join.table.as_slice(), join.alias));
        for (table, alias) in std::iter::once((table, alias)).chain(joined) {
            if !table.iter().map(String::as_str).chain(alias).all(bounded) {
                return Err(UnsupportedSql);
            }
        }
    }
    let mut seen = names(table, alias);
    for join in joins {
        for name in names(&join.table, join.alias) {
            if seen.iter().any(|other| same_name(other, &name)) {
                return Err(UnsupportedSql);
            }
            seen.push(name);
        }
    }
    Ok(())
}

/// A plain table reference with an optional simple alias.
fn plain(factor: &TableFactor) -> Result<(&ObjectName, Option<&str>), Error> {
    let TableFactor::Table {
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
    } = factor
    else {
        return Err(UnsupportedSql);
    };
    if !with_hints.is_empty() || !partitions.is_empty() || !index_directives.is_empty() {
        return Err(UnsupportedSql);
    }
    let visible = match alias {
        None => None,
        Some(a) if a.columns.is_empty() && a.at.is_none() => Some(ident(&a.name)?),
        _ => return Err(UnsupportedSql),
    };
    Ok((name, visible))
}

pub(super) fn ident(id: &Ident) -> Result<&str, Error> {
    if id.quote_style.is_some() || id.value.is_empty() || id.value.contains('.') {
        return Err(UnsupportedSql);
    }
    Ok(&id.value)
}

pub(super) fn components(name: &ObjectName) -> Result<Vec<String>, Error> {
    if name.0.is_empty() {
        return Err(UnsupportedSql);
    }
    name.0
        .iter()
        .map(|part| ident(part.as_ident().ok_or(UnsupportedSql)?).map(str::to_owned))
        .collect()
}

/// Whether the tokens hold the keyword `LIMIT` directly followed (after
/// whitespace and comments) by the keyword `ALL`.
fn limit_all(tokens: &[sqlparser::tokenizer::TokenWithSpan]) -> bool {
    let keyword = |t: &Token| match t {
        Token::Word(w) => Some(w.keyword),
        _ => None,
    };
    let words: Vec<_> = tokens
        .iter()
        .filter(|t| !matches!(t.token, Token::Whitespace(_)))
        .map(|t| keyword(&t.token))
        .collect();
    words
        .windows(2)
        .any(|w| w == [Some(Keyword::LIMIT), Some(Keyword::ALL)])
}
