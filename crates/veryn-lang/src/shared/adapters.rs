use super::{Grammar, Kind, Role, Rule, VERSION, admission, rules};
use std::{collections::BTreeSet, sync::OnceLock};
use tree_sitter::Query;

mod bash;
mod c;
mod cpp;
mod csharp;
mod dart;
mod elixir;
mod go;
mod java;
mod javascript;
mod kotlin;
mod lua;
mod php;
mod ruby;
mod rust;
mod scala;
mod swift;

/// Static mapping format. A language module under `shared/adapters/<id>.rs`
/// exports `pub(super) static ADAPTER: Adapter`. Only the engine registers it.
/// No callbacks. Optional hooks are data in that module or its hooks.rs.
/// Use `const RULES: &[Rule]` and `const HOOKS: &[Hook]` with
/// `Adapter { grammar: Grammar::Java, version: VERSION, rules: RULES, hooks: HOOKS }`.
/// The limit is 256 rules, 16 fields and 16 positions per production.
/// Each Rule field is (grammar field name, operand role, required).
/// For example a method may declare ("object", Receiver, false),
/// ("name", Callee, true), ("arguments", Arguments, true).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Adapter {
    pub grammar: Grammar,
    /// Mapping format version. The grammar pin is grammar.version().
    pub version: &'static str,
    pub rules: &'static [Rule],
    pub hooks: &'static [Hook],
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Order {
    Source,
    IterableFirst,
    ChainedValueFirst,
}

/// At most one override per production. Positions are required, zero-based
/// indices among unfielded named children excluding extras. When supplied,
/// they must cover those children exactly. Fields never compete for slots.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Hook {
    pub node: &'static str,
    pub positions: &'static [(u8, Role)],
    pub order: Order,
}

impl Adapter {
    pub(super) fn hook(&self, node: &str) -> Option<&Hook> {
        self.hooks.iter().find(|h| h.node == node)
    }
    pub(super) fn rule(&self, node: &str) -> Option<&Rule> {
        self.rules.iter().find(|r| r.node == node)
    }
}

const TS: &[Hook] = &[
    Hook {
        node: "else_clause",
        positions: &[(0, Role::Body)],
        order: Order::Source,
    },
    Hook {
        node: "for_in_statement",
        positions: &[],
        order: Order::IterableFirst,
    },
];
const PY: &[Hook] = &[
    Hook {
        node: "conditional_expression",
        positions: &[(0, Role::Then), (1, Role::Test), (2, Role::Else)],
        order: Order::Source,
    },
    Hook {
        node: "assignment",
        positions: &[],
        order: Order::ChainedValueFirst,
    },
    Hook {
        node: "for_statement",
        positions: &[],
        order: Order::IterableFirst,
    },
];

/// Only published, checked adapters are available to the walker.
pub fn adapter(grammar: Grammar) -> Option<&'static Adapter> {
    const COUNT: usize = crate::universal::REGISTRY.len();
    static SLOTS: [OnceLock<Option<Adapter>>; COUNT] = [const { OnceLock::new() }; COUNT];
    SLOTS[grammar as usize]
        .get_or_init(|| {
            let baseline = |hooks| {
                Some(Adapter {
                    grammar,
                    version: VERSION,
                    rules: rules::baseline(grammar)?,
                    hooks,
                })
            };
            let candidate = match grammar {
                Grammar::Typescript | Grammar::Tsx => baseline(TS)?,
                Grammar::Python => baseline(PY)?,
                // A language module adds one arm here, e.g. Grammar::Go => go::ADAPTER.
                Grammar::Go => go::ADAPTER,
                Grammar::Java => java::ADAPTER,
                Grammar::Csharp => csharp::ADAPTER,
                Grammar::Javascript => javascript::ADAPTER,
                Grammar::Php => php::ADAPTER,
                Grammar::Ruby => ruby::ADAPTER,
                Grammar::Scala => scala::ADAPTER,
                Grammar::C => c::ADAPTER,
                Grammar::Cpp => cpp::ADAPTER,
                Grammar::Bash => bash::ADAPTER,
                Grammar::Elixir => elixir::ADAPTER,
                Grammar::Lua => lua::ADAPTER,
                Grammar::Dart => dart::ADAPTER,
                Grammar::Rust => rust::ADAPTER,
                Grammar::Kotlin => kotlin::ADAPTER,
                Grammar::Swift => swift::ADAPTER,
            };
            if candidate.grammar != grammar || private_shape(&candidate) {
                return None;
            }
            check(&candidate).ok()?;
            Some(candidate)
        })
        .as_ref()
}

