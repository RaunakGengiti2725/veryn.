//! Fixture-local policy (IMPLEMENTATION_PLAN.md §7.5, milestone A4): a strict subset of
//! the future `.veryn/policy.toml`, `schema_version = 0`.
//!
//! [`parse`] turns policy text into a validated [`Policy`] or one specific
//! [`PolicyError`]. It runs in three steps, each in its own module:
//! 1. `parse` reads the TOML and checks the shape of every section: known keys only,
//!    required keys present, value types, and the syntax of roles, atoms, triggers, and
//!    names.
//! 2. `validate` checks the rules against each other: duplicates, overlapping callees,
//!    roles, predicate definitions and arities, action constants, variable safety, and
//!    implication cycles.
//! 3. `digest` writes the canonical document and derives the policy version from it.
//!
//! [`parse_project`] also accepts `{ lang, name, module? }` on guards and
//! explicit sinks. These entries only produce [`SyntaxObservation`] values.
//! Use [`ProjectPolicy::legacy`] for the independently checked executable policy.
//!
//! # The A4 subset
//!
//! Top-level keys: `schema_version` (must be `0`), then the arrays of tables
//! `entrypoint`, `guard`, `implies`, `predicate`, `loader`, `non_guard`, and `sink`. Any
//! other key, at any level, is [`PolicyError::UnknownKey`].
//!
//! | Section | Keys (`?` optional) |
//! |---|---|
//! | `entrypoint` | `match = { file, export }` or `{ file, symbol }`; `principal = "param:N[.field]"`; `principal_id? = "param:N.field[.field]..."`; `context?` |
//! | `guard` | `callee`; `kind`; `establishes = { pred, args }`; `arity?`; `context?` |
//! | `implies` | `from = "P(x, y)"`; `to = "Q(x, 'action', y)"`; `context?` |
//! | `predicate` | `name`; `invalidated_by`; `context?` |
//! | `loader` | `callee`; `returns_row = { table, key_arg }`; `arity?`; `context?` |
//! | `non_guard` | `callee`; `pure?` (default `false`); `context?` |
//! | sink (explicit) | callee, action, resource, arity?, context? |
//! | sink (SQL) | `callee`; `sql_arg`; `params_arg` or `params_from_arg`; `dialect`; `tables.<name> = { key, action_for, parent_key?, alternate_keys?, reference?, owner? }`, where `reference = { kinds = ["SELECT"], reason }` and `owner = { column, actions }`; `arity?`; `context?` |
//!
//! A callee is `{ import, name, method? }`. Guard roles are `arg:N`, `arg:N.field`, and
//! `ret`. An implication is one premise and one conclusion; terms are variables or
//! quoted action constants (`'update'`).
//!
//! Choices this subset makes beyond the text of §7.5, each recorded in §19 (A4):
//! - **`arity` (optional) on `guard`, `loader`, and `sink`.** The callee's parameter
//!   count, so that a role like `arg:9` on a two-parameter guard is rejected here
//!   ([`PolicyError::RoleOutOfRange`]). Without it, argument positions are checked at
//!   each call site from A6a/CP1a on, where a missing argument can only make a result
//!   `Unknown`, never a pass.
//! - Explicit sinks require action and resource. SQL keys cannot be mixed with them.
//! - **Cycles are found on the predicate graph** (`from` predicate → `to` predicate), so
//!   a rule like `Allowed(p, 'admin', r) -> Allowed(p, 'update', r)` is a self-loop and
//!   is rejected. Action hierarchies are an open item.
//! - **One rule per callee.** A callee matched by two of `guard`, `loader`, `non_guard`,
//!   and `sink` is [`PolicyError::OverlappingCallee`]: "policy rules beat summaries"
//!   assumes exactly one rule models each call.
//! - **`context` is accepted on every section.** Entries are non-empty strings kept
//!   verbatim. `context = []` means the same as no `context` key.
//!
//! # Error order
//!
//! When a document has several problems, the first one found is reported, so every
//! document has exactly one error:
//! 1. TOML syntax.
//! 2. `schema_version`: present, an integer, equal to 0.
//! 3. Shape, in document order: top-level keys, then sections in the order of the table
//!    above, entries in array order. Within a table, unknown keys come first (in byte
//!    order of the key, not source order), then each listed key in the order of the
//!    table above.
//! 4. Cross-rule checks, in this order:
//!    1. Duplicate rules, section by section in document order.
//!    2. Callees matched by rules in two sections.
//!    3. Each guard, in order: `ret` only in `returns_checked` guards, `ret` present in
//!       them, argument roles below the declared `arity`, the predicate's arity, and a
//!       constant action for `Allowed`.
//!    4. Loader and sink argument indices below their declared `arity`.
//!    5. Each implication, in order, `from` then `to`: the predicate is defined, its
//!       arity matches, the action position holds a constant and every other position a
//!       variable. Then every variable of `to` occurs in `from`.
//!    6. Each `[[predicate]]` entry names a defined predicate.
//!    7. No cycle in the predicate graph (`from` predicate → `to` predicate).
//!
//! A predicate is defined if it is built in or some guard establishes it (§7.5); one
//! used only in `[[implies]]` or `[[predicate]]` is undefined. The first guard to
//! establish a predicate fixes its arity. Built-in arities are fixed
//! ([`BuiltinPredicate::arity`]).

