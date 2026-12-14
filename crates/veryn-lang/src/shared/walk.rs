use super::{
    Adapter, Hook, Kind, Location, MAX_MAPPING_NODES, Operation, Order, Role, Rule, SyntaxIndex,
    UnknownCause, Unsupported, adapter,
};
use std::collections::{BTreeMap, BTreeSet};
use tree_sitter::Node;

fn location(n: Node<'_>) -> Location {
    let p = n.start_position();
    Location {
        offset: n.start_byte(),
        line: p.row + 1,
        column: p.column + 1,
    }
}

pub(super) fn diagnostic(n: Node<'_>, cause: UnknownCause) -> Unsupported {
    Unsupported {
        cause,
        syntax: n.kind().into(),
        location: location(n),
        span: n.byte_range(),
    }
}

pub(super) type Output = (Vec<Operation>, Vec<usize>, Vec<Unsupported>);
type Span = (usize, usize);
fn span(n: Node<'_>) -> Span {
    (n.start_byte(), n.end_byte())
}

struct Child<'a> {
    inert: bool,
    node: Node<'a>,
    field: Option<&'a str>,
    position: Option<usize>,
}

fn children(n: Node<'_>) -> Vec<Child<'_>> {
    let mut cursor = n.walk();
    let mut out = Vec::with_capacity(n.child_count() as usize);
    let mut next = 0;
    if cursor.goto_first_child() {
        loop {
            out.push(Child {
                inert: false,
                node: cursor.node(),
                field: cursor.field_name(),
                position: if cursor.field_name().is_none()
                    && cursor.node().is_named()
                    && !cursor.node().is_extra()
                {
                    next += 1;
                    Some(next - 1)
                } else {
                    None
                },
            });
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }
    out
}

// Erased children retain their source records and cannot supply operands.
// Python annotations can execute. Reject the entire annotation if any
// descendant requires evaluation beyond a simple type expression.
fn simple_annotation(node: Node<'_>) -> bool {
    let mut todo = vec![node];
    while let Some(n) = todo.pop() {
        if matches!(
            n.kind(),
            "call"
                | "lambda"
                | "named_expression"
                | "list_comprehension"
                | "dictionary_comprehension"
                | "set_comprehension"
                | "generator_expression"
                | "await"
                | "yield"
        ) {
            return false;
        }
        let mut cursor = n.walk();
        todo.extend(n.named_children(&mut cursor));
    }
    true
}

fn erased(g: super::Grammar, parent: &str, c: &Child<'_>) -> bool {
    let k = c.node.kind();
    if matches!(k, "optional_chain" | "?.") {
        return matches!(g, super::Grammar::Typescript | super::Grammar::Tsx)
            && matches!(parent, "member_expression" | "call_expression");
    }
    match g {
        super::Grammar::Python => match (parent, c.field, k) {
            (_, _, "pass_statement")
            | ("expression_statement", _, "ellipsis")
            | ("function_definition", _, "->") => true,
            ("typed_parameter" | "typed_default_parameter" | "assignment", Some("type"), _)
            | ("function_definition", Some("return_type"), _) => simple_annotation(c.node),
            _ => false,
        },
        // The package clause names the file's package and evaluates nothing.
        // Its identifier is inert only here; import names stay visible.
        super::Grammar::Go => parent == "package_clause",
        super::Grammar::Typescript | super::Grammar::Tsx => match k {
            "type_annotation"
            | "type_arguments"
            | "type_parameters"
            | "interface_declaration"
            | "type_alias_declaration" => true,
            "readonly" | "abstract" | "accessibility_modifier" | "?"
                if matches!(parent, "optional_parameter" | "required_parameter") =>
            {
                true
            }
            "!" if parent == "non_null_expression" => true,
            _ => {
                matches!(parent, "as_expression" | "satisfies_expression")
                    && (matches!(k, "as" | "satisfies") || c.position == Some(1))
            }
        },
        _ => false,
    }
}

// Each callable starts a new await context. Only its own async token
// permits await, and only in the body, never in a parameter initializer.
fn async_declaration(node: Node<'_>, children: &[Child<'_>]) -> bool {
    let keyword = match node.kind() {
        "function_definition" => "def",
        "function_declaration" | "function_expression" => "function",
        "arrow_function" => {
            return children
                .iter()
                .find(|c| !c.node.is_extra())
                .is_some_and(|c| {
                    c.node.kind() == "async" && !c.node.is_named() && c.field.is_none()
                });
        }
        _ => return false,
    };
    let mut parts = children.iter().filter(|c| !c.node.is_extra());
    if !parts
        .next()
        .is_some_and(|c| c.node.kind() == "async" && !c.node.is_named() && c.field.is_none())
        || !parts
            .next()
            .is_some_and(|c| c.node.kind() == keyword && !c.node.is_named())
    {
        return false;
    }
    let Some(parent) = node.parent() else {
        return false;
    };
    if node.kind() == "function_expression" {
        return true;
    }
    match parent.kind() {
        "block" | "statement_block" => parent.parent().is_some_and(|p| {
            matches!(
                p.kind(),
                "function_declaration"
                    | "function_definition"
                    | "function_expression"
                    | "arrow_function"
            )
        }),
        "module" | "program" => true,
        "export_statement" if parent.parent().is_some_and(|p| p.kind() == "program") => {
            let mut cursor = parent.walk();
            let mut items = parent
                .children(&mut cursor)
                .filter(|n| n.kind() != "comment")
                .map(|n| n.kind())
                .peekable();
            items.next() == Some("export") && {
                items.next_if_eq(&"default");
                items.eq(["function_declaration"])
            }
        }
        _ => false,
    }
}

fn valid(
    a: &Adapter,
    rule: &Rule,
    hook: Option<&Hook>,
    children: &[Child<'_>],
    asynchronous: bool,
) -> bool {
    // These grammars put the receiver directly on the call. Only a
    // literal method name with an ordinary dispatch operator is a property.
    if rule.kind == Kind::Call
        && children
            .iter()
            .any(|c| role(Some(rule), hook, c) == Role::Receiver)
    {
        let (separator, name) = match (a.grammar, rule.node) {
            (super::Grammar::Java, "method_invocation") | (super::Grammar::Ruby, "call") => {
                (".", "identifier")
            }
            (super::Grammar::Php, "member_call_expression") => ("->", "name"),
            (super::Grammar::Php, "scoped_call_expression") => ("::", "name"),
            _ => return false,
        };
        if !children
            .iter()
            .any(|c| !c.node.is_named() && c.node.kind() == separator)
            || !children
                .iter()
                .any(|c| role(Some(rule), hook, c) == Role::Callee && c.node.kind() == name)
        {
            return false;
        }
    }
    let slots = hook.map_or(&[][..], |h| h.positions);
    if (!slots.is_empty() || rule.kind == Kind::Call)
        && children
            .iter()
            .filter(|c| c.position.is_some() && !(c.inert && c.node.kind() == "optional_chain"))
            .count()
            != slots.len()
    {
        return false;
    }
    if rule.kind == Kind::Call
        && !children.iter().any(|c| {
            role(Some(rule), hook, c) == Role::Arguments
                && a.rule(c.node.kind())
                    .is_some_and(|r| r.kind == Kind::Arguments)
        })
    {
        return false;
    }
    for &(field, _, required) in rule.fields {
        let mut matches = children.iter().filter(|c| {
            c.field == Some(field)
                && c.node.is_named()
                && !c.node.is_extra()
                && !c.node.is_missing()
        });
        if matches.next().is_none() && required {
            return false;
        }
        if matches.next().is_some()
            && !(a.grammar == super::Grammar::Python
                && rule.node == "if_statement"
                && field == "alternative")
            // A Go parameter declaration may name several parameters of
            // one type; each declares in source order.
            && !(a.grammar == super::Grammar::Go
                && rule.node == "parameter_declaration"
                && field == "name")
        {
            return false;
        }
    }
    for c in children.iter().filter(|c| !c.inert) {
        if super::admission::wave(a.grammar) && matches!(rule.kind, Kind::Call | Kind::Member) {
            if !matches!(c.node.kind(), "line_comment" | "block_comment")
                && role(Some(rule), hook, c) == Role::Other
            {
                return false;
            }
        } else if let Some(name) = c.field
            && c.node.is_named()
            && !rule.fields.iter().any(|f| f.0 == name)
        {
            return false;
        }
        // Keep the suspension tokens unsupported in the child owner.
        if (rule.node == "generator_function" && matches!(c.node.kind(), "*" | "async"))
            || (c.node.kind() == "async" && asynchronous)
            || (c.node.kind() == "await"
                && (rule.kind == Kind::Await
                    || (a.grammar == super::Grammar::Python && c.node.is_named())))
        {
            continue;
        }
        if matches!(
            c.node.kind(),
            "optional_chain"
                | "?."
                | "async"
                | "await"
                | "*"
                | "computed_property_name"
                | "interpolation"
                | "object_pattern"
                | "array_pattern"
                | "pattern_list"
                | "tuple_pattern"
                | "list_pattern"
        ) {
            return false;
        }
    }
    match rule.node {
        "await" | "await_expression" => {
            let mut parts = children.iter().filter(|c| !c.node.is_extra());
            parts
                .next()
                .is_some_and(|c| c.node.kind() == "await" && !c.node.is_named())
                && parts.next().is_some_and(|c| c.position == Some(0))
                && parts.next().is_none()
        }
        "try_statement" => children.iter().any(|child| {
            !child.node.is_missing()
                && matches!(
                    role(Some(rule), hook, child),
                    Role::Handler | Role::Finalizer
                )
        }),
        "finally_clause" => {
            children
                .iter()
                .filter(|child| {
                    !child.node.is_missing()
                        && matches!(child.node.kind(), "block" | "statement_block")
                        && role(Some(rule), hook, child) == Role::Body
                })
                .count()
                == 1
        }
        // Python may recover a missing suite as an error-free empty block.
        "block" if a.grammar == super::Grammar::Python => children
            .iter()
            .any(|c| c.node.is_named() && !c.node.is_extra() && !c.node.is_missing()),
        "object" => {
            let mut methods = 0;
            for c in children
                .iter()
                .filter(|c| !c.node.is_extra() && c.node.is_named())
            {
                if c.node.kind() != "method_definition" {
                    return false;
                }
                let parts = self::children(c.node);
                if !parts
                    .iter()
                    .filter(|p| !p.node.is_extra())
                    .all(|p| match p.field {
                        Some("name") => matches!(p.node.kind(), "property_identifier" | "string"),
                        Some("parameters" | "body") => true,
                        _ => false,
                    })
                {
                    return false;
                }
                methods += 1;
            }
            methods > 0
        }
        "array" | "list" | "tuple" => {
            let mut element = true;
            for c in children.iter().filter(|c| !c.node.is_extra()) {
                match c.node.kind() {
                    "[" | "]" if rule.node != "tuple" => {}
                    "(" | ")" if rule.node == "tuple" => {}
                    "," if !element => element = true,
                    "spread_element" | "list_splat" => return false,
                    _ if element && c.node.is_named() => element = false,
                    _ => return false,
                }
            }
            true
        }
        "arrow_function" => {
            children
                .iter()
                .filter(|c| matches!(c.field, Some("parameter" | "parameters")))
                .count()
                == 1
        }
        "assignment" | "assignment_expression" | "variable_declarator" => {
            children.iter().any(|c| {
                matches!(c.field, Some("name" | "left"))
                    && matches!(
                        c.node.kind(),
                        "identifier" | "member_expression" | "attribute"
                    )
            })
        }
        "typed_parameter" => children
            .iter()
            .any(|c| c.node.kind() == "identifier" && c.field.is_none()),
        "optional_parameter" | "required_parameter" => children
            .iter()
            .any(|c| c.field == Some("pattern") && c.node.kind() == "identifier"),
        _ => true,
    }
}

fn operator<'a>(children: &[Child<'a>]) -> Option<&'a str> {
    let mut operators = children
        .iter()
        .filter(|c| c.field == Some("operator") && !c.node.is_named());
    let op = operators.next()?.node.kind();
    if operators.next().is_some() {
        return None;
    }
    Some(op)
}

