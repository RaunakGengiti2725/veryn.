//! Dependency contracts for TypeScript parsing and SQL placeholder identities and spans.
//!
//! Each test pins one upstream API or behavior that later milestones rely on, so an
//! upgrade of the pinned `oxc_*` or `sqlparser` versions fails here first. Test names
//! starting with `sql_` are selected by later milestones (`--test dep_contracts sql_`).

use oxc_allocator::Allocator;
use oxc_parser::Parser;
use oxc_semantic::{SemanticBuilder, SymbolFlags};
use oxc_span::SourceType;
use sqlparser::ast::{BinaryOperator, Expr, Statement, Value};
use sqlparser::dialect::{Dialect, PostgreSqlDialect, SQLiteDialect};
use sqlparser::parser::Parser as SqlParser;
use sqlparser::tokenizer::{Span, Token, Tokenizer};

fn ts_source_type() -> SourceType {
    SourceType::from_path("contract.ts").expect("`.ts` is a known extension")
}

#[test]
fn oxc_source_type_rejects_unknown_extension() {
    assert!(SourceType::from_path("contract.unknown").is_err());
}

#[test]
fn oxc_parses_simple_const_without_diagnostics() {
    let allocator = Allocator::default();
    let ret = Parser::new(&allocator, "const a = 1;", ts_source_type()).parse();
    assert!(!ret.fatal_error, "unexpected fatal error");
    assert!(
        ret.diagnostics.is_empty(),
        "unexpected diagnostics: {:?}",
        ret.diagnostics
    );
    assert_eq!(ret.program.body.len(), 1);
}

#[test]
fn oxc_reports_diagnostics_for_invalid_syntax() {
    let allocator = Allocator::default();
    let ret = Parser::new(&allocator, "const = ;", ts_source_type()).parse();
    assert!(!ret.diagnostics.is_empty(), "expected syntax diagnostics");
    assert!(ret.diagnostics.has_errors());
}

#[test]
fn oxc_semantic_resolves_import_reference_to_import_symbol() {
    let allocator = Allocator::default();
    let source = "import { requireAdmin } from \"./auth\";\nrequireAdmin();\n";
    let ret = Parser::new(&allocator, source, ts_source_type()).parse();
    assert!(!ret.fatal_error && ret.diagnostics.is_empty());

    let built = SemanticBuilder::new().build(&ret.program);
    assert!(
        built.diagnostics.is_empty(),
        "unexpected semantic diagnostics: {:?}",
        built.diagnostics
    );
    let scoping = built.semantic.scoping();

    let symbol = scoping
        .get_root_binding("requireAdmin".into())
        .expect("import creates a root binding");
    assert_eq!(scoping.symbol_name(symbol), "requireAdmin");
    assert!(scoping.symbol_flags(symbol).contains(SymbolFlags::Import));

    let references = scoping.get_resolved_reference_ids(symbol);
    assert_eq!(references.len(), 1, "the call site resolves to the import");
    let reference = scoping.get_reference(references[0]);
    assert_eq!(reference.symbol_id(), Some(symbol));
    assert!(reference.is_read());
}

#[test]
fn oxc_module_record_marks_type_only_imports() {
    let allocator = Allocator::default();
    let source =
        "import type { Policy } from \"./types\";\nimport { requireAdmin } from \"./auth\";\n";
    let ret = Parser::new(&allocator, source, ts_source_type()).parse();
    assert!(!ret.fatal_error && ret.diagnostics.is_empty());

    let entries: Vec<(&str, &str, bool)> = ret
        .module_record
        .import_entries
        .iter()
        .map(|entry| {
            (
                entry.local_name.name.as_str(),
                entry.module_request.name.as_str(),
                entry.is_type,
            )
        })
        .collect();
    assert_eq!(
        entries,
        vec![
            ("Policy", "./types", true),
            ("requireAdmin", "./auth", false)
        ]
    );
}

