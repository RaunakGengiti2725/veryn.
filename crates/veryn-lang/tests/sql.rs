use veryn_lang::sql::{
    Dialect::{self, *},
    Error::{self, *},
    Kind, extract, parse,
};

fn binding(dialect: Dialect, sql: &str) -> Result<(usize, usize), Error> {
    let parsed = parse(dialect, sql)?;
    Ok((extract(&parsed, "id")?, parsed.slots()))
}

#[test]
fn identity_precedes_key_lookup() {
    for (sql, kind, err) in [
        ("SELECT * FROM public.Workspaces", Kind::Select, MissingKey),
        (
            "DELETE FROM public.Workspaces WHERE owner=$1",
            Kind::Delete,
            MissingKey,
        ),
        (
            "INSERT INTO public.Workspaces(id) VALUES ($1)",
            Kind::Insert,
            UnsupportedSql,
        ),
        (
            "UPDATE public.Workspaces SET name=$1 WHERE id=$2 OR active",
            Kind::Update,
            UnsupportedSql,
        ),
    ] {
        let p = parse(Postgres, sql).unwrap();
        assert_eq!(p.kind(), kind);
        assert_eq!(p.table(), ["public", "Workspaces"]);
        assert_eq!(extract(&p, "id"), Err(err));
    }
}

#[test]
fn postgres_numbers_are_not_occurrence_indices() {
    let p=parse(Postgres,"UPDATE public.t AS w SET n=lower($4), m=$2 WHERE ((w.owner=$2) AND (($1=w.id) AND active=true))").unwrap();
    assert_eq!(p.slots(), 4);
    assert_eq!(extract(&p, "id"), Ok(0));
    assert_eq!(extract(&p, "owner"), Ok(1));
    assert_eq!(extract(&p, "ID"), Err(MissingKey));
    assert_eq!(
        binding(Postgres, "DELETE FROM public.t WHERE public.t.id=$2;"),
        Ok((1, 2))
    );
    assert_eq!(
        binding(Postgres, "SELECT t.id FROM public.t WHERE t.id=$1"),
        Ok((0, 1))
    );
}

#[test]
fn sqlite_uses_whole_statement_spans() {
    assert_eq!(
        binding(
            Sqlite,
            "UPDATE t SET a=coalesce(?, ?), b='é🦊?;''?', c=? /* ? */ WHERE (x=? AND (?=id)) -- ?\n AND y=?"
        ),
        Ok((4, 6))
    );
    assert_eq!(
        binding(Sqlite, "SELECT ?, '?' FROM t AS w WHERE (w.id)=(?) AND b=?"),
        Ok((1, 3))
    );
    assert_eq!(
        binding(Sqlite, "DELETE FROM t AS w WHERE (?=w.id)"),
        Ok((0, 1))
    );
}

#[test]
fn no_guessing_qualifiers_or_sources() {
    for sql in [
        "DELETE FROM t AS w WHERE t.id=$1",
        "DELETE FROM t WHERE o.id=$1",
        "DELETE FROM t WHERE public.t.id=$1",
        "UPDATE t AS w(id) SET x=$2 WHERE w.id=$1",
        "UPDATE t SET x=$1 FROM u WHERE u.id=$2",
        "DELETE FROM t USING u WHERE u.id=$1",
        "SELECT * FROM t,u WHERE t.id=$1",
        r#"DELETE FROM "public.t" WHERE id=$1"#,
        r#"DELETE FROM "public"."t" WHERE id=$1"#,
        r#"DELETE FROM t WHERE "t.id"=$1"#,
        r#"DELETE FROM t WHERE "id"=$1"#,
    ] {
        assert_eq!(binding(Postgres, sql), Err(UnsupportedSql), "{sql}");
    }
    // A SELECT join with ON binds only on the primary table's qualifier;
    // the joined table's equal column is never the key.
    assert_eq!(
        binding(
            Postgres,
            "SELECT * FROM t JOIN u ON t.id=u.id WHERE t.id=$1"
        ),
        Ok((0, 1))
    );
    assert_eq!(
        binding(
            Postgres,
            "SELECT * FROM t JOIN u ON t.id=u.id WHERE u.id=$1"
        ),
        Err(MissingKey)
    );
}

