//! `sql::relations::relations`: the base tables a SELECT reads, with the key
//! equalities of each read. The list is complete or the statement is an
//! error. All SQL here is inert synthetic text.

use veryn_lang::sql::{
    Dialect::{self, *},
    Error::{self, *},
    extract, parse,
    relations::{Place, Relations, relations},
};

/// Each read as `place table column=slot ...`, in listed order. `+` marks a
/// joined table and `_` an equality with something other than a marker.
fn render(relations: &Relations) -> Vec<String> {
    let read = |read: &veryn_lang::sql::relations::Read| {
        let place = match read.place() {
            Place::Outer => "outer",
            Place::Cte => "cte",
            Place::Subquery => "sub",
            Place::Lateral => "lateral",
        };
        let joined = if read.joined() { "+" } else { "" };
        let mut text = format!("{place}{joined} {}", read.table().join("."));
        for (column, slot) in read.equalities() {
            let slot = slot.map_or("_".to_owned(), |slot| slot.to_string());
            text.push_str(&format!(" {column}={slot}"));
        }
        text
    };
    relations.reads().iter().map(read).collect()
}

fn list(dialect: Dialect, sql: &str) -> Result<Vec<String>, Error> {
    relations(dialect, sql).map(|found| render(&found))
}

/// Assert the whole list and the slot count of every row.
fn lists(dialect: Dialect, rows: &[(&str, usize, &[&str])]) {
    for (sql, slots, expected) in rows {
        let found = relations(dialect, sql).unwrap_or_else(|e| panic!("{e:?}: {sql}"));
        assert_eq!(render(&found), *expected, "{sql}");
        assert_eq!(found.slots(), *slots, "{sql}");
    }
}

fn unsupported(dialect: Dialect, rows: &[&str]) {
    for sql in rows {
        assert_eq!(list(dialect, sql), Err(UnsupportedSql), "{sql}");
    }
}

#[test]
fn relations_cte_reads() {
    lists(
        Postgres,
        &[
            (
                "WITH mine AS (SELECT id FROM docs WHERE owner_id = $1) SELECT id FROM mine",
                1,
                &["cte docs owner_id=0"],
            ),
            (
                "WITH mine AS (SELECT id FROM docs WHERE owner_id = $1), \
                 few AS (SELECT id FROM mine LIMIT 5) SELECT id FROM few",
                1,
                &["cte docs owner_id=0"],
            ),
            (
                "WITH zone AS (SELECT tz FROM users WHERE id = $1) \
                 SELECT d.title FROM docs d CROSS JOIN zone z WHERE d.id = $2",
                2,
                &["cte users id=0", "outer docs id=1"],
            ),
            (
                "WITH zone AS (SELECT tz FROM users WHERE id = $1) \
                 SELECT z.tz FROM zone z JOIN app.docs d ON d.tz = z.tz WHERE d.id = $1",
                1,
                &["cte users id=0", "outer+ app.docs id=0"],
            ),
            // A CTE that nothing uses is still listed.
            (
                "WITH spare AS (SELECT id FROM users) SELECT id FROM docs WHERE id = $1",
                1,
                &["cte users", "outer docs id=0"],
            ),
        ],
    );
    lists(
        Sqlite,
        &[(
            "WITH zone AS (SELECT tz FROM users WHERE id = ?) \
             SELECT d.title FROM docs d CROSS JOIN zone z WHERE d.state = 'a' AND d.id = ?",
            2,
            &["cte users id=0", "outer docs state=_ id=1"],
        )],
    );
}