mod digest;
pub mod model;
mod parse;
mod project;
pub mod selectors;
pub use project::{
    ProjectPolicy, SyntaxCallee, SyntaxGuard, SyntaxObservation, SyntaxSink, parse_project,
};
mod validate;

#[cfg(test)]
pub(crate) mod test_fixtures;

use veryn_core::id::RepoPathError;

pub use model::{
    ArgRole, Atom, BuiltinPredicate, CalleePattern, Dialect, EntryTarget, Entrypoint, ExplicitSink,
    Guard, GuardFact, GuardKind, Implication, Loader, NonGuard, ParamRole, Policy, PolicyRule,
    PredicateInfo, RowReturn, RuleRef, Section, SinkTable, SqlSink, StatementKind, Term, Trigger,
};

/// The value type a key needed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Expected {
    /// A string.
    String,
    /// An integer.
    Integer,
    /// `true` or `false`.
    Boolean,
    /// A table.
    Table,
    /// An array.
    Array,
    /// An array of tables (`[[section]]`).
    ArrayOfTables,
}

impl Expected {
    /// The written name, as used in error messages.
    pub fn as_str(self) -> &'static str {
        match self {
            Expected::String => "string",
            Expected::Integer => "integer",
            Expected::Boolean => "boolean",
            Expected::Table => "table",
            Expected::Array => "array",
            Expected::ArrayOfTables => "array of tables",
        }
    }
}