/// Check engine invariants and the independently registered production set.
/// Supplying a candidate cannot extend the registry or relax its contract.
pub fn validate_adapter(candidate: &Adapter) -> Result<(), &'static str> {
    let expected = adapter(candidate.grammar).ok_or("unmapped grammar")?;
    rules::validate(candidate.grammar, candidate.rules)?;
    if candidate.hooks.len() != expected.hooks.len()
        || !expected
            .hooks
            .iter()
            .all(|h| candidate.hook(h.node) == Some(h))
    {
        return Err("invalid hooks");
    }
    check(candidate)
}

// A named syntax node alone does not authorize an operation. In particular,
// the walker derives implicit child roles from the parent kind, even for
// productions without fields. Admit only reviewed production families here.
// This predicate cannot select fields, order children or register a grammar.
pub(super) fn production_allowed(grammar: Grammar, rule: &Rule) -> bool {
    if admission::wave(grammar) {
        return admission::production(grammar, rule);
    }
    use Grammar::{C, Cpp, Dart, Lua, Scala};
    use Grammar::{Kotlin, Python, Tsx, Typescript};
    use Kind::*;
    if grammar == Grammar::Swift {
        return matches!(
            (rule.kind, rule.node),
            (Module, "source_file") | (Trivia, "comment" | "multiline_comment")
        );
    }
    if matches!(grammar, Grammar::Elixir | Grammar::Bash) {
        return matches!(
            (grammar, rule.kind, rule.node),
            (_, Trivia, "comment")
                | (Grammar::Bash, Module, "program")
                | (Grammar::Elixir, Module, "source")
                | (Grammar::Elixir, Arguments, "arguments")
                | (Grammar::Elixir, Name, "identifier")
        );
    }
    if matches!(grammar, Scala | C | Cpp | Lua | Dart) {
        return matches!(
            (grammar, rule.kind, rule.node),
            (_, Name, "identifier")
                | (Scala, Module, "compilation_unit")
                | (C | Cpp, Module, "translation_unit")
                | (Lua, Module, "chunk")
                | (Dart, Module, "source_file")
                | (Scala | C | Cpp | Dart, Call, "call_expression")
                | (Lua, Call, "function_call")
                | (Scala | Lua | Dart, Arguments, "arguments")
                | (C | Cpp, Arguments, "argument_list")
                | (C | Cpp, Name, "field_identifier")
                | (Scala | C | Cpp, Member, "field_expression")
                | (Lua, Member, "dot_index_expression")
                | (Dart, Member, "member_expression")
        );
    }
    let ts = matches!(grammar, Typescript | Tsx);
    let py = grammar == Python;
    let common = ts || py;
    match (rule.kind, rule.node) {
        (Try, "try_statement") | (Transparent, "finally_clause") => common,
        (Handler, "catch_clause") | (Throw, "throw_statement") | (Await, "await_expression") => ts,
        (Transparent, "as_pattern" | "as_pattern_target")
        | (Handler, "except_clause")
        | (Throw, "raise_statement")
        | (Subscript, "subscript")
        | (Await, "await")
        | (Not, "not_operator") => py,
        (Not, "unary_expression") => ts,
        (Module, "program") => ts,
        (Module, "module") | (Block, "block") => py,
        (Module, "source_file") => grammar == Kotlin,
        (Block, "statement_block") => ts,
        (Parameters, "formal_parameters") => ts,
        (Parameters, "parameters" | "lambda_parameters") => py,
        (Arguments, "arguments" | "array" | "object") => ts,
        (Arguments, "list" | "tuple") => py,
        (Arguments, "argument_list") => py,
        (Arguments, "value_arguments") => grammar == Kotlin,
        (Name, "identifier") => common || grammar == Kotlin,
        (Transparent, "expression_statement") => common,
        (Break, "break_statement")
        | (Continue, "continue_statement")
        | (Return, "return_statement")
        | (Transparent, "parenthesized_expression" | "else_clause")
        | (Conditional, "if_statement")
        | (Loop, "for_statement" | "while_statement")
        | (Literal, "string" | "true" | "false")
        | (Trivia, "comment") => common,
        (Conditional, "ternary_expression")
        | (LogicalAssign, "augmented_assignment_expression")
        | (ShortCircuit, "binary_expression")
        | (Name, "property_identifier")
        | (
            Function,
            "function_declaration"
            | "function_expression"
            | "generator_function"
            | "method_definition"
            | "arrow_function",
        )
        | (
            Transparent,
            "as_expression"
            | "satisfies_expression"
            | "non_null_expression"
            | "optional_parameter"
            | "required_parameter"
            | "lexical_declaration"
            | "variable_declaration",
        )
        | (Assign, "variable_declarator" | "assignment_expression")
        | (Member, "member_expression")
        | (Loop, "for_in_statement")
        | (Literal, "number" | "null")
        | (Trivia, "string_fragment") => ts,
        (Transparent, "typed_parameter" | "default_parameter")
        | (Function, "function_definition" | "lambda")
        | (Conditional, "elif_clause" | "conditional_expression")
        | (ShortCircuit, "boolean_operator")
        | (Assign, "assignment")
        | (Member, "attribute")
        | (Call, "call")
        | (Literal, "integer" | "float" | "none")
        | (Trivia, "string_start" | "string_end" | "string_content") => py,
        (Call, "call_expression") => ts || grammar == Kotlin,
        (Member, "navigation_expression") => grammar == Kotlin,
        _ => false,
    }
}