/// Each arm of a UNION is a SELECT of its own.
#[test]
fn relations_union() {
    lists(
        Postgres,
        &[
            (
                "SELECT id FROM docs WHERE id = $1 UNION SELECT id FROM users",
                1,
                &["outer docs id=0", "outer users"],
            ),
            (
                "SELECT id FROM docs UNION ALL SELECT id FROM users WHERE id = $1",
                1,
                &["outer docs", "outer users id=0"],
            ),
            // One table, keyed in one arm only.
            (
                "SELECT id FROM docs WHERE docs.id = $1 UNION DISTINCT SELECT id FROM docs \
                 WHERE docs.owner_id = $2 ORDER BY 1, id DESC LIMIT $3",
                3,
                &["outer docs id=0", "outer docs owner_id=1"],
            ),
            (
                "WITH c AS (SELECT id FROM docs WHERE id = $1 UNION SELECT u.id FROM users u \
                 CROSS JOIN shares s UNION SELECT $2) SELECT id FROM c WHERE id = $2",
                2,
                &["cte docs id=0", "cte users", "cte+ shares"],
            ),
            (
                "SELECT 1 UNION SELECT 2 UNION SELECT id FROM docs WHERE owner_id = $1",
                1,
                &["outer docs owner_id=0"],
            ),
        ],
    );
    lists(
        Sqlite,
        &[(
            "SELECT id FROM docs WHERE id = ? UNION ALL SELECT id FROM docs WHERE owner_id = ?",
            2,
            &["outer docs id=0", "outer docs owner_id=1"],
        )],
    );
    unsupported(
        Postgres,
        &[
            // The name of one arm means nothing in the other.
            "SELECT d.id FROM docs d UNION SELECT u.id FROM users u WHERE d.id = $1",
            "SELECT id FROM docs INTERSECT SELECT id FROM users",
            "SELECT id FROM docs EXCEPT SELECT id FROM users",
            "SELECT id FROM docs UNION SELECT id FROM users INTERSECT SELECT id FROM shares",
            "SELECT id FROM docs UNION BY NAME SELECT id FROM users",
            "SELECT id FROM docs UNION ALL BY NAME SELECT id FROM users",
            "SELECT id FROM docs UNION (SELECT id FROM users)",
            "(SELECT id FROM docs) UNION SELECT id FROM users",
            "SELECT id FROM docs UNION VALUES (1)",
            "SELECT id FROM docs UNION TABLE users",
            "SELECT id FROM docs UNION SELECT id FROM users ORDER BY lower(id)",
            "SELECT id FROM docs UNION SELECT id FROM users ORDER BY docs.id",
            "SELECT id FROM docs UNION SELECT id FROM users ORDER BY (SELECT 1)",
            // Only the statement and a CTE body may hold a UNION.
            "SELECT (SELECT id FROM docs UNION SELECT id FROM users)",
            "SELECT 1 FROM docs WHERE EXISTS (SELECT 1 FROM users UNION SELECT 2)",
            "SELECT 1 FROM docs WHERE id IN (SELECT id FROM users UNION SELECT 2)",
            "SELECT 1 FROM docs d JOIN LATERAL (SELECT 1 FROM users UNION SELECT 2) s ON true",
        ],
    );
    // Without RECURSIVE, SQLite still lets this CTE read itself.
    unsupported(
        Sqlite,
        &["WITH c AS (SELECT id FROM docs UNION ALL SELECT id FROM c) SELECT id FROM c"],
    );
}

#[test]
fn relations_projection_subquery() {
    lists(
        Postgres,
        &[
            (
                "SELECT (SELECT count(*) FROM shares s WHERE s.owner_id = $2)::int AS n \
                 FROM docs WHERE id = $1",
                2,
                // The subquery comes first in the text.
                &["sub shares owner_id=1", "outer docs id=0"],
            ),
            (
                "SELECT (SELECT count(DISTINCT kind) FROM shares WHERE owner_id = $1)",
                1,
                &["sub shares owner_id=0"],
            ),
        ],
    );
    lists(
        Sqlite,
        &[(
            "SELECT (SELECT count(*) FROM shares s WHERE s.owner_id = ?), \
             (SELECT max(at) FROM visits WHERE owner_id = ?)",
            2,
            &["sub shares owner_id=0", "sub visits"],
        )],
    );
}

#[test]
fn relations_lateral() {
    lists(
        Postgres,
        &[
            (
                "SELECT d.id, s.kind FROM docs d LEFT JOIN LATERAL (SELECT kind FROM shares \
                 WHERE doc_id = d.id ORDER BY at DESC LIMIT 1) s ON true WHERE d.id = $1",
                1,
                &["outer docs id=0", "lateral shares"],
            ),
            (
                "SELECT d.id FROM docs d LEFT JOIN LATERAL (SELECT x.kind FROM shares x \
                 WHERE x.doc_id = d.id AND x.owner_id = $2) s ON true \
                 JOIN users u ON u.id = d.owner_id WHERE d.id = $1",
                2,
                &[
                    "outer docs id=0",
                    "lateral shares doc_id=_ owner_id=1",
                    "outer+ users",
                ],
            ),
        ],
    );
    unsupported(
        Postgres,
        &[
            // The body cannot see an item to its right, or itself.
            "SELECT d.id FROM docs d JOIN LATERAL (SELECT 1 FROM shares x WHERE x.id = u.id) s \
             ON true JOIN users u ON true",
            "SELECT d.id FROM docs d JOIN LATERAL (SELECT 1 FROM shares x WHERE x.id = s.id) s \
             ON true",
            "SELECT s.id FROM LATERAL (SELECT id FROM shares) s",
            "SELECT d.id FROM docs d JOIN (SELECT id FROM shares) s ON true",
        ],
    );
    let sql = "SELECT d.id FROM docs d JOIN LATERAL (SELECT id FROM shares) s ON true";
    assert!(list(Sqlite, sql).is_err());
}

