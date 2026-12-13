//! Statements whose parse hides or invents a call.
//!
//! In a C or C++ block, `a * b(c);` and `checks[kind](user, doc);` parse as
//! declarations when the leading name could be a type, but they are
//! expressions with a call when it names a variable. Such a declaration is
//! reported as ambiguous, so the file is never complete without the call.
//! In Elixir, `doc.size` without parentheses reads a field; it is not a call.
use veryn_core::{evidence::UnknownCause, id::RepoPath};
use veryn_lang::{
    shared,
    universal::{Grammar, Grammar::*, index},
};

const UC: UnknownCause = UnknownCause::UnsupportedConstruct;
const TABLE: &str = "const CheckTable &checks, int kind, User user, Doc doc";
const POINTER: &str = "const check_fn *checks, int kind, User user, Doc doc";

/// (name, qualifier, owner symbol, line, column, dynamic)
type Site = (
    Option<&'static str>,
    Option<&'static str>,
    &'static str,
    usize,
    usize,
    bool,
);

/// C++ function `run`: the probed statement on line 2, `publish(doc);` on line 3.
fn cpp(params: &str, statement: &str) -> String {
    format!("void run({params}) {{\n    {statement}\n    publish(doc);\n}}\n")
}

/// C function `run`: the probed statement on line 2, `return publish(doc);` on line 3.
fn c(params: &str, statement: &str) -> String {
    format!("int run({params}) {{\n    {statement}\n    return publish(doc);\n}}\n")
}

/// Elixir function `run` whose whole body, on line 2, is the probed expression.
fn ex(expression: &str) -> String {
    format!("def run(doc) do\n  {expression}\nend\n")
}

/// The same function inside `defmodule M`, so the expression is on line 3.
fn module(expression: &str) -> String {
    format!("defmodule M do\n  def run(doc) do\n    {expression}\n  end\nend\n")
}

fn named(name: &'static str, line: usize, column: usize) -> Site {
    (Some(name), None, "run", line, column, false)
}

fn dynamic(line: usize, column: usize) -> Site {
    (None, None, "run", line, column, true)
}

fn publish_cpp() -> Site {
    named("publish", 3, 5)
}

fn publish_c() -> Site {
    named("publish", 3, 12)
}

/// Checks one file through `index` and through `map_batch`, which must agree.
fn check(
    g: Grammar,
    source: &str,
    complete: bool,
    diagnostics: &[(UnknownCause, usize, usize)],
    calls: &[Site],
) {
    let path = RepoPath::new("a").unwrap();
    let indexed = index(g, &path, source.as_bytes()).unwrap();
    let mapped = shared::map_batch(&[(g, &path, source.as_bytes())])
        .pop()
        .unwrap()
        .unwrap();
    assert_eq!(
        mapped.index, indexed,
        "index and map_batch differ: {g:?} {source}"
    );
    let found: Vec<_> = indexed
        .diagnostics
        .iter()
        .map(|d| (d.cause, d.location.line, d.location.column))
        .collect();
    assert_eq!(found, diagnostics, "diagnostics: {g:?} {source}");
    let found: Vec<_> = indexed
        .calls
        .iter()
        .map(|call| {
            (
                call.name.as_deref(),
                call.qualifier.as_deref(),
                call.key.function().qualified_symbol(),
                call.location.line,
                call.location.column,
                call.name.is_none(),
            )
        })
        .collect();
    assert_eq!(found, calls, "calls: {g:?} {source}");
    assert_eq!(indexed.complete, complete, "complete: {g:?} {source}");
}

#[test]
fn ambiguity_cpp_declaration_rows() {
    for source in [
        cpp(TABLE, "checks[kind](user, doc);"),
        cpp(POINTER, "checks[kind](user, doc);"),
        cpp("int a, int c", "a * b(c);"),
    ] {
        check(Cpp, &source, false, &[(UC, 2, 5)], &[publish_cpp()]);
    }
}

#[test]
fn ambiguity_c_declaration_rows() {
    check(
        C,
        &c("int a, int c", "a * b(c);"),
        false,
        &[(UC, 2, 5)],
        &[publish_c()],
    );
}