#[test]
fn unsupported_structure_even_beside_a_valid_key() {
    for sql in [
        "DELETE FROM t WHERE id=$1 AND $2=id",
        "DELETE FROM t WHERE id=$1 AND id=$1",
        "DELETE FROM t WHERE id=$1 AND id=3",
        "DELETE FROM t WHERE id=$1 AND (x=$2 OR y=$3)",
        "DELETE FROM t WHERE id=$1 AND owner IN (SELECT id FROM u)",
        "DELETE FROM t WHERE id=(SELECT id FROM u)",
        "UPDATE t SET x=(SELECT id FROM u) WHERE id=$1",
        "SELECT (SELECT id FROM u) FROM t WHERE id=$1",
        "DELETE FROM t WHERE id=$1; DELETE FROM u WHERE id=$1",
    ] {
        assert_eq!(binding(Postgres, sql), Err(UnsupportedSql), "{sql}");
    }
    assert_eq!(
        binding(Sqlite, "DELETE FROM t WHERE id=? OR b=?"),
        Err(UnsupportedSql)
    );
    assert_eq!(binding(Sqlite, "DELETE FROM t WHERE id="), Err(Syntax));
    assert_eq!(binding(Sqlite, "DELETE FROM t WHERE id=1"), Err(MissingKey));
}

#[test]
fn markers_must_match_the_dialect_everywhere() {
    for sql in [
        "UPDATE t SET a=?2 WHERE id=?",
        "UPDATE t SET a=$1 WHERE id=?",
        "DELETE FROM t WHERE id=$1",
        "DELETE FROM t WHERE id=? AND x=:name",
    ] {
        assert_eq!(binding(Sqlite, sql), Err(UnsupportedSql), "{sql}");
    }
    for sql in [
        "DELETE FROM t WHERE id=?1",
        "DELETE FROM t WHERE id=:name",
        "UPDATE t SET n=?2 WHERE id=?1",
    ] {
        assert_eq!(binding(Sqlite, sql), Err(UnsupportedMarker), "{sql}");
    }
    for sql in [
        "DELETE FROM t WHERE id=?",
        "UPDATE t SET x=$name WHERE id=$1",
    ] {
        assert_eq!(binding(Postgres, sql), Err(UnsupportedSql), "{sql}");
    }
    for sql in [
        "DELETE FROM t WHERE id=$0",
        "DELETE FROM t WHERE id=$18446744073709551616",
        "DELETE FROM t WHERE id=$name",
    ] {
        assert_eq!(binding(Postgres, sql), Err(UnsupportedMarker), "{sql}");
    }
}

#[test]
fn only_plain_equality_binds_even_when_the_parser_normalizes_operators() {
    for (dialect, first, second, update_slot, delete_slot) in
        [(Postgres, "$1", "$2", 0, 1), (Sqlite, "?", "?", 1, 0)]
    {
        for (kind, sql, slot, count) in [
            (
                Kind::Select,
                format!("SELECT * FROM t WHERE id == {first}"),
                0,
                1,
            ),
            (
                Kind::Select,
                format!("SELECT * FROM t WHERE {first} == id"),
                0,
                1,
            ),
            (
                Kind::Update,
                format!("UPDATE t SET a={second} WHERE id=={first}"),
                update_slot,
                2,
            ),
            (
                Kind::Delete,
                format!("DELETE FROM t WHERE id == {second} AND other = {first}"),
                delete_slot,
                2,
            ),
            (
                Kind::Delete,
                format!("DELETE FROM t WHERE id = {second} AND other == {first}"),
                delete_slot,
                2,
            ),
        ] {
            let plain = sql.replace("==", "=");
            assert_eq!(binding(dialect, &plain), Ok((slot, count)), "{plain}");
            let parsed = parse(dialect, &sql).unwrap();
            assert_eq!(parsed.kind(), kind);
            assert_eq!(parsed.table(), ["t"]);
            assert_eq!(extract(&parsed, "id"), Err(UnsupportedSql), "{sql}");
        }
    }
}

#[test]
fn equality_text_in_strings_and_comments_preserves_slots() {
    for (dialect, first, second) in [(Postgres, "$1", "$2"), (Sqlite, "?", "?")] {
        let sql = format!(
            "UPDATE t SET a={first}, b='== ? $3' /* == ? $4 */ WHERE -- == ? $5\n id={second}"
        );
        assert_eq!(binding(dialect, &sql), Ok((1, 2)), "{sql}");
    }
}

#[test]
fn parsed_named_markers_are_distinct_from_driver_syntax() {
    for dialect in [Postgres, Sqlite] {
        for marker in [":name", "@name", "$name"] {
            let sql = format!("DELETE FROM t WHERE id={marker}");
            let parsed = parse(dialect, &sql).unwrap();
            assert_eq!(parsed.kind(), Kind::Delete);
            assert_eq!(parsed.table(), ["t"]);
            assert_eq!(extract(&parsed, "id"), Err(UnsupportedMarker), "{sql}");
        }
        for marker in ["%s", "%(name)s"] {
            let sql = format!("DELETE FROM t WHERE id={marker}");
            assert_eq!(parse(dialect, &sql).unwrap_err(), Syntax, "{sql}");
        }
    }
}