/// `secret` stands in each position. It is listed, or the whole statement is
/// an error; it never goes missing from an accepted list.
#[test]
fn relations_never_partial() {
    let listed = [
        "SELECT id FROM secret",
        "SELECT d.id FROM docs d JOIN secret s ON s.id = d.id",
        "SELECT d.id FROM docs d CROSS JOIN secret s",
        "WITH c AS (SELECT id FROM secret) SELECT id FROM docs",
        "WITH c AS (SELECT (SELECT max(id) FROM secret) FROM docs) SELECT 1 FROM c",
        "SELECT (SELECT max(id) FROM secret) FROM docs",
        "SELECT lower((SELECT max(id) FROM secret)) FROM docs",
        "SELECT count(*) FILTER (WHERE EXISTS (SELECT 1 FROM secret)) FROM docs",
        "SELECT rank() OVER (PARTITION BY (SELECT max(id) FROM secret)) FROM docs",
        "SELECT rank() OVER (ORDER BY (SELECT max(id) FROM secret)) FROM docs",
        "SELECT CASE (SELECT max(id) FROM secret) WHEN 1 THEN 2 END FROM docs",
        "SELECT CASE WHEN EXISTS (SELECT 1 FROM secret) THEN 1 END FROM docs",
        "SELECT CASE WHEN a THEN (SELECT max(id) FROM secret) END FROM docs",
        "SELECT CASE WHEN a THEN 1 ELSE (SELECT max(id) FROM secret) END FROM docs",
        "SELECT at AT TIME ZONE (SELECT max(tz) FROM secret) FROM docs",
        "SELECT (SELECT max(at) FROM secret) AT TIME ZONE 'utc' FROM docs",
        "SELECT id FROM docs WHERE id = (SELECT max(id) FROM secret)",
        "SELECT id FROM docs WHERE EXISTS (SELECT 1 FROM secret)",
        "SELECT id FROM docs WHERE NOT EXISTS (SELECT 1 FROM secret)",
        "SELECT id FROM docs WHERE id IN (SELECT id FROM secret)",
        "SELECT id FROM docs WHERE id IN (1, (SELECT max(id) FROM secret))",
        "SELECT id FROM docs WHERE (SELECT max(id) FROM secret) IN (1)",
        "SELECT id FROM docs WHERE a OR EXISTS (SELECT 1 FROM secret)",
        "SELECT id FROM docs WHERE id BETWEEN (SELECT max(id) FROM secret) AND 5",
        "SELECT id FROM docs WHERE id BETWEEN 1 AND (SELECT max(id) FROM secret)",
        "SELECT id FROM docs WHERE a LIKE (SELECT max(id) FROM secret)",
        "SELECT id FROM docs WHERE (SELECT max(id) FROM secret) IS NULL",
        "SELECT id FROM docs WHERE EXISTS (SELECT 1 FROM users u WHERE u.id IN (SELECT id FROM secret))",
        "SELECT d.id FROM docs d JOIN users u ON u.id = (SELECT max(id) FROM secret)",
        "SELECT d.id FROM docs d JOIN LATERAL (SELECT id FROM secret) s ON true",
        "SELECT count(*) FROM docs GROUP BY (SELECT max(id) FROM secret)",
        "SELECT count(*) FROM docs GROUP BY kind HAVING count(*) > (SELECT max(id) FROM secret)",
        "SELECT id FROM docs ORDER BY (SELECT max(id) FROM secret)",
        "SELECT id FROM docs LIMIT (SELECT max(id) FROM secret)",
        "SELECT INTERVAL (SELECT max(id) FROM secret) FROM docs",
        "SELECT d.id FROM docs d RIGHT JOIN secret s ON s.id = d.id",
        "SELECT d.id FROM docs d FULL OUTER JOIN secret s ON s.id = d.id",
        "SELECT id FROM docs UNION SELECT id FROM secret",
        "SELECT id FROM docs UNION SELECT id FROM users UNION ALL SELECT id FROM secret",
        "WITH c AS (SELECT id FROM docs UNION SELECT id FROM secret) SELECT 1 FROM c",
        "SELECT id FROM docs LIMIT 1 OFFSET (SELECT max(id) FROM secret)",
    ];
    for sql in listed {
        let found = list(Postgres, sql).unwrap_or_else(|e| panic!("{e:?}: {sql}"));
        let hits = found.iter().filter(|read| read.ends_with(" secret"));
        assert_eq!(hits.count(), 1, "{sql}: {found:?}");
        let expected = 1 + usize::from(sql.contains("docs")) + usize::from(sql.contains("users"));
        assert_eq!(found.len(), expected, "{sql}: {found:?}");
    }
    for sql in [
        "SELECT id FROM docs UNION TABLE secret",
        "SELECT id FROM docs WHERE id IN (TABLE secret)",
        "(SELECT id FROM secret)",
        "SELECT id FROM docs INTERSECT SELECT id FROM secret",
        "SELECT id FROM docs WHERE id IN (SELECT id FROM docs UNION SELECT id FROM secret)",
        "SELECT id FROM docs WHERE id = ANY (SELECT id FROM secret)",
        "SELECT id FROM docs WHERE id > ALL (SELECT id FROM secret)",
        "SELECT ARRAY(SELECT id FROM secret) FROM docs",
        "SELECT ARRAY[(SELECT max(id) FROM secret)] FROM docs",
        "SELECT ((SELECT s FROM secret s)).id FROM docs",
        "SELECT DISTINCT ON ((SELECT max(id) FROM secret)) id FROM docs",
        "SELECT string_agg(a, ',' ORDER BY (SELECT max(id) FROM secret)) FROM docs",
        "SELECT mode() WITHIN GROUP (ORDER BY (SELECT max(id) FROM secret)) FROM docs",
        "SELECT rank() OVER w FROM docs WINDOW w AS (ORDER BY (SELECT max(id) FROM secret))",
        "SELECT id FROM docs, secret",
        "SELECT d.id FROM docs d JOIN (SELECT id FROM secret) s ON true",
        "SELECT id FROM (docs CROSS JOIN secret)",
        "SELECT id FROM docs FOR UPDATE OF secret",
        "SELECT id FROM docs FETCH FIRST 1 ROWS ONLY",
        "SELECT ROW((SELECT max(id) FROM secret)) IS DISTINCT FROM 1 FROM docs",
        "SELECT count(*) FROM docs GROUP BY ROLLUP (a, b)",
        "SELECT count(*) FROM docs GROUP BY GROUPING SETS ((a), (b))",
        "SELECT count(*) FROM docs GROUP BY ALL",
        "SELECT d.id FROM docs d JOIN secret(1) s ON true",
        "SELECT id FROM secret WITH ORDINALITY",
        "SELECT id FROM secret TABLESAMPLE BERNOULLI (5)",
        "SELECT f(a => (SELECT max(id) FROM secret)) FROM docs",
    ] {
        assert_eq!(list(Postgres, sql), Err(UnsupportedSql), "{sql}");
    }
    // SQLite reads a table, or calls a table function, after a bare IN.
    unsupported(
        Sqlite,
        &[
            "SELECT id FROM docs WHERE id IN secret",
            "SELECT id FROM docs WHERE id IN secret(1)",
        ],
    );
    // The count of SELECT keywords must match the walk, even for a column.
    unsupported(Postgres, &["SELECT d.select FROM docs d"]);
}