// Grammar fields alone cannot establish semantics. Keep these constraints
// separate from adapter declarations, including the direction of each pair.
fn field_allowed(kind: Kind, name: &str, role: Role) -> bool {
    use Role::*;
    matches!(
        (kind, name, role),
        (Kind::Try | Kind::Handler, "body", Body)
            | (Kind::Try, "handler", Handler)
            | (Kind::Try, "finalizer", Finalizer)
            | (Kind::Handler, "parameter", Binding)
            | (Kind::Transparent, "alias", Binding)
            | (Kind::Handler, "value", ExceptionType)
            | (Kind::Throw, "cause", Cause)
            | (Kind::Subscript, "value", Receiver)
            | (Kind::Subscript, "subscript", Value)
            | (Kind::Not, "argument", Value)
            | (Kind::Call, "function" | "name" | "method", Callee)
            | (Kind::Call, "arguments", Arguments)
            | (Kind::Call | Kind::Member, "object" | "receiver", Receiver)
            | (Kind::Member, "attribute" | "property" | "field", Property)
            | (Kind::LogicalAssign, "left", Target)
            | (Kind::LogicalAssign, "right", Value)
            | (Kind::ShortCircuit, "left", Left)
            | (Kind::ShortCircuit, "right", Right)
            | (Kind::Assign, "left" | "name", Target)
            | (Kind::Assign, "right" | "value", Value)
            | (Kind::Conditional | Kind::Loop, "condition", Test)
            | (Kind::Conditional, "consequence", Then)
            | (Kind::Conditional | Kind::Loop, "alternative", Else)
            | (
                Kind::Function | Kind::Loop | Kind::Transparent,
                "body",
                Body
            )
            | (Kind::Loop, "left", Target)
            | (Kind::Loop, "right", Iterable)
            | (Kind::Loop, "initializer", Initializer)
            | (Kind::Loop, "increment", Increment)
            | (Kind::Function, "name", Name)
            | (Kind::Function, "parameters", Parameters)
            | (Kind::Function, "parameter", Parameter)
            | (Kind::Transparent, "pattern", Parameter)
    )
}