#[test]
fn sql_postgres_update_keeps_placeholder_identity() {
    let statements =
        SqlParser::parse_sql(&PostgreSqlDialect {}, "UPDATE t SET a = $1 WHERE id = $2")
            .expect("valid Postgres UPDATE parses");
    assert_eq!(statements.len(), 1);

    let Statement::Update(update) = &statements[0] else {
        panic!("expected Statement::Update, got {:?}", statements[0]);
    };

    assert_eq!(update.assignments.len(), 1);
    assert!(
        matches!(&update.assignments[0].value,
            Expr::Value(v) if v.value == Value::Placeholder("$1".to_string())),
        "assignment keeps `$1`: {:?}",
        update.assignments[0].value
    );

    let Some(Expr::BinaryOp { left, op, right }) = &update.selection else {
        panic!("expected a binary WHERE, got {:?}", update.selection);
    };
    assert_eq!(*op, BinaryOperator::Eq);
    assert!(
        matches!(left.as_ref(), Expr::Identifier(ident) if ident.value == "id"),
        "left side is the key column: {left:?}"
    );
    let Expr::Value(value) = right.as_ref() else {
        panic!("expected a placeholder on the right, got {right:?}");
    };
    assert_eq!(value.value, Value::Placeholder("$2".to_string()));
}

#[test]
fn sql_postgres_rejects_incomplete_update() {
    assert!(SqlParser::parse_sql(&PostgreSqlDialect {}, "UPDATE").is_err());
}

// Each marker occupies one line. Columns count Unicode scalars, end exclusive.
type Marker<'a> = (&'a str, u64, u64, u64);

fn marker(text: &str, span: Span) -> Marker<'_> {
    assert_eq!(span.start.line, span.end.line);
    (text, span.start.line, span.start.column, span.end.column)
}

fn expression_markers<'a>(expr: &'a Expr, reversed_key: bool, out: &mut Vec<Marker<'a>>) {
    match expr {
        Expr::Value(value) => {
            if let Value::Placeholder(text) = &value.value {
                out.push(marker(text, value.span));
            }
        }
        Expr::BinaryOp {
            left,
            op: BinaryOperator::And,
            right,
        } => {
            expression_markers(left, reversed_key, out);
            expression_markers(right, reversed_key, out);
        }
        Expr::BinaryOp {
            left,
            op: BinaryOperator::Eq,
            right,
        } => {
            // Only the DELETE fixtures put the id marker on the left.
            let operand = match (left.as_ref(), right.as_ref()) {
                (Expr::Identifier(col), value @ Expr::Value(_))
                    if !reversed_key || col.value != "id" =>
                {
                    value
                }
                (value @ Expr::Value(_), Expr::Identifier(col))
                    if reversed_key && col.value == "id" =>
                {
                    value
                }
                _ => panic!("unexpected equality operands: {expr:?}"),
            };
            expression_markers(operand, reversed_key, out);
        }
        _ => panic!("unexpected test expression: {expr:?}"),
    }
}