impl std::fmt::Display for Expected {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Why a policy was rejected. Every check has its own variant.
///
/// `at` is the path of the offending value in the document, such as
/// `guard[1].establishes.args[0]`, with 0-based array indices. [`ROOT`] is the
/// document itself.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum PolicyError {
    /// The text is not valid TOML (this includes a key defined twice in one table).
    #[error("policy is not valid TOML: {message}")]
    Syntax {
        /// The TOML parser's message, with line and column.
        message: String,
    },
    /// `schema_version` is an integer other than 0.
    #[error("unsupported schema_version {found}; this analyzer reads schema_version 0")]
    UnsupportedSchemaVersion {
        /// The version found.
        found: i64,
    },
    /// One rule contains keys from both forms.
    #[error("{at}: cannot mix explicit and SQL sink keys")]
    MixedSinkForms { at: String },
    /// A key outside the supported subset.
    #[error("{at}: unknown key `{key}`")]
    UnknownKey {
        /// The table holding the key.
        at: String,
        /// The key.
        key: String,
    },
    /// A required key is absent.
    #[error("{at}: missing key `{key}`")]
    MissingKey {
        /// The table that should hold the key.
        at: String,
        /// The key.
        key: String,
    },
    /// A value has the wrong type.
    #[error("{at}: expected {expected}")]
    WrongType {
        /// The value.
        at: String,
        /// The type needed.
        expected: Expected,
    },
    /// A value outside a closed vocabulary (guard kind, trigger, dialect, statement kind).
    #[error("{at}: unknown value `{value}`")]
    UnknownVariant {
        /// The value.
        at: String,
        /// The text found.
        value: String,
    },
    /// An integer outside `0..=u32::MAX`.
    #[error("{at}: integer {value} is out of range (0 to 4294967295)")]
    IntegerOutOfRange {
        /// The value.
        at: String,
        /// The integer found.
        value: i64,
    },
    /// An empty string, or an empty table or array that must have entries.
    #[error("{at}: must not be empty")]
    EmptyValue {
        /// The value.
        at: String,
    },
    /// A predicate name that is not an identifier, a callee name or method that is not a
    /// field name (`[A-Za-z_$][A-Za-z0-9_$]*`, so never containing `.`), or an action name
    /// with characters outside `[A-Za-z0-9_.:-]`.
    #[error("{at}: invalid name `{value}`")]
    InvalidName {
        /// The value.
        at: String,
        /// The text found.
        value: String,
    },
    /// A role that is not `arg:N`, `arg:N.field`, `ret` (guards) or `param:N`,
    /// `param:N.field` (entrypoints).
    #[error("{at}: {reason}")]
    InvalidSinkKey { at: String, reason: &'static str },
    /// A `principal_id` that is not a path of fields from the rule's `principal`, so it
    /// would speak of another person.
    #[error("{at}: `{value}` must start with the principal `{principal}`")]
    PrincipalIdOutsidePrincipal {
        /// The `principal_id`.
        at: String,
        /// The text found.
        value: String,
        /// The rule's `principal`.
        principal: String,
    },
    #[error("{at}: malformed role `{value}`")]
    MalformedRole {
        /// The value.
        at: String,
        /// The text found.
        value: String,
    },
    /// An implication atom that is not `Pred(term, …)`.
    #[error("{at}: malformed atom `{value}`")]
    MalformedAtom {
        /// The value.
        at: String,
        /// The text found.
        value: String,
    },
    /// An entrypoint file that is not a canonical repository path.
    #[error("{at}: invalid repository path `{value}`: {reason}")]
    InvalidPath {
        /// The value.
        at: String,
        /// The text found.
        value: String,
        /// Why it is not a repository path.
        reason: RepoPathError,
    },
    /// A table needs exactly one of two keys and has both or neither.
    #[error("{at}: needs exactly one of `{first}` and `{second}`")]
    ExactlyOneOf {
        /// The table.
        at: String,
        /// The first key.
        first: &'static str,
        /// The second key.
        second: &'static str,
    },
    /// A list that is a set (`invalidated_by`, `context`) names one entry twice.
    #[error("{at}: `{value}` is listed twice")]
    DuplicateEntry {
        /// The second occurrence.
        at: String,
        /// The repeated entry.
        value: String,
    },
    /// Two rules in one section have the same identity: the same function for
    /// entrypoints, the same callee for callee-matching rules, the same name for
    /// predicates, and the same rule up to variable renaming for implications.
    #[error("{second} duplicates {first}")]
    DuplicateRule {
        /// The earlier rule.
        first: String,
        /// The later rule.
        second: String,
    },
    /// Two callee-matching rules in different sections match the same callee.
    #[error("{second} matches callee {callee}, already matched by {first}")]
    OverlappingCallee {
        /// The callee.
        callee: String,
        /// The earlier rule.
        first: String,
        /// The later rule.
        second: String,
    },
    /// `ret` in a guard whose kind is not `returns_checked`.
    #[error("{at}: role `ret` needs kind `returns_checked`, not `{kind}`")]
    ReturnRoleUnavailable {
        /// The role.
        at: String,
        /// The guard's kind.
        kind: GuardKind,
    },
    /// A `returns_checked` guard whose fact does not mention `ret`.
    #[error("{at}: a `returns_checked` guard must establish a fact about `ret`")]
    ReturnRoleMissing {
        /// The guard's `establishes.args`.
        at: String,
    },
    /// An argument position at or beyond the rule's declared `arity`.
    #[error("{at}: role `{role}` is out of range for arity {arity}")]
    RoleOutOfRange {
        /// The role or index.
        at: String,
        /// The role, written `arg:N`.
        role: String,
        /// The declared arity.
        arity: u32,
    },
    /// A predicate that is neither built in nor established by any guard.
    #[error("{at}: undefined predicate `{name}`")]
    UndefinedPredicate {
        /// Where it is used.
        at: String,
        /// The predicate.
        name: String,
    },
    /// A predicate used with a different number of arguments than its definition.
    #[error("{at}: `{name}` takes {expected} arguments, found {found}")]
    ArityMismatch {
        /// Where it is used.
        at: String,
        /// The predicate.
        name: String,
        /// Its arity.
        expected: u32,
        /// The number of arguments found.
        found: u32,
    },
    /// The action position of `Allowed` holds a variable or a role instead of a quoted
    /// action constant.
    #[error("{at}: the action of `Allowed` must be a quoted constant")]
    ActionNotConstant {
        /// The term or role.
        at: String,
    },
    /// A quoted constant in a position that holds a value, not an action.
    #[error("{at}: constant in position {position}, which is not an action position")]
    ConstantOutsideAction {
        /// The atom.
        at: String,
        /// The 0-based position.
        position: u32,
    },
    /// A variable in `to` that does not occur in `from`.
    #[error("{at}: variable `{variable}` does not occur in `from`")]
    UnboundVariable {
        /// The conclusion.
        at: String,
        /// The variable, as written.
        variable: String,
    },
    /// Implications form a cycle in the predicate graph.
    #[error("implication cycle: {}", cycle_text(.cycle))]
    ImplicationCycle {
        /// The predicates on the cycle, in edge order, starting at the smallest name. A
        /// self-loop lists one predicate.
        cycle: Vec<String>,
    },
}

/// `A -> B -> A`: the cycle closed back on its first predicate (`P -> P` for a self-loop).
fn cycle_text(cycle: &[String]) -> String {
    let mut text = cycle.join(" -> ");
    if let Some(first) = cycle.first() {
        text.push_str(" -> ");
        text.push_str(first);
    }
    text
}

/// The path of the document root in [`PolicyError`] locations.
pub const ROOT: &str = "<root>";

/// Parses and validates a policy document.
///
/// Returns the validated [`Policy`], whose [`Policy::version`] depends only on the
/// meaning of the document: never on key order, whitespace, comments, rule order,
/// quoting, implication variable names, or explicitly written defaults.
pub fn parse(text: &str) -> Result<Policy, PolicyError> {
    let document = self::parse::parse_document(text)?;
    validate::validate(document)
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, BTreeSet};