fn operands(grammar: Grammar, rule: &Rule, hook: Option<&Hook>) -> Result<(), &'static str> {
    use Role::*;
    let slots = hook.map_or(&[][..], |h| h.positions);
    let mut roles = Vec::new();
    let mut fields = BTreeSet::new();
    for &(field, role, _) in rule.fields {
        let default_field = rule.node == "default_parameter"
            && matches!((field, role), ("name", Parameter) | ("value", Value));
        let member_receiver = rule.kind == Kind::Member
            && role == Receiver
            && matches!(
                (grammar, rule.node, field),
                (Grammar::Scala, "field_expression", "value")
                    | (Grammar::C | Grammar::Cpp, "field_expression", "argument")
                    | (Grammar::Lua, "dot_index_expression", "table")
            );
        if !fields.insert(field)
            || roles.contains(&role)
            || !(member_receiver || default_field || field_allowed(rule.kind, field, role))
        {
            return Err("invalid or ambiguous field");
        }
        roles.push(role);
    }
    // Only the engine may identify the semantics of an unlabelled slot.
    // Require an exact layout, including both sides of positional calls.
    let layout: &[Role] = match (grammar, rule.kind, rule.node) {
        (Grammar::Typescript | Grammar::Tsx, Kind::Transparent, "else_clause") => &[Body],
        (Grammar::Python, Kind::Conditional, "conditional_expression") => &[Then, Test, Else],
        (Grammar::Kotlin, Kind::Call, "call_expression") => &[Callee, Arguments],
        (Grammar::Kotlin, Kind::Member, "navigation_expression") => &[Receiver, Property],
        (_, Kind::Transparent, "expression_statement" | "parenthesized_expression")
            if !slots.is_empty() =>
        {
            &[Value]
        }
        (_, Kind::Return, "return_statement") if !slots.is_empty() => &[Value],
        _ => &[],
    };
    if slots.len() != layout.len() {
        return Err("missing or unexpected position");
    }
    for &(index, role) in slots {
        if layout.get(usize::from(index)) != Some(&role) || roles.contains(&role) {
            return Err("invalid or ambiguous position");
        }
        roles.push(role);
    }
    let iteration =
        rule.kind == Kind::Loop && (roles.contains(&Iterable) || roles.contains(&Target));
    let required: &[Role] = match rule.kind {
        Kind::Try if grammar != Grammar::Python => {
            if !roles.contains(&Handler) || !roles.contains(&Finalizer) {
                return Err("missing try alternatives");
            }
            &[Body]
        }
        Kind::Transparent if rule.node == "finally_clause" && grammar != Grammar::Python => &[Body],
        Kind::Try => &[Body],
        Kind::Handler if grammar != Grammar::Python => &[Body],
        Kind::Subscript => &[Receiver, Value],
        Kind::Not => &[Value],
        Kind::Call => &[Callee, Arguments],
        Kind::Member => &[Receiver, Property],
        Kind::Assign if rule.node == "variable_declarator" && roles.contains(&Value) => &[Target],
        Kind::Assign | Kind::LogicalAssign => &[Target, Value],
        Kind::ShortCircuit => &[Left, Right],
        Kind::Conditional
            if matches!(rule.node, "conditional_expression" | "ternary_expression") =>
        {
            &[Test, Then, Else]
        }
        Kind::Conditional => &[Test, Then],
        Kind::Loop if iteration => &[Target, Iterable, Body],
        Kind::Loop => &[Test, Body],
        Kind::Function if rule.node == "arrow_function" => {
            if !roles.contains(&Parameter) || !roles.contains(&Parameters) {
                return Err("missing parameter alternative");
            }
            &[Body]
        }
        Kind::Function if rule.node == "lambda" => &[Body],
        Kind::Transparent if rule.node == "default_parameter" => &[Parameter, Value],
        Kind::Transparent if rule.node == "else_clause" => &[Body],
        Kind::Transparent if matches!(rule.node, "required_parameter" | "optional_parameter") => {
            &[Parameter]
        }
        Kind::Function => &[Parameters, Body],
        _ => &[],
    };
    if !required.iter().all(|role| {
        rule.fields.iter().any(|f| f.1 == *role && f.2) || slots.iter().any(|s| s.1 == *role)
    }) {
        return Err("missing required operand");
    }
    let order = if iteration {
        if roles
            .iter()
            .any(|r| matches!(r, Test | Initializer | Increment))
        {
            return Err("conflicting loop forms");
        }
        Order::IterableFirst
    } else if grammar == Grammar::Python && rule.kind == Kind::Assign {
        Order::ChainedValueFirst
    } else {
        Order::Source
    };
    if hook.map_or(Order::Source, |h| h.order) != order
        || (hook.is_some() && order == Order::Source && slots.is_empty())
    {
        return Err("invalid operand order");
    }
    Ok(())
}