fn parent(dialect: Dialect, sql: &str) -> Result<usize, Error> {
    veryn_lang::sql::extract_parent(&parse(dialect, sql)?, "workspace_id")
}

#[test]
fn sql_insert_binds_only_the_parent_column() {
    assert_eq!(
        parent(
            Postgres,
            "INSERT INTO p (workspace_id, name) VALUES ($1, $2)"
        ),
        Ok(0)
    );
    assert_eq!(
        parent(
            Postgres,
            "INSERT INTO p (name, workspace_id) VALUES ($1, $2)"
        ),
        Ok(1)
    );
    assert_eq!(
        parent(
            Postgres,
            "INSERT INTO p (name, workspace_id) VALUES ($2, $1) RETURNING id"
        ),
        Ok(0)
    );
    assert_eq!(
        parent(Sqlite, "INSERT INTO p (name, workspace_id) VALUES (?, ?)"),
        Ok(1)
    );
    // `extract` keeps refusing INSERT; only the parent path binds it.
    let p = parse(Postgres, "INSERT INTO p (workspace_id) VALUES ($1)").unwrap();
    assert_eq!(extract(&p, "workspace_id"), Err(UnsupportedSql));
    // The parent path refuses every other statement kind.
    assert_eq!(
        parent(Postgres, "UPDATE p SET name = $1 WHERE workspace_id = $2"),
        Err(UnsupportedSql)
    );
}

#[test]
fn sql_insert_rejects_unbindable_shapes() {
    for (sql, err) in [
        ("INSERT INTO p (name) VALUES ($1)", MissingKey),
        (
            "INSERT INTO p (workspace_id, name) VALUES (7, $1)",
            MissingKey,
        ),
        (
            "INSERT INTO p (workspace_id, name) VALUES ($1, $2), ($3, $4)",
            UnsupportedSql,
        ),
        (
            "INSERT INTO p (workspace_id, name) SELECT $1, name FROM p",
            UnsupportedSql,
        ),
        ("INSERT INTO p VALUES ($1, $2)", UnsupportedSql),
        ("INSERT INTO p DEFAULT VALUES", UnsupportedSql),
        (
            "INSERT INTO p (workspace_id, workspace_id) VALUES ($1, $2)",
            UnsupportedSql,
        ),
        (
            "INSERT INTO p (workspace_id, name) VALUES ($1, $2) ON CONFLICT (id) DO UPDATE SET name = $2",
            UnsupportedSql,
        ),
        (
            "INSERT INTO p (workspace_id, name) VALUES ($1, $2) ON CONFLICT DO NOTHING",
            UnsupportedSql,
        ),
    ] {
        assert_eq!(parent(Postgres, sql), Err(err), "{sql}");
    }
    for sql in [
        "INSERT OR REPLACE INTO p (workspace_id, name) VALUES (?, ?)",
        "REPLACE INTO p (workspace_id, name) VALUES (?, ?)",
    ] {
        assert!(parent(Sqlite, sql).is_err(), "{sql}");
    }
    // A case-variant repeat of a column: SQLite stores the first occurrence,
    // so binding any one of them could check the wrong value.
    for (dialect, sql) in [
        (
            Sqlite,
            "INSERT INTO p (WORKSPACE_ID, workspace_id, name) VALUES (?, ?, ?)",
        ),
        (
            Sqlite,
            "INSERT INTO p (workspace_id, Workspace_Id) VALUES (?, ?)",
        ),
        (
            Postgres,
            "INSERT INTO p (WORKSPACE_ID, workspace_id) VALUES ($1, $2)",
        ),
    ] {
        assert_eq!(parent(dialect, sql), Err(UnsupportedSql), "{sql}");
    }
    // The parent-key match itself stays exact.
    assert_eq!(
        parent(
            Postgres,
            "INSERT INTO p (WORKSPACE_ID, name) VALUES ($1, $2)"
        ),
        Err(MissingKey)
    );
}