// Nested assignments can share most of a receiver subtree. Scan each
// outermost member target once, then query nested targets by byte range.
#[derive(Default)]
struct OptionalChains {
    through: usize,
    offsets: BTreeSet<usize>,
}

impl OptionalChains {
    fn contains(&mut self, target: Node<'_>) -> bool {
        if target.end_byte() > self.through {
            self.through = target.end_byte();
            let mut todo = vec![target];
            while let Some(n) = todo.pop() {
                if matches!(n.kind(), "optional_chain" | "?.") {
                    self.offsets.insert(n.start_byte());
                }
                todo.extend(n.children(&mut n.walk()));
            }
        }
        self.offsets.range(target.byte_range()).next().is_some()
    }
}

fn logical_assign(children: &[Child<'_>], chains: &mut OptionalChains) -> Option<Kind> {
    let kind = match operator(children)? {
        "&&=" => Kind::AndAssign,
        "||=" => Kind::OrAssign,
        "??=" => Kind::NullishAssign,
        _ => return None,
    };
    let left = children.iter().find(|c| c.field == Some("left"))?.node;
    match left.kind() {
        "identifier" => Some(kind),
        "member_expression" if !chains.contains(left) => Some(kind),
        _ => None,
    }
}

fn logical(children: &[Child<'_>]) -> Option<Kind> {
    match operator(children)? {
        "&&" | "and" => Some(Kind::And),
        "||" | "or" => Some(Kind::Or),
        "??" => Some(Kind::Nullish),
        _ => None,
    }
}

fn token(g: super::Grammar, n: Node<'_>) -> Kind {
    token_kind(g, n.kind())
}

// The shared list is grammar-agnostic. A keyword that is meaning-free only
// in one grammar's admitted parents is Trivia for that grammar alone.
pub(super) fn token_kind(g: super::Grammar, kind: &str) -> Kind {
    match (g, kind) {
        (
            _,
            "(" | ")" | "{" | "}" | "," | ";" | ":" | "." | "=" | "=>" | "function" | "def"
            | "lambda" | "return" | "if" | "else" | "elif" | "for" | "of" | "in" | "while" | "let"
            | "const" | "var" | "'" | "\"",
        )
        | (super::Grammar::Go, "func" | "package")
        | (super::Grammar::Ruby, "end" | "then") => Kind::Trivia,
        _ => Kind::Unsupported,
    }
}

fn role(rule: Option<&Rule>, hook: Option<&Hook>, child: &Child<'_>) -> Role {
    if !child.node.is_named() || child.node.kind() == "comment" {
        return Role::Token;
    }
    let Some(rule) = rule else { return Role::Other };
    if let Some(field) = child.field {
        return rule
            .fields
            .iter()
            .find(|f| f.0 == field)
            .map_or(Role::Other, |f| f.1);
    }
    if let Some(hook) = hook.filter(|h| !h.positions.is_empty()) {
        return hook
            .positions
            .iter()
            .find(|s| Some(usize::from(s.0)) == child.position)
            .map_or(Role::Other, |s| s.1);
    }
    match rule.kind {
        Kind::Module | Kind::Block => Role::Statement,
        Kind::Parameters => Role::Parameter,
        Kind::Arguments => Role::Argument,
        Kind::Try if child.node.kind() == "except_clause" => Role::Handler,
        Kind::Try if child.node.kind() == "finally_clause" => Role::Finalizer,
        Kind::Transparent if rule.node == "finally_clause" && child.node.kind() == "block" => {
            Role::Body
        }
        Kind::Try if child.node.kind() == "else_clause" => Role::Else,
        Kind::Handler if child.node.kind() == "block" => Role::Body,
        Kind::Return | Kind::Throw | Kind::Await => Role::Value,
        Kind::Transparent if rule.node == "as_pattern" => Role::ExceptionType,
        Kind::Transparent if rule.node == "as_pattern_target" => Role::Binding,
        Kind::Transparent if rule.node == "typed_parameter" => Role::Parameter,
        Kind::Transparent => Role::Value,
        _ => Role::Other,
    }
}

// Mark each ancestor at most once. A nested function owns its own yields.
fn yielding_tries(root: Node<'_>) -> BTreeSet<usize> {
    let mut marked = BTreeSet::new();
    let mut todo = vec![root];
    while let Some(node) = todo.pop() {
        if node.kind() == "yield" {
            let mut parent = node.parent();
            while let Some(p) = parent {
                if matches!(p.kind(), "function_definition" | "lambda") || !marked.insert(p.id()) {
                    break;
                }
                parent = p.parent();
            }
        }
        todo.extend(node.named_children(&mut node.walk()));
    }
    marked
}

// Keep the entire unsupported subtree on the original grammar. In
// particular, lexical analysis must still see the complete try span.
fn unsupported_try(children: &[Child<'_>]) -> bool {
    children.iter().any(|c| match c.node.kind() {
        "finally_clause" => children.iter().any(|n| n.node.kind() == "else_clause"),
        "except_group_clause" => true,
        "catch_clause" => c
            .node
            .child_by_field_name("parameter")
            .is_some_and(|n| n.kind() != "identifier"),
        "except_clause" => (0..c.node.child_count()).any(|i| {
            c.node
                .child(i)
                .is_some_and(|n| matches!(n.kind(), "*" | "except*"))
        }),
        _ => false,
    })
}

// Class members are declarations, not expressions in the enclosing owner.
// Only a body reached through a checked top-level header admits methods.
fn method_shape(
    source: Option<&[u8]>,
    g: super::Grammar,
    node: Node<'_>,
    parent: Option<&Operation>,
    children: &mut [Child<'_>],
) -> Option<Kind> {
    use super::Grammar::{Csharp, Java};
    use super::admission::{method_container, method_modifier};
    if !matches!(g, Java | Csharp) {
        return None;
    }
    let p = parent?;
    let syntax = node.kind();
    let field = |name| node.child_by_field_name(name).map(|n| n.kind());
    let modifier = |n: Node<'_>| {
        let mut cursor = n.walk();
        n.children(&mut cursor).all(|v| {
            (!v.is_named() && method_modifier(g, syntax, v.kind()))
                || (g == Java
                    && syntax == "method_declaration"
                    && v.kind() == "marker_annotation"
                    && source.and_then(|s| s.get(v.byte_range())) == Some(b"@Override"))
        })
    };
    if g == Java
        && ((p.kind == Kind::Module
            && matches!(syntax, "package_declaration" | "import_declaration"))
            || (p.kind == Kind::Block
                && matches!(
                    p.syntax.as_str(),
                    "import_declaration" | "scoped_identifier"
                )
                && syntax == "scoped_identifier"))
    {
        for c in children {
            c.inert = syntax == "package_declaration"
                || !matches!(c.node.kind(), "scoped_identifier" | "identifier");
        }
        return Some(Kind::Block);
    }
    if syntax == "class_declaration" && p.kind == Kind::Module {
        if field("name") != Some("identifier")
            || !field("body").is_some_and(|b| method_container(g, b))
            || !children.iter().all(|c| match c.node.kind() {
                "class" | "identifier" => true,
                "superclass" | "super_interfaces" => g == Java,
                "base_list" if g == Csharp => {
                    let mut cursor = c.node.walk();
                    c.node.named_children(&mut cursor).all(|entry| {
                        matches!(
                            entry.kind(),
                            "identifier"
                                | "qualified_name"
                                | "generic_name"
                                | "alias_qualified_name"
                        )
                    })
                }
                "modifiers" | "modifier" => modifier(c.node),
                b => method_container(g, b),
            })
        {
            return Some(Kind::Unsupported);
        }
        for c in children {
            c.inert = c.field != Some("body");
        }
        return Some(Kind::Block);
    }
    if method_container(g, syntax) && p.syntax == "class_declaration" && p.kind == Kind::Block {
        return Some(Kind::Block);
    }
    if syntax == "method_declaration" {
        if !method_container(g, &p.syntax) || p.kind != Kind::Block {
            return Some(Kind::Unsupported);
        }
        let result = if g == Java { "type" } else { "returns" };
        if field("name") != Some("identifier")
            || field(result).is_none()
            || field("parameters").is_none()
        {
            return Some(Kind::Unsupported);
        }
        // Leave rejected children visible at their own source locations.
        for c in children {
            c.inert = c.field == Some(result)
                || c.field == Some("name")
                || (g == Java && c.node.kind() == "throws")
                || (matches!(c.node.kind(), "modifiers" | "modifier") && modifier(c.node));
        }
        return Some(if field("body").is_some() {
            Kind::Function
        } else {
            Kind::Unsupported
        });
    }
    if p.syntax == "method_declaration"
        && !matches!(syntax, "block" | "formal_parameters" | "parameter_list")
    {
        if g == Java && syntax == "modifiers" {
            for c in children {
                c.inert = method_modifier(g, &p.syntax, c.node.kind())
                    || (c.node.kind() == "marker_annotation"
                        && source.and_then(|s| s.get(c.node.byte_range())) == Some(b"@Override"));
            }
            return Some(Kind::Block);
        }
        for c in children {
            c.inert = true;
        }
        return Some(Kind::Unsupported);
    }
    if p.syntax == "modifiers" && g == Java {
        for c in children {
            c.inert = true;
        }
        return Some(Kind::Unsupported);
    }
    if g == Java
        && p.kind == Kind::Parameters
        && matches!(syntax, "spread_parameter" | "receiver_parameter")
    {
        for c in children {
            c.inert = true;
        }
        return Some(Kind::Unsupported);
    }
    if p.owner.is_some() {
        if g == Csharp && syntax == "local_declaration_statement" && p.syntax == "block" {
            return Some(
                if matches!(children,[decl,semi] if decl.node.kind()=="variable_declaration" && semi.node.kind()==";")
                {
                    Kind::Block
                } else {
                    Kind::Unsupported
                },
            );
        }
        if matches!(
            (g, syntax, p.syntax.as_str()),
            (Java, "local_variable_declaration", "block")
                | (
                    Csharp,
                    "variable_declaration",
                    "local_declaration_statement"
                )
        ) {
            if matches!(
                field("type"),
                None | Some("ref_type" | "pointer_type" | "scoped_type")
            ) || children
                .iter()
                .filter(|c| c.node.kind() == "variable_declarator")
                .count()
                != 1
                || children.iter().any(|c| {
                    c.field != Some("type") && !matches!(c.node.kind(), "variable_declarator" | ";")
                })
            {
                return Some(Kind::Unsupported);
            }
            for c in children {
                c.inert = c.field == Some("type");
            }
            return Some(Kind::Block);
        }
        if syntax == "variable_declarator"
            && p.kind == Kind::Block
            && matches!(
                p.syntax.as_str(),
                "variable_declaration" | "local_variable_declaration"
            )
        {
            return Some(
                if field("name") == Some("identifier")
                    && matches!(children,[name,eq,value] if name.field==Some("name") && eq.node.kind()=="=" && value.node.is_named() && !value.node.is_extra())
                {
                    Kind::Assign
                } else {
                    Kind::Unsupported
                },
            );
        }
        if p.kind == Kind::Return
            && matches!(
                (g, syntax),
                (Java, "decimal_integer_literal") | (Csharp, "integer_literal")
            )
        {
            return Some(Kind::Literal);
        }
    }
    if matches!(
        (g, syntax),
        (Java, "formal_parameter") | (Csharp, "parameter")
    ) && p.kind == Kind::Parameters
        && p.owner.is_some()
    {
        if field("type").is_none()
            || field("type") == Some("scoped_type")
            || field("name") != Some("identifier")
            || children.iter().any(|c| {
                !matches!(c.field, Some("type" | "name"))
                    && !(g == Java && c.node.kind() == "modifiers" && modifier(c.node))
            })
        {
            for c in children {
                c.inert = true;
            }
            return Some(Kind::Unsupported);
        }
        for c in children {
            c.inert = c.field != Some("name");
        }
        return Some(Kind::Parameters);
    }
    None
}

struct Frame<'a> {
    node: Node<'a>,
    parent: Option<usize>,
    incoming: Role,
    outer: Option<usize>,
    recovery: bool,
    inert: bool,
    async_body: bool,
    protected: bool,
    condition: bool,
    rejected: bool,
}

pub(super) fn collect(index: &SyntaxIndex, root: Node<'_>) -> Result<Output, UnknownCause> {
    let a = adapter(index.grammar).ok_or(UnknownCause::UnsupportedConstruct)?;
    collect_with(a, index, root)
}

pub(super) fn collect_with(
    a: &Adapter,
    index: &SyntaxIndex,
    root: Node<'_>,
) -> Result<Output, UnknownCause> {
    collect_recording(a, index, root, &mut BTreeMap::new(), None)
}

pub(super) fn collect_recording(
    a: &Adapter,
    index: &SyntaxIndex,
    root: Node<'_>,
    declared_async: &mut BTreeMap<usize, bool>,
    source: Option<&[u8]>,
) -> Result<Output, UnknownCause> {
    if a.grammar != index.grammar {
        return Err(UnknownCause::UnsupportedConstruct);
    }
    let count = root.descendant_count();
    if count > MAX_MAPPING_NODES {
        return Err(UnknownCause::BudgetExceeded);
    }
    let yielding = (a.grammar == super::Grammar::Python).then(|| yielding_tries(root));
    let mut definitions: BTreeMap<_, _> = index
        .definitions
        .iter()
        .enumerate()
        .map(|(i, d)| ((d.span.start, d.span.end), i))
        .collect();
    let mut calls: BTreeMap<_, _> = index
        .calls
        .iter()
        .enumerate()
        .map(|(i, c)| ((c.span.start, c.span.end), i))
        .collect();
    let mut seen = BTreeSet::new();
    let mut expected = count;
    let mut chains = OptionalChains::default();
    let mut operations: Vec<Operation> = Vec::with_capacity(count);

    let mut unsupported = vec![];
    let mut stack = vec![Frame {
        node: root,
        parent: None,
        incoming: Role::Root,
        outer: None,
        async_body: false,
        protected: false,
        condition: false,
        rejected: false,
        recovery: false,
        inert: false,
    }];
    while let Some(Frame {
        node,
        parent,
        incoming,
        outer,
        recovery,
        async_body,
        protected,
        condition,
        rejected,
        inert,
    }) = stack.pop()
    {
        if seen.len() >= count || !seen.insert(node.id()) {
            return Err(UnknownCause::UnsupportedConstruct);
        }
        let mut children = children(node);

        for c in &mut children {
            c.inert = inert || erased(a.grammar, node.kind(), c);
        }
        // A module or expression statement can span exactly its only child.
        // Consume an identity only at the introducing production.
        let rejected = rejected
            || (node.kind() == "try_statement"
                && (unsupported_try(&children)
                    || (yielding
                        .as_ref()
                        .is_some_and(|set| set.contains(&node.id()))
                        && children.iter().any(|c| c.node.kind() == "finally_clause"))));
        let rule = a.rule(node.kind()).filter(|r| {
            node.is_named()
                && !(rejected
                    && (matches!(
                        r.kind,
                        Kind::Try
                            | Kind::Handler
                            | Kind::Throw
                            | Kind::Not
                            | Kind::Subscript
                            | Kind::Await
                    ) || matches!(
                        r.node,
                        "as_pattern" | "as_pattern_target" | "finally_clause"
                    )))
                && (r.node != "default_parameter"
                    || (parent.and_then(|p| operations[p].parent).is_some_and(|f| {
                        operations[f].syntax == "lambda"
                            || (operations[f].syntax == "function_definition"
                                && operations[f]
                                    .parent
                                    .is_some_and(|p| operations[p].owner.is_some()))
                    }) && children
                        .iter()
                        .any(|c| c.field == Some("name") && c.node.kind() == "identifier")
                        && children.iter().any(|c| {
                            c.field == Some("value")
                                && matches!(
                                    c.node.kind(),
                                    "integer" | "float" | "string" | "none" | "true" | "false"
                                )
                        })))
                && (r.node != "as_pattern" || incoming == Role::ExceptionType)
                && (r.node != "as_pattern_target" || incoming == Role::Binding)
                && (protected || r.kind != Kind::Subscript)
                && (r.kind != Kind::Not
                    || match r.node {
                        "not_operator" => protected || condition,
                        _ => {
                            !protected
                                && condition
                                && operator(&children) == Some("!")
                                && children
                                    .iter()
                                    .filter(|c| c.node.is_named() && !c.node.is_extra())
                                    .count()
                                    == 1
                        }
                    })
                && (async_body || r.kind != Kind::Await)
                && !(async_body && r.kind == Kind::Function && r.node == "method_definition")
                && (r.kind != Kind::LogicalAssign
                    || logical_assign(&children, &mut chains).is_some())
                && (r.kind != Kind::ShortCircuit || logical(&children).is_some())
        });
        let hook = rule.and_then(|r| a.hook(r.node));
        let typed = matches!(a.grammar, super::Grammar::Java | super::Grammar::Csharp);
        // An erased type must never account for a runtime identity.
        if typed
            && inert
            && (calls.contains_key(&span(node)) || definitions.contains_key(&span(node)))
        {
            return Err(UnknownCause::UnsupportedConstruct);
        }
        let definition = match node.kind() {
            "constructor_declaration" | "destructor_declaration" if typed => {
                definitions.remove(&span(node))
            }
            _ if rule.is_some_and(|r| r.kind == Kind::Function) => definitions.remove(&span(node)),
            "function_definition"
            | "function_declaration"
            | "function_expression"
            | "method_definition"
            | "generator_function_declaration"
            | "generator_function"
            | "arrow_function"
            | "lambda_literal"
            | "lambda" => definitions.remove(&span(node)),
            _ => None,
        };
        let asynchronous = definition.is_some() && async_declaration(node, &children);
        if a.grammar == super::Grammar::Python
            && node.kind() == "function_definition"
            && let Some(i) = definition
        {
            declared_async.insert(i, asynchronous);
        }
        let owner = definition.or(outer);
        let call = match node.kind() {
            _ if rule.is_some_and(|r| r.kind == Kind::Call) => calls.remove(&span(node)),
            "call" | "call_expression" | "new_expression" => calls.remove(&span(node)),
            _ => None,
        };
        // A node-local construct stays Unsupported and rejects only its owner.
        // Only the identities whose span equals the node's span are consumed.
        let local = super::admission::node_local_fallback(a.grammar, node.kind())
            || (a.grammar == super::Grammar::Java
                && node.kind() == "block"
                && parent.is_some_and(|p| operations[p].syntax == "class_body"));
        if local {
            calls.remove(&span(node));
            definitions.remove(&span(node));
        }
        let recovery = recovery || node.is_error() || node.is_missing();
        let mut kind = if recovery || node.has_error() {
            Kind::Unsupported
        } else if inert {
            Kind::Trivia
        } else if let Some(shape) = method_shape(
            source,
            a.grammar,
            node,
            parent.map(|p| &operations[p]),
            &mut children,
        ) {
            shape
        } else if !node.is_named() {
            match (parent.map(|p| operations[p].kind), node.kind()) {
                (Some(Kind::Member), "->" | "::")
                    if parent.is_some_and(|p| operations[p].syntax == "receiver_member") =>
                {
                    Kind::Trivia
                }
                (Some(Kind::Arguments), "[" | "]")
                    if parent.is_some_and(|p| {
                        matches!(operations[p].syntax.as_str(), "array" | "list")
                    }) =>
                {
                    Kind::Trivia
                }
                (Some(Kind::Transparent), "as")
                    if parent.is_some_and(|p| operations[p].syntax == "as_pattern") =>
                {
                    Kind::Trivia
                }
                (Some(Kind::Function), "async")
                    if parent.is_some_and(|p| operations[p].syntax != "generator_function") =>
                {
                    Kind::Trivia
                }
                (Some(Kind::Transparent), "finally")
                | (Some(Kind::Try), "try")
                | (Some(Kind::Handler), "catch" | "except" | "as")
                | (Some(Kind::Throw), "throw" | "raise" | "from")
                | (Some(Kind::Subscript), "[" | "]")
                | (Some(Kind::Await), "await")
                | (Some(Kind::Not), "not" | "!") => Kind::Trivia,
                (
                    Some(Kind::AndAssign | Kind::OrAssign | Kind::NullishAssign),
                    "&&=" | "||=" | "??=",
                )
                | (Some(Kind::And | Kind::Or | Kind::Nullish), "&&" | "||" | "??" | "and" | "or")
                | (Some(Kind::Break), "break")
                | (Some(Kind::Continue), "continue")
                | (Some(Kind::Conditional), "?") => Kind::Trivia,
                _ => token(a.grammar, node),
            }
        } else if incoming == Role::Receiver
            && parent.is_some_and(|p| operations[p].syntax == "receiver_member")
            && matches!(
                (a.grammar, node.kind()),
                (super::Grammar::Ruby, "constant") | (super::Grammar::Php, "relative_scope")
            )
        {
            Kind::Name
        } else if let Some(rule) = rule.filter(|r| valid(a, r, hook, &children, asynchronous)) {
            if rule.kind == Kind::LogicalAssign {
                logical_assign(&children, &mut chains).unwrap_or(Kind::Unsupported)
            } else if rule.kind == Kind::ShortCircuit {
                logical(&children).unwrap_or(Kind::Unsupported)
            } else {
                rule.kind
            }
        } else {
            Kind::Unsupported
        };
        // A validated receiver call consumes its own identity. Other layouts
        // retain the node-local diagnostic, including null-safe calls.
        let admitted_receiver = kind == Kind::Call
            && a.grammar == super::Grammar::Php
            && matches!(
                node.kind(),
                "member_call_expression" | "scoped_call_expression"
            );
        if (local && !admitted_receiver)
            || (kind == Kind::Call) != call.is_some()
            || (kind == Kind::Function) != definition.is_some()
        {
            kind = Kind::Unsupported;
        }
        if kind == Kind::Unsupported {
            unsupported.push(diagnostic(
                node,
                if recovery || node.has_error() {
                    UnknownCause::ParseError
                } else {
                    UnknownCause::UnsupportedConstruct
                },
            ));
        }
        let id = operations.len();
        operations.push(Operation {
            kind,
            syntax: node.kind().into(),
            span: node.byte_range(),
            location: location(node),
            parent,
            role: incoming,
            owner,
            call,
        });

        // Preserve every concrete syntax node and account for one extra
        // operation per normalized call against the same mapping budget.
        let member = if kind == Kind::Call
            && children
                .iter()
                .any(|c| role(rule, hook, c) == Role::Receiver)
        {
            expected += 1;
            if expected > MAX_MAPPING_NODES {
                return Err(UnknownCause::BudgetExceeded);
            }
            let property = children
                .iter()
                .find(|c| role(rule, hook, c) == Role::Callee)
                .ok_or(UnknownCause::UnsupportedConstruct)?;
            let member = operations.len();
            operations.push(Operation {
                kind: Kind::Member,
                syntax: "receiver_member".into(),
                span: node.start_byte()..property.node.end_byte(),
                location: location(node),
                parent: Some(id),
                role: Role::Callee,
                owner,
                call: None,
            });
            Some(member)
        } else {
            None
        };
        for child in children.iter().rev() {
            let mut incoming = if child.inert {
                Role::Other
            } else {
                role(rule, hook, child)
            };
            if matches!(a.grammar, super::Grammar::Java | super::Grammar::Csharp) {
                if kind == Kind::Block
                    && matches!(node.kind(), "import_declaration" | "scoped_identifier")
                    && child.node.kind() == "identifier"
                {
                    incoming = Role::Name;
                }
                if kind == Kind::Block
                    && super::admission::method_container(a.grammar, node.kind())
                    && child.node.is_named()
                {
                    incoming = Role::Statement;
                }
                if kind == Kind::Assign
                    && node.kind() == "variable_declarator"
                    && child.node.is_named()
                {
                    incoming = if child.field == Some("name") {
                        Role::Target
                    } else {
                        Role::Value
                    };
                }
                if kind == Kind::Parameters
                    && matches!(node.kind(), "parameter" | "formal_parameter")
                    && child.field == Some("name")
                {
                    incoming = Role::Parameter;
                }
            }
            // Ruby attribute reads without arguments are outside the call
            // layout. Preserve their original unmapped receiver role.
            if kind == Kind::Unsupported
                && a.grammar == super::Grammar::Ruby
                && node.kind() == "call"
                && incoming == Role::Receiver
                && node.child_by_field_name("arguments").is_none()
            {
                incoming = Role::Other;
            }
            let child_parent = if let Some(m) =
                member.filter(|&m| child.node.end_byte() <= operations[m].span.end)
            {
                if incoming == Role::Callee {
                    incoming = Role::Property;
                }
                m
            } else {
                id
            };
            // A call's arguments and the arms of a ternary are values even
            // when their enclosing expression is used as a condition.
            let child_condition = match kind {
                Kind::Conditional | Kind::Loop => incoming == Role::Test,
                Kind::And | Kind::Or => condition && matches!(incoming, Role::Left | Role::Right),
                Kind::Not => condition && incoming == Role::Value,
                Kind::Transparent if node.kind() == "parenthesized_expression" => {
                    condition && incoming == Role::Value
                }
                _ => false,
            };
            stack.push(Frame {
                node: child.node,
                condition: child_condition,
                rejected,
                async_body: if definition.is_some() {
                    kind == Kind::Function && asynchronous && child.field == Some("body")
                } else {
                    async_body
                },
                protected: kind == Kind::Try || (protected && kind != Kind::Function),
                parent: Some(child_parent),
                incoming,
                inert: child.inert,
                outer: owner,
                recovery,
            });
        }
    }
    if !calls.is_empty()
        || !definitions.is_empty()
        || seen.len() != count
        || operations.len() != expected
    {
        return Err(UnknownCause::UnsupportedConstruct);
    }
    let order = operand_order(&operations, a);
    Ok((operations, order, unsupported))
}

// Keep the source-ordered containment edges intact. Only the work list below
// changes for operands whose evaluation order differs from source order.
fn operand_order(ops: &[Operation], a: &Adapter) -> Vec<usize> {
    let mut order = Vec::with_capacity(ops.len());
    let mut children = vec![Vec::new(); ops.len()];
    for (i, op) in ops.iter().enumerate() {
        if let Some(p) = op.parent {
            children[p].push(i);
        }
    }
    let mut stack = vec![(0, false)];

    while let Some((id, visited)) = stack.pop() {
        if visited {
            order.push(id);
            continue;
        }
        stack.push((id, true));
        let schedule = a.hook(&ops[id].syntax).map_or(Order::Source, |h| h.order);
        if schedule == Order::ChainedValueFirst && ops[id].kind == Kind::Assign {
            // A chain is right-nested in the grammar. Schedule its final value
            // once, then evaluate targets left to right. Leave each assignment
            // marker below its operands on the stack.
            let mut current = id;
            let mut targets = Vec::new();
            loop {
                let mut value = None;
                for &child in &children[current] {
                    if ops[child].role == Role::Value {
                        value = Some(child);
                    } else {
                        targets.push(child);
                    }
                }
                let Some(rhs) = value else { break };
                if ops[rhs].kind != Kind::Assign {
                    targets.push(rhs);
                    targets.rotate_right(1);
                    break;
                }
                stack.push((rhs, true));
                current = rhs;
            }
            stack.extend(targets.into_iter().rev().map(|i| (i, false)));
            continue;
        }
        let operands = &mut children[id];
        if ops[id].syntax == "conditional_expression"
            && ops[id].kind == Kind::Conditional
            && let (Some(test), Some(then)) = (
                operands.iter().position(|&i| ops[i].role == Role::Test),
                operands.iter().position(|&i| ops[i].role == Role::Then),
            )
        {
            operands.swap(test, then);
        }
        if schedule == Order::IterableFirst && ops[id].kind == Kind::Loop {
            // Compute the iterable before the per-iteration target. C-style
            // loops have neither role and retain structural source order.
            let position = |role| operands.iter().position(|&i| ops[i].role == role);
            if let (Some(target), Some(iterable)) =
                (position(Role::Target), position(Role::Iterable))
            {
                operands.swap(target, iterable);
            }
        }
        stack.extend(operands.iter().rev().map(|&i| (i, false)));
    }
    order
}