#[test]
fn relations_name_scope() {
    lists(
        Postgres,
        &[
            // The CTE is found whatever the case of its name.
            (
                "WITH Mine AS (SELECT id FROM docs) SELECT id FROM mINE WHERE id = $1",
                1,
                &["cte docs"],
            ),
            // An alias is not a table, even beside a CTE of that name.
            (
                "WITH s AS (SELECT id FROM users) SELECT s.id FROM shares s WHERE s.id = $1",
                1,
                &["cte users", "outer shares id=0"],
            ),
            // Qualifiers ignore case too.
            (
                "SELECT d.id FROM docs D JOIN users u ON u.id = d.owner WHERE d.id = $1 AND U.id = $2",
                2,
                &["outer docs id=0", "outer+ users id=1"],
            ),
        ],
    );
    unsupported(
        Postgres,
        &[
            // A CTE that shadows a table read in its own body, or by a path.
            "WITH docs AS (SELECT id FROM docs) SELECT id FROM docs",
            "WITH docs AS (SELECT id FROM users) SELECT id FROM app.docs",
            "WITH DOCS AS (SELECT id FROM users) SELECT id FROM app.docs",
            "WITH docs AS (SELECT id FROM app.Docs) SELECT id FROM docs",
            // Used before its definition.
            "WITH a AS (SELECT id FROM b), b AS (SELECT id FROM docs) SELECT id FROM a",
            "WITH a AS (SELECT id FROM docs), A AS (SELECT id FROM users) SELECT id FROM a",
            // A name that two visible items share.
            "SELECT d.id FROM docs d JOIN users D ON true",
            "SELECT docs.id FROM app.docs JOIN other.docs ON true",
            "SELECT id FROM docs d WHERE EXISTS (SELECT 1 FROM shares D WHERE d.id = $1)",
            // Names that PostgreSQL may cut or fold in its own way.
            "SELECT d.id FROM docs d JOIN users \u{e9} ON true",
            "WITH aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa AS \
             (SELECT id FROM docs) SELECT id FROM users",
            // One name is enough: the caller could miss the table it becomes.
            "SELECT id FROM docs\u{e9} WHERE id = $1",
            "SELECT id FROM aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
            // A qualifier that names nothing in scope.
            "SELECT id FROM docs d WHERE docs.id = $1",
            "SELECT d.id FROM docs d WHERE x.id = $1",
        ],
    );
    // SQLite lets a CTE read itself and later ones, so these are errors too.
    unsupported(
        Sqlite,
        &[
            "WITH a AS (SELECT id FROM b), b AS (SELECT id FROM docs) SELECT id FROM a",
            "WITH a AS (SELECT id FROM a) SELECT id FROM a",
        ],
    );
}