fn assert_markers(dialect: &dyn Dialect, sql: &str, expected: &[Marker<'_>]) {
    let tokens = Tokenizer::new(dialect, sql)
        .tokenize_with_location()
        .expect("valid tokens");
    let lexical: Vec<_> = tokens
        .iter()
        .filter_map(|token| match &token.token {
            Token::Placeholder(text) => Some(marker(text, token.span)),
            _ => None,
        })
        .collect();
    assert_eq!(lexical, expected, "tokenizer for {sql}");

    let statements = SqlParser::parse_sql(dialect, sql).expect("valid statement");
    let mut ast = Vec::new();
    let (selection, reversed_key) = match statements.as_slice() {
        [Statement::Update(update)] => {
            for assignment in &update.assignments {
                expression_markers(&assignment.value, false, &mut ast);
            }
            (&update.selection, false)
        }
        [Statement::Delete(delete)] => (&delete.selection, true),
        _ => panic!("expected one UPDATE or DELETE for {sql}"),
    };
    expression_markers(
        selection.as_ref().expect("WHERE clause"),
        reversed_key,
        &mut ast,
    );
    // These fixtures walk left to right, so a misplaced span must also fail.
    assert_eq!(ast, expected, "AST for {sql}");
    assert!(
        ast.windows(2)
            .all(|pair| (pair[0].1, pair[0].2) < (pair[1].1, pair[1].2))
    );
}

#[test]
fn sql_postgres_update_preserves_repeated_and_out_of_order_indices() {
    assert_markers(
        &PostgreSqlDialect {},
        "UPDATE t SET a = $2 WHERE id = $1 AND b = $1",
        &[("$2", 1, 18, 20), ("$1", 1, 32, 34), ("$1", 1, 43, 45)],
    );
}

#[test]
fn sql_postgres_delete_preserves_left_hand_placeholder() {
    assert_markers(
        &PostgreSqlDialect {},
        "DELETE FROM t WHERE b = $2 AND $1 = id",
        &[("$2", 1, 25, 27), ("$1", 1, 32, 34)],
    );
}

#[test]
fn sql_sqlite_update_counts_set_before_where_and_skips_quoted_and_commented_marks() {
    let sql = "UPDATE t SET a = ?, b = 'é🦊?' /* ? */ , c = ? -- ?\nWHERE x = ? AND id = ?";
    // The second marker starts at byte column 49 but scalar column 45.
    assert_markers(
        &SQLiteDialect {},
        sql,
        &[
            ("?", 1, 18, 19),
            ("?", 1, 45, 46),
            ("?", 2, 11, 12),
            ("?", 2, 22, 23),
        ],
    );
}

#[test]
fn sql_sqlite_delete_ignores_quoted_identifier_and_preserves_reversed_equality() {
    assert_markers(
        &SQLiteDialect {},
        "DELETE FROM t WHERE \"?\" = ? /* ? */\nAND ? = id",
        &[("?", 1, 27, 28), ("?", 2, 5, 6)],
    );
}

#[test]
fn sql_sqlite_rejects_missing_equality_operand() {
    assert!(SqlParser::parse_sql(&SQLiteDialect {}, "DELETE FROM t WHERE id =").is_err());
}

// Both forms parse. Neither is supported by the bare-question-mark binding model.
#[test]
fn sql_sqlite_preserves_numbered_placeholders() {
    assert_markers(
        &SQLiteDialect {},
        "UPDATE t SET a = ?2 WHERE id = ?1",
        &[("?2", 1, 18, 20), ("?1", 1, 32, 34)],
    );
}

#[test]
fn sql_sqlite_preserves_mixed_placeholders() {
    assert_markers(
        &SQLiteDialect {},
        "UPDATE t SET a = $1 WHERE id = ?",
        &[("$1", 1, 18, 20), ("?", 1, 32, 33)],
    );
}

#[test]
fn sql_contract_placeholder_offsets() {
    use veryn_lang::sql::pyformat::{MarkerOffset, normalize};

    let placeholders = |dialect: &dyn Dialect, text: &str| -> Vec<String> {
        Tokenizer::new(dialect, text)
            .tokenize()
            .expect("placeholder text tokenizes")
            .into_iter()
            .filter_map(|t| match t {
                Token::Placeholder(p) => Some(p),
                _ => None,
            })
            .collect()
    };

    // psycopg `%s`: the k-th marker becomes `$k`, `%%` becomes `%`, and the
    // offset map records both byte ranges of every marker.
    let original = "UPDATE t SET n = n %% 7, a = %s WHERE id = %s";
    let n = normalize(original).expect("plain %s text normalizes");
    assert_eq!(n.text, "UPDATE t SET n = n % 7, a = $1 WHERE id = $2");
    assert_eq!(
        n.markers,
        [
            MarkerOffset {
                original: 29..31,
                normalized: 28..30
            },
            MarkerOffset {
                original: 43..45,
                normalized: 42..44
            },
        ]
    );
    for (k, m) in n.markers.iter().enumerate() {
        assert_eq!(&original[m.original.clone()], "%s");
        assert_eq!(&n.text[m.normalized.clone()], format!("${}", k + 1));
    }
    assert_eq!(placeholders(&PostgreSqlDialect {}, &n.text), ["$1", "$2"]);

    // The other styles are single placeholder tokens in the pinned tokenizer.
    assert_eq!(
        placeholders(&PostgreSqlDialect {}, "UPDATE t SET a = $2 WHERE id = $1"),
        ["$2", "$1"]
    );
    assert_eq!(
        placeholders(&SQLiteDialect {}, "UPDATE t SET a = ? WHERE id = ?"),
        ["?", "?"]
    );
    // `:name` is assembled by the parser from a colon and a word, so the
    // tokenizer reports no placeholder token for it.
    assert!(placeholders(&SQLiteDialect {}, "UPDATE t SET a = :name WHERE id = :id").is_empty());
    // `%(name)s` is not a placeholder token, so it can never be bound by
    // the tokenizer; it stays an unsupported marker.
    assert!(
        placeholders(
            &PostgreSqlDialect {},
            "UPDATE t SET a = 1 WHERE id = %(id)s"
        )
        .is_empty()
    );
}
