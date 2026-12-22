//! The validated policy model (IMPLEMENTATION_PLAN.md §7.5, fixture-local `schema_version = 0`).
//!
//! A [`Policy`] is only built by [`super::parse`], which rejects anything outside the supported
//! subset. Every section is kept in canonical order (sorted by the compact canonical
//! bytes of each rule), so two documents with the same meaning produce equal models and
//! the same [`Policy::version`].
//!
//! Spellings follow the policy document: guard kinds, triggers, and dialects are written
//! as in TOML (`"async_throws"`, `"field_write:tenantId"`, `"postgres"`), SQL statement
//! kinds in upper case (`"UPDATE"`), roles as `"arg:0.user"`, `"ret"`, or `"param:0"`.
//!
//! The predicate and invalidation types here are the policy's own vocabulary. The
//! analysis-side `PredicateKind` and `InvalidationKind` of §8.2 live in
//! `veryn-core::fact` from A6a and are built from these.

use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use veryn_core::canon::{CanonicalKey, ToCanonical, ValueWriter, Written};
use veryn_core::evidence::UnknownCause;
use veryn_core::id::{ContentDigest, RepoPath};
use veryn_core::ir::{Callee, Field};

/// Defines a fieldless label enum with one written name per variant. `Ord` is the byte
/// order of the written names, so sets and maps of labels print sorted by name.
macro_rules! label_enum {
    (
        $(#[$meta:meta])*
        pub enum $name:ident {
            $( $(#[$vmeta:meta])* $variant:ident => $text:literal, )+
        }
    ) => {
        $(#[$meta])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        pub enum $name {
            $( $(#[$vmeta])* $variant, )+
        }

        impl $name {
            /// Every variant, in declaration order.
            pub const ALL: &'static [Self] = &[$( Self::$variant ),+];

            /// The written name.
            pub fn as_str(self) -> &'static str {
                match self {
                    $( Self::$variant => $text, )+
                }
            }

            /// The variant written as `name`, if any.
            pub fn from_name(name: &str) -> Option<Self> {
                match name {
                    $( $text => Some(Self::$variant), )+
                    _ => None,
                }
            }
        }

        /// Byte order of the written names.
        impl Ord for $name {
            fn cmp(&self, other: &Self) -> Ordering {
                self.as_str().cmp(other.as_str())
            }
        }

        impl PartialOrd for $name {
            fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
                Some(self.cmp(other))
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(self.as_str())
            }
        }

        impl ToCanonical for $name {
            fn write_canonical(&self, out: ValueWriter<'_>) -> Written {
                out.str(self.as_str())
            }
        }
    };
}

label_enum! {
    /// The section of the policy document a rule comes from.
    pub enum Section {
        Entrypoint => "entrypoint",
        Guard => "guard",
        Implies => "implies",
        Predicate => "predicate",
        Loader => "loader",
        NonGuard => "non_guard",
        Sink => "sink",
    }
}

label_enum! {
    /// How a guard establishes its fact (§7.5 "Guard kinds").
    pub enum GuardKind {
        /// The fact holds on the call's normal successor.
        Throws => "throws",
        /// The fact holds after an `Await` of the call's promise.
        AsyncThrows => "async_throws",
        /// The fact holds on the edge where the returned value is truthy.
        ReturnsBool => "returns_bool",
        /// As `returns_bool`, after awaiting the returned promise.
        AsyncReturnsBool => "async_returns_bool",
        /// The fact holds about the return value (role `ret`).
        ReturnsChecked => "returns_checked",
    }
}

label_enum! {
    /// SQL dialect of a SQL-form sink (§7.5; the sqlparser dialects of §1.4).
    pub enum Dialect {
        Generic => "generic",
        MySql => "mysql",
        Postgres => "postgres",
        Sqlite => "sqlite",
    }
}

label_enum! {
    /// SQL statement kind, the key of a sink table's `action_for` map.
    pub enum StatementKind {
        Delete => "DELETE",
        Insert => "INSERT",
        Select => "SELECT",
        Update => "UPDATE",
    }
}

/// Written as the upper-case statement name; `Ord` is that name's byte order.
impl CanonicalKey for StatementKind {
    fn as_key(&self) -> &str {
        self.as_str()
    }
}

label_enum! {
    /// Built-in predicates (§7.5). Each is always defined, with a fixed arity.
    pub enum BuiltinPredicate {
        Allowed => "Allowed",
        Authenticated => "Authenticated",
        Equal => "Equal",
        InTx => "InTx",
        MemberOf => "MemberOf",
        WithinRoot => "WithinRoot",
    }
}

impl BuiltinPredicate {
    /// Fixed arity.
    /// - `Allowed(principal, 'action', resource)`: 3, as written in §6.2 and §7.5. The
    ///   context of spec §3.1 is not a policy argument; rules that need one are
    ///   `ContextUnsupported` in Phase A.
    /// - `Equal(a, b)`: 2 (§7.5 loaders).
    /// - `Authenticated(principal)`: 1 (spec §12.1 fixture 1).
    /// - `MemberOf(principal, group)`, `WithinRoot(path, root)`: 2, and `InTx(handle)`: 1.
    ///   These three are proposals: Phase A gives them no semantics.
    pub fn arity(self) -> u32 {
        match self {
            Self::Allowed => 3,
            Self::Equal | Self::MemberOf | Self::WithinRoot => 2,
            Self::Authenticated | Self::InTx => 1,
        }
    }

    /// The position holding the action constant, if the predicate has one. Only
    /// `Allowed` does: position 1.
    pub fn action_position(self) -> Option<usize> {
        match self {
            Self::Allowed => Some(1),
            _ => None,
        }
    }
}

/// The action position of predicate `name`, if it has one.
pub fn action_position(name: &str) -> Option<usize> {
    BuiltinPredicate::from_name(name).and_then(BuiltinPredicate::action_position)
}

/// An invalidation trigger of a `[[predicate]]` entry (§7.5).
///
/// Reassignment is not listed: it always invalidates, because the new value is fresh.
/// Declaration order is the byte order of the written forms (`alias_mutation` <
/// `await` < `field_write` < `field_write:<name>`), so the derived `Ord` sorts sets by
/// their written text.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Trigger {
    /// `alias_mutation`.
    AliasMutation,
    /// `await`.
    Await,
    /// `field_write` (any field, `None`) or `field_write:<name>`.
    FieldWrite(Option<String>),
}

impl Trigger {
    /// The triggers of a predicate with no `[[predicate]]` entry:
    /// `{field_write, alias_mutation}`.
    pub fn default_set() -> BTreeSet<Trigger> {
        BTreeSet::from([Trigger::AliasMutation, Trigger::FieldWrite(None)])
    }
}

impl fmt::Display for Trigger {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Trigger::AliasMutation => f.write_str("alias_mutation"),
            Trigger::Await => f.write_str("await"),
            Trigger::FieldWrite(None) => f.write_str("field_write"),
            Trigger::FieldWrite(Some(field)) => write!(f, "field_write:{field}"),
        }
    }
}