#[test]
fn relations_key_rules() {
    lists(
        Postgres,
        &[
            // Not a conjunct of WHERE.
            (
                "SELECT id = $1, CASE WHEN id = $1 THEN 1 END, rank() OVER (PARTITION BY id = $1) FROM docs",
                1,
                &["outer docs"],
            ),
            // Rule 4: a marker equality among the top-level conjuncts.
            (
                "SELECT id FROM docs WHERE (state = 'a' AND ($1 = id))",
                1,
                &["outer docs state=_ id=0"],
            ),
            (
                "SELECT d.id FROM docs d LEFT JOIN users u ON u.id = $1 AND d.id = $1",
                1,
                &["outer docs", "outer+ users"],
            ),
            (
                "SELECT id FROM docs WHERE id = $1 OR id = $2",
                2,
                &["outer docs"],
            ),
            (
                "SELECT id FROM docs WHERE state = $2 AND (id = $1 OR public)",
                2,
                &["outer docs state=1"],
            ),
            ("SELECT id FROM docs WHERE NOT id = $1", 1, &["outer docs"]),
            (
                "SELECT id FROM docs WHERE id = $1::uuid AND ref::text = $2",
                2,
                &["outer docs id=_"],
            ),
            (
                "SELECT count(*) FROM docs GROUP BY id HAVING id = $1",
                1,
                &["outer docs"],
            ),
            (
                "SELECT count(*) FILTER (WHERE id = $1) FROM docs",
                1,
                &["outer docs"],
            ),
            (
                "SELECT kind FROM docs GROUP BY kind HAVING count(*) FILTER (WHERE id = $1) > 1 \
                 ORDER BY count(*) FILTER (WHERE id = $1)",
                1,
                &["outer docs"],
            ),
            // The WHERE has to be that of the SELECT that reads the table.
            (
                "SELECT d.id FROM docs d WHERE EXISTS (SELECT 1 FROM users u WHERE d.id = $1)",
                1,
                &["outer docs", "sub users"],
            ),
            // Rule 5: an outer condition never keys an inner table.
            (
                "WITH s AS (SELECT * FROM docs) SELECT * FROM s WHERE s.id = $1",
                1,
                &["cte docs"],
            ),
            (
                "WITH s AS (SELECT * FROM docs) SELECT * FROM s WHERE id = $1",
                1,
                &["cte docs"],
            ),
            (
                "SELECT s.id FROM users u JOIN LATERAL (SELECT id FROM docs) s ON true WHERE s.id = $1",
                1,
                &["outer users", "lateral docs"],
            ),
            // Rule 6: bare columns.
            ("SELECT id FROM docs WHERE id = $1", 1, &["outer docs id=0"]),
            (
                "WITH s AS (SELECT id FROM docs WHERE id = $1) SELECT id FROM s",
                1,
                &["cte docs id=0"],
            ),
            (
                "SELECT id FROM users WHERE EXISTS (SELECT 1 FROM docs WHERE id = $1)",
                1,
                &["outer users", "sub docs"],
            ),
            (
                "SELECT u.id FROM users u JOIN LATERAL (SELECT 1 FROM docs WHERE id = $1) s ON true",
                1,
                &["outer users", "lateral docs"],
            ),
            (
                "SELECT d.id FROM docs d JOIN users u ON true WHERE id = $1",
                1,
                &["outer docs", "outer+ users"],
            ),
            // Rule 7: correlation has no marker.
            (
                "SELECT u.id FROM users u WHERE u.id = $1 AND EXISTS (SELECT 1 FROM docs d WHERE d.owner_id = u.id)",
                1,
                &["outer users id=0", "sub docs owner_id=_"],
            ),
        ],
    );
    // A bare column of a subquery is its own only where no enclosing SELECT has
    // a FROM item, and never in SQLite.
    let bare = "(SELECT max(id) FROM docs WHERE id = $1)";
    for (sql, keyed) in [
        (format!("SELECT {bare}"), true),
        (format!("SELECT (SELECT {bare})"), true),
        (
            format!("WITH c AS (SELECT {bare} AS id) SELECT id FROM c"),
            true,
        ),
        (format!("SELECT {bare} FROM users"), false),
        (format!("SELECT (SELECT {bare}) FROM users"), false),
        (format!("SELECT (SELECT {bare} FROM users)"), false),
        (format!("SELECT 1 LIMIT {bare}"), false),
        (format!("SELECT 1 OFFSET {bare}"), false),
        (format!("SELECT {bare} UNION SELECT 1"), false),
        (format!("SELECT 1 UNION SELECT 2 LIMIT {bare}"), false),
        (
            "SELECT (SELECT 1 FROM docs d JOIN users u ON true WHERE id = $1)".to_owned(),
            false,
        ),
    ] {
        let docs = |dialect, sql: &str| {
            let found = relations(dialect, sql).unwrap_or_else(|e| panic!("{e:?}: {sql}"));
            let mut reads = found.reads().iter();
            reads.find(|r| r.table() == ["docs"]).unwrap().key("id")
        };
        let expected = if keyed { Ok(0) } else { Err(MissingKey) };
        assert_eq!(docs(Postgres, &sql), expected, "{sql}");
        if !sql.contains("OFFSET") {
            assert_eq!(
                docs(Sqlite, &sql.replace("$1", "?")),
                Err(MissingKey),
                "{sql}"
            );
        }
    }
    // An equality with something else makes the key ambiguous, as in extract.
    for sql in [
        "SELECT id FROM docs WHERE id = $1 AND id = 5",
        "SELECT id FROM docs WHERE id = $1 AND id = $2",
    ] {
        let found = relations(Postgres, sql).unwrap();
        assert_eq!(found.reads()[0].key("id"), Err(UnsupportedSql), "{sql}");
    }
}

