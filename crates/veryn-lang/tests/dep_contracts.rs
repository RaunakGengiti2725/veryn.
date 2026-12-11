//! Dependency contract tests (IMPLEMENTATION_PLAN.md §9.1; U7, and the Postgres `$n`
//! part of U9).
//!
//! Each test pins one upstream API or behavior that later milestones rely on, so an
//! upgrade of the pinned `oxc_*` or `sqlparser` versions fails here first. Test names
//! starting with `sql_` are selected by later milestones (`--test dep_contracts sql_`).

use oxc_allocator::Allocator;
use oxc_parser::Parser;
use oxc_semantic::{SemanticBuilder, SymbolFlags};
use oxc_span::SourceType;
use sqlparser::ast::{BinaryOperator, Expr, Statement, Value};
use sqlparser::dialect::PostgreSqlDialect;
use sqlparser::parser::Parser as SqlParser;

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