impl ToCanonical for Trigger {
    fn write_canonical(&self, out: ValueWriter<'_>) -> Written {
        out.str(&self.to_string())
    }
}

/// A role in a guard's `establishes.args`: `arg:N`, `arg:N.field`, or `ret`.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ArgRole {
    /// Argument `index` of the guard call, or field `field` of it.
    Arg { index: u32, field: Option<String> },
    /// The guard's return value (`returns_checked` only).
    Ret,
}

impl fmt::Display for ArgRole {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ArgRole::Arg { index, field: None } => write!(f, "arg:{index}"),
            ArgRole::Arg {
                index,
                field: Some(field),
            } => write!(f, "arg:{index}.{field}"),
            ArgRole::Ret => f.write_str("ret"),
        }
    }
}

impl ToCanonical for ArgRole {
    fn write_canonical(&self, out: ValueWriter<'_>) -> Written {
        out.str(&self.to_string())
    }
}

/// A role of an entrypoint: a parameter, or a path of fields from it. `principal` is
/// `param:N` or `param:N.field`, `principal_id` is `param:N` with one to four fields.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ParamRole {
    /// Parameter position of the entry function.
    pub index: u32,
    /// The fields read from that parameter, outermost first (`param:0.user` has one).
    pub fields: Vec<String>,
}

impl ParamRole {
    /// Whether this path is `base` itself or a path of fields from it. Compared field by
    /// field, so `param:0.username` does not start with `param:0.user`.
    pub fn starts_with(&self, base: &ParamRole) -> bool {
        self.index == base.index && self.fields.starts_with(&base.fields)
    }
}

impl fmt::Display for ParamRole {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "param:{}", self.index)?;
        self.fields
            .iter()
            .try_for_each(|field| write!(f, ".{field}"))
    }
}

impl ToCanonical for ParamRole {
    fn write_canonical(&self, out: ValueWriter<'_>) -> Written {
        out.str(&self.to_string())
    }
}

/// A term of an implication atom: a variable or a quoted action constant.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Term {
    /// A variable. In a validated policy, variables are renamed `v0`, `v1`, … in order of
    /// first occurrence in `from`, so the model and the digest never depend on the
    /// names a document chose.
    Var(String),
    /// An action constant, written `'update'` in the document (without the quotes here).
    Const(String),
}

impl fmt::Display for Term {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Term::Var(name) => f.write_str(name),
            Term::Const(text) => write!(f, "'{text}'"),
        }
    }
}

impl ToCanonical for Term {
    fn write_canonical(&self, out: ValueWriter<'_>) -> Written {
        out.object(|members| match self {
            Term::Var(name) => members.field("var", name),
            Term::Const(text) => members.field("const", text),
        })
    }
}

/// `Pred(t0, t1, …)` in an implication.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Atom {
    /// Predicate name.
    pub pred: String,
    /// Terms, in position order.
    pub args: Vec<Term>,
}
veryn_core::canonical_struct!(Atom { pred, args });

impl fmt::Display for Atom {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}(", self.pred)?;
        for (index, arg) in self.args.iter().enumerate() {
            if index > 0 {
                f.write_str(", ")?;
            }
            write!(f, "{arg}")?;
        }
        f.write_str(")")
    }
}

