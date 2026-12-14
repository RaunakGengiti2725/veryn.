//! Keyed SQL statements with narrowing clauses: ORDER BY, LIMIT and OFFSET,
//! NOT, IN lists, BETWEEN, LIKE, IS TRUE and IS FALSE, and casts. Each clause
//! only narrows the rows a statement touches, so the key equality still binds
//! when it is a top-level conjunct and every marker maps to its slot. All SQL
//! here is inert synthetic text.

use veryn_lang::sql::{
    Dialect::{self, *},
    Error::{self, *},
    extract, parse,
};

/// (slot of the key `id`, total slots).
fn binding(dialect: Dialect, sql: &str) -> Result<(usize, usize), Error> {
    let parsed = parse(dialect, sql)?;
    Ok((extract(&parsed, "id")?, parsed.slots()))
}

#[test]
fn select_order_by_keeps_key_slot() {
    for sql in [
        "SELECT * FROM docs WHERE id = $1 ORDER BY created_at DESC",
        "SELECT * FROM docs WHERE id = $1 ORDER BY created_at ASC NULLS LAST, docs.name",
        "SELECT * FROM docs WHERE id = $1 ORDER BY created_at NULLS FIRST",
    ] {
        assert_eq!(binding(Postgres, sql), Ok((0, 1)), "{sql}");
    }
    assert_eq!(
        binding(
            Postgres,
            "SELECT * FROM docs WHERE id = $2 ORDER BY lower(name) || $1"
        ),
        Ok((1, 2))
    );
}

#[test]
fn select_limit_offset_markers_consume_slots() {
    assert_eq!(
        binding(
            Postgres,
            "SELECT * FROM docs WHERE id = $2 AND tenant_id = $1 LIMIT $3 OFFSET $4"
        ),
        Ok((1, 4))
    );
    assert_eq!(
        binding(Postgres, "SELECT * FROM docs WHERE id = $1 LIMIT 1"),
        Ok((0, 1))
    );
    assert_eq!(
        binding(Postgres, "SELECT * FROM docs WHERE id = $1 OFFSET $2 ROWS"),
        Ok((0, 2))
    );
    // SQLite markers are lexical: the key's marker is the second one.
    assert_eq!(
        binding(
            Sqlite,
            "SELECT * FROM docs WHERE tenant_id = ? AND id = ? LIMIT ?"
        ),
        Ok((1, 3))
    );
    assert_eq!(
        binding(Sqlite, "SELECT * FROM docs WHERE id = ? LIMIT ? OFFSET ?"),
        Ok((0, 3))
    );
}

#[test]
fn sqlite_offset_comma_limit() {
    assert_eq!(
        binding(Sqlite, "SELECT * FROM docs WHERE id = ? LIMIT ?, ?"),
        Ok((0, 3))
    );
    assert_eq!(
        binding(
            Sqlite,
            "SELECT * FROM docs WHERE name = ? AND id = ? LIMIT 5, ?"
        ),
        Ok((1, 3))
    );
}

#[test]
fn not_in_between_like_conjuncts_keep_key() {
    for (sql, expected) in [
        ("SELECT * FROM docs WHERE id = $1 AND NOT deleted", (0, 1)),
        (
            "SELECT * FROM docs WHERE NOT (deleted = true) AND id = $1",
            (0, 1),
        ),
        (
            "SELECT * FROM docs WHERE id = $2 AND status IN ('a', $1, 'b')",
            (1, 2),
        ),
        (
            "SELECT * FROM docs WHERE id = $1 AND status NOT IN ('x', 'y')",
            (0, 1),
        ),
        (
            "SELECT * FROM docs WHERE created_at BETWEEN $2 AND $3 AND id = $1",
            (0, 3),
        ),
        (
            "SELECT * FROM docs WHERE id = $1 AND created_at NOT BETWEEN 1 AND $2",
            (0, 2),
        ),
        (
            "SELECT * FROM docs WHERE id = $3 AND name LIKE $1 AND title NOT LIKE $2",
            (2, 3),
        ),
        (
            "SELECT * FROM docs WHERE id = $1 AND name ILIKE 'a%'",
            (0, 1),
        ),
        (
            "SELECT * FROM docs WHERE id = $1 AND archived IS TRUE",
            (0, 1),
        ),
        (
            "SELECT * FROM docs WHERE id = $1 AND (hidden = $2) IS NOT FALSE",
            (0, 2),
        ),
        (
            "SELECT * FROM docs WHERE id = $1 AND draft IS NOT TRUE",
            (0, 1),
        ),
        (
            "SELECT * FROM docs WHERE id = $1 AND draft IS FALSE",
            (0, 1),
        ),
    ] {
        assert_eq!(binding(Postgres, sql), Ok(expected), "{sql}");
    }
    assert_eq!(
        binding(
            Sqlite,
            "SELECT * FROM docs WHERE kind IN (?, ?) AND id = ? AND NOT deleted"
        ),
        Ok((2, 3))
    );
    // The new forms also hold in UPDATE and DELETE predicates.
    assert_eq!(
        binding(
            Postgres,
            "UPDATE docs SET name = $1 WHERE id = $2 AND status IN ('a', 'b') AND NOT locked"
        ),
        Ok((1, 2))
    );
    assert_eq!(
        binding(
            Postgres,
            "DELETE FROM docs WHERE id = $1 AND created_at BETWEEN $2 AND $3"
        ),
        Ok((0, 3))
    );
}