#[test]
fn ambiguity_declaration_controls() {
    // C parses the subscript call as an expression with a dynamic target.
    check(
        C,
        &c(POINTER, "checks[kind](user, doc);"),
        true,
        &[],
        &[dynamic(2, 5), publish_c()],
    );
    let factory = "make_check(kind)(user, doc);";
    let params = "int kind, User user, Doc doc";
    check(
        C,
        &c(params, factory),
        true,
        &[],
        &[dynamic(2, 5), named("make_check", 2, 5), publish_c()],
    );
    check(
        Cpp,
        &cpp(params, factory),
        true,
        &[],
        &[dynamic(2, 5), named("make_check", 2, 5), publish_cpp()],
    );
    check(
        Cpp,
        &cpp(TABLE, "(checks[kind])(user, doc);"),
        true,
        &[],
        &[dynamic(2, 5), publish_cpp()],
    );
    // A primitive type cannot begin an expression.
    check(C, &c("int c", "int (*fp)(int);"), true, &[], &[publish_c()]);
    check(
        C,
        &c("int c", "int (*fp)(int) = pick(c);"),
        true,
        &[],
        &[named("pick", 2, 22), publish_c()],
    );
    check(
        C,
        &c("int c", "int helper(int);"),
        true,
        &[],
        &[publish_c()],
    );
    // File scope and class bodies hold no expression statements.
    check(
        C,
        "a * b(c);\nint run(int c) {\n    return publish(doc);\n}\n",
        true,
        &[],
        &[publish_c()],
    );
    check(
        Cpp,
        "a * b(c);\nvoid run(int c) {\n    publish(doc);\n}\n",
        true,
        &[],
        &[publish_cpp()],
    );
    check(
        C,
        "struct S { T f(U); };\nint run(int c) {\n    return publish(doc);\n}\n",
        true,
        &[],
        &[publish_c()],
    );
    check(
        Cpp,
        "struct S { T f(U); };\nvoid run(int c) {\n    publish(doc);\n}\n",
        true,
        &[],
        &[publish_cpp()],
    );
    // Block-scope declarations without a function or parenthesized declarator.
    check(
        C,
        &c("int id", "const Document *doc = load(id);"),
        true,
        &[],
        &[named("load", 2, 27), publish_c()],
    );
    check(
        Cpp,
        &cpp("int id", "const Document *doc = load(id);"),
        true,
        &[],
        &[named("load", 2, 27), publish_cpp()],
    );
    check(
        C,
        &c("int id", "Document doc = load(id);"),
        true,
        &[],
        &[named("load", 2, 20), publish_c()],
    );
    check(
        Cpp,
        &cpp("int id", "Document doc = load(id);"),
        true,
        &[],
        &[named("load", 2, 20), publish_cpp()],
    );
    check(
        Cpp,
        &cpp("int c", "auto [x, y] = pair(c);"),
        true,
        &[],
        &[named("pair", 2, 19), publish_cpp()],
    );
}

#[test]
fn ambiguity_declaration_keeps_nested_calls() {
    check(
        Cpp,
        &cpp("int c", "T (*fp)(int) = pick(c);"),
        false,
        &[(UC, 2, 5)],
        &[named("pick", 2, 20), publish_cpp()],
    );
}

#[test]
fn ambiguity_elixir_field_reads() {
    check(Elixir, &ex("doc.size"), true, &[], &[]);
    check(Elixir, &ex("doc.user.require_publisher"), true, &[], &[]);
    // The receiver call stays visible; the field read on its result does not.
    check(
        Elixir,
        &ex("load(id).size"),
        true,
        &[],
        &[named("load", 2, 3)],
    );
    check(Elixir, &ex("@config.size"), true, &[], &[]);
    // Nesting in a module changes neither rule.
    check(Elixir, &module("doc.size"), true, &[], &[]);
    check(
        Elixir,
        &module("doc.user.require_publisher"),
        true,
        &[],
        &[],
    );
}

#[test]
fn ambiguity_elixir_call_controls() {
    let size = |qualifier, column| (Some("size"), qualifier, "run", 2, column, false);
    check(Elixir, &ex("Mod.size"), true, &[], &[size(Some("Mod"), 7)]);
    check(
        Elixir,
        &ex("Mod.Sub.size"),
        true,
        &[],
        &[size(Some("Mod.Sub"), 11)],
    );
    check(
        Elixir,
        &ex("doc.size()"),
        true,
        &[],
        &[size(Some("doc"), 7)],
    );
    check(
        Elixir,
        &ex("doc.size(1)"),
        true,
        &[],
        &[size(Some("doc"), 7)],
    );
    check(
        Elixir,
        &ex("doc.size 1"),
        true,
        &[],
        &[size(Some("doc"), 7)],
    );
    check(
        Elixir,
        &ex("__MODULE__.size"),
        true,
        &[],
        &[size(Some("__MODULE__"), 14)],
    );
    check(Elixir, &ex(":os.type"), true, &[], &[named("type", 2, 7)]);
    check(Elixir, &ex("doc[:size]"), true, &[], &[]);
    check(Elixir, &ex("&Mod.size/0"), true, &[], &[]);
    check(
        Elixir,
        &module("__MODULE__.size"),
        true,
        &[],
        &[(Some("size"), Some("__MODULE__"), "run", 3, 16, false)],
    );
}

/// Direct-initialization constructor calls are implicit calls that the
/// universal syntax model does not index, like operator overloading and
/// destructors. `Widget w(c);` also parses as a function declarator, so the
/// declaration rule reports it as ambiguous; `Widget v{c};` stays complete.
#[test]
fn limitation_cpp_constructor_declaration() {
    check(
        Cpp,
        "void run(int c) {\n    Widget w(c);\n    Widget v{c};\n    publish(doc);\n}\n",
        false,
        &[(UC, 2, 5)],
        &[named("publish", 4, 5)],
    );
    check(
        Cpp,
        &cpp("int c", "Widget v{c};"),
        true,
        &[],
        &[publish_cpp()],
    );
}