/// Which calls a callee-matching rule models: an import specifier, the imported name,
/// and an optional method on it (`import("./db").db.query`).
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CalleePattern {
    /// The import specifier, as written in the source (`"./auth"`).
    pub import: String,
    /// The imported binding (`"requireServiceWrite"`, `"default"`). A field name: never
    /// contains `.`.
    pub name: String,
    /// A method called on the imported binding (`db.query`). A field name: never contains
    /// `.`.
    pub method: Option<String>,
}
veryn_core::canonical_struct!(CalleePattern {
    import,
    name,
    method
});

impl CalleePattern {
    /// The call that this pattern matches.
    pub(crate) fn to_callee(&self) -> Callee {
        Callee::Import {
            specifier: self.import.clone(),
            imported_name: self.name.clone(),
            member_path: self.method.iter().map(Field::new).collect(),
        }
    }
}

impl fmt::Display for CalleePattern {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "import(\"{}\").{}", self.import, self.name)?;
        if let Some(method) = &self.method {
            write!(f, ".{method}")?;
        }
        Ok(())
    }
}

/// What an entrypoint names in its file.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum EntryTarget {
    /// An export name (`match = { file, export }`).
    Export(String),
    /// A qualified symbol (`match = { file, symbol }`).
    Symbol(String),
}

/// `[[entrypoint]]`: obligations are compiled for sinks in this function.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Entrypoint {
    /// The file holding the function.
    pub file: RepoPath,
    /// The function within the file.
    pub target: EntryTarget,
    /// With [`EntryTarget::Symbol`] only: the one function with that qualified
    /// symbol and this disambiguator (sibling closures share a symbol).
    pub disambiguator: Option<u32>,
    /// The principal's role.
    pub principal: ParamRole,
    /// The path that holds the principal's id when the function starts. It has at least
    /// one field, starts with `principal`, and is never derived from it.
    pub principal_id: Option<ParamRole>,
    /// Context predicates the rule needs (unsupported in Phase A).
    pub context: BTreeSet<String>,
}

impl ToCanonical for Entrypoint {
    fn write_canonical(&self, out: ValueWriter<'_>) -> Written {
        let Entrypoint {
            file,
            target,
            disambiguator,
            principal,
            principal_id,
            context,
        } = self;
        out.object(|members| {
            members.field(
                "match",
                &EntryMatch {
                    file,
                    target: target.clone(),
                    disambiguator: *disambiguator,
                },
            );
            members.field("principal", principal);
            // Written only when present, so policies without it keep their hash.
            if let Some(principal_id) = principal_id {
                members.field("principal_id", principal_id);
            }
            members.field("context", context);
        })
    }
}

/// The written `match` table of an entrypoint.
struct EntryMatch<'a> {
    file: &'a RepoPath,
    target: EntryTarget,
    disambiguator: Option<u32>,
}

impl ToCanonical for EntryMatch<'_> {
    fn write_canonical(&self, out: ValueWriter<'_>) -> Written {
        out.object(|members| {
            members.field("file", self.file);
            match &self.target {
                EntryTarget::Export(name) => members.field("export", name),
                EntryTarget::Symbol(name) => members.field("symbol", name),
            }
            // Written only when present, so policies without it keep their hash.
            if let Some(disambiguator) = &self.disambiguator {
                members.field("disambiguator", disambiguator);
            }
        })
    }
}

/// A guard's `establishes = { pred, args }`.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct GuardFact {
    /// Predicate name.
    pub pred: String,
    /// One role per predicate position.
    pub args: Vec<ArgRole>,
}
veryn_core::canonical_struct!(GuardFact { pred, args });

/// `[[guard]]`.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Guard<C = CalleePattern> {
    /// The calls this rule models.
    pub callee: C,
    /// How the fact is established.
    pub kind: GuardKind,
    /// The fact.
    pub establishes: GuardFact,
    /// The callee's declared parameter count, if given (a proposal; see [`super`]).
    pub arity: Option<u32>,
    /// Context predicates the rule needs (unsupported in Phase A).
    pub context: BTreeSet<String>,
}
veryn_core::canonical_struct!(Guard {
    callee,
    kind,
    establishes,
    arity,
    context
});

/// `[[implies]]`: a single-premise Horn rule `from -> to`.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Implication {
    /// The premise.
    pub from: Atom,
    /// The conclusion. Its variables all occur in `from`.
    pub to: Atom,
    /// Context predicates the rule needs (unsupported in Phase A).
    pub context: BTreeSet<String>,
}
veryn_core::canonical_struct!(Implication { from, to, context });

impl fmt::Display for Implication {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} -> {}", self.from, self.to)
    }
}

/// The effective configuration of one defined predicate.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PredicateInfo {
    /// Number of arguments.
    pub arity: u32,
    /// Its `[[predicate]]` triggers, or [`Trigger::default_set`] without an entry.
    pub invalidated_by: BTreeSet<Trigger>,
    /// Context predicates of its `[[predicate]]` entry (unsupported in Phase A).
    pub context: BTreeSet<String>,
}
veryn_core::canonical_struct!(PredicateInfo {
    arity,
    invalidated_by,
    context
});

impl PredicateInfo {
    /// `Some(ContextUnsupported)` if the entry names context predicates.
    pub fn unsupported_cause(&self) -> Option<UnknownCause> {
        context_cause(&self.context)
    }
}