#[test]
fn sql_select_for_update_keeps_the_where_key() {
    let p = parse(
        Postgres,
        "SELECT name FROM w WHERE owner = $2 AND id = $1 FOR UPDATE",
    )
    .unwrap();
    assert_eq!(extract(&p, "id"), Ok(0));
    let p = parse(Postgres, "SELECT name FROM w FOR UPDATE").unwrap();
    assert_eq!(extract(&p, "id"), Err(MissingKey));
    for sql in [
        "SELECT name FROM w WHERE id = $1 FOR SHARE",
        "SELECT name FROM w WHERE id = $1 FOR UPDATE NOWAIT",
        "SELECT name FROM w WHERE id = $1 FOR UPDATE SKIP LOCKED",
        "SELECT name FROM w WHERE id = $1 FOR UPDATE OF w",
        "SELECT name FROM w WHERE id = $1 FOR UPDATE FOR UPDATE",
    ] {
        let p = parse(Postgres, sql).unwrap();
        assert_eq!(extract(&p, "id"), Err(UnsupportedSql), "{sql}");
    }
}

#[test]
fn sql_modulo_outside_the_key_keeps_the_binding() {
    assert_eq!(
        binding(Postgres, "UPDATE w SET n = n % 7, name = $1 WHERE id = $2"),
        Ok((1, 2))
    );
    assert_eq!(
        binding(Postgres, "DELETE FROM w WHERE id = $1 AND n % 2 = 0"),
        Ok((0, 1)),
        "an extra conjunct only narrows the rows, like `active = true`"
    );
    // A key wrapped in an expression is never the key comparison.
    assert_eq!(
        binding(Postgres, "UPDATE w SET name = $1 WHERE id % 1000 = $2"),
        Err(MissingKey)
    );
}

#[test]
fn sql_pyformat_normalizes_only_exact_markers() {
    use veryn_lang::sql::pyformat::{normalize, uses_pyformat};
    let n = normalize("UPDATE w SET n = n %% 7, name = %s WHERE id = %s").unwrap();
    assert_eq!(n.text, "UPDATE w SET n = n % 7, name = $1 WHERE id = $2");
    assert_eq!(binding(Postgres, &n.text), Ok((1, 2)));
    assert!(uses_pyformat("WHERE id = %s"));
    assert!(!uses_pyformat("WHERE id = $1 AND n % 2 = 0"));
    for (text, err) in [
        ("WHERE id = %s AND name = '%s'", UnsupportedMarker),
        ("WHERE id = %s AND name = '%%'", UnsupportedMarker),
        ("WHERE id = %(id)s", UnsupportedMarker),
        ("WHERE id = %d", UnsupportedMarker),
        ("WHERE id = x%s", UnsupportedMarker),
        ("WHERE id = %s -- %s", UnsupportedSql),
        ("WHERE id = %s /* %s */", UnsupportedSql),
        ("WHERE id = %s AND n = $1", UnsupportedSql),
        ("WHERE id = %s AND name = E'x'", UnsupportedSql),
    ] {
        assert_eq!(normalize(text).map(|n| n.text), Err(err), "{text}");
    }
}

#[test]
fn plain_read_requires_every_condition() {
    let plain = |sql: &str| parse(Postgres, sql).unwrap().plain_read();
    for sql in [
        "SELECT id FROM t WHERE slug = $1 ORDER BY name LIMIT 5",
        "SELECT Count(id), lower(CAST(name AS text)) FROM t",
        "SELECT id::varchar(10) FROM t",
    ] {
        assert!(plain(sql), "{sql}");
    }
    for sql in [
        // Not a SELECT.
        "UPDATE t SET name = $1 WHERE id = $2",
        "DELETE FROM t WHERE id = $1",
        "INSERT INTO t (id) VALUES ($1)",
        // A join.
        "SELECT t.id FROM t JOIN u ON u.id = t.id",
        // An unsupported shape.
        "SELECT id FROM t LIMIT ALL",
        "SELECT id FROM t WHERE id == $1",
        "SELECT id FROM t WHERE id = $1 OR active",
        // A row lock.
        "SELECT id FROM t FOR UPDATE",
        // A function outside the list, wherever it is written.
        "SELECT f(id) FROM t",
        "SELECT id FROM t WHERE f(id)",
        "SELECT id FROM t ORDER BY f(id)",
        "SELECT id FROM t LIMIT f($1)",
        "SELECT id FROM t LIMIT 1 OFFSET f($1)",
        "SELECT CAST(f(id) AS text) FROM t",
        "SELECT lower(f(name)) FROM t",
        // A listed name that is qualified or quoted.
        "SELECT priv.lower(name) FROM t",
        "SELECT \"lower\"(name) FROM t",
        // A cast outside the list.
        "SELECT name::owner_type FROM t",
        "SELECT CAST(name AS priv.owner_type) FROM t",
        "SELECT name::regclass FROM t",
        "SELECT name::owner_type[] FROM t",
    ] {
        assert!(!plain(sql), "{sql}");
    }
}
