//! `Parsed::opaque_call`: a supported statement that calls a function or casts
//! to a type outside the built-in lists. Expected values follow the documented
//! rule; a row lock is not such a call.

use veryn_lang::sql::{Dialect::Postgres, parse};

fn opaque(sql: &str) -> bool {
    parse(Postgres, sql).unwrap().opaque_call()
}

#[test]
fn unlisted_calls_and_casts_are_opaque_in_every_statement_kind() {
    for sql in [
        "SELECT owner_secret($2) FROM t WHERE id = $1",
        "SELECT name FROM t WHERE id = $1 ORDER BY owner_secret(name)",
        "SELECT name::my_domain FROM t WHERE id = $1",
        "INSERT INTO t (id, name) VALUES ($1, owner_secret($2))",
        "UPDATE t SET name = owner_secret($2) WHERE id = $1",
        "DELETE FROM t WHERE id = $1 AND owner_secret(name) = 'x'",
        // A listed call beside an unlisted one does not clear the flag.
        "SELECT owner_secret(name), lower(name) FROM t WHERE id = $1",
        // A schema-qualified name is not the built-in.
        "SELECT app.lower(name) FROM t WHERE id = $1",
    ] {
        assert!(opaque(sql), "{sql}");
    }
}

#[test]
fn listed_calls_and_casts_are_not_opaque() {
    for sql in [
        "SELECT name FROM t WHERE id = $1",
        "SELECT Count(id), lower(CAST(name AS text)) FROM t WHERE id = $1",
        "UPDATE t SET name = lower($2) WHERE id = $1",
        "DELETE FROM t WHERE id = $1",
    ] {
        assert!(!opaque(sql), "{sql}");
    }
}

#[test]
fn a_row_lock_is_not_an_opaque_call() {
    let sql = "SELECT name FROM t WHERE id = $1 FOR UPDATE";
    let parsed = parse(Postgres, sql).unwrap();
    assert!(!parsed.plain_read());
    assert!(!parsed.opaque_call());
}