/// A loader's `returns_row = { table, key_arg }`.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct RowReturn {
    /// The table the returned row comes from.
    pub table: String,
    /// The argument holding the row key.
    pub key_arg: u32,
}
veryn_core::canonical_struct!(RowReturn { table, key_arg });

/// `[[loader]]`.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Loader {
    /// The calls this rule models.
    pub callee: CalleePattern,
    /// The row the awaited result holds.
    pub returns_row: RowReturn,
    /// The callee's declared parameter count, if given.
    pub arity: Option<u32>,
    /// Context predicates the rule needs (unsupported in Phase A).
    pub context: BTreeSet<String>,
}
veryn_core::canonical_struct!(Loader {
    callee,
    returns_row,
    arity,
    context
});

/// `[[non_guard]]`.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct NonGuard {
    /// The calls this rule models.
    pub callee: CalleePattern,
    /// Whether the call leaves its arguments unmutated (default `false`).
    pub pure: bool,
    /// Context predicates the rule needs (unsupported in Phase A).
    pub context: BTreeSet<String>,
}
veryn_core::canonical_struct!(NonGuard {
    callee,
    pure,
    context
});

/// One `[sink.tables.<name>]` entry.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SinkTable {
    /// The row-key column.
    pub key: String,
    /// The action each statement kind performs on the table.
    pub action_for: BTreeMap<StatementKind, String>,
    /// The parent-key column an `INSERT` is checked on (the new row has no
    /// key yet). Only valid with an `INSERT` entry in `action_for`.
    pub parent_key: Option<String>,
    /// Reviewed unique identifiers for this resource, in fallback order.
    pub alternate_keys: Vec<String>,
    /// A reviewed declaration that the table holds reference data every
    /// principal may read with the listed statement kinds.
    pub reference: Option<SinkReference>,
    /// A reviewed declaration that a row belongs to the principal whose id its key column
    /// holds. Never together with `reference`.
    pub owner: Option<SinkOwner>,
}

/// The `reference = { kinds, reason }` declaration of one SQL table.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SinkReference {
    /// The statement kinds the declaration covers. Only `SELECT` is accepted.
    pub kinds: BTreeSet<StatementKind>,
    /// Why the table is reference data, as the reviewer wrote it.
    pub reason: String,
}
veryn_core::canonical_struct!(SinkReference { kinds, reason });

/// The `owner = { column, actions }` declaration of one SQL table.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SinkOwner {
    /// The column that holds the owner's id. Always the table's `key`.
    pub column: String,
    /// What an owner may do with the row. Only the `SELECT` action is accepted.
    pub actions: BTreeSet<String>,
}
veryn_core::canonical_struct!(SinkOwner { column, actions });

// Hand-written so that an absent optional key is omitted rather than written
// as null: every policy that does not use it keeps its canonical form.
impl veryn_core::canon::ToCanonical for SinkTable {
    fn write_canonical(
        &self,
        out: veryn_core::canon::ValueWriter<'_>,
    ) -> veryn_core::canon::Written {
        let SinkTable {
            key,
            action_for,
            parent_key,
            alternate_keys,
            reference,
            owner,
        } = self;
        out.object(|members| {
            members.field("key", key);
            members.field("action_for", action_for);
            if let Some(parent_key) = parent_key {
                members.field("parent_key", parent_key);
            }
            if !alternate_keys.is_empty() {
                members.field("alternate_keys", alternate_keys);
            }
            if let Some(reference) = reference {
                members.field("reference", reference);
            }
            if let Some(owner) = owner {
                members.field("owner", owner);
            }
        })
    }
}

/// An explicit sink names one required action and one argument role.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExplicitSink<C = CalleePattern> {
    pub callee: C,
    pub action: String,
    pub resource: ArgRole,
    pub arity: Option<u32>,
    pub context: BTreeSet<String>,
}
veryn_core::canonical_struct!(ExplicitSink {
    callee,
    action,
    resource,
    arity,
    context
});

impl PolicyRule for ExplicitSink {
    const SECTION: Section = Section::Sink;
    fn key(&self) -> String {
        self.callee.to_string()
    }
    fn context(&self) -> &BTreeSet<String> {
        &self.context
    }
}

/// SQL-form sink (§7.5).
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SqlSink {
    /// The calls this rule models.
    pub callee: CalleePattern,
    /// The argument holding the SQL text.
    pub sql_arg: u32,
    /// The argument holding the placeholder values. Exactly one of this and
    /// `params_from_arg` is set.
    pub params_arg: Option<u32>,
    /// Varargs form: placeholder `$k` is call argument `params_from_arg + k - 1`.
    pub params_from_arg: Option<u32>,
    /// The SQL dialect.
    pub dialect: Dialect,
    /// The modeled tables, by name.
    pub tables: BTreeMap<String, SinkTable>,
    /// The callee's declared parameter count, if given.
    pub arity: Option<u32>,
    /// Context predicates the rule needs (unsupported in Phase A).
    pub context: BTreeSet<String>,
}
// Hand-written for the same reason as `SinkTable`: `params_arg` keeps its
// place and bytes when set, and `params_from_arg` is appended only when set.
impl veryn_core::canon::ToCanonical for SqlSink {
    fn write_canonical(
        &self,
        out: veryn_core::canon::ValueWriter<'_>,
    ) -> veryn_core::canon::Written {
        let SqlSink {
            callee,
            sql_arg,
            params_arg,
            params_from_arg,
            dialect,
            tables,
            arity,
            context,
        } = self;
        out.object(|members| {
            members.field("callee", callee);
            members.field("sql_arg", sql_arg);
            if let Some(params_arg) = params_arg {
                members.field("params_arg", params_arg);
            }
            members.field("dialect", dialect);
            members.field("tables", tables);
            members.field("arity", arity);
            members.field("context", context);
            if let Some(params_from_arg) = params_from_arg {
                members.field("params_from_arg", params_from_arg);
            }
        })
    }
}

