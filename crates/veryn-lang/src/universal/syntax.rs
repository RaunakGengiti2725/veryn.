//! CST adapters. Only identifier-like nodes may contribute names.
use super::Grammar;
use tree_sitter::Node;

pub(super) fn text<'a>(n: Node<'_>, s: &'a str) -> &'a str {
    s.get(n.byte_range()).unwrap_or_default()
}

// Return only the two directive tokens. Nested conditionals still need pairing.
pub(super) fn include_guard<'a>(root: Node<'a>, s: &str) -> Option<[Node<'a>; 2]> {
    let mut cursor = root.walk();
    let mut items = root
        .named_children(&mut cursor)
        .filter(|n| n.kind() != "comment");
    let guard = items.next()?;
    if items.next().is_some() || guard.kind() != "preproc_ifdef" {
        return None;
    }
    let open = guard.child(0)?;
    let close = guard.child(guard.child_count().checked_sub(1)?)?;
    if open.kind() != "#ifndef"
        || close.kind() != "#endif"
        || close.is_missing()
        || guard.child_by_field_name("alternative").is_some()
    {
        return None;
    }
    let name = guard.child_by_field_name("name")?;
    let mut next = name.next_named_sibling()?;
    while next.kind() == "comment" {
        next = next.next_named_sibling()?;
    }
    (next.kind() == "preproc_def"
        && next.child_by_field_name("value").is_none()
        && text(next.child_by_field_name("name")?, s) == text(name, s))
    .then_some([open, close])
}

pub(super) fn macro_value_has_identifier(value: &str) -> bool {
    let bytes = value.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'/' if bytes.get(i + 1) == Some(&b'/') => {
                i += 2;
                while i < bytes.len() && bytes[i] != b'\n' {
                    i += 1;
                }
            }
            b'/' if bytes.get(i + 1) == Some(&b'*') => {
                i += 2;
                while i < bytes.len() && !bytes[i..].starts_with(b"*/") {
                    i += 1;
                }
                i += 2;
            }
            quote @ (b'"' | b'\'') => {
                i += 1;
                while i < bytes.len() {
                    let c = bytes[i];
                    i += 1;
                    if c == quote {
                        break;
                    }
                    if c == b'\\' {
                        i += 1;
                    }
                }
            }
            c if c.is_ascii_digit()
                || (c == b'.' && bytes.get(i + 1).is_some_and(u8::is_ascii_digit)) =>
            {
                // A preprocessing number absorbs suffixes and signed exponents.
                i += 1;
                while let Some(&b) = bytes.get(i) {
                    if b.is_ascii_alphanumeric()
                        || matches!(b, b'_' | b'.')
                        || (matches!(b, b'+' | b'-')
                            && matches!(bytes[i - 1], b'e' | b'E' | b'p' | b'P'))
                    {
                        i += 1;
                    } else {
                        break;
                    }
                }
            }
            b'a'..=b'z' | b'A'..=b'Z' | b'_' => return true,
            _ => i += 1,
        }
    }
    false
}

