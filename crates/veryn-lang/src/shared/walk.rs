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

fn valid(a: &Adapter, rule: &Rule, hook: Option<&Hook>, children: &[Child<'_>]) -> bool {
    let slots = hook.map_or(&[][..], |h| h.positions);
    if (!slots.is_empty() || rule.kind == Kind::Call)
        && children.iter().filter(|c| c.position.is_some()).count() != slots.len()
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
        {
            return false;
        }
    }
    for c in children {
        if let Some(name) = c.field
            && c.node.is_named()
            && !rule.fields.iter().any(|f| f.0 == name)
        {
            return false;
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
        // Python may recover a missing suite as an error-free empty block.
        "block" => children
            .iter()
            .any(|c| c.node.is_named() && !c.node.is_extra() && !c.node.is_missing()),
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
        "required_parameter" => children
            .iter()
            .any(|c| c.field == Some("pattern") && c.node.kind() == "identifier"),
        _ => true,
    }
}

fn logical(children: &[Child<'_>]) -> Option<Kind> {
    let mut operators = children
        .iter()
        .filter(|c| c.field == Some("operator") && !c.node.is_named());
    let op = operators.next()?.node.kind();
    if operators.next().is_some() {
        return None;
    }
    match op {
        "&&" | "and" => Some(Kind::And),
        "||" | "or" => Some(Kind::Or),
        "??" => Some(Kind::Nullish),
        _ => None,
    }
}

fn token(n: Node<'_>) -> Kind {
    match n.kind() {
        "(" | ")" | "{" | "}" | "," | ";" | ":" | "." | "=" | "=>" | "function" | "def"
        | "lambda" | "return" | "if" | "else" | "elif" | "for" | "of" | "in" | "while" | "let"
        | "const" | "var" | "'" | "\"" => Kind::Trivia,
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
        Kind::Return => Role::Value,
        Kind::Transparent => Role::Value,
        _ => Role::Other,
    }
}

struct Frame<'a> {
    node: Node<'a>,
    parent: Option<usize>,
    incoming: Role,
    outer: Option<usize>,
    recovery: bool,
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
    if a.grammar != index.grammar {
        return Err(UnknownCause::UnsupportedConstruct);
    }
    let count = root.descendant_count();
    if count > MAX_MAPPING_NODES {
        return Err(UnknownCause::BudgetExceeded);
    }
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
    let mut operations: Vec<Operation> = Vec::with_capacity(count);

    let mut unsupported = vec![];
    let mut stack = vec![Frame {
        node: root,
        parent: None,
        incoming: Role::Root,
        outer: None,
        recovery: false,
    }];
    while let Some(Frame {
        node,
        parent,
        incoming,
        outer,
        recovery,
    }) = stack.pop()
    {
        if operations.len() >= count || !seen.insert(node.id()) {
            return Err(UnknownCause::UnsupportedConstruct);
        }
        let children = children(node);
        // A module or expression statement can span exactly its only child.
        // Consume an identity only at the introducing production.
        let rule = a.rule(node.kind()).filter(|r| {
            node.is_named() && (r.kind != Kind::ShortCircuit || logical(&children).is_some())
        });
        let hook = rule.and_then(|r| a.hook(r.node));
        let definition = match node.kind() {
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
        let owner = definition.or(outer);
        let call = match node.kind() {
            _ if rule.is_some_and(|r| r.kind == Kind::Call) => calls.remove(&span(node)),
            "call" | "call_expression" | "new_expression" => calls.remove(&span(node)),
            _ => None,
        };
        let recovery = recovery || node.is_error() || node.is_missing();
        let mut kind = if recovery || node.has_error() {
            Kind::Unsupported
        } else if !node.is_named() {
            match (parent.map(|p| operations[p].kind), node.kind()) {
                (Some(Kind::And | Kind::Or | Kind::Nullish), "&&" | "||" | "??" | "and" | "or")
                | (Some(Kind::Break), "break")
                | (Some(Kind::Continue), "continue")
                | (Some(Kind::Conditional), "?") => Kind::Trivia,
                _ => token(node),
            }
        } else if let Some(rule) = rule.filter(|r| valid(a, r, hook, &children)) {
            if rule.kind == Kind::ShortCircuit {
                logical(&children).unwrap_or(Kind::Unsupported)
            } else {
                rule.kind
            }
        } else {
            Kind::Unsupported
        };
        if (kind == Kind::Call) != call.is_some()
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

        for child in children.iter().rev() {
            stack.push(Frame {
                node: child.node,
                parent: Some(id),
                incoming: role(rule, hook, child),
                outer: owner,
                recovery,
            });
        }
    }
    if !calls.is_empty() || !definitions.is_empty() || operations.len() != count {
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