/// A stable reference to one rule: its section and its identity key. Within a section
/// no two rules share a key (duplicates are rejected), so the reference is unique and
/// does not move when other rules are added or reordered.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct RuleRef {
    /// The section.
    pub section: Section,
    /// The identity key: the callee for callee-matching rules, `file:export=name` or
    /// `file:symbol=name` for entrypoints, the rule text for implications, the name for
    /// predicates.
    pub key: String,
}
veryn_core::canonical_struct!(RuleRef { section, key });

impl fmt::Display for RuleRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}", self.section, self.key)
    }
}

/// `Some(ContextUnsupported)` when `context` is non-empty (§7.5 "(any rule)").
fn context_cause(context: &BTreeSet<String>) -> Option<UnknownCause> {
    if context.is_empty() {
        None
    } else {
        Some(UnknownCause::ContextUnsupported)
    }
}

/// Common view of a rule: where it lives, its identity, and its context.
pub trait PolicyRule {
    /// The section the rule comes from.
    const SECTION: Section;

    /// The identity key within the section (see [`RuleRef::key`]).
    fn key(&self) -> String;

    /// Context predicates the rule needs.
    fn context(&self) -> &BTreeSet<String>;

    /// The rule's stable reference.
    fn rule_ref(&self) -> RuleRef {
        RuleRef {
            section: Self::SECTION,
            key: self.key(),
        }
    }

    /// `Some(UnknownCause::ContextUnsupported)` if the rule names any context predicate.
    /// In Phase A every obligation that depends on such a rule is `Unknown` with this
    /// cause, never a pass (§7.5, §6.3).
    fn unsupported_cause(&self) -> Option<UnknownCause> {
        context_cause(self.context())
    }
}

impl PolicyRule for Entrypoint {
    const SECTION: Section = Section::Entrypoint;
    fn key(&self) -> String {
        match &self.target {
            EntryTarget::Export(name) => format!("{}:export={name}", self.file),
            EntryTarget::Symbol(name) => match self.disambiguator {
                Some(at) => format!("{}:symbol={name}#{at}", self.file),
                None => format!("{}:symbol={name}", self.file),
            },
        }
    }
    fn context(&self) -> &BTreeSet<String> {
        &self.context
    }
}

impl PolicyRule for Guard {
    const SECTION: Section = Section::Guard;
    fn key(&self) -> String {
        self.callee.to_string()
    }
    fn context(&self) -> &BTreeSet<String> {
        &self.context
    }
}

impl PolicyRule for Implication {
    const SECTION: Section = Section::Implies;
    fn key(&self) -> String {
        self.to_string()
    }
    fn context(&self) -> &BTreeSet<String> {
        &self.context
    }
}

impl PolicyRule for Loader {
    const SECTION: Section = Section::Loader;
    fn key(&self) -> String {
        self.callee.to_string()
    }
    fn context(&self) -> &BTreeSet<String> {
        &self.context
    }
}

impl PolicyRule for NonGuard {
    const SECTION: Section = Section::NonGuard;
    fn key(&self) -> String {
        self.callee.to_string()
    }
    fn context(&self) -> &BTreeSet<String> {
        &self.context
    }
}

impl PolicyRule for SqlSink {
    const SECTION: Section = Section::Sink;
    fn key(&self) -> String {
        self.callee.to_string()
    }
    fn context(&self) -> &BTreeSet<String> {
        &self.context
    }
}

/// A validated policy and its version.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Policy {
    pub(super) entrypoint: Vec<Entrypoint>,
    pub(super) guard: Vec<Guard>,
    pub(super) implies: Vec<Implication>,
    pub(super) predicate: BTreeMap<String, PredicateInfo>,
    pub(super) loader: Vec<Loader>,
    /// The author's document has a loader, whether or not [`Policy::loaders`] still
    /// lists it. Not part of the version, so the policies of one language with and
    /// without a dropped loader share a version. A reuse of results must not be keyed on
    /// the version of a projected policy alone; the full policy's version differs.
    pub(super) loader_declared: bool,
    /// What every loader in the author's document returns, also of one that the policy of a
    /// language dropped. One whose import text is ambiguous is removed. Like
    /// `loader_declared` not part of the version.
    pub(super) row_tables: BTreeMap<Callee, RowReturn>,
    pub(super) non_guard: Vec<NonGuard>,
    pub(super) sink: Vec<SqlSink>,
    pub(super) explicit: Vec<ExplicitSink>,
    pub(super) version: ContentDigest,
}

