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
        "SELECT * FROM t JOIN u ON t.id=u.id WHERE t.id=$1",
        "SELECT * FROM t,u WHERE t.id=$1",
        r#"DELETE FROM "public.t" WHERE id=$1"#,
        r#"DELETE FROM "public"."t" WHERE id=$1"#,
        r#"DELETE FROM t WHERE "t.id"=$1"#,
        r#"DELETE FROM t WHERE "id"=$1"#,
    ] {
        assert_eq!(binding(Postgres, sql), Err(UnsupportedSql), "{sql}");
    }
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