fn first(n: Node<'_>) -> Option<Node<'_>> {
    let mut cursor = n.walk();
    n.named_children(&mut cursor).find(|c| !c.is_extra())
}
fn last(n: Node<'_>) -> Option<Node<'_>> {
    n.named_child(n.named_child_count().checked_sub(1)? as u32)
}
fn identifier(n: Node<'_>) -> bool {
    !n.has_error()
        && !n.is_missing()
        && n.end_byte() > n.start_byte()
        && matches!(
            n.kind(),
            "identifier"
                | "simple_identifier"
                | "property_identifier"
                | "private_property_identifier"
                | "field_identifier"
                | "type_identifier"
                | "name"
                | "word"
                | "constant"
                | "alias"
                | "this"
                | "self"
                | "operator"
                | "operator_name"
        )
}

pub(super) fn elixir_head(n: Node<'_>) -> Option<Node<'_>> {
    let mut cursor = n.walk();
    let args = n
        .named_children(&mut cursor)
        .find(|c| c.kind() == "arguments")?;
    let head = first(args)?;
    if head.kind() == "binary_operator" {
        head.child_by_field_name("left")
    } else {
        Some(head)
    }
}

fn bodyless(g: Grammar, n: Node<'_>) -> bool {
    use Grammar::*;
    match (g, n.kind()) {
        (Java | Csharp | Php | Go, "method_declaration")
        | (
            Csharp,
            "local_function_statement" | "constructor_declaration" | "destructor_declaration",
        )
        | (Go, "function_declaration") => n.child_by_field_name("body").is_none(),
        (Cpp, "function_definition") => last(n)
            .is_some_and(|c| matches!(c.kind(), "default_method_clause" | "delete_method_clause")),
        (Scala, "function_declaration") => true,
        (Kotlin, "function_declaration") => {
            let mut cursor = n.walk();
            !n.named_children(&mut cursor)
                .any(|c| c.kind() == "function_body")
        }
        _ => false,
    }
}

pub(super) enum Role<'a> {
    Definition(Option<Node<'a>>),
    Call(Node<'a>),
    Unsupported,
    Ambiguous,
    Other,
}

pub(super) fn conditional_attribute(n: Node<'_>, s: &str) -> bool {
    matches!(n.kind(), "attribute_item" | "inner_attribute_item")
        && first(n).and_then(first).is_some_and(|path| {
            let name = match path.kind() {
                "identifier" => Some(path),
                "scoped_identifier" => path.child_by_field_name("name"),
                _ => None,
            };
            name.is_some_and(|name| {
                let raw = text(name, s);
                matches!(raw.strip_prefix("r#").unwrap_or(raw), "cfg" | "cfg_attr")
            })
        })
}

pub(super) fn go_file_constraint(path: &str) -> bool {
    const GOOS: &[&str] = &[
        "aix",
        "android",
        "darwin",
        "dragonfly",
        "freebsd",
        "hurd",
        "illumos",
        "ios",
        "js",
        "linux",
        "nacl",
        "netbsd",
        "openbsd",
        "plan9",
        "solaris",
        "wasip1",
        "windows",
        "zos",
    ];
    const GOARCH: &[&str] = &[
        "386",
        "amd64",
        "amd64p32",
        "arm",
        "armbe",
        "arm64",
        "arm64be",
        "loong64",
        "mips",
        "mipsle",
        "mips64",
        "mips64le",
        "mips64p32",
        "mips64p32le",
        "ppc",
        "ppc64",
        "ppc64le",
        "riscv",
        "riscv64",
        "s390",
        "s390x",
        "sparc",
        "sparc64",
        "wasm",
    ];

    let mut parts = path.rsplit('/');
    let file = parts.next().unwrap_or_default();
    // The Go tool ignores dot and underscore prefixes at every path level.
    if file.starts_with(['_', '.'])
        || file.ends_with("_test.go")
        || parts.any(|dir| dir == "testdata" || dir.starts_with(['_', '.']))
    {
        return true;
    }

    // go/build cuts at the first dot. Only underscore-prefixed tags count,
    // even after removing a trailing _test from a generated file's stem.
    let stem = file.split_once('.').map_or(file, |(stem, _)| stem);
    let stem = stem.strip_suffix("_test").unwrap_or(stem);
    stem.rsplit_once('_')
        .is_some_and(|(_, tag)| GOOS.contains(&tag) || GOARCH.contains(&tag))
}

pub(super) fn build_constraint(n: Node<'_>, s: &str) -> bool {
    let Some(comment) = text(n, s).strip_prefix("//") else {
        return false;
    };
    comment
        .strip_prefix("go:build")
        .or_else(|| comment.trim_start().strip_prefix("+build"))
        .is_some_and(|rest| rest.is_empty() || rest.starts_with(char::is_whitespace))
}

// Macro arguments are opaque token trees, not expression nodes. Scan each
// sibling list separately so delimiters cannot join unrelated tokens.
fn macro_has_call(n: Node<'_>) -> bool {
    let mut pending = vec![n];
    while let Some(tree) = pending.pop() {
        let mut possible_callee = false;
        for token in tree.children(&mut tree.walk()) {
            if token.is_extra() {
                continue;
            }
            if token.kind() == "token_tree" {
                if possible_callee && token.child(0).is_some_and(|open| open.kind() == "(") {
                    return true;
                }
                pending.push(token);
            }
            possible_callee = matches!(
                token.kind(),
                "identifier"
                    | "self"
                    | "super"
                    | "crate"
                    | ">"
                    | "token_tree"
                    | "integer_literal"
                    | "?"
            );
        }
    }
    false
}

pub(super) fn role<'a>(g: Grammar, n: Node<'a>, s: &str) -> Role<'a> {
    use Role::*;
    let kind = n.kind();
    let field = |key: &str| n.child_by_field_name(key);
    let name = field("name");
    match (g, kind) {
        (Grammar::Scala, "infix_expression") => {
            return match field("operator") {
                Some(op) if op.kind() == "identifier" => Call(op),
                Some(op) if op.kind() == "operator_identifier" => Other,
                _ => Ambiguous,
            };
        }
        (Grammar::Scala, "postfix_expression") | (Grammar::Kotlin, "infix_expression") => {
            // Comments are named extras. Ambiguous keeps nested calls visible.
            let mut cursor = n.walk();
            let mut parts = n.named_children(&mut cursor).filter(|c| !c.is_extra());
            let operands_after = usize::from(g == Grammar::Kotlin);
            return match parts.nth(1) {
                Some(op) if op.kind() == "identifier" && parts.count() == operands_after => {
                    Call(op)
                }
                _ => Ambiguous,
            };
        }
        (Grammar::Swift, "call_expression") => {
            let mut cursor = n.walk();
            if n.named_children(&mut cursor).any(|suffix| {
                suffix.kind() == "call_suffix"
                    && first(suffix).is_some_and(|args| {
                        args.kind() == "value_arguments"
                            && args.child(0).is_some_and(|open| open.kind() == "[")
                    })
            }) {
                return Other;
            }
        }
        (Grammar::Rust, "macro_invocation") if macro_has_call(n) => return Unsupported,
        _ => {}
    }
    if bodyless(g, n) {
        return Other;
    }
    // PHP's first-class callable syntax refers to a function. Argument
    // unpacking instead has an argument node containing variadic_unpacking.
    if g == Grammar::Php
        && field("arguments")
            .and_then(first)
            .is_some_and(|a| a.kind() == "variadic_placeholder")
    {
        return Other;
    }
    // The Go grammar cannot distinguish a generic conversion from a
    // single-argument instantiation call. Still visit its operand.
    if g == Grammar::Go
        && kind == "type_conversion_expression"
        && field("type").is_some_and(|t| t.kind() == "generic_type")
    {
        return Ambiguous;
    }
    if g == Grammar::Php && kind == "text" && !text(n, s).trim().is_empty() {
        return Unsupported;
    }
    // A command touching an error can be the recovered prefix of a broken
    // declaration. Do not report it as an independent command.
    if g == Grammar::Bash
        && kind == "command"
        && n.next_sibling()
            .is_some_and(|next| next.is_error() && next.start_byte() == n.end_byte())
    {
        return Other;
    }
    if kind == "call_expression" && field("function").is_some_and(|f| f.kind() == "import") {
        return Other;
    }
    // The trailing lambda is another argument of the inner invocation.
    if g == Grammar::Kotlin
        && kind == "call_expression"
        && first(n).is_some_and(|c| c.kind() == "call_expression")
        && last(n).is_some_and(|c| c.kind() == "annotated_lambda")
    {
        return Other;
    }

    if g == Grammar::Elixir && kind == "call" {
        // &Module.name/arity is a reference, even though the left node is a call.
        if let Some(div) = n.parent()
            && div.kind() == "binary_operator"
            && div.child_by_field_name("left") == Some(n)
            && div
                .child_by_field_name("operator")
                .is_some_and(|op| text(op, s) == "/")
            && div
                .parent()
                .is_some_and(|u| u.kind() == "unary_operator" && text(u, s).starts_with('&'))
        {
            return Other;
        }
        // A dot without parentheses, arguments or a do block reads a map or
        // struct field. Only a module receiver makes it a zero-arity call.
        if let Some(dot) = field("target").filter(|t| t.kind() == "dot")
            && let Some(receiver) = dot.child_by_field_name("left")
            && !matches!(receiver.kind(), "alias" | "atom" | "quoted_atom")
            && !(receiver.kind() == "identifier" && text(receiver, s) == "__MODULE__")
        {
            let mut cursor = n.walk();
            if !n
                .named_children(&mut cursor)
                .any(|c| matches!(c.kind(), "arguments" | "do_block"))
            {
                return Other;
            }
        }
        let Some(target) = field("target") else {
            return Other;
        };
        match text(target, s) {
            "def" | "defp" | "defmacro" | "defmacrop" | "defguard" | "defguardp" => {
                return Definition(
                    elixir_head(n)
                        .and_then(|h| h.child_by_field_name("target").or(Some(h)))
                        .filter(|h| identifier(*h)),
                );
            }
            "quote" => return Unsupported,
            "defmodule" | "defprotocol" | "defimpl" | "alias" | "import" | "require" | "use"
            | "if" | "unless" | "case" | "cond" | "for" | "with" | "try" | "receive" | "raise" => {
                return Other;
            }
            _ => return Call(target),
        }
    }
    if g == Grammar::Ruby
        && kind == "call"
        && field("receiver").is_none()
        && field("method")
            .is_some_and(|m| matches!(text(m, s), "require" | "require_relative" | "load"))
    {
        return Other;
    }
    match kind {
        "function_definition" if matches!(g, Grammar::C | Grammar::Cpp) => {
            let mut declarator = field("declarator");
            let mut callable = false;
            while let Some(d) = declarator {
                callable |= matches!(d.kind(), "function_declarator" | "operator_cast");
                if identifier(d) {
                    break;
                }
                declarator = d
                    .child_by_field_name("declarator")
                    .or_else(|| d.child_by_field_name("name"))
                    .or_else(|| first(d));
            }
            // A C parse of a C++ namespace can give its bare name a function body.
            if callable {
                Definition(declarator)
            } else {
                Ambiguous
            }
        }
        "declaration" if matches!(g, Grammar::C | Grammar::Cpp) && hides_expression(n) => Ambiguous,
        "local_function_declaration" if g == Grammar::Dart => {
            Definition(first(n).and_then(|sig| sig.child_by_field_name("name")))
        }
        "cascade_call_expression" => Call(field("property").unwrap_or(n)),
        "constructor_expression" => Call(field("constructed_type").unwrap_or(n)),
        "function_declaration" | "method_declaration" if g == Grammar::Dart => {
            let sig = field("signature").and_then(|sig| {
                if sig.kind() == "method_signature" {
                    first(sig)
                } else {
                    Some(sig)
                }
            });
            Definition(
                sig.and_then(|sig| sig.child_by_field_name("name"))
                    .filter(|t| identifier(*t)),
            )
        }
        "function_definition"
        | "function_declaration"
        | "function_item"
        | "method_declaration"
        | "constructor_declaration"
        | "destructor_declaration"
        | "method"
        | "singleton_method"
        | "method_definition"
        | "generator_function_declaration"
        | "generator_function"
        | "function_expression"
        | "local_function_statement"
        | "init_declaration"
        | "deinit_declaration" => Definition(name.and_then(|a| terminal(a).0)),
        "block" | "do_block"
            if g == Grammar::Ruby && n.parent().is_some_and(|p| p.kind() == "call") =>
        {
            Definition(None)
        }
        "lambda"
        | "lambda_literal"
        | "lambda_expression"
        | "arrow_function"
        | "anonymous_function"
        | "anonymous_method_expression"
        | "closure_expression"
        | "func_literal" => Definition(None),
        "call" if g == Grammar::Ruby => Call(field("method").unwrap_or(n)),
        "method_invocation"
        | "function_call"
        | "member_call_expression"
        | "nullsafe_member_call_expression"
        | "scoped_call_expression"
        | "command" => Call(name.unwrap_or(n)),
        "call_expression" | "call" | "function_call_expression" | "invocation_expression" => {
            Call(field("function").or_else(|| first(n)).unwrap_or(n))
        }
        "new_expression" => Call(field("constructor").or_else(|| field("type")).unwrap_or(n)),
        "object_creation_expression" => Call(field("type").or_else(|| first(n)).unwrap_or(n)),
        _ => Other,
    }
}

/// In a block, `a * b(c);` and `checks[kind](user, doc);` parse as
/// declarations when the leading name could be a type, but they are
/// expressions when it names a variable. Only a primitive type settles it.
fn hides_expression(n: Node<'_>) -> bool {
    let block =
        std::iter::successors(n.parent(), |p| p.parent()).any(|p| p.kind() == "compound_statement");
    let primitive = n
        .child_by_field_name("type")
        .is_some_and(|t| matches!(t.kind(), "primitive_type" | "sized_type_specifier"));
    let mut cursor = n.walk();
    block
        && !primitive
        && n.children_by_field_name("declarator", &mut cursor)
            .any(|d| {
                std::iter::successors(Some(d), |d| {
                    matches!(
                        d.kind(),
                        "init_declarator"
                            | "pointer_declarator"
                            | "reference_declarator"
                            | "array_declarator"
                            | "parenthesized_declarator"
                            | "function_declarator"
                            | "attributed_declarator"
                    )
                    .then(|| d.child_by_field_name("declarator").or_else(|| first(*d)))
                    .flatten()
                })
                .any(|d| matches!(d.kind(), "function_declarator" | "parenthesized_declarator"))
            })
}

/// Unwrap only syntax that preserves the target. A subscript or the result
/// of another call cannot be named by descending into its children.
fn terminal(mut n: Node<'_>) -> (Option<Node<'_>>, Option<Node<'_>>) {
    let mut receiver = None;
    loop {
        if identifier(n) {
            return (Some(n), receiver);
        }
        let field = |key: &str| n.child_by_field_name(key);
        let next = match n.kind() {
            "member_expression"
            | "null_aware_member_expression"
            | "conditional_access_expression"
            | "attribute"
            | "selector_expression"
            | "field_expression"
            | "member_access_expression"
            | "dot_index_expression"
            | "method_index_expression"
            | "navigation_expression"
            | "dot"
            | "scoped_identifier"
            | "qualified_identifier"
            | "qualified_name" => {
                receiver = first(n);
                match n.kind() {
                    "dot" => field("right"),
                    "qualified_name"
                    | "navigation_expression"
                    | "conditional_access_expression" => last(n),
                    _ => field("property")
                        .or_else(|| field("attribute"))
                        .or_else(|| field("field"))
                        .or_else(|| field("method"))
                        .or_else(|| field("name")),
                }
            }
            "member_binding_expression" => field("name"),
            "navigation_suffix" => field("suffix"),
            "dependent_name"
            | "type"
            | "user_type"
            | "generic_type"
            | "command_name"
            | "parenthesized_expression"
            | "generic_function"
            | "generic_name"
            | "template_function"
            | "template_method"
            | "non_null_expression" => first(n),
            _ => None,
        };
        let Some(next) = next else {
            return (None, receiver);
        };
        n = next;
    }
}

// C++ qualified identifiers associate to the right. Retain the whole
// namespace prefix only if every separator is exactly a scope operator.
fn cpp_scope<'s>(mut node: Node<'_>, s: &'s str) -> Option<&'s str> {
    let start = node.start_byte();
    while node.kind() == "qualified_identifier" {
        let scope = node.child_by_field_name("scope")?;
        let name = node.child_by_field_name("name")?;
        if scope.kind() != "namespace_identifier"
            || scope.start_byte() != node.start_byte()
            || s.get(scope.end_byte()..name.start_byte())? != "::"
        {
            return None;
        }
        node = name;
    }
    s.get(start..node.start_byte().checked_sub(2)?)
}

pub(super) fn target<'a, 's>(
    call: Node<'a>,
    callee: Node<'a>,
    s: &'s str,
) -> (Option<Node<'a>>, Option<&'s str>) {
    let (name, receiver) = terminal(callee);
    if callee.kind() == "qualified_identifier" {
        return (name, cpp_scope(callee, s));
    }
    let receiver = receiver.or_else(|| {
        if matches!(call.kind(), "infix_expression" | "postfix_expression") {
            let mut cursor = call.walk();
            return call.named_children(&mut cursor).find(|c| !c.is_extra());
        }
        ["object", "receiver", "scope"]
            .iter()
            .find_map(|k| call.child_by_field_name(k))
    });
    (
        name,
        receiver.filter(|n| simple_receiver(*n)).map(|q| text(q, s)),
    )
}

// Accept dotted identifier paths only when every component is static.
// Do not include comments, argument text, indexing or interpolated names.
fn simple_receiver(mut n: Node<'_>) -> bool {
    loop {
        if identifier(n) {
            return true;
        }
        if n.kind() == "variable_name" {
            return first(n).is_some_and(identifier);
        }
        if !matches!(
            n.kind(),
            "member_expression"
                | "attribute"
                | "selector_expression"
                | "field_expression"
                | "dot_index_expression"
                | "member_access_expression"
                | "scoped_identifier"
                | "qualified_identifier"
        ) || n.named_child_count() != 2
            || !last(n).is_some_and(identifier)
        {
            return false;
        }
        let Some(base) = first(n) else { return false };
        n = base;
    }
}

/// These constructs may denote calls, but the grammar cannot establish that.
pub(super) fn ambiguous_target<'a, 's>(
    g: Grammar,
    n: Node<'a>,
    s: &'s str,
) -> Option<(Node<'a>, Option<&'s str>)> {
    match (g, n.kind()) {
        (Grammar::Kotlin, "binary_expression") => {
            let inner = n.child_by_field_name("left")?;
            if inner.kind() != "binary_expression"
                || n.child_by_field_name("operator")?.kind() != ">"
                || inner.child_by_field_name("operator")?.kind() != "<"
                || n.child_by_field_name("right")?.kind() != "parenthesized_expression"
                || inner.child_by_field_name("right")?.kind() != "identifier"
            {
                return None;
            }
            let left = inner.child_by_field_name("left")?;
            if !matches!(left.kind(), "identifier" | "navigation_expression") {
                return None;
            }
            let (token, qualifier) = target(n, left, s);
            Some((token?, qualifier))
        }
        (Grammar::Go, "type_conversion_expression") => {
            let ty = n.child_by_field_name("type")?;
            if ty.kind() != "generic_type" {
                return None;
            }
            let base = ty.child_by_field_name("type")?;
            match base.kind() {
                "type_identifier" if identifier(base) => Some((base, None)),
                "qualified_type" => {
                    let name = base.child_by_field_name("name")?;
                    let package = base.child_by_field_name("package")?;
                    (identifier(name) && !package.has_error())
                        .then(|| (name, Some(text(package, s))))
                }
                _ => None,
            }
        }
        _ => None,
    }
}