    use veryn_core::evidence::UnknownCause;

    use super::test_fixtures::{CP01_WITHOUT_SINK, PLAN_6_2, accepted, plan_plus};
    use super::*;

    fn strings(items: &[&str]) -> Vec<String> {
        items.iter().map(|item| (*item).to_owned()).collect()
    }

    #[test]
    fn plan_6_2_parses_to_the_expected_model() {
        let policy = accepted(PLAN_6_2);
        let keys = |refs: Vec<RuleRef>| refs.into_iter().map(|r| r.to_string()).collect::<Vec<_>>();

        assert_eq!(
            keys(
                policy
                    .entrypoints()
                    .iter()
                    .map(PolicyRule::rule_ref)
                    .collect()
            ),
            ["entrypoint:src/workspace.ts:export=updateWorkspace"]
        );
        assert_eq!(policy.entrypoints()[0].principal.to_string(), "param:0");

        assert_eq!(
            keys(policy.guards().iter().map(PolicyRule::rule_ref).collect()),
            [
                "guard:import(\"./auth\").requireServiceWrite",
                "guard:import(\"./auth\").requireWorkspaceAdmin"
            ]
        );
        for guard in policy.guards() {
            assert_eq!(guard.kind, GuardKind::AsyncThrows);
            assert_eq!(guard.arity, None);
            let roles: Vec<String> = guard
                .establishes
                .args
                .iter()
                .map(ToString::to_string)
                .collect();
            assert_eq!(roles, ["arg:0", "arg:1"]);
        }

        let rules: Vec<String> = policy
            .implications()
            .iter()
            .map(ToString::to_string)
            .collect();
        assert_eq!(
            rules,
            [
                "ServiceWrite(v0, v1) -> Allowed(v0, 'update', v1)",
                "WorkspaceAdmin(v0, v1) -> Allowed(v0, 'update', v1)"
            ]
        );

        let defined: Vec<&str> = policy.predicates().keys().map(String::as_str).collect();
        assert_eq!(
            defined,
            [
                "Allowed",
                "Authenticated",
                "Equal",
                "InTx",
                "MemberOf",
                "ServiceWrite",
                "WithinRoot",
                "WorkspaceAdmin"
            ]
        );
        let admin = policy.predicate("WorkspaceAdmin").cloned();
        assert_eq!(
            admin,
            Some(PredicateInfo {
                arity: 2,
                invalidated_by: BTreeSet::from([
                    Trigger::AliasMutation,
                    Trigger::Await,
                    Trigger::FieldWrite(None)
                ]),
                context: BTreeSet::new(),
            })
        );
        assert_eq!(
            policy
                .predicate("ServiceWrite")
                .map(|info| &info.invalidated_by),
            Some(&Trigger::default_set())
        );
        assert_eq!(policy.predicate("Allowed").map(|info| info.arity), Some(3));
        assert_eq!(policy.predicate("Undefined"), None);

        assert_eq!(
            policy
                .loaders()
                .iter()
                .map(|l| &l.returns_row)
                .collect::<Vec<_>>(),
            [&RowReturn {
                table: "workspaces".to_owned(),
                key_arg: 0
            }]
        );
        assert!(policy.non_guards().is_empty());

        let [sink] = policy.sinks() else {
            panic!("one sink expected: {:?}", policy.sinks());
        };
        assert_eq!(sink.callee.to_string(), "import(\"./db\").db.query");
        assert_eq!(
            (
                sink.sql_arg,
                sink.params_arg,
                sink.params_from_arg,
                sink.dialect
            ),
            (0, Some(1), None, Dialect::Postgres)
        );
        let expected_tables = BTreeMap::from([(
            "workspaces".to_owned(),
            SinkTable {
                key: "id".to_owned(),
                action_for: BTreeMap::from([
                    (StatementKind::Delete, "delete".to_owned()),
                    (StatementKind::Update, "update".to_owned()),
                ]),
                parent_key: None,
                alternate_keys: Vec::new(),
                reference: None,
                owner: None,
            },
        )]);
        assert_eq!(sink.tables, expected_tables);

        assert!(policy.context_unsupported_rules().is_empty());
        assert_eq!(
            policy.canonical_document().lines().next(),
            Some("{"),
            "the pretty document starts with the object"
        );
    }