#[test]
fn relations_markers_are_consumed_once() {
    lists(
        Postgres,
        &[(
            "WITH a AS (SELECT id FROM docs WHERE owner_id = $3) SELECT id FROM users \
             WHERE id = $1 AND $3 > 1 LIMIT $5",
            5,
            &["cte docs owner_id=2", "outer users id=0"],
        )],
    );
    // SQLite counts markers across the whole text, not per SELECT.
    lists(
        Sqlite,
        &[(
            "SELECT ?, (SELECT max(s.at) FROM shares s WHERE s.kind = ?) FROM docs WHERE id = ? LIMIT ?",
            4,
            &["sub shares kind=1", "outer docs id=2"],
        )],
    );
    unsupported(Postgres, &["SELECT id FROM docs WHERE id = $1 AND a = ?"]);
    for (dialect, sql) in [
        (Postgres, "SELECT id FROM docs WHERE id = $0"),
        (Sqlite, "SELECT id FROM docs WHERE id = ?1"),
        (Sqlite, "SELECT id FROM docs WHERE id = :id"),
    ] {
        assert_eq!(list(dialect, sql), Err(UnsupportedMarker), "{sql}");
    }
}

#[test]
fn relations_unsupported() {
    unsupported(
        Postgres,
        &[
            "WITH RECURSIVE c AS (SELECT id FROM docs) SELECT id FROM c",
            "WITH c AS (INSERT INTO docs (id) VALUES ($1) RETURNING id) SELECT id FROM c",
            "WITH c AS (UPDATE docs SET a = $1 RETURNING id) SELECT id FROM c",
            "WITH c AS (DELETE FROM docs RETURNING id) SELECT id FROM c",
            "WITH c (x) AS (SELECT id FROM docs) SELECT x FROM c",
            "WITH c AS MATERIALIZED (SELECT id FROM docs) SELECT id FROM c",
            "WITH c AS NOT MATERIALIZED (SELECT id FROM docs) SELECT id FROM c",
            "VALUES (1)",
            "WITH c AS (VALUES (1)) SELECT * FROM c",
            "SELECT n FROM generate_series(1, 3) n",
            "SELECT d.id FROM docs d JOIN unnest($1) u ON true",
            "SELECT id FROM \"docs\"",
            "SELECT \"id\" FROM docs",
            "SELECT d.id FROM docs \"d\"",
            "WITH \"c\" AS (SELECT id FROM docs) SELECT id FROM c",
            "WITH c AS (SELECT id FROM docs FOR UPDATE) SELECT id FROM c",
            "SELECT id FROM docs WHERE id IN (SELECT id FROM users FOR UPDATE)",
            "SELECT id INTO copy FROM docs",
            "SELECT 1 FROM docs, users",
            "SELECT id FROM docs WHERE id IN (WITH c AS (SELECT id FROM users) SELECT id FROM c)",
            "SELECT id FROM docs LIMIT ALL",
            "SELECT id FROM docs; SELECT id FROM users",
            "UPDATE docs SET a = $1 WHERE id = $2",
            "DELETE FROM docs WHERE id = $1",
            "INSERT INTO docs (id) VALUES ($1)",
            "SELECT id FROM docs NATURAL JOIN users",
            "SELECT id FROM docs JOIN users USING (id)",
            // Each can run any function.
            "SELECT id FROM docs WHERE a OPERATOR(app.+) 1",
            "SELECT regclass 'docs'",
        ],
    );
    unsupported(
        Sqlite,
        &[
            "WITH RECURSIVE c AS (SELECT id FROM docs) SELECT id FROM c",
            "SELECT id FROM docs WHERE id == ?",
            "SELECT id FROM docs, users",
        ],
    );
    assert_eq!(list(Postgres, "SELECT FROM WHERE"), Err(Syntax));
}

