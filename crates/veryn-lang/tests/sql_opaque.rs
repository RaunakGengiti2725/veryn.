//! `Parsed::opaque_call`: a supported statement that calls a function or casts
//! to a type outside the built-in lists. Expected values follow the documented
//! rule; a row lock is not such a call.

use veryn_lang::sql::{
    Dialect::{Postgres, Sqlite},
    Error::UnsupportedSql,
    parse,
};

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

#[test]
fn plain_tells_a_locked_join_from_an_unlocked_one() {
    let join = "FROM t JOIN u ON u.id = t.u_id WHERE t.id = $1";
    for (sql, plain) in [
        (format!("SELECT t.name {join}"), true),
        (format!("SELECT lower(t.name) {join}"), true),
        (format!("SELECT t.name {join} FOR UPDATE"), false),
        (format!("SELECT owner_secret(t.name) {join}"), false),
        (format!("SELECT t.name::my_domain {join}"), false),
        // Key extraction rejects a subquery.
        (format!("SELECT (SELECT 1) {join}"), false),
    ] {
        let parsed = parse(Postgres, &sql).unwrap();
        assert_eq!(parsed.plain(), plain, "{sql}");
        // A join is never a plain read, with or without the lock.
        assert!(!parsed.plain_read(), "{sql}");
    }
    let locked = parse(Postgres, &format!("SELECT t.name {join} FOR UPDATE")).unwrap();
    assert!(!locked.opaque_call());
}

#[test]
fn relations_of_a_join_need_names_that_differ_in_more_than_letter_case() {
    // The relations of a FROM clause, and whether their visible names collide.
    let cases = [
        ("items i JOIN kinds i ON true", true),
        ("items i JOIN kinds I ON true", true),
        ("items I JOIN kinds i ON true", true),
        ("items i LEFT JOIN kinds I ON true", true),
        // Without an alias the table name is visible.
        ("items JOIN kinds ITEMS ON true", true),
        ("items KINDS JOIN kinds ON true", true),
        ("items JOIN Items ON true", true),
        // Two joined relations.
        ("items i JOIN kinds k ON true JOIN colors K ON true", true),
        ("items i JOIN kinds K ON true JOIN colors k ON true", true),
        ("items i JOIN kinds k ON true JOIN colors I ON true", true),
        // The last component of a qualified table is visible, its path too.
        ("lab.colors JOIN kinds COLORS ON true", true),
        ("kinds COLORS JOIN lab.colors ON true", true),
        ("lab.colors JOIN old.Colors ON true", true),
        ("lab.colors JOIN LAB.COLORS ON true", true),
        // Different names.
        ("items i JOIN kinds k ON true", false),
        ("items i JOIN kinds K ON true JOIN colors C ON true", false),
        ("items i JOIN items p ON true", false),
        ("items i JOIN kinds ITEMS ON true", false),
        ("lab.colors c JOIN kinds COLORS ON true", false),
        // Only whole paths of the same length are compared.
        ("lab.colors JOIN lab.kinds ON true", false),
        ("lab.colors JOIN kinds LAB ON true", false),
    ];
    let mut wrong = Vec::new();
    for dialect in [Postgres, Sqlite] {
        for (from, collides) in cases {
            let parsed = parse(dialect, &format!("SELECT 1 FROM {from}"));
            let want = if collides { Some(UnsupportedSql) } else { None };
            if parsed.err() != want {
                wrong.push((dialect, from));
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[test]
fn postgres_join_names_stay_within_the_identifier_bound() {
    let long = "a".repeat(63);
    let short = "a".repeat(62);
    // The relations of a FROM clause, and whether PostgreSQL could read one
    // of their names as another name.
    let cases = [
        // Aliases that are equal in their first 63 bytes.
        (format!("items {long}x JOIN kinds {long}y ON true"), true),
        // One name is too long, in every place a name can have.
        (format!("items {long}x JOIN kinds k ON true"), true),
        (format!("items i JOIN kinds {long}x ON true"), true),
        (format!("{long}x i JOIN kinds k ON true"), true),
        (format!("items i JOIN {long}x k ON true"), true),
        (format!("items i JOIN {long}x ON true"), true),
        (format!("items i JOIN {long}x.kinds k ON true"), true),
        (format!("items i JOIN lab.{long}x k ON true"), true),
        (
            format!("items i JOIN kinds k ON true JOIN {long}x c ON true"),
            true,
        ),
        // Outside ASCII, also below 63 characters.
        ("items \u{e9} JOIN kinds \u{c9} ON true".into(), true),
        ("items i JOIN kind\u{e9} k ON true".into(), true),
        ("item\u{e9} i JOIN kinds k ON true".into(), true),
        // Exactly 63 bytes.
        (format!("items {short}x JOIN kinds {short}y ON true"), false),
        (format!("{long} i JOIN lab.{long} k ON true"), false),
        // Without a join nothing changes.
        (format!("items {long}x"), false),
        (format!("{long}x"), false),
        ("item\u{e9} i".into(), false),
    ];
    let mut wrong = Vec::new();
    for (from, outside) in &cases {
        let text = format!("SELECT 1 FROM {from}");
        let want = if *outside { Some(UnsupportedSql) } else { None };
        if parse(Postgres, &text).err() != want {
            wrong.push(("Postgres", from));
        }
        // SQLite does not cut a name.
        if parse(Sqlite, &text).is_err() {
            wrong.push(("Sqlite", from));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
    // Both dialects still refuse one long name used twice.
    for dialect in [Postgres, Sqlite] {
        let text = format!("SELECT 1 FROM items {long}x JOIN kinds {long}X ON true");
        assert_eq!(parse(dialect, &text).err(), Some(UnsupportedSql));
    }
}