impl Policy {
    /// The policy version: BLAKE3 with the policy context over the compact canonical
    /// document (see [`Policy::canonical_document`]). Not the raw text digest.
    pub fn version(&self) -> &ContentDigest {
        &self.version
    }

    /// Entrypoints, in canonical order.
    pub fn entrypoints(&self) -> &[Entrypoint] {
        &self.entrypoint
    }

    /// Guards, in canonical order.
    pub fn guards(&self) -> &[Guard] {
        &self.guard
    }

    /// Implications, in canonical order. For closure order see
    /// [`Policy::implications_in_closure_order`].
    pub fn implications(&self) -> &[Implication] {
        &self.implies
    }

    /// Every defined predicate (the six built-ins and every predicate a guard
    /// establishes) with its arity, effective triggers, and context.
    pub fn predicates(&self) -> &BTreeMap<String, PredicateInfo> {
        &self.predicate
    }

    /// One defined predicate.
    pub fn predicate(&self, name: &str) -> Option<&PredicateInfo> {
        self.predicate.get(name)
    }

    /// The row that a call returns, by the policy as written. This language or this
    /// project may not bind that loader, so the answer may only keep or take away a proof
    /// that stands without it.
    pub(crate) fn row_table(&self, callee: &Callee) -> Option<&RowReturn> {
        self.row_tables.get(callee)
    }

