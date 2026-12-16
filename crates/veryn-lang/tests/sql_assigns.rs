//! `Parsed::assigns`: the columns a supported UPDATE writes.
use veryn_lang::sql::{
    Dialect::{self, Postgres, Sqlite},
    Error, extract, parse,
};

#[test]
fn every_assigned_column_is_known() {
    let parsed = parse(
        Postgres,
        "UPDATE t SET a = $2, b = c, d = NULL WHERE id = $1 AND e = 1 RETURNING f",
    )
    .unwrap();
    assert_eq!(extract(&parsed, "id"), Ok(0));
    for column in ["a", "b", "d", "A", "D"] {
        assert!(parsed.assigns(column), "{column}");
    }
    for column in ["c", "e", "f", "id", "t", "", "ab"] {
        assert!(!parsed.assigns(column), "{column}");
    }
    let parsed = parse(Sqlite, "UPDATE t SET Owner_ID = ? WHERE id = ?").unwrap();
    assert!(parsed.assigns("owner_id"));
}

#[test]
fn only_an_update_assigns() {
    for sql in [
        "INSERT INTO t (a, id) VALUES ($1, $2)",
        "DELETE FROM t WHERE id = $1 AND a = $2",
        "SELECT a FROM t WHERE id = $1",
    ] {
        assert!(!parse(Postgres, sql).unwrap().assigns("a"), "{sql}");
    }
}

/// Where a column name cannot be read, the statement yields no binding. No
/// caller can mistake a missing name for a column that is not written.
#[test]
fn unreadable_column_yields_no_binding() {
    let rejected = |dialect: Dialect, sql: &str| {
        parse(dialect, sql).map_or_else(Err, |parsed| {
            assert!(!parsed.assigns("a"), "{sql}");
            extract(&parsed, "id").map(|_| ())
        })
    };
    for sql in [
        "UPDATE t SET (a, b) = ($2, $3) WHERE id = $1",
        "UPDATE t SET b = 1, (a, c) = ($2, $3) WHERE id = $1",
        "UPDATE t SET \"a\" = $2 WHERE id = $1",
        "UPDATE t SET t.a = $2 WHERE id = $1",
    ] {
        assert_eq!(rejected(Postgres, sql), Err(Error::UnsupportedSql), "{sql}");
    }
    let sql = "UPDATE t SET [a] = ? WHERE id = ?";
    assert_eq!(rejected(Sqlite, sql), Err(Error::UnsupportedSql));
}