    #[test]
    fn the_cp1b_policy_without_its_explicit_sink_parses() {
        let policy = accepted(CP01_WITHOUT_SINK);
        assert_eq!(policy.entrypoints().len(), 3);
        let [non_guard] = policy.non_guards() else {
            panic!("one non_guard expected");
        };
        assert!(non_guard.pure);
        assert_eq!(
            non_guard.callee.to_string(),
            "import(\"./db\").loadWorkspace"
        );
        assert!(policy.sinks().is_empty());
        assert!(policy.loaders().is_empty());
    }

    /// [`PLAN_6_2`] with `context` on one rule of every section (the second guard and
    /// implication only), and a `non_guard` with context.
    fn plan_with_context() -> Policy {
        let mut text = plan_plus(
            "[[non_guard]]\ncallee = { import = \"./log\", name = \"audit\" }\ncontext = [\"Tenant\"]\n",
        );
        for (old, new) in [
            (
                "principal = \"param:0\"",
                "principal = \"param:0\"\ncontext = [\"Tenant\"]",
            ),
            (
                "establishes = { pred = \"WorkspaceAdmin\", args = [\"arg:0\", \"arg:1\"] }",
                "establishes = { pred = \"WorkspaceAdmin\", args = [\"arg:0\", \"arg:1\"] }\ncontext = [\"Region\", \"Tenant\"]",
            ),
            (
                "from = \"WorkspaceAdmin(p, r)\"",
                "from = \"WorkspaceAdmin(p, r)\"\ncontext = [\"Region\"]",
            ),
            (
                "name = \"WorkspaceAdmin\"",
                "name = \"WorkspaceAdmin\"\ncontext = [\"Tenant\"]",
            ),
            (
                "returns_row = { table = \"workspaces\", key_arg = 0 }",
                "returns_row = { table = \"workspaces\", key_arg = 0 }\ncontext = [\"Tenant\"]",
            ),
            (
                "dialect = \"postgres\"",
                "dialect = \"postgres\"\ncontext = [\"Tenant\"]",
            ),
        ] {
            assert_eq!(text.matches(old).count(), 1, "{old:?}");
            text = text.replacen(old, new, 1);
        }
        accepted(&text)
    }