    /// The callee of every loader in the policy as written that [`Policy::row_table`] knows,
    /// also where [`Policy::loaders`] leaves it out.
    pub(super) fn declared_loaders(&self) -> impl Iterator<Item = CalleePattern> + '_ {
        self.row_tables.keys().filter_map(|callee| match callee {
            Callee::Import {
                specifier,
                imported_name,
                member_path,
            } => Some(CalleePattern {
                import: specifier.clone(),
                name: imported_name.clone(),
                method: member_path.first().map(|field| field.as_str().to_owned()),
            }),
            _ => None,
        })
    }

    /// Loaders, in canonical order.
    pub fn loaders(&self) -> &[Loader] {
        &self.loader
    }

    /// Non-guards, in canonical order.
    pub fn non_guards(&self) -> &[NonGuard] {
        &self.non_guard
    }

    /// Explicit sinks, in canonical order.
    pub fn explicit_sinks(&self) -> &[ExplicitSink] {
        &self.explicit
    }

    /// SQL-form sinks, in canonical order.
    pub fn sinks(&self) -> &[SqlSink] {
        &self.sink
    }

    /// Every action name the policy declares: explicit sink actions, SQL
    /// sink table actions and the action constants of implications.
    pub fn declared_actions(&self) -> BTreeSet<&str> {
        let explicit = self.explicit.iter().map(|sink| sink.action.as_str());
        let tables = self
            .sink
            .iter()
            .flat_map(|sink| sink.tables.values())
            .flat_map(|table| table.action_for.values().map(String::as_str));
        let constants = self
            .implies
            .iter()
            .flat_map(|rule| rule.from.args.iter().chain(&rule.to.args))
            .filter_map(|term| match term {
                Term::Const(action) => Some(action.as_str()),
                Term::Var(_) => None,
            });
        explicit.chain(tables).chain(constants).collect()
    }

    /// A copy without the guard, loader and non-guard rules whose callee is in
    /// `removed`. Such a loader is no declared one for [`Policy::row_table`] either.
    /// Entrypoints, implications, predicates, sinks, explicit sinks and the stored version
    /// are those of the policy as written. The copy is for analysis only and is never
    /// serialized: its [`Policy::version`] still names the document as written.
    pub(crate) fn without_roles(&self, removed: &BTreeSet<&CalleePattern>) -> Policy {
        let mut copy = self.clone();
        copy.guard.retain(|rule| !removed.contains(&rule.callee));
        copy.loader.retain(|rule| !removed.contains(&rule.callee));
        copy.non_guard
            .retain(|rule| !removed.contains(&rule.callee));
        for callee in removed {
            copy.row_tables.remove(&callee.to_callee());
        }
        copy
    }

    /// The canonical document in the pretty form, ending with one newline. Its compact
    /// form is what [`Policy::version`] hashes.
    pub fn canonical_document(&self) -> String {
        super::digest::pretty_document(self)
    }

    /// Whether the policy file declares any loader. This stays true when the loader itself
    /// binds nowhere: on a language that takes no loader, or behind a relative import that
    /// does not name one module. A rule that needs a policy without loaders asks this, not
    /// whether [`Policy::loaders`] is empty.
    pub(crate) fn declares_loader(&self) -> bool {
        self.loader_declared
    }

    /// Implications ordered for a single forward closure pass: a rule whose conclusion
    /// can feed another rule's premise comes first. Ties keep canonical order.
    ///
    /// Validation rejects cycles in the predicate graph (`from` predicate → `to`
    /// predicate), so this order always exists (§7.5).
    pub fn implications_in_closure_order(&self) -> Vec<&Implication> {
        let rank = super::validate::predicate_rank(&self.implies);
        let mut ordered: Vec<(usize, usize, &Implication)> = self
            .implies
            .iter()
            .enumerate()
            .map(|(index, rule)| {
                let at = rank.get(&rule.from.pred).copied().unwrap_or(usize::MAX);
                (at, index, rule)
            })
            .collect();
        ordered.sort_by_key(|&(at, index, _)| (at, index));
        ordered.into_iter().map(|(_, _, rule)| rule).collect()
    }

    /// Every rule and predicate entry that names a context predicate, sorted. In Phase A
    /// each of them makes the obligations depending on it `Unknown(ContextUnsupported)`.
    pub fn context_unsupported_rules(&self) -> Vec<RuleRef> {
        fn collect<R: PolicyRule>(rules: &[R], out: &mut Vec<RuleRef>) {
            out.extend(
                rules
                    .iter()
                    .filter(|rule| rule.unsupported_cause().is_some())
                    .map(PolicyRule::rule_ref),
            );
        }
        let mut out = Vec::new();
        collect(&self.entrypoint, &mut out);
        collect(&self.guard, &mut out);
        collect(&self.implies, &mut out);
        collect(&self.loader, &mut out);
        collect(&self.non_guard, &mut out);
        collect(&self.sink, &mut out);
        collect(&self.explicit, &mut out);
        out.extend(
            self.predicate
                .iter()
                .filter(|(_, info)| info.unsupported_cause().is_some())
                .map(|(name, _)| RuleRef {
                    section: Section::Predicate,
                    key: name.clone(),
                }),
        );
        out.sort();
        out
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::fmt;

    use veryn_core::canon::to_compact_string;
    use veryn_core::id::RepoPath;

    use super::*;

    fn names<T: fmt::Display>(all: &[T]) -> Vec<String> {
        all.iter().map(ToString::to_string).collect()
    }

    /// `Ord` of a label is the byte order of its written name.
    fn assert_name_order<T: Ord + fmt::Debug + fmt::Display>(all: &[T]) {
        for a in all {
            for b in all {
                assert_eq!(
                    a.cmp(b),
                    a.to_string().cmp(&b.to_string()),
                    "{a:?} vs {b:?}"
                );
            }
        }
    }

    #[test]
    fn labels_are_written_as_in_the_policy_document() {
        assert_eq!(
            names(Section::ALL),
            [
                "entrypoint",
                "guard",
                "implies",
                "predicate",
                "loader",
                "non_guard",
                "sink"
            ]
        );
        assert_eq!(
            names(GuardKind::ALL),
            [
                "throws",
                "async_throws",
                "returns_bool",
                "async_returns_bool",
                "returns_checked"
            ]
        );
        assert_eq!(
            names(Dialect::ALL),
            ["generic", "mysql", "postgres", "sqlite"]
        );
        assert_eq!(
            names(StatementKind::ALL),
            ["DELETE", "INSERT", "SELECT", "UPDATE"]
        );
        assert_eq!(
            names(BuiltinPredicate::ALL),
            [
                "Allowed",
                "Authenticated",
                "Equal",
                "InTx",
                "MemberOf",
                "WithinRoot"
            ]
        );
    }

    #[test]
    fn labels_parse_only_their_own_spelling() {
        for kind in GuardKind::ALL {
            assert_eq!(GuardKind::from_name(kind.as_str()), Some(*kind));
        }
        for dialect in Dialect::ALL {
            assert_eq!(Dialect::from_name(dialect.as_str()), Some(*dialect));
        }
        for statement in StatementKind::ALL {
            assert_eq!(
                StatementKind::from_name(statement.as_str()),
                Some(*statement)
            );
        }
        for section in Section::ALL {
            assert_eq!(Section::from_name(section.as_str()), Some(*section));
        }
        for builtin in BuiltinPredicate::ALL {
            assert_eq!(
                BuiltinPredicate::from_name(builtin.as_str()),
                Some(*builtin)
            );
        }
        for wrong in ["Throws", "async-throws", "asyncThrows", " throws", ""] {
            assert_eq!(GuardKind::from_name(wrong), None, "{wrong:?}");
        }
        for wrong in ["Postgres", "postgresql", "mssql", "MySQL"] {
            assert_eq!(Dialect::from_name(wrong), None, "{wrong:?}");
        }
        for wrong in ["update", "Update", "MERGE", "UPSERT"] {
            assert_eq!(StatementKind::from_name(wrong), None, "{wrong:?}");
        }
        for wrong in ["allowed", "Context", "ServiceWrite"] {
            assert_eq!(BuiltinPredicate::from_name(wrong), None, "{wrong:?}");
        }
    }

    #[test]
    fn label_order_is_the_byte_order_of_the_written_names() {
        assert_name_order(Section::ALL);
        assert_name_order(GuardKind::ALL);
        assert_name_order(Dialect::ALL);
        assert_name_order(StatementKind::ALL);
        assert_name_order(BuiltinPredicate::ALL);
        let triggers = [
            Trigger::FieldWrite(Some("tenantId".to_owned())),
            Trigger::Await,
            Trigger::FieldWrite(None),
            Trigger::AliasMutation,
            Trigger::FieldWrite(Some("id".to_owned())),
            Trigger::FieldWrite(Some("$x".to_owned())),
            Trigger::FieldWrite(Some("Id".to_owned())),
        ];
        assert_name_order(&triggers);
    }

    #[test]
    fn the_default_triggers_are_field_write_and_alias_mutation() {
        let written: Vec<String> = Trigger::default_set()
            .iter()
            .map(ToString::to_string)
            .collect();
        assert_eq!(written, ["alias_mutation", "field_write"]);
        assert_eq!(
            to_compact_string(&Trigger::default_set()),
            r#"["alias_mutation","field_write"]"#
        );
        assert_eq!(
            Trigger::FieldWrite(Some("tenantId".to_owned())).to_string(),
            "field_write:tenantId"
        );
    }

    #[test]
    fn builtin_arities_and_action_positions_are_fixed() {
        let arities: Vec<(&str, u32)> = BuiltinPredicate::ALL
            .iter()
            .map(|builtin| (builtin.as_str(), builtin.arity()))
            .collect();
        assert_eq!(
            arities,
            [
                ("Allowed", 3),
                ("Authenticated", 1),
                ("Equal", 2),
                ("InTx", 1),
                ("MemberOf", 2),
                ("WithinRoot", 2)
            ]
        );
        for builtin in BuiltinPredicate::ALL {
            let expected = (*builtin == BuiltinPredicate::Allowed).then_some(1);
            assert_eq!(builtin.action_position(), expected, "{builtin}");
        }
        assert_eq!(action_position("Allowed"), Some(1));
        assert_eq!(action_position("ServiceWrite"), None);
        assert_eq!(action_position("allowed"), None);
    }

    #[test]
    fn roles_terms_atoms_and_callees_display_as_written() {
        let arg = |index, field: Option<&str>| ArgRole::Arg {
            index,
            field: field.map(str::to_owned),
        };
        assert_eq!(arg(0, None).to_string(), "arg:0");
        assert_eq!(arg(12, Some("user")).to_string(), "arg:12.user");
        assert_eq!(ArgRole::Ret.to_string(), "ret");
        let param = ParamRole {
            index: 1,
            fields: vec!["session".to_owned()],
        };
        assert_eq!(param.to_string(), "param:1.session");
        let path = ParamRole {
            index: 1,
            fields: vec!["session".to_owned(), "user".to_owned(), "id".to_owned()],
        };
        assert_eq!(path.to_string(), "param:1.session.user.id");
        assert!(path.starts_with(&param));
        assert!(!param.starts_with(&path));
        assert!(!path.starts_with(&ParamRole {
            index: 0,
            fields: Vec::new(),
        }));
        assert!(!path.starts_with(&ParamRole {
            index: 1,
            fields: vec!["sess".to_owned()],
        }));
        let atom = Atom {
            pred: "Allowed".to_owned(),
            args: vec![
                Term::Var("v0".to_owned()),
                Term::Const("update".to_owned()),
                Term::Var("v1".to_owned()),
            ],
        };
        assert_eq!(atom.to_string(), "Allowed(v0, 'update', v1)");
        assert_eq!(
            to_compact_string(&atom),
            r#"{"pred":"Allowed","args":[{"var":"v0"},{"const":"update"},{"var":"v1"}]}"#
        );
        let rule = Implication {
            from: Atom {
                pred: "WorkspaceAdmin".to_owned(),
                args: vec![Term::Var("v0".to_owned()), Term::Var("v1".to_owned())],
            },
            to: atom,
            context: BTreeSet::new(),
        };
        assert_eq!(
            rule.to_string(),
            "WorkspaceAdmin(v0, v1) -> Allowed(v0, 'update', v1)"
        );
        let plain = CalleePattern {
            import: "./auth".to_owned(),
            name: "requireServiceWrite".to_owned(),
            method: None,
        };
        assert_eq!(plain.to_string(), "import(\"./auth\").requireServiceWrite");
        let method = CalleePattern {
            import: "./db".to_owned(),
            name: "db".to_owned(),
            method: Some("query".to_owned()),
        };
        assert_eq!(method.to_string(), "import(\"./db\").db.query");
        assert_eq!(
            RuleRef {
                section: Section::NonGuard,
                key: method.to_string()
            }
            .to_string(),
            "non_guard:import(\"./db\").db.query"
        );
    }

    #[test]
    fn an_entrypoint_is_written_with_its_match_table() {
        let entrypoint = |target| Entrypoint {
            file: RepoPath::new("src/admin/ops.ts").unwrap_or_else(|error| panic!("{error}")),
            target,
            disambiguator: None,
            principal: ParamRole {
                index: 1,
                fields: vec!["user".to_owned()],
            },
            principal_id: None,
            context: BTreeSet::from(["Tenant".to_owned()]),
        };
        let symbol = entrypoint(EntryTarget::Symbol("Ops.purge".to_owned()));
        assert_eq!(
            to_compact_string(&symbol),
            r#"{"match":{"file":"src/admin/ops.ts","symbol":"Ops.purge"},"principal":"param:1.user","context":["Tenant"]}"#
        );
        assert_eq!(symbol.key(), "src/admin/ops.ts:symbol=Ops.purge");
        assert_eq!(
            symbol.unsupported_cause(),
            Some(UnknownCause::ContextUnsupported)
        );
        let export = entrypoint(EntryTarget::Export("purge".to_owned()));
        assert_eq!(export.key(), "src/admin/ops.ts:export=purge");
        assert_eq!(
            export.rule_ref().to_string(),
            "entrypoint:src/admin/ops.ts:export=purge"
        );
    }
}