/// `plain` covers the whole statement, wherever the call, cast or lock is.
#[test]
fn relations_plain_is_statement_wide() {
    for (sql, plain) in [
        ("SELECT id FROM docs WHERE id = $1", true),
        ("SELECT id FROM docs WHERE id = $1 FOR UPDATE", false),
        ("SELECT owner_secret($1)", false),
        ("SELECT rank() OVER (ORDER BY id) FROM docs", false),
        (
            "SELECT at AT TIME ZONE 'utc' FROM docs WHERE at > '2026-01-01'::date - INTERVAL '1 day'",
            true,
        ),
        (
            "WITH c AS (SELECT owner_secret(id) FROM docs) SELECT 1 FROM c",
            false,
        ),
        (
            "SELECT (SELECT max(id::my_domain) FROM users) FROM docs",
            false,
        ),
        (
            "SELECT 1 FROM docs d JOIN LATERAL (SELECT f(id) FROM users) s ON true",
            false,
        ),
        (
            "SELECT count(*) FILTER (WHERE owner_secret(id)) FROM docs",
            false,
        ),
    ] {
        assert_eq!(relations(Postgres, sql).unwrap().plain(), plain, "{sql}");
    }
}

/// Statements that `parse` accepts give the same tables, slots, keys and
/// plainness here. That includes both built-in lists, which are copies.
#[test]
fn relations_agrees_with_parse() {
    let mut rows: Vec<(Dialect, String)> = [
        (Postgres, "SELECT * FROM docs"),
        (Postgres, "SELECT * FROM app.docs WHERE app.docs.id = $2 AND docs.owner = $1"),
        (Postgres, "SELECT d.id FROM docs AS d WHERE ((d.owner = $2) AND ($1 = d.id AND a = true))"),
        (Postgres, "SELECT id FROM docs WHERE id = $1 AND id = 5"),
        (Postgres, "SELECT id FROM docs WHERE id = owner AND owner = $3"),
        (Postgres, "SELECT id FROM docs WHERE id = $1::uuid"),
        (Postgres, "SELECT id FROM docs WHERE id = $1 FOR UPDATE"),
        (Postgres, "SELECT id FROM docs WHERE id = $1 AND a IN ($2, 3) AND b NOT BETWEEN 1 AND $4"),
        (Postgres, "SELECT id FROM docs WHERE id = $1 AND a ILIKE $2 AND NOT (c = $3) AND d IS NOT NULL"),
        (Postgres, "SELECT id FROM docs WHERE id = $1 ORDER BY lower(a) DESC NULLS LAST LIMIT $2 OFFSET $3"),
        (Postgres, "SELECT d.id FROM docs d JOIN users u ON u.id = d.owner WHERE d.id = $1 AND u.id = $2"),
        (Postgres, "SELECT d.id FROM docs d LEFT JOIN app.users ON users.id = $2 WHERE id = $1"),
        (Sqlite, "SELECT ?, '?' FROM docs AS d WHERE (d.id) = (?) AND b = ? LIMIT ?, 5"),
        (Sqlite, "SELECT d.id FROM docs d INNER JOIN users u ON u.id = ? WHERE d.id = ?"),
    ]
    .map(|(dialect, sql)| (dialect, sql.to_owned()))
    .into();
    for name in [
        "abs",
        "avg",
        "coalesce",
        "concat",
        "count",
        "length",
        "lower",
        "max",
        "min",
        "nullif",
        "round",
        "sum",
        "upper",
        "UPPER",
        "now",
        "random",
        "app.lower",
    ] {
        rows.push((Postgres, format!("SELECT {name}(a) FROM docs")));
    }
    for name in [
        "text",
        "varchar(5)",
        "uuid",
        "smallint",
        "int",
        "integer",
        "bigint",
        "numeric(5, 1)",
        "real",
        "double precision",
        "boolean",
        "date",
        "timestamp",
        "timestamptz",
        "json",
        "bytea",
        "char(3)",
        "my_domain",
        "int[]",
    ] {
        rows.push((Postgres, format!("SELECT a::{name} FROM docs")));
    }
    // The one difference: a name that PostgreSQL may change is an error here.
    let sql = "SELECT id FROM docs\u{e9} WHERE id = $1";
    assert_eq!(extract(&parse(Postgres, sql).unwrap(), "id"), Ok(0));
    assert_eq!(list(Postgres, sql), Err(UnsupportedSql));
    // These two have their own syntax node, which neither side supports.
    for sql in ["SELECT ceil(a) FROM docs", "SELECT floor(a) FROM docs"] {
        let parsed = parse(Postgres, sql).unwrap();
        assert_eq!(extract(&parsed, "id"), Err(UnsupportedSql), "{sql}");
        assert_eq!(list(Postgres, sql), Err(UnsupportedSql), "{sql}");
    }
    let mut plain = [0, 0];
    for (dialect, sql) in &rows {
        let parsed = parse(*dialect, sql).unwrap_or_else(|e| panic!("{e:?}: {sql}"));
        assert!(
            !matches!(extract(&parsed, "?"), Err(UnsupportedSql)),
            "{sql}"
        );
        let found = relations(*dialect, sql).unwrap_or_else(|e| panic!("{e:?}: {sql}"));
        let mut tables = vec![parsed.table().to_vec()];
        tables.extend_from_slice(parsed.joined());
        let listed: Vec<_> = found.reads().iter().map(|r| r.table().to_vec()).collect();
        assert_eq!(listed, tables, "{sql}");
        for (index, read) in found.reads().iter().enumerate() {
            assert_eq!(read.joined(), index > 0, "{sql}");
            assert_eq!(read.place(), Place::Outer, "{sql}");
        }
        assert_eq!(found.slots(), parsed.slots(), "{sql}");
        for column in ["id", "owner", "a", "b", "missing"] {
            let key = found.reads()[0].key(column);
            assert_eq!(key, extract(&parsed, column), "{column}: {sql}");
        }
        if parsed.joined().is_empty() {
            assert_eq!(found.plain(), parsed.plain_read(), "{sql}");
            plain[usize::from(found.plain())] += 1;
        }
    }
    assert!(plain[0] > 5 && plain[1] > 25, "{plain:?}");
}