    #[test]
    fn context_on_any_rule_is_kept_and_makes_the_rule_unsupported() {
        let policy = plan_with_context();
        let unsupported: Vec<String> = policy
            .context_unsupported_rules()
            .iter()
            .map(ToString::to_string)
            .collect();
        assert_eq!(
            unsupported,
            [
                "entrypoint:src/workspace.ts:export=updateWorkspace",
                "guard:import(\"./auth\").requireWorkspaceAdmin",
                "implies:WorkspaceAdmin(v0, v1) -> Allowed(v0, 'update', v1)",
                "loader:import(\"./db\").db.loadWorkspace",
                "non_guard:import(\"./log\").audit",
                "predicate:WorkspaceAdmin",
                "sink:import(\"./db\").db.query",
            ]
        );

        let unsupported = Some(UnknownCause::ContextUnsupported);
        assert_eq!(policy.entrypoints()[0].unsupported_cause(), unsupported);
        let guards: Vec<_> = policy
            .guards()
            .iter()
            .map(PolicyRule::unsupported_cause)
            .collect();
        assert_eq!(guards, [None, unsupported]);
        let rules: Vec<_> = policy
            .implications()
            .iter()
            .map(PolicyRule::unsupported_cause)
            .collect();
        assert_eq!(rules, [None, unsupported]);
        assert_eq!(policy.loaders()[0].unsupported_cause(), unsupported);
        assert_eq!(policy.non_guards()[0].unsupported_cause(), unsupported);
        assert_eq!(policy.sinks()[0].unsupported_cause(), unsupported);
        assert_eq!(
            policy
                .predicate("WorkspaceAdmin")
                .and_then(PredicateInfo::unsupported_cause),
            unsupported
        );
        assert_eq!(
            policy
                .predicate("ServiceWrite")
                .and_then(PredicateInfo::unsupported_cause),
            None
        );

        // Context predicates are kept verbatim, as a set.
        assert_eq!(
            policy.guards()[1]
                .context
                .iter()
                .cloned()
                .collect::<Vec<_>>(),
            strings(&["Region", "Tenant"])
        );
        assert_ne!(policy.version(), accepted(PLAN_6_2).version());
    }

    #[test]
    fn errors_name_the_location_and_the_problem() {
        let cases = [
            (
                PolicyError::UnknownKey {
                    at: "guard[1].callee".to_owned(),
                    key: "methd".to_owned(),
                },
                "guard[1].callee: unknown key `methd`",
            ),
            (
                PolicyError::RoleOutOfRange {
                    at: "guard[0].establishes.args[1]".to_owned(),
                    role: "arg:9".to_owned(),
                    arity: 2,
                },
                "guard[0].establishes.args[1]: role `arg:9` is out of range for arity 2",
            ),
            (
                PolicyError::WrongType {
                    at: "implies".to_owned(),
                    expected: Expected::ArrayOfTables,
                },
                "implies: expected array of tables",
            ),
            (
                PolicyError::ImplicationCycle {
                    cycle: strings(&["A", "B", "C"]),
                },
                "implication cycle: A -> B -> C -> A",
            ),
            (
                PolicyError::ImplicationCycle {
                    cycle: strings(&["Allowed"]),
                },
                "implication cycle: Allowed -> Allowed",
            ),
            (
                PolicyError::ReturnRoleUnavailable {
                    at: "guard[0].establishes.args[0]".to_owned(),
                    kind: GuardKind::AsyncThrows,
                },
                "guard[0].establishes.args[0]: role `ret` needs kind `returns_checked`, not `async_throws`",
            ),
        ];
        for (error, expected) in cases {
            assert_eq!(error.to_string(), expected);
        }
    }
}