#[test]
fn cast_is_never_a_binding() {
    assert_eq!(
        binding(Postgres, "SELECT * FROM docs WHERE id = $1::uuid"),
        Err(MissingKey)
    );
    assert_eq!(
        binding(Postgres, "SELECT * FROM docs WHERE id = CAST($1 AS uuid)"),
        Err(MissingKey)
    );
    assert_eq!(
        binding(
            Postgres,
            "SELECT * FROM docs WHERE id = $1 AND kind = 'a'::text"
        ),
        Ok((0, 1))
    );
    assert_eq!(
        binding(
            Postgres,
            "SELECT * FROM docs WHERE id = $1 AND version > CAST($2 AS int)"
        ),
        Ok((0, 2))
    );
    assert_eq!(
        binding(
            Postgres,
            "SELECT * FROM docs WHERE id = $1 AND version = CAST($2 AS int)"
        ),
        Ok((0, 2))
    );
}

#[test]
fn key_only_under_not_in_or_function_is_missing() {
    for (sql, expected) in [
        ("SELECT * FROM docs WHERE NOT (id <> $1)", MissingKey),
        ("SELECT * FROM docs WHERE NOT (id = $1)", MissingKey),
        ("SELECT * FROM docs WHERE id IN ($1)", MissingKey),
        ("SELECT * FROM docs WHERE id BETWEEN $1 AND $1", MissingKey),
        ("SELECT * FROM docs WHERE lower(id) = $1", MissingKey),
        ("SELECT * FROM docs WHERE id::text = $1", MissingKey),
        ("SELECT * FROM docs WHERE (id = $1) IS TRUE", MissingKey),
    ] {
        assert_eq!(binding(Postgres, sql), Err(expected), "{sql}");
    }
}

#[test]
fn or_and_subquery_stay_unsupported() {
    for sql in [
        "SELECT * FROM docs WHERE id = $1 AND (a = 1 OR b = 2)",
        "SELECT * FROM docs WHERE id = $1 OR a",
        "SELECT * FROM docs WHERE id = $1 AND NOT (a OR b)",
        "SELECT * FROM docs WHERE id = $1 AND owner IN (SELECT id FROM users)",
        "SELECT * FROM docs WHERE id = $1 AND owner NOT IN (SELECT id FROM users)",
        "SELECT * FROM docs WHERE id = $1 AND EXISTS (SELECT 1)",
        "SELECT * FROM docs WHERE id = $1 ORDER BY (SELECT 1)",
        "SELECT * FROM docs WHERE id = $1 LIMIT ALL",
        "SELECT * FROM docs WHERE id = $1 LIMIT ALL OFFSET 2",
        "SELECT * FROM docs WHERE id = $1 LIMIT (SELECT 1)",
        "SELECT * FROM docs WHERE id = $1 FETCH FIRST 1 ROWS ONLY",
        "SELECT * FROM docs WHERE id = $1 ORDER BY name USING <",
        "SELECT * FROM docs WHERE id = $1 AND name SIMILAR TO 'a%'",
        "SELECT * FROM docs WHERE id = $1 AND name ~ 'a'",
        "SELECT * FROM docs WHERE id = $1 AND name LIKE 'a!%' ESCAPE '!'",
        "SELECT * FROM docs WHERE id = $1 AND name LIKE ANY (ARRAY['a', 'b'])",
        "SELECT * FROM docs WHERE id = $1 AND hidden IS UNKNOWN",
        "SELECT * FROM docs WHERE id = $1 AND TRY_CAST(v AS int) > 1",
        "SELECT * FROM docs WHERE id = $1 GROUP BY name",
        "SELECT DISTINCT * FROM docs WHERE id = $1",
    ] {
        assert_eq!(binding(Postgres, sql), Err(UnsupportedSql), "{sql}");
    }
}

#[test]
fn update_delete_limit_stays_unsupported() {
    for sql in [
        "UPDATE docs SET name = ? WHERE id = ? LIMIT 1",
        "DELETE FROM docs WHERE id = ? LIMIT 1",
        "DELETE FROM docs WHERE id = ? ORDER BY name LIMIT 1",
    ] {
        assert_eq!(binding(Sqlite, sql), Err(UnsupportedSql), "{sql}");
    }
    // The parser rejects an UPDATE whose ORDER BY precedes its LIMIT.
    assert_eq!(
        binding(
            Sqlite,
            "UPDATE docs SET name = ? WHERE id = ? ORDER BY name LIMIT 1"
        ),
        Err(Syntax)
    );
}

#[test]
fn other_table_columns_rejected_in_new_clauses() {
    for sql in [
        "SELECT * FROM docs WHERE id = $1 ORDER BY other.x",
        "SELECT * FROM docs WHERE id = $1 AND other.y IN (1)",
        "SELECT * FROM docs WHERE id = $1 AND NOT other.z",
        "SELECT * FROM docs WHERE id = $1 AND other.w BETWEEN 1 AND 2",
        "SELECT * FROM docs WHERE id = $1 AND other.v LIKE 'a%'",
        "SELECT * FROM docs WHERE id = $1 AND other.u IS TRUE",
        "SELECT * FROM docs WHERE id = $1 AND other.t::text = 'a'",
        "SELECT * FROM docs AS d WHERE d.id = $1 ORDER BY docs.name",
    ] {
        assert_eq!(binding(Postgres, sql), Err(UnsupportedSql), "{sql}");
    }
    assert_eq!(
        binding(
            Postgres,
            "SELECT * FROM docs AS d WHERE d.id = $1 ORDER BY d.name LIMIT 1"
        ),
        Ok((0, 1))
    );
}

#[test]
fn duplicate_key_still_rejected() {
    assert_eq!(
        binding(
            Postgres,
            "SELECT * FROM docs WHERE id = $1 AND id = $2 LIMIT 1"
        ),
        Err(UnsupportedSql)
    );
    assert_eq!(
        binding(
            Postgres,
            "SELECT * FROM docs WHERE id = $1 AND NOT deleted AND id = $1 ORDER BY name"
        ),
        Err(UnsupportedSql)
    );
}