// Only the pre-existing, private Java shape exercises receiver metadata.
// No published adapter may use its relaxed fields.
fn private_shape(a: &Adapter) -> bool {
    #[cfg(test)]
    if a == &tests::JAVA {
        return true;
    }
    let _ = a;
    false
}

pub(super) fn check(a: &Adapter) -> Result<(), &'static str> {
    if a.version != VERSION
        || a.rules.is_empty()
        || a.rules.len() > 256
        || a.hooks.len() > a.rules.len()
    {
        return Err("invalid format or table size");
    }
    let language = a.grammar.language();
    let mut nodes = BTreeSet::new();
    for h in a.hooks {
        if h.positions.len() > 16 || !nodes.insert(h.node) || a.rule(h.node).is_none() {
            return Err("duplicate, oversized or unknown hook");
        }
    }
    nodes.clear();
    let mut patterns = String::new();
    for r in a.rules {
        if r.fields.len() > 16 || !nodes.insert(r.node) {
            return Err("oversized or duplicate dispatch");
        }
        let id = language.id_for_node_kind(r.node, true);
        if !language.node_kind_is_named(id) || language.node_kind_for_id(id) != Some(r.node) {
            return Err("unknown production");
        }
        if !production_allowed(a.grammar, r) {
            return Err("invalid operation for production");
        }
        if admission::wave(a.grammar) && !private_shape(a) {
            admission::operands(a.grammar, r, a.hook(r.node))?;
        } else {
            operands(a.grammar, r, a.hook(r.node))?;
        }
        for &(name, _, _) in r.fields {
            if language.field_id_for_name(name).is_none() {
                return Err("unknown field");
            }
            patterns.push_str(&format!("({} {}: (_))\n", r.node, name));
        }
    }
    if a.rules.iter().filter(|r| r.kind == Kind::Module).count() != 1 {
        return Err("missing or ambiguous module");
    }
    if a.rules.iter().any(|r| r.kind == Kind::Call)
        && !a.rules.iter().any(|r| r.kind == Kind::Arguments)
    {
        return Err("missing argument list");
    }
    Query::new(&language, &patterns).map_err(|_| "field invalid for node")?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{shared::walk, universal};
    use veryn_core::id::RepoPath;

    #[test]
    fn finalizer_format() {
        for g in [Grammar::Typescript, Grammar::Tsx, Grammar::Python] {
            let a = adapter(g).unwrap();
            let path = RepoPath::new("demo").unwrap();
            for (ts, py, handlers, accepted) in [
                ("try {} finally {}", "try: pass\nfinally: pass", 0, true),
                (
                    "try {} catch {} finally {}",
                    "try: pass\nexcept: pass\nfinally: pass",
                    1,
                    true,
                ),
                ("try {}", "try: pass", 0, false),
                ("try {} finally", "try: pass\nfinally:", 0, false),
            ] {
                let source = if g == Grammar::Python { py } else { ts };
                let files = [(g, &path, source.as_bytes())];
                let results = universal::with_index(&files, |index, root| {
                    walk::collect_with(a, &index, root)
                });
                if let Err(veryn_core::evidence::UnknownCause::ParseError) = &results[0] {
                    assert!(!accepted, "{source}");
                    continue;
                }
                let (ops, _, reasons) = results[0].as_ref().unwrap().as_ref().unwrap();
                assert_eq!(reasons.is_empty(), accepted, "{source} {ops:?}");
                if accepted {
                    assert_eq!(
                        ops.iter().filter(|o| o.role == Role::Handler).count(),
                        handlers
                    );
                    let clauses: Vec<_> = ops
                        .iter()
                        .enumerate()
                        .filter(|(_, o)| o.role == Role::Finalizer)
                        .collect();
                    let [(i, clause)] = clauses.as_slice() else {
                        panic!("{ops:?}")
                    };
                    assert_eq!(clause.kind, Kind::Transparent);
                    assert_eq!(ops[clause.parent.unwrap()].kind, Kind::Try);
                    assert_eq!(
                        ops.iter()
                            .filter(|o| o.parent == Some(*i)
                                && o.role == Role::Body
                                && o.kind == Kind::Block)
                            .count(),
                        1
                    );
                }
            }
        }
    }

    // The shared route activates exactly these wave-1 grammars.
    const WAVE1_ACTIVE: [Grammar; 3] = [Grammar::Go, Grammar::Java, Grammar::Csharp];

    pub(super) const JAVA: Adapter = Adapter {
        grammar: Grammar::Java,
        version: VERSION,
        rules: &[
            Rule {
                node: "program",
                kind: Kind::Module,
                fields: &[],
            },
            Rule {
                node: "expression_statement",
                kind: Kind::Transparent,
                fields: &[],
            },
            Rule {
                node: "method_invocation",
                kind: Kind::Call,
                fields: &[
                    ("object", Role::Receiver, false),
                    ("name", Role::Callee, true),
                    ("arguments", Role::Arguments, true),
                ],
            },
            Rule {
                node: "argument_list",
                kind: Kind::Arguments,
                fields: &[],
            },
            Rule {
                node: "identifier",
                kind: Kind::Name,
                fields: &[],
            },
        ],
        hooks: &[Hook {
            node: "expression_statement",
            positions: &[(0, Role::Value)],
            order: Order::Source,
        }],
    };
    const KOTLIN: Adapter = Adapter {
        grammar: Grammar::Kotlin,
        version: VERSION,
        rules: &[
            Rule {
                node: "source_file",
                kind: Kind::Module,
                fields: &[],
            },
            Rule {
                node: "call_expression",
                kind: Kind::Call,
                fields: &[],
            },
            Rule {
                node: "value_arguments",
                kind: Kind::Arguments,
                fields: &[],
            },
            Rule {
                node: "identifier",
                kind: Kind::Name,
                fields: &[],
            },
        ],
        hooks: &[Hook {
            node: "call_expression",
            positions: &[(0, Role::Callee), (1, Role::Arguments)],
            order: Order::Source,
        }],
    };

    // A private Kotlin candidate with the published member row. Its safe
    // navigation token must still reject the member, unlike TS and TSX.
    #[test]
    fn optional_gaps_kotlin() {
        const NAV: Adapter = Adapter {
            rules: &[
                KOTLIN.rules[0],
                KOTLIN.rules[1],
                KOTLIN.rules[2],
                KOTLIN.rules[3],
                Rule {
                    node: "navigation_expression",
                    kind: Kind::Member,
                    fields: &[],
                },
            ],
            hooks: &[
                KOTLIN.hooks[0],
                Hook {
                    node: "navigation_expression",
                    positions: &[(0, Role::Receiver), (1, Role::Property)],
                    order: Order::Source,
                },
            ],
            ..KOTLIN
        };
        check(&NAV).unwrap();
        let path = RepoPath::new("demo.kt").unwrap();
        for (code, safe) in [("a.b()", false), ("a?.b()", true)] {
            let files = [(NAV.grammar, &path, code.as_bytes())];
            let result =
                universal::with_index(&files, |index, root| walk::collect_with(&NAV, &index, root));
            let (ops, _, _) = result[0].as_ref().unwrap().as_ref().unwrap();
            let member = ops
                .iter()
                .find(|op| op.syntax == "navigation_expression")
                .unwrap();
            assert_eq!(
                member.kind,
                if safe {
                    Kind::Unsupported
                } else {
                    Kind::Member
                }
            );
        }
    }

    #[test]
    fn private_call_shapes() {
        for (a, bytes, expected) in [
            (
                JAVA,
                "obj.run(inner()); plain();",
                &[
                    Role::Callee,
                    Role::Arguments,
                    Role::Callee,
                    Role::Arguments,
                    Role::Callee,
                    Role::Arguments,
                ][..],
            ),
            (KOTLIN, "plain()", &[Role::Callee, Role::Arguments]),
        ] {
            check(&a).unwrap();
            if WAVE1_ACTIVE.contains(&a.grammar) {
                // The private shape is never the published adapter.
                assert_ne!(adapter(a.grammar), Some(&a));
                assert!(private_shape(&a));
            } else {
                // Kotlin publishes its own five-row table; this private
                // four-row candidate is neither that table nor valid for it.
                assert_eq!(a.grammar, Grammar::Kotlin);
                assert_eq!(adapter(a.grammar), Some(&kotlin::ADAPTER));
                assert_ne!(adapter(a.grammar), Some(&a));
                assert!(!private_shape(&a));
                assert!(validate_adapter(&a).is_err());
            }
            let p = RepoPath::new("demo").unwrap();
            let files = [(a.grammar, &p, bytes.as_bytes())];
            let results =
                universal::with_index(&files, |index, root| walk::collect_with(&a, &index, root));
            let (ops, order, reasons) = results[0].as_ref().unwrap().as_ref().unwrap();
            assert!(reasons.is_empty(), "{reasons:?}");
            assert_eq!(
                order.iter().copied().collect::<BTreeSet<_>>(),
                (0..ops.len()).collect()
            );
            let roles: Vec<_> = ops
                .iter()
                .filter(|op| {
                    op.parent.is_some_and(|i| ops[i].kind == Kind::Call) && op.role != Role::Token
                })
                .map(|op| op.role)
                .collect();
            assert_eq!(roles, expected);
            if a.grammar == Grammar::Java {
                let members: Vec<_> = ops
                    .iter()
                    .enumerate()
                    .filter(|(_, op)| op.kind == Kind::Member)
                    .collect();
                assert_eq!(members.len(), 1);
                let (id, member) = members[0];
                assert_eq!(member.role, Role::Callee);
                let call = member.parent.unwrap();
                assert_eq!(ops[call].kind, Kind::Call);
                let operands = |parent| {
                    ops.iter()
                        .filter(|o| o.parent == Some(parent) && o.role != Role::Token)
                        .map(|o| o.role)
                        .collect::<Vec<_>>()
                };
                assert_eq!(operands(call), [Role::Callee, Role::Arguments]);
                assert_eq!(operands(id), [Role::Receiver, Role::Property]);
            }
        }
    }

    #[test]
    fn private_unimplemented_shapes() {
        for (a, bytes) in [(JAVA, "obj.<T>run();"), (KOTLIN, "plain() { next() }")] {
            check(&a).unwrap();
            let p = RepoPath::new("demo").unwrap();
            let files = [(a.grammar, &p, bytes.as_bytes())];
            let results =
                universal::with_index(&files, |index, root| walk::collect_with(&a, &index, root));
            let (ops, order, reasons) = results[0].as_ref().unwrap().as_ref().unwrap();
            assert!(
                reasons.iter().any(
                    |r| r.syntax == a.rules.iter().find(|r| r.kind == Kind::Call).unwrap().node
                ),
                "{reasons:?}"
            );
            assert_eq!(order.len(), ops.len());
            assert!(ops.iter().any(|op| op.call.is_some()));
        }
    }

    #[test]
    fn registration_kinds_and_implicit_roles() {
        use Grammar::*;
        for grammar in [Typescript, Tsx, Python] {
            let (root, block, params, source) = if grammar == Python {
                ("module", "block", "parameters", "def f(x):\n return g(x)")
            } else {
                (
                    "program",
                    "statement_block",
                    "formal_parameters",
                    "function f(x) {return g(x)}",
                )
            };
            let candidate = Adapter {
                grammar,
                version: VERSION,
                rules: rules::baseline(grammar).unwrap(),
                hooks: if grammar == Python { PY } else { TS },
            };
            check(&candidate).unwrap();
            let path = RepoPath::new("demo").unwrap();
            let files = [(grammar, &path, source.as_bytes())];
            let results = universal::with_index(&files, |index, root| {
                walk::collect_with(&candidate, &index, root)
            });
            let (ops, _, reasons) = results[0].as_ref().unwrap().as_ref().unwrap();
            assert!(reasons.is_empty(), "{reasons:?}");
            assert_eq!((ops[0].kind, ops[0].role), (Kind::Module, Role::Root));
            for (parent, role) in [
                (Kind::Module, Role::Statement),
                (Kind::Block, Role::Statement),
                (Kind::Parameters, Role::Parameter),
                (Kind::Return, Role::Value),
                (Kind::Arguments, Role::Argument),
            ] {
                let roles: Vec<_> = ops
                    .iter()
                    .filter(|op| {
                        op.role != Role::Token && op.parent.is_some_and(|i| ops[i].kind == parent)
                    })
                    .map(|op| op.role)
                    .collect();
                assert_eq!(roles, [role], "{grammar:?} {parent:?}");
            }

            // Mutate the declaration before publication, without comparing it
            // to the registered adapter. Keep exactly one root in the swap.
            let mut cases = vec![
                (params, Kind::Arguments),
                ("return_statement", Kind::Arguments),
                (root, Kind::Name),
                ("identifier", Kind::Literal),
                (block, Kind::Arguments),
            ];
            if grammar == Python {
                cases.push(("lambda_parameters", Kind::Arguments));
            }
            for (node, kind) in cases {
                let mut rules = candidate.rules.to_vec();
                rules.iter_mut().find(|r| r.node == node).unwrap().kind = kind;
                if node == root {
                    rules
                        .iter_mut()
                        .find(|r| r.node == "identifier")
                        .unwrap()
                        .kind = Kind::Module;
                }
                let altered = Adapter {
                    rules: rules.leak(),
                    ..candidate
                };
                assert!(check(&altered).is_err(), "{grammar:?} {node} as {kind:?}");
            }
        }
    }

    #[test]
    fn independent_operand_checks() {
        let mut method = JAVA.rules[2];
        for fields in [
            &[
                ("object", Role::Callee, true),
                ("name", Role::Receiver, false),
                ("arguments", Role::Arguments, true),
            ][..],
            &[
                ("name", Role::Callee, true),
                ("arguments", Role::Arguments, false),
            ],
            &[
                ("name", Role::Callee, true),
                ("name", Role::Callee, true),
                ("arguments", Role::Arguments, true),
            ],
        ] {
            method.fields = fields;
            assert!(operands(JAVA.grammar, &method, None).is_err());
        }
        for positions in [
            &[(0, Role::Arguments), (1, Role::Callee)][..],
            &[(0, Role::Callee), (0, Role::Arguments)],
            &[(0, Role::Callee)],
        ] {
            let hook = Hook {
                positions,
                ..KOTLIN.hooks[0]
            };
            assert!(operands(KOTLIN.grammar, &KOTLIN.rules[1], Some(&hook)).is_err());
        }
    }
}