/// A long chain must not exhaust the stack.
#[test]
fn relations_long_chains() {
    let chain = vec!["a = $1"; 2000].join(" OR ");
    let sql = format!("SELECT id FROM docs WHERE id = $1 AND ({chain})");
    assert_eq!(list(Postgres, &sql), Ok(vec!["outer docs id=0".to_owned()]));
}

/// A listed name with a number of arguments that its built-in does not take can
/// only be a function of the database or the application, in both copies of the
/// list. The parameters `$1` and `$2` are written for both dialects.
#[test]
fn a_built_in_has_its_number_of_arguments() {
    let both = [Postgres, Sqlite];
    for (dialects, call, plain) in [
        (&both[..], "abs(id)", true),
        (&both[..], "abs()", false),
        (&both[..], "abs(id, 1)", false),
        (&both[..], "avg(id)", true),
        (&both[..], "avg(id, 1)", false),
        (&both[..], "ceil()", false),
        (&both[..], "floor()", false),
        (&both[..], "concat(id)", true),
        (&both[..], "concat(id, 1, 2)", true),
        (&both[..], "concat()", false),
        (&both[..], "count(id)", true),
        (&both[..], "count()", false),
        (&both[..], "count(id, 1)", false),
        (&both[..], "length(id)", true),
        (&both[..], "length()", false),
        (&both[..], "length(id, 1)", false),
        (&both[..], "lower(id)", true),
        (&both[..], "lower()", false),
        (&both[..], "lower(id, 1)", false),
        (&both[..], "nullif(id, 1)", true),
        (&both[..], "nullif(id)", false),
        (&both[..], "nullif(id, 1, 2)", false),
        (&both[..], "round(id)", true),
        (&both[..], "round(id, 1)", true),
        (&both[..], "round()", false),
        (&both[..], "round(id, 1, 2)", false),
        (&both[..], "sum(id)", true),
        (&both[..], "sum()", false),
        (&both[..], "sum(id, 1)", false),
        (&both[..], "upper(id)", true),
        (&both[..], "upper()", false),
        (&both[..], "upper(id, 1)", false),
        (&both[..], "coalesce(id, 1)", true),
        (&both[..], "coalesce(id, 1, 2)", true),
        (&both[..], "coalesce()", false),
        (&both[..1], "coalesce(id)", true),
        (&both[1..], "coalesce(id)", false),
        (&both[..], "max(id)", true),
        (&both[..], "max()", false),
        (&both[..1], "max(id, 1)", false),
        (&both[1..], "max(id, 1)", true),
        (&both[..], "min(id)", true),
        (&both[..], "min()", false),
        (&both[..1], "min(id, 1)", false),
        (&both[1..], "min(id, 1)", true),
    ] {
        for dialect in dialects {
            let sql = format!("SELECT {call} FROM docs WHERE id = $1");
            let sql = match dialect {
                Postgres => sql,
                Sqlite => sql.replace("$1", "?"),
            };
            let parsed = parse(*dialect, &sql).unwrap_or_else(|e| panic!("{e:?}: {sql}"));
            assert_eq!(parsed.plain_read(), plain, "extract: {dialect:?} {sql}");
            let found = relations(*dialect, &sql).unwrap_or_else(|e| panic!("{e:?}: {sql}"));
            assert_eq!(found.plain(), plain, "relations: {dialect:?} {sql}");
        }
    }
    // `f(*)` passes no argument, and only `count` is a built-in of that form.
    for (call, plain) in [("count(*)", true), ("lower(*)", false), ("max(*)", false)] {
        let sql = format!("SELECT {call} FROM docs WHERE id = $1");
        assert_eq!(relations(Postgres, &sql).unwrap().plain(), plain, "{sql}");
    }
}
