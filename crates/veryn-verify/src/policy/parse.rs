//! Step 1: read the TOML and check the shape of every section (IMPLEMENTATION_PLAN.md §7.5).
//!
//! The document is parsed into a `toml::Table`, which is a `BTreeMap` (the `toml` crate's
//! `preserve_order` feature is off), and walked by hand. Walking by hand, instead of
//! deserializing with `deny_unknown_fields`, gives every rejection its own
//! [`PolicyError`] variant and a document path, and makes the reported error independent
//! of key order: within a table, keys are visited in byte order.
//!
//! The result is a [`Document`]: typed rules with their paths, not yet checked against
//! each other. Implication variables keep the names the document used until validation
//! renames them.

use std::collections::BTreeSet;

use toml::{Table, Value};
use veryn_core::id::RepoPath;

use super::model::{
    ArgRole, Atom, CalleePattern, Dialect, EntryTarget, Entrypoint, ExplicitSink, Guard, GuardFact,
    GuardKind, Implication, Loader, NonGuard, ParamRole, RowReturn, SinkOwner, SinkReference,
    SinkTable, SqlSink, StatementKind, Term, Trigger,
};
use super::{Expected, PolicyError, ROOT};

type Result<T> = std::result::Result<T, PolicyError>;

/// A rule and its path in the document (`guard[1]`).
#[derive(Clone, Debug)]
pub(super) struct Located<T> {
    pub(super) at: String,
    pub(super) rule: T,
}

/// One `[[predicate]]` entry as written.
#[derive(Clone, Debug)]
pub(super) struct PredicateEntry {
    pub(super) name: String,
    pub(super) invalidated_by: BTreeSet<Trigger>,
    pub(super) context: BTreeSet<String>,
}

/// Keep both forms in document order for duplicate and overlap diagnostics.
#[derive(Clone, Debug)]
pub(super) enum SinkRule<C = CalleePattern> {
    Sql(SqlSink),
    Explicit(ExplicitSink<C>),
}
/// A shape-checked document, in document order.
#[derive(Clone, Debug, Default)]
pub(super) struct Document<C = CalleePattern> {
    pub(super) entrypoint: Vec<Located<Entrypoint>>,
    pub(super) guard: Vec<Located<Guard<C>>>,
    pub(super) implies: Vec<Located<Implication>>,
    pub(super) predicate: Vec<Located<PredicateEntry>>,
    pub(super) loader: Vec<Located<Loader>>,
    pub(super) non_guard: Vec<Located<NonGuard>>,
    pub(super) sink: Vec<Located<SinkRule<C>>>,
}

/// The only supported schema version.
pub(super) const SCHEMA_VERSION: i64 = 0;

/// Top-level keys, in check order.
const ROOT_KEYS: &[&str] = &[
    "schema_version",
    "entrypoint",
    "guard",
    "implies",
    "predicate",
    "loader",
    "non_guard",
    "sink",
];

/// Parses `text` and checks its shape.
pub(super) fn parse_document(text: &str) -> Result<Document> {
    read(text, |entry| entry.callee())
}

pub(super) fn project_document(text: &str) -> Result<Document<super::project::Callee>> {
    use super::project::{Callee, SyntaxCallee};
    read(text, |entry| {
        let c = entry.table("callee")?;
        if c.optional("lang").is_none() {
            return entry.callee().map(Callee::Legacy);
        }
        c.only(&["lang", "module", "name"])?;
        let lang = c.text("lang")?;
        let grammar = veryn_lang::universal::REGISTRY
            .iter()
            .copied()
            .find(|g| g.id() == lang)
            .ok_or_else(|| PolicyError::InvalidName {
                at: c.path("lang"),
                value: lang.into(),
            })?;
        let module = c
            .optional("module")
            .map(|v| non_empty(v, &c.path("module")))
            .transpose()?;
        if let Some(hint) = module
            && (hint.trim().is_empty() || hint.chars().any(char::is_control))
        {
            return Err(PolicyError::InvalidName {
                at: c.path("module"),
                value: hint.into(),
            });
        }
        let name = c.text("name")?;
        if !super::project::terminal(grammar, name) {
            return Err(PolicyError::InvalidName {
                at: c.path("name"),
                value: name.into(),
            });
        }
        Ok(Callee::Syntax(SyntaxCallee {
            grammar,
            module: module.map(str::to_owned),
            name: name.into(),
        }))
    })
}

type ReadCallee<C> = fn(&Reader<'_>) -> Result<C>;

fn read<C>(text: &str, callee: ReadCallee<C>) -> Result<Document<C>> {
    let root: Table = text
        .parse()
        .map_err(|error: toml::de::Error| PolicyError::Syntax {
            message: error.to_string().trim_end().to_owned(),
        })?;
    let root = Reader {
        at: ROOT.to_owned(),
        table: &root,
    };

    let version = root.required("schema_version")?;
    match version {
        Value::Integer(SCHEMA_VERSION) => {}
        Value::Integer(found) => {
            return Err(PolicyError::UnsupportedSchemaVersion { found: *found });
        }
        _ => {
            return Err(PolicyError::WrongType {
                at: root.path("schema_version"),
                expected: Expected::Integer,
            });
        }
    }
    root.only(ROOT_KEYS)?;

    Ok(Document {
        entrypoint: root.section("entrypoint", entrypoint)?,
        guard: root.section("guard", |entry| guard(entry, callee))?,
        implies: root.section("implies", implication)?,
        predicate: root.section("predicate", predicate)?,
        loader: root.section("loader", loader)?,
        non_guard: root.section("non_guard", non_guard)?,
        sink: root.section("sink", |entry| sink(entry, callee))?,
    })
}

// ---- paths -------------------------------------------------------------------------

/// The path of `key` inside the table at `at`.
fn child(at: &str, key: &str) -> String {
    if at == ROOT {
        key.to_owned()
    } else {
        format!("{at}.{key}")
    }
}

/// The path of element `index` of the array at `at`.
fn element(at: &str, index: usize) -> String {
    format!("{at}[{index}]")
}

// ---- table reader ------------------------------------------------------------------

/// A table and its path.
struct Reader<'a> {
    at: String,
    table: &'a Table,
}

impl<'a> Reader<'a> {
    /// `value` as a table at `at`.
    fn of(at: String, value: &'a Value) -> Result<Self> {
        match value {
            Value::Table(table) => Ok(Reader { at, table }),
            _ => Err(PolicyError::WrongType {
                at,
                expected: Expected::Table,
            }),
        }
    }

    fn path(&self, key: &str) -> String {
        child(&self.at, key)
    }

    /// Rejects the first key, in byte order, that is not in `allowed`.
    fn only(&self, allowed: &[&str]) -> Result<()> {
        match self
            .table
            .keys()
            .find(|key| !allowed.contains(&key.as_str()))
        {
            Some(key) => Err(PolicyError::UnknownKey {
                at: self.at.clone(),
                key: key.clone(),
            }),
            None => Ok(()),
        }
    }

    fn required(&self, key: &str) -> Result<&'a Value> {
        self.table.get(key).ok_or_else(|| PolicyError::MissingKey {
            at: self.at.clone(),
            key: key.to_owned(),
        })
    }

    fn optional(&self, key: &str) -> Option<&'a Value> {
        self.table.get(key)
    }

    /// A required sub-table.
    fn table(&self, key: &str) -> Result<Reader<'a>> {
        Reader::of(self.path(key), self.required(key)?)
    }

    /// A required non-empty string.
    fn text(&self, key: &str) -> Result<&'a str> {
        non_empty(self.required(key)?, &self.path(key))
    }

    /// A required integer in `0..=u32::MAX`.
    fn index(&self, key: &str) -> Result<u32> {
        unsigned(self.required(key)?, &self.path(key))
    }

    /// An optional integer in `0..=u32::MAX`.
    fn optional_index(&self, key: &str) -> Result<Option<u32>> {
        self.optional(key)
            .map(|value| unsigned(value, &self.path(key)))
            .transpose()
    }

    /// A required callee pattern.
    fn callee(&self) -> Result<CalleePattern> {
        let callee = self.table("callee")?;
        callee.only(&["import", "name", "method"])?;
        let import = callee.text("import")?.to_owned();
        let name = callee_member(callee.required("name")?, &callee.path("name"))?;
        let method = callee
            .optional("method")
            .map(|value| callee_member(value, &callee.path("method")))
            .transpose()?;
        Ok(CalleePattern {
            import,
            name,
            method,
        })
    }

    /// The optional `context` list: non-empty strings, no repeats. Absent means empty.
    fn context(&self) -> Result<BTreeSet<String>> {
        let Some(value) = self.optional("context") else {
            return Ok(BTreeSet::new());
        };
        let at = self.path("context");
        let mut entries = BTreeSet::new();
        for (index, item) in array(value, &at)?.iter().enumerate() {
            let item_at = element(&at, index);
            let entry = non_empty(item, &item_at)?;
            if !entries.insert(entry.to_owned()) {
                return Err(PolicyError::DuplicateEntry {
                    at: item_at,
                    value: entry.to_owned(),
                });
            }
        }
        Ok(entries)
    }

    /// The array of tables `key`, each parsed by `parse_one`. Absent means empty.
    fn section<T>(
        &self,
        key: &str,
        parse_one: impl Fn(&Reader<'_>) -> Result<T>,
    ) -> Result<Vec<Located<T>>> {
        let Some(value) = self.optional(key) else {
            return Ok(Vec::new());
        };
        let at = self.path(key);
        let Value::Array(items) = value else {
            return Err(PolicyError::WrongType {
                at,
                expected: Expected::ArrayOfTables,
            });
        };
        let mut rules = Vec::with_capacity(items.len());
        for (index, item) in items.iter().enumerate() {
            let entry = Reader::of(element(&at, index), item)?;
            let rule = parse_one(&entry)?;
            rules.push(Located { at: entry.at, rule });
        }
        Ok(rules)
    }
}

// ---- values ------------------------------------------------------------------------

fn string<'a>(value: &'a Value, at: &str) -> Result<&'a str> {
    match value {
        Value::String(text) => Ok(text),
        _ => Err(PolicyError::WrongType {
            at: at.to_owned(),
            expected: Expected::String,
        }),
    }
}

fn non_empty<'a>(value: &'a Value, at: &str) -> Result<&'a str> {
    let text = string(value, at)?;
    if text.is_empty() {
        return Err(PolicyError::EmptyValue { at: at.to_owned() });
    }
    Ok(text)
}

fn unsigned(value: &Value, at: &str) -> Result<u32> {
    match value {
        Value::Integer(number) => {
            u32::try_from(*number).map_err(|_| PolicyError::IntegerOutOfRange {
                at: at.to_owned(),
                value: *number,
            })
        }
        _ => Err(PolicyError::WrongType {
            at: at.to_owned(),
            expected: Expected::Integer,
        }),
    }
}

fn boolean(value: &Value, at: &str) -> Result<bool> {
    match value {
        Value::Boolean(flag) => Ok(*flag),
        _ => Err(PolicyError::WrongType {
            at: at.to_owned(),
            expected: Expected::Boolean,
        }),
    }
}

fn array<'a>(value: &'a Value, at: &str) -> Result<&'a [Value]> {
    match value {
        Value::Array(items) => Ok(items),
        _ => Err(PolicyError::WrongType {
            at: at.to_owned(),
            expected: Expected::Array,
        }),
    }
}

/// A non-empty string from a closed vocabulary.
fn variant<T>(value: &Value, at: &str, from_name: fn(&str) -> Option<T>) -> Result<T> {
    let text = non_empty(value, at)?;
    from_name(text).ok_or_else(|| PolicyError::UnknownVariant {
        at: at.to_owned(),
        value: text.to_owned(),
    })
}

/// A predicate name: a non-empty identifier.
fn predicate_name(value: &Value, at: &str) -> Result<String> {
    let text = non_empty(value, at)?;
    if !is_identifier(text) {
        return Err(PolicyError::InvalidName {
            at: at.to_owned(),
            value: text.to_owned(),
        });
    }
    Ok(text.to_owned())
}

/// A callee's imported name or method: a non-empty field name (no `.`), so the display
/// `import("…").name.method` and therefore [`super::model::RuleRef`] keys are unambiguous
/// (`name = "db.check"` would collide with `name = "db", method = "check"`).
fn callee_member(value: &Value, at: &str) -> Result<String> {
    let text = non_empty(value, at)?;
    if !is_field_name(text) {
        return Err(PolicyError::InvalidName {
            at: at.to_owned(),
            value: text.to_owned(),
        });
    }
    Ok(text.to_owned())
}

// ---- lexical rules -----------------------------------------------------------------

/// `[A-Za-z_][A-Za-z0-9_]*`: predicate names and implication variables.
pub(super) fn is_identifier(text: &str) -> bool {
    let mut bytes = text.bytes();
    matches!(bytes.next(), Some(b'A'..=b'Z' | b'a'..=b'z' | b'_'))
        && bytes.all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

/// `[A-Za-z_$][A-Za-z0-9_$]*`: field names in roles and triggers, and callee names and
/// methods.
pub(super) fn is_field_name(text: &str) -> bool {
    let mut bytes = text.bytes();
    matches!(bytes.next(), Some(b'A'..=b'Z' | b'a'..=b'z' | b'_' | b'$'))
        && bytes.all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'$')
}

/// `[A-Za-z0-9_.:-]+`: action names, in `action_for` and as quoted constants.
pub(super) fn is_action_name(text: &str) -> bool {
    !text.is_empty()
        && text
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b':' | b'-'))
}

/// `N` or `N.field`, where `N` is a decimal `u32` without leading zeros.
/// One plain, unquoted SQL identifier: an ASCII letter or `_`, then ASCII
/// letters, digits or `_`.
fn is_sql_identifier(text: &str) -> bool {
    let mut bytes = text.bytes();
    bytes
        .next()
        .is_some_and(|b| b.is_ascii_alphabetic() || b == b'_')
        && bytes.all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

fn index_and_field(text: &str) -> Option<(u32, Option<String>)> {
    let (digits, field) = match text.split_once('.') {
        Some((digits, field)) => (digits, Some(field)),
        None => (text, None),
    };
    let canonical_digits = digits == "0"
        || (matches!(digits.as_bytes().first(), Some(b'1'..=b'9'))
            && digits.bytes().all(|b| b.is_ascii_digit()));
    if !canonical_digits {
        return None;
    }
    let index = digits.parse::<u32>().ok()?;
    match field {
        None => Some((index, None)),
        Some(field) if is_field_name(field) => Some((index, Some(field.to_owned()))),
        Some(_) => None,
    }
}

/// `arg:N`, `arg:N.field`, or `ret`.
pub(super) fn parse_arg_role(text: &str) -> Option<ArgRole> {
    if text == "ret" {
        return Some(ArgRole::Ret);
    }
    let (index, field) = index_and_field(text.strip_prefix("arg:")?)?;
    Some(ArgRole::Arg { index, field })
}

/// `param:N` or `param:N.field`.
pub(super) fn parse_param_role(text: &str) -> Option<ParamRole> {
    let (index, field) = index_and_field(text.strip_prefix("param:")?)?;
    Some(ParamRole {
        index,
        fields: field.into_iter().collect(),
    })
}

/// The most fields a `principal_id` may have.
const MAX_PATH_FIELDS: usize = 4;

/// `param:N.field` with one to four fields, separated by single dots.
pub(super) fn parse_param_path(text: &str) -> Option<ParamRole> {
    let (index, path) = text.strip_prefix("param:")?.split_once('.')?;
    let (index, None) = index_and_field(index)? else {
        return None;
    };
    let fields: Vec<String> = path.split('.').map(str::to_owned).collect();
    (fields.len() <= MAX_PATH_FIELDS && fields.iter().all(|field| is_field_name(field)))
        .then_some(ParamRole { index, fields })
}

/// `alias_mutation`, `await`, `field_write`, or `field_write:<field>`.
pub(super) fn parse_trigger(text: &str) -> Option<Trigger> {
    match text {
        "alias_mutation" => Some(Trigger::AliasMutation),
        "await" => Some(Trigger::Await),
        "field_write" => Some(Trigger::FieldWrite(None)),
        _ => {
            let field = text.strip_prefix("field_write:")?;
            is_field_name(field).then(|| Trigger::FieldWrite(Some(field.to_owned())))
        }
    }
}

/// `Pred(term, …)` with ASCII whitespace allowed around every token. A term is an
/// identifier (variable) or a quoted action name (`'update'`). No trailing comma.
pub(super) fn parse_atom(text: &str) -> Option<Atom> {
    let mut cursor = Cursor {
        bytes: text.as_bytes(),
        at: 0,
    };
    cursor.skip_space();
    let pred = cursor.identifier()?;
    cursor.skip_space();
    cursor.expect(b'(')?;
    cursor.skip_space();
    let mut args = Vec::new();
    if cursor.peek() == Some(b')') {
        cursor.at += 1;
    } else {
        loop {
            args.push(cursor.term()?);
            cursor.skip_space();
            match cursor.next()? {
                b',' => cursor.skip_space(),
                b')' => break,
                _ => return None,
            }
        }
    }
    cursor.skip_space();
    if cursor.at != cursor.bytes.len() {
        return None;
    }
    Some(Atom { pred, args })
}

struct Cursor<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl Cursor<'_> {
    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.at).copied()
    }

    fn next(&mut self) -> Option<u8> {
        let byte = self.peek()?;
        self.at += 1;
        Some(byte)
    }

    fn expect(&mut self, wanted: u8) -> Option<()> {
        (self.next()? == wanted).then_some(())
    }

    fn skip_space(&mut self) {
        while self.peek().is_some_and(|b| b.is_ascii_whitespace()) {
            self.at += 1;
        }
    }

    /// The longest run of identifier bytes, if it is an identifier.
    fn identifier(&mut self) -> Option<String> {
        let start = self.at;
        while self
            .peek()
            .is_some_and(|b| b.is_ascii_alphanumeric() || b == b'_')
        {
            self.at += 1;
        }
        let text = std::str::from_utf8(self.bytes.get(start..self.at)?).ok()?;
        is_identifier(text).then(|| text.to_owned())
    }

    fn term(&mut self) -> Option<Term> {
        if self.peek() == Some(b'\'') {
            self.at += 1;
            let start = self.at;
            while self.peek().is_some_and(|b| b != b'\'') {
                self.at += 1;
            }
            let text = std::str::from_utf8(self.bytes.get(start..self.at)?).ok()?;
            self.expect(b'\'')?;
            is_action_name(text).then(|| Term::Const(text.to_owned()))
        } else {
            self.identifier().map(Term::Var)
        }
    }
}

// ---- sections ----------------------------------------------------------------------

fn entrypoint(entry: &Reader<'_>) -> Result<Entrypoint> {
    entry.only(&["match", "principal", "principal_id", "context"])?;

    let target = entry.table("match")?;
    target.only(&["file", "export", "symbol", "disambiguator"])?;
    let file_text = target.text("file")?;
    let file = RepoPath::new(file_text).map_err(|reason| PolicyError::InvalidPath {
        at: target.path("file"),
        value: file_text.to_owned(),
        reason,
    })?;
    let disambiguator = target.optional_index("disambiguator")?;
    if disambiguator.is_some() && target.optional("export").is_some() {
        // Only a symbol can be shared by sibling functions.
        return Err(PolicyError::UnknownKey {
            at: target.at.clone(),
            key: "disambiguator".to_owned(),
        });
    }
    let target = match (target.optional("export"), target.optional("symbol")) {
        (Some(name), None) => EntryTarget::Export(non_empty(name, &target.path("export"))?.into()),
        (None, Some(name)) => EntryTarget::Symbol(non_empty(name, &target.path("symbol"))?.into()),
        _ => {
            return Err(PolicyError::ExactlyOneOf {
                at: target.at.clone(),
                first: "export",
                second: "symbol",
            });
        }
    };

    let principal_text = entry.text("principal")?;
    let principal = parse_param_role(principal_text).ok_or_else(|| PolicyError::MalformedRole {
        at: entry.path("principal"),
        value: principal_text.to_owned(),
    })?;
    let principal_id = match entry.optional("principal_id") {
        None => None,
        Some(value) => {
            let at = entry.path("principal_id");
            let text = non_empty(value, &at)?;
            let Some(path) = parse_param_path(text) else {
                return Err(PolicyError::MalformedRole {
                    at,
                    value: text.to_owned(),
                });
            };
            if !path.starts_with(&principal) {
                return Err(PolicyError::PrincipalIdOutsidePrincipal {
                    at,
                    value: text.to_owned(),
                    principal: principal.to_string(),
                });
            }
            Some(path)
        }
    };

    Ok(Entrypoint {
        file,
        target,
        disambiguator,
        principal,
        principal_id,
        context: entry.context()?,
    })
}

fn guard<C>(entry: &Reader<'_>, read_callee: ReadCallee<C>) -> Result<Guard<C>> {
    entry.only(&["callee", "kind", "establishes", "arity", "context"])?;
    let callee = read_callee(entry)?;
    let kind = variant(
        entry.required("kind")?,
        &entry.path("kind"),
        GuardKind::from_name,
    )?;

    let establishes = entry.table("establishes")?;
    establishes.only(&["pred", "args"])?;
    let pred = predicate_name(establishes.required("pred")?, &establishes.path("pred"))?;
    let args_at = establishes.path("args");
    let mut args = Vec::new();
    for (index, item) in array(establishes.required("args")?, &args_at)?
        .iter()
        .enumerate()
    {
        let at = element(&args_at, index);
        let text = non_empty(item, &at)?;
        args.push(
            parse_arg_role(text).ok_or_else(|| PolicyError::MalformedRole {
                at,
                value: text.to_owned(),
            })?,
        );
    }

    Ok(Guard {
        callee,
        kind,
        establishes: GuardFact { pred, args },
        arity: entry.optional_index("arity")?,
        context: entry.context()?,
    })
}

fn implication(entry: &Reader<'_>) -> Result<Implication> {
    entry.only(&["from", "to", "context"])?;
    let atom = |key: &str| -> Result<Atom> {
        let text = entry.text(key)?;
        parse_atom(text).ok_or_else(|| PolicyError::MalformedAtom {
            at: entry.path(key),
            value: text.to_owned(),
        })
    };
    Ok(Implication {
        from: atom("from")?,
        to: atom("to")?,
        context: entry.context()?,
    })
}

fn predicate(entry: &Reader<'_>) -> Result<PredicateEntry> {
    entry.only(&["name", "invalidated_by", "context"])?;
    let name = predicate_name(entry.required("name")?, &entry.path("name"))?;
    let at = entry.path("invalidated_by");
    let mut invalidated_by = BTreeSet::new();
    for (index, item) in array(entry.required("invalidated_by")?, &at)?
        .iter()
        .enumerate()
    {
        let item_at = element(&at, index);
        let trigger = variant(item, &item_at, parse_trigger)?;
        let written = trigger.to_string();
        if !invalidated_by.insert(trigger) {
            return Err(PolicyError::DuplicateEntry {
                at: item_at,
                value: written,
            });
        }
    }
    Ok(PredicateEntry {
        name,
        invalidated_by,
        context: entry.context()?,
    })
}

fn loader(entry: &Reader<'_>) -> Result<Loader> {
    entry.only(&["callee", "returns_row", "arity", "context"])?;
    let callee = entry.callee()?;
    let row = entry.table("returns_row")?;
    row.only(&["table", "key_arg"])?;
    let returns_row = RowReturn {
        table: row.text("table")?.to_owned(),
        key_arg: row.index("key_arg")?,
    };
    Ok(Loader {
        callee,
        returns_row,
        arity: entry.optional_index("arity")?,
        context: entry.context()?,
    })
}

fn non_guard(entry: &Reader<'_>) -> Result<NonGuard> {
    entry.only(&["callee", "pure", "context"])?;
    Ok(NonGuard {
        callee: entry.callee()?,
        pure: entry
            .optional("pure")
            .map(|value| boolean(value, &entry.path("pure")))
            .transpose()?
            .unwrap_or(false),
        context: entry.context()?,
    })
}

fn sink<C>(entry: &Reader<'_>, read_callee: ReadCallee<C>) -> Result<SinkRule<C>> {
    entry.only(&[
        "action",
        "resource",
        "callee",
        "sql_arg",
        "params_arg",
        "params_from_arg",
        "dialect",
        "tables",
        "arity",
        "context",
    ])?;
    if entry.optional("action").is_some() || entry.optional("resource").is_some() {
        let callee = read_callee(entry)?;
        if [
            "sql_arg",
            "params_arg",
            "params_from_arg",
            "dialect",
            "tables",
        ]
        .iter()
        .any(|key| entry.optional(key).is_some())
        {
            return Err(PolicyError::MixedSinkForms {
                at: entry.at.clone(),
            });
        }
        let action = entry.text("action")?;
        if !is_action_name(action) {
            return Err(PolicyError::InvalidName {
                at: entry.path("action"),
                value: action.into(),
            });
        }
        let role = entry.text("resource")?;
        let Some(resource @ ArgRole::Arg { .. }) = parse_arg_role(role) else {
            return Err(PolicyError::MalformedRole {
                at: entry.path("resource"),
                value: role.into(),
            });
        };
        return Ok(SinkRule::Explicit(ExplicitSink {
            callee,
            action: action.into(),
            resource,
            arity: entry.optional_index("arity")?,
            context: entry.context()?,
        }));
    }
    let callee = entry.callee()?;
    let sql_arg = entry.index("sql_arg")?;
    // Exactly one parameter form. Without `params_from_arg` the error for a
    // missing `params_arg` is unchanged.
    let params_from_arg = entry.optional_index("params_from_arg")?;
    let params_arg = match params_from_arg {
        None => Some(entry.index("params_arg")?),
        Some(_) if entry.optional("params_arg").is_some() => {
            return Err(PolicyError::InvalidSinkKey {
                at: entry.path("params_from_arg"),
                reason: "cannot be combined with params_arg",
            });
        }
        Some(from) if from <= sql_arg => {
            return Err(PolicyError::InvalidSinkKey {
                at: entry.path("params_from_arg"),
                reason: "must be greater than sql_arg",
            });
        }
        Some(_) if entry.optional("arity").is_some() => {
            return Err(PolicyError::InvalidSinkKey {
                at: entry.path("params_from_arg"),
                reason: "cannot be combined with arity",
            });
        }
        Some(_) => None,
    };
    let dialect = variant(
        entry.required("dialect")?,
        &entry.path("dialect"),
        Dialect::from_name,
    )?;

    let tables_reader = entry.table("tables")?;
    if tables_reader.table.is_empty() {
        return Err(PolicyError::EmptyValue {
            at: tables_reader.at,
        });
    }
    let mut tables = std::collections::BTreeMap::new();
    for (name, value) in tables_reader.table {
        let table = Reader::of(tables_reader.path(name), value)?;
        if name.is_empty() {
            return Err(PolicyError::EmptyValue { at: table.at });
        }
        table.only(&[
            "key",
            "action_for",
            "parent_key",
            "alternate_keys",
            "reference",
            "owner",
        ])?;
        let key = table.text("key")?.to_owned();
        let mut alternate_keys = Vec::new();
        if let Some(value) = table.optional("alternate_keys") {
            let at = table.path("alternate_keys");
            let list = array(value, &at)?;
            if list.is_empty() {
                return Err(PolicyError::EmptyValue { at });
            }
            let mut seen = BTreeSet::from([key.to_ascii_lowercase()]);
            for (index, item) in list.iter().enumerate() {
                let at = element(&at, index);
                let column = non_empty(item, &at)?;
                if !is_sql_identifier(column) {
                    return Err(PolicyError::InvalidName {
                        at,
                        value: column.to_owned(),
                    });
                }
                if !seen.insert(column.to_ascii_lowercase()) {
                    return Err(PolicyError::DuplicateEntry {
                        at,
                        value: column.to_owned(),
                    });
                }
                alternate_keys.push(column.to_owned());
            }
        }
        let actions = table.table("action_for")?;
        if actions.table.is_empty() {
            return Err(PolicyError::EmptyValue { at: actions.at });
        }
        let mut action_for = std::collections::BTreeMap::new();
        for (kind_text, action) in actions.table {
            let at = actions.path(kind_text);
            let kind =
                StatementKind::from_name(kind_text).ok_or_else(|| PolicyError::UnknownVariant {
                    at: at.clone(),
                    value: kind_text.clone(),
                })?;
            let action = non_empty(action, &at)?;
            if !is_action_name(action) {
                return Err(PolicyError::InvalidName {
                    at,
                    value: action.to_owned(),
                });
            }
            action_for.insert(kind, action.to_owned());
        }
        let parent_key = match table.optional("parent_key") {
            None => None,
            Some(value) => {
                let at = table.path("parent_key");
                let column = non_empty(value, &at)?;
                if !is_sql_identifier(column) {
                    return Err(PolicyError::InvalidName {
                        at,
                        value: column.to_owned(),
                    });
                }
                if !action_for.contains_key(&StatementKind::Insert) {
                    return Err(PolicyError::InvalidSinkKey {
                        at,
                        reason: "requires an INSERT entry in action_for",
                    });
                }
                Some(column.to_owned())
            }
        };
        let reference = match table.optional("reference") {
            None => None,
            Some(value) => Some(sink_reference(
                Reader::of(table.path("reference"), value)?,
                &action_for,
            )?),
        };
        let owner = match table.optional("owner") {
            None => None,
            Some(_) if reference.is_some() => {
                return Err(PolicyError::InvalidSinkKey {
                    at: table.path("owner"),
                    reason: "cannot be combined with reference",
                });
            }
            Some(value) => Some(sink_owner(
                Reader::of(table.path("owner"), value)?,
                &key,
                &action_for,
            )?),
        };
        tables.insert(
            name.clone(),
            SinkTable {
                key,
                action_for,
                parent_key,
                alternate_keys,
                reference,
                owner,
            },
        );
    }

    Ok(SinkRule::Sql(SqlSink {
        callee,
        sql_arg,
        params_arg,
        params_from_arg,
        dialect,
        tables,
        arity: entry.optional_index("arity")?,
        context: entry.context()?,
    }))
}

/// `reference = { kinds = ["SELECT"], reason = "..." }` on one SQL table. Only
/// reads are accepted: writes to reference data stay keyed.
fn sink_reference(
    reference: Reader<'_>,
    action_for: &std::collections::BTreeMap<StatementKind, String>,
) -> Result<SinkReference> {
    reference.only(&["kinds", "reason"])?;
    let at = reference.path("kinds");
    let list = array(reference.required("kinds")?, &at)?;
    if list.is_empty() {
        return Err(PolicyError::EmptyValue { at });
    }
    let mut kinds = BTreeSet::new();
    for (index, item) in list.iter().enumerate() {
        let at = element(&at, index);
        let kind = variant(item, &at, StatementKind::from_name)?;
        if kind != StatementKind::Select {
            return Err(PolicyError::InvalidSinkKey {
                at,
                reason: "a reference table only admits SELECT",
            });
        }
        if !action_for.contains_key(&kind) {
            return Err(PolicyError::InvalidSinkKey {
                at,
                reason: "requires a SELECT entry in action_for",
            });
        }
        if !kinds.insert(kind) {
            return Err(PolicyError::DuplicateEntry {
                at,
                value: kind.as_str().to_owned(),
            });
        }
    }
    let at = reference.path("reason");
    let reason = string(reference.required("reason")?, &at)?;
    if reason.trim().is_empty() {
        return Err(PolicyError::EmptyValue { at });
    }
    Ok(SinkReference {
        kinds,
        reason: reason.to_owned(),
    })
}

/// `owner = { column = "...", actions = ["..."] }` on one SQL table. Only the action of
/// `SELECT` is accepted, and only if no other statement kind has the same action: the
/// declaration covers reads alone.
fn sink_owner(
    owner: Reader<'_>,
    key: &str,
    action_for: &std::collections::BTreeMap<StatementKind, String>,
) -> Result<SinkOwner> {
    owner.only(&["column", "actions"])?;
    let column = owner.text("column")?;
    if column != key {
        return Err(PolicyError::InvalidSinkKey {
            at: owner.path("column"),
            reason: "must be the key of the table",
        });
    }
    let at = owner.path("actions");
    let list = array(owner.required("actions")?, &at)?;
    if list.is_empty() {
        return Err(PolicyError::EmptyValue { at });
    }
    let mut actions = BTreeSet::new();
    for (index, item) in list.iter().enumerate() {
        let at = element(&at, index);
        let action = non_empty(item, &at)?;
        if action_for.get(&StatementKind::Select).map(String::as_str) != Some(action) {
            return Err(PolicyError::InvalidSinkKey {
                at,
                reason: "must be the SELECT action of action_for",
            });
        }
        if action_for
            .iter()
            .any(|(kind, other)| *kind != StatementKind::Select && other == action)
        {
            return Err(PolicyError::InvalidSinkKey {
                at,
                reason: "is also the action of a statement that writes",
            });
        }
        if !actions.insert(action.to_owned()) {
            return Err(PolicyError::DuplicateEntry {
                at,
                value: action.to_owned(),
            });
        }
    }
    Ok(SinkOwner {
        column: column.to_owned(),
        actions,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn var(name: &str) -> Term {
        Term::Var(name.to_owned())
    }

    fn constant(text: &str) -> Term {
        Term::Const(text.to_owned())
    }

    #[test]
    fn atoms_parse_with_any_ascii_whitespace() {
        let expected = Atom {
            pred: "Allowed".to_owned(),
            args: vec![var("p"), constant("update"), var("r")],
        };
        for text in [
            "Allowed(p, 'update', r)",
            "Allowed(p,'update',r)",
            "  Allowed ( p ,\t'update' ,\n r )  ",
        ] {
            assert_eq!(parse_atom(text), Some(expected.clone()), "{text:?}");
        }
        assert_eq!(
            parse_atom("Checked()"),
            Some(Atom {
                pred: "Checked".to_owned(),
                args: Vec::new(),
            })
        );
        assert_eq!(
            parse_atom("P(x_1, 'billing:write-all.v2')"),
            Some(Atom {
                pred: "P".to_owned(),
                args: vec![var("x_1"), constant("billing:write-all.v2")],
            })
        );
    }

    #[test]
    fn malformed_atoms_are_rejected() {
        for text in [
            "",
            "P",
            "P(",
            "P(x",
            "P(x,)",
            "P(,x)",
            "P(x y)",
            "P(x))",
            "P(x) Q(y)",
            "P(x), Q(y)",
            "1P(x)",
            "P(1x)",
            "P('')",
            "P('a b')",
            "P('it''s')",
            "P(\"x\")",
            "P('x)",
            "P(x.y)",
            "P(-x)",
            "Pé(x)",
        ] {
            assert_eq!(parse_atom(text), None, "{text:?}");
        }
    }

    #[test]
    fn roles_have_one_spelling() {
        assert_eq!(parse_arg_role("ret"), Some(ArgRole::Ret));
        assert_eq!(
            parse_arg_role("arg:0"),
            Some(ArgRole::Arg {
                index: 0,
                field: None
            })
        );
        assert_eq!(
            parse_arg_role("arg:4294967295.$tenant_id"),
            Some(ArgRole::Arg {
                index: u32::MAX,
                field: Some("$tenant_id".to_owned()),
            })
        );
        assert_eq!(
            parse_param_role("param:12.user"),
            Some(ParamRole {
                index: 12,
                fields: vec!["user".to_owned()],
            })
        );
        for text in [
            "arg:",
            "arg:01",
            "arg:-1",
            "arg:+1",
            "arg: 1",
            "arg:1 ",
            "arg:4294967296",
            "arg:1.",
            "arg:1.a.b",
            "arg:1.9a",
            "arg:x",
            "Arg:1",
            "ret.id",
            "param:0",
            "",
        ] {
            assert_eq!(parse_arg_role(text), None, "{text:?}");
        }
        for text in [
            "param:",
            "param:00",
            "arg:0",
            "ret",
            "param:0.",
            "param:0.a-b",
        ] {
            assert_eq!(parse_param_role(text), None, "{text:?}");
        }
    }

    #[test]
    fn written_roles_round_trip() {
        for text in ["ret", "arg:0", "arg:7.user", "arg:10.$x"] {
            assert_eq!(
                parse_arg_role(text).map(|r| r.to_string()).as_deref(),
                Some(text)
            );
        }
        for text in ["param:0", "param:3.ctx"] {
            assert_eq!(
                parse_param_role(text).map(|r| r.to_string()).as_deref(),
                Some(text)
            );
        }
    }

    #[test]
    fn triggers_have_one_spelling() {
        let cases = [
            ("alias_mutation", Trigger::AliasMutation),
            ("await", Trigger::Await),
            ("field_write", Trigger::FieldWrite(None)),
            (
                "field_write:tenantId",
                Trigger::FieldWrite(Some("tenantId".to_owned())),
            ),
        ];
        for (text, trigger) in cases {
            assert_eq!(parse_trigger(text), Some(trigger.clone()), "{text:?}");
            assert_eq!(trigger.to_string(), text);
        }
        for text in [
            "reassign",
            "Await",
            "field_write:",
            "field_write:a.b",
            "field_write: x",
            "alias",
            "",
        ] {
            assert_eq!(parse_trigger(text), None, "{text:?}");
        }
    }

    #[test]
    fn lexical_classes() {
        assert!(is_identifier("_a1"));
        assert!(!is_identifier("$a"));
        assert!(!is_identifier(""));
        assert!(is_field_name("$a"));
        assert!(!is_field_name("1a"));
        assert!(is_action_name("billing:write-all.v2"));
        assert!(!is_action_name("a b"));
        assert!(!is_action_name("it's"));
        assert!(!is_action_name(""));
    }
}

/// Shape errors through the public [`super::parse`]: the §6.2 policy with one mutation.
#[cfg(test)]
mod shape {
    use veryn_core::id::RepoPathError;

    use super::super::PolicyError::*;
    use super::super::test_fixtures::{
        CP01_EXPLICIT_SINK, CP01_WITHOUT_SINK, PLAN_6_2, accepted, plan_error, plan_plus, rejected,
        s,
    };
    use super::super::{Expected, ROOT};

    #[test]
    fn invalid_toml_is_a_syntax_error() {
        for text in [
            "schema_version = 0\nschema_version = 0\n",
            "schema_version = \n",
            "[[guard]\n",
        ] {
            let error = rejected(text);
            assert!(
                matches!(&error, Syntax { message } if message.contains("line")),
                "{text:?} gave {error:?}"
            );
        }
    }

    #[test]
    fn schema_version_must_be_present_and_an_integer() {
        assert_eq!(
            rejected("[[guard]]\n"),
            MissingKey {
                at: s(ROOT),
                key: s("schema_version"),
            }
        );
        assert_eq!(
            plan_error("schema_version = 0\n", "schema_version = \"0\"\n"),
            WrongType {
                at: s("schema_version"),
                expected: Expected::Integer,
            }
        );
    }

    #[test]
    fn only_schema_version_0_is_read() {
        assert_eq!(
            plan_error("schema_version = 0\n", "schema_version = 1\n"),
            UnsupportedSchemaVersion { found: 1 }
        );
        // The version is checked before anything else, so a newer document with keys
        // this subset does not know is reported as a version problem.
        assert_eq!(
            rejected("schema_version = 1\nfuture = true\n"),
            UnsupportedSchemaVersion { found: 1 }
        );
    }

    #[test]
    fn unknown_keys_are_rejected_at_every_level() {
        assert_eq!(
            plan_error("schema_version = 0\n", "schema_version = 0\nversion = 2\n"),
            UnknownKey {
                at: s(ROOT),
                key: s("version"),
            }
        );
        assert_eq!(
            plan_error(
                "kind = \"async_throws\"\n",
                "kind = \"async_throws\"\nnote = \"x\"\n"
            ),
            UnknownKey {
                at: s("guard[1]"),
                key: s("note"),
            }
        );
        assert_eq!(
            plan_error(
                r#"{ import = "./auth", name = "requireServiceWrite" }"#,
                r#"{ import = "./auth", name = "requireServiceWrite", module = "x" }"#,
            ),
            UnknownKey {
                at: s("guard[0].callee"),
                key: s("module"),
            }
        );
        assert_eq!(
            plan_error("key = \"id\"\n", "key = \"id\"\ncolumn = \"id\"\n"),
            UnknownKey {
                at: s("sink[0].tables.workspaces"),
                key: s("column"),
            }
        );
    }

    #[test]
    fn the_reported_unknown_key_does_not_depend_on_key_order() {
        let one = plan_error(
            "kind = \"async_throws\"\n",
            "zeta = 1\nkind = \"async_throws\"\nalpha = 1\n",
        );
        let two = plan_error(
            "kind = \"async_throws\"\n",
            "alpha = 1\nkind = \"async_throws\"\nzeta = 1\n",
        );
        let expected = UnknownKey {
            at: s("guard[1]"),
            key: s("alpha"),
        };
        assert_eq!(one, expected);
        assert_eq!(two, expected);
    }

    #[test]
    fn cp01_explicit_sink_and_error_order() {
        use super::{ArgRole, BTreeSet, CalleePattern, ExplicitSink};
        let text = format!("{CP01_WITHOUT_SINK}{CP01_EXPLICIT_SINK}");
        let policy = accepted(&text);
        assert_eq!(policy.entrypoints().len(), 3);
        assert!(policy.non_guards()[0].pure);
        assert!(policy.sinks().is_empty());
        assert_eq!(
            policy.explicit_sinks(),
            &[ExplicitSink {
                callee: CalleePattern {
                    import: "./db".into(),
                    name: "saveWorkspace".into(),
                    method: None
                },
                action: "update".into(),
                resource: ArgRole::Arg {
                    index: 0,
                    field: None
                },
                arity: None,
                context: BTreeSet::new(),
            }]
        );
        assert_eq!(
            rejected(&format!("{text}sql_arg = 0\n")),
            MixedSinkForms { at: s("sink[0]") }
        );
        for extra in [
            "zzz = 1\nabc = 2\nsql_arg = 0",
            "abc = 2\nsql_arg = 0\nzzz = 1",
        ] {
            assert_eq!(
                rejected(&format!("{text}{extra}\n")),
                UnknownKey {
                    at: s("sink[0]"),
                    key: s("abc")
                }
            );
        }
    }

    #[test]
    fn required_keys_must_be_present() {
        assert_eq!(
            plan_error("kind = \"async_throws\"\n", ""),
            MissingKey {
                at: s("guard[1]"),
                key: s("kind"),
            }
        );
        assert_eq!(
            plan_error(", key_arg = 0 }", " }"),
            MissingKey {
                at: s("loader[0].returns_row"),
                key: s("key_arg"),
            }
        );
        assert_eq!(
            plan_error("dialect = \"postgres\"\n", ""),
            MissingKey {
                at: s("sink[0]"),
                key: s("dialect"),
            }
        );
    }

    #[test]
    fn values_must_have_the_right_type() {
        let cases = [
            (
                "kind = \"async_throws\"\n",
                "kind = 1\n",
                "guard[1].kind",
                Expected::String,
            ),
            (
                "params_arg = 1\n",
                "params_arg = \"1\"\n",
                "sink[0].params_arg",
                Expected::Integer,
            ),
            (
                "params_arg = 1\n",
                "params_arg = 1.0\n",
                "sink[0].params_arg",
                Expected::Integer,
            ),
            (
                r#"establishes = { pred = "WorkspaceAdmin", args = ["arg:0", "arg:1"] }"#,
                r#"establishes = "WorkspaceAdmin(arg:0, arg:1)""#,
                "guard[1].establishes",
                Expected::Table,
            ),
            (
                r#"invalidated_by = ["field_write", "alias_mutation", "await"]"#,
                r#"invalidated_by = "await""#,
                "predicate[0].invalidated_by",
                Expected::Array,
            ),
            (
                "principal = \"param:0\"",
                "principal = 1979-05-27",
                "entrypoint[0].principal",
                Expected::String,
            ),
        ];
        for (old, new, at, expected) in cases {
            assert_eq!(
                plan_error(old, new),
                WrongType {
                    at: s(at),
                    expected,
                },
                "{new}"
            );
        }
        assert_eq!(
            rejected(&plan_plus(
                "[[non_guard]]\ncallee = { import = \"./x\", name = \"f\" }\npure = \"yes\"\n"
            )),
            WrongType {
                at: s("non_guard[0].pure"),
                expected: Expected::Boolean,
            }
        );
        assert_eq!(
            rejected("schema_version = 0\n[implies]\nfrom = \"A(x)\"\n"),
            WrongType {
                at: s("implies"),
                expected: Expected::ArrayOfTables,
            }
        );
        assert_eq!(
            rejected("schema_version = 0\nguard = [1]\n"),
            WrongType {
                at: s("guard[0]"),
                expected: Expected::Table,
            }
        );
    }

    #[test]
    fn closed_vocabularies_reject_unknown_values() {
        let cases = [
            (
                "kind = \"async_throws\"\n",
                "kind = \"maybe\"\n",
                "guard[1].kind",
                "maybe",
            ),
            (
                r#"["field_write", "alias_mutation", "await"]"#,
                r#"["field_write", "reassign"]"#,
                "predicate[0].invalidated_by[1]",
                "reassign",
            ),
            (
                "dialect = \"postgres\"",
                "dialect = \"oracle\"",
                "sink[0].dialect",
                "oracle",
            ),
            (
                "{ UPDATE = \"update\", DELETE = \"delete\" }",
                "{ UPDATE = \"update\", MERGE = \"update\" }",
                "sink[0].tables.workspaces.action_for.MERGE",
                "MERGE",
            ),
            (
                "{ UPDATE = \"update\", DELETE = \"delete\" }",
                "{ update = \"update\" }",
                "sink[0].tables.workspaces.action_for.update",
                "update",
            ),
        ];
        for (old, new, at, value) in cases {
            assert_eq!(
                plan_error(old, new),
                UnknownVariant {
                    at: s(at),
                    value: s(value),
                },
                "{new}"
            );
        }
    }

    #[test]
    fn indices_must_fit_u32() {
        assert_eq!(
            plan_error("key_arg = 0", "key_arg = -1"),
            IntegerOutOfRange {
                at: s("loader[0].returns_row.key_arg"),
                value: -1,
            }
        );
        assert_eq!(
            plan_error("sql_arg = 0\n", "sql_arg = 4294967296\n"),
            IntegerOutOfRange {
                at: s("sink[0].sql_arg"),
                value: 4_294_967_296,
            }
        );
        accepted(&plan_error_free("sql_arg = 0\n", "sql_arg = 4294967295\n"));
    }

    /// The base with a mutation that must still parse.
    fn plan_error_free(old: &str, new: &str) -> String {
        super::super::test_fixtures::plan_with(old, new)
    }

    #[test]
    fn empty_strings_and_collections_are_rejected() {
        let cases = [
            (
                r#"name = "requireServiceWrite""#,
                r#"name = """#,
                "guard[0].callee.name",
            ),
            (
                r#"import = "./auth", name = "requireWorkspaceAdmin""#,
                r#"import = "", name = "requireWorkspaceAdmin""#,
                "guard[1].callee.import",
            ),
            (
                r#"method = "query""#,
                r#"method = """#,
                "sink[0].callee.method",
            ),
            (
                r#"export = "updateWorkspace""#,
                r#"export = """#,
                "entrypoint[0].match.export",
            ),
            (
                r#"key = "id""#,
                r#"key = """#,
                "sink[0].tables.workspaces.key",
            ),
            (
                r#"table = "workspaces""#,
                r#"table = """#,
                "loader[0].returns_row.table",
            ),
            (
                r#"UPDATE = "update""#,
                r#"UPDATE = """#,
                "sink[0].tables.workspaces.action_for.UPDATE",
            ),
            (
                r#"pred = "ServiceWrite""#,
                r#"pred = """#,
                "guard[0].establishes.pred",
            ),
            (
                r#"["arg:0", "arg:1"] }   #"#,
                r#"["arg:0", ""] }   #"#,
                "guard[0].establishes.args[1]",
            ),
            (
                "from = \"ServiceWrite(p, r)\"",
                "from = \"\"",
                "implies[0].from",
            ),
            (
                "principal = \"param:0\"",
                "principal = \"\"",
                "entrypoint[0].principal",
            ),
            (
                "[sink.tables.workspaces]              # subtable of the last [[sink]] entry\nkey = \"id\"\naction_for = { UPDATE = \"update\", DELETE = \"delete\" }\n",
                "tables = {}\n",
                "sink[0].tables",
            ),
            (
                "action_for = { UPDATE = \"update\", DELETE = \"delete\" }",
                "action_for = {}",
                "sink[0].tables.workspaces.action_for",
            ),
        ];
        for (old, new, at) in cases {
            assert_eq!(plan_error(old, new), EmptyValue { at: s(at) }, "{new}");
        }
        assert_eq!(
            plan_error(
                "[sink.tables.workspaces]              # subtable of the last [[sink]] entry",
                "[sink.tables.\"\"]"
            ),
            EmptyValue {
                at: s("sink[0].tables.")
            }
        );
        assert_eq!(
            rejected(&plan_plus(
                "[[guard]]\ncallee = { import = \"./auth\", name = \"x\" }\nkind = \"throws\"\nestablishes = { pred = \"P\", args = [\"arg:0\"] }\ncontext = [\"\"]\n"
            )),
            EmptyValue {
                at: s("guard[2].context[0]")
            }
        );
    }

    #[test]
    fn names_must_follow_their_lexical_rules() {
        assert_eq!(
            plan_error(r#"pred = "ServiceWrite""#, r#"pred = "Service-Write""#),
            InvalidName {
                at: s("guard[0].establishes.pred"),
                value: s("Service-Write"),
            }
        );
        assert_eq!(
            plan_error(r#"name = "WorkspaceAdmin""#, r#"name = "Workspace Admin""#),
            InvalidName {
                at: s("predicate[0].name"),
                value: s("Workspace Admin"),
            }
        );
        assert_eq!(
            plan_error(r#"UPDATE = "update""#, r#"UPDATE = "up date""#),
            InvalidName {
                at: s("sink[0].tables.workspaces.action_for.UPDATE"),
                value: s("up date"),
            }
        );
    }

    /// R1: a callee name or method containing `.` would give two rules the same
    /// `RuleRef` key, so it is rejected. The twin spells the same call with `method`.
    #[test]
    fn callee_names_and_methods_have_no_dots() {
        assert_eq!(
            plan_error(
                r#"name = "requireServiceWrite""#,
                r#"name = "auth.requireServiceWrite""#
            ),
            InvalidName {
                at: s("guard[0].callee.name"),
                value: s("auth.requireServiceWrite"),
            }
        );
        assert_eq!(
            plan_error(r#"method = "query""#, r#"method = "q.uery""#),
            InvalidName {
                at: s("sink[0].callee.method"),
                value: s("q.uery"),
            }
        );
        assert_eq!(
            plan_error(
                r#"name = "requireServiceWrite""#,
                r#"name = "require-write""#
            ),
            InvalidName {
                at: s("guard[0].callee.name"),
                value: s("require-write"),
            }
        );
        // The lead's collision pair: the dotted spelling is rejected, so only one remains.
        let guard = |callee: &str| {
            format!(
                "[[guard]]\ncallee = {{ {callee} }}\nkind = \"async_throws\"\n\
                 establishes = {{ pred = \"ServiceWrite\", args = [\"arg:0\", \"arg:1\"] }}\n"
            )
        };
        assert_eq!(
            rejected(&plan_plus(&guard(r#"import = "./db", name = "db.check""#))),
            InvalidName {
                at: s("guard[2].callee.name"),
                value: s("db.check"),
            }
        );
        // Passing twins: the method spelling, and `$`/`_`/`default` names.
        accepted(&plan_plus(&guard(
            r#"import = "./db", name = "db", method = "check""#,
        )));
        accepted(&plan_plus(&guard(r#"import = "./db", name = "$db_1""#)));
        accepted(&plan_plus(&guard(r#"import = "./db", name = "default""#)));
    }

    #[test]
    fn roles_must_be_well_formed() {
        assert_eq!(
            plan_error(
                r#"["arg:0", "arg:1"] }   #"#,
                r#"["arg:0", "arg:01"] }   #"#
            ),
            MalformedRole {
                at: s("guard[0].establishes.args[1]"),
                value: s("arg:01"),
            }
        );
        assert_eq!(
            plan_error("principal = \"param:0\"", "principal = \"arg:0\""),
            MalformedRole {
                at: s("entrypoint[0].principal"),
                value: s("arg:0"),
            }
        );
    }

    #[test]
    fn atoms_must_be_well_formed() {
        assert_eq!(
            plan_error(
                "from = \"ServiceWrite(p, r)\"",
                "from = \"ServiceWrite(p r)\""
            ),
            MalformedAtom {
                at: s("implies[0].from"),
                value: s("ServiceWrite(p r)"),
            }
        );
        assert_eq!(
            plan_error(
                "to = \"Allowed(p, 'update', r)\"\n\n[[predicate]]",
                "to = \"Allowed(p, update, r), Equal(p, r)\"\n\n[[predicate]]",
            ),
            MalformedAtom {
                at: s("implies[1].to"),
                value: s("Allowed(p, update, r), Equal(p, r)"),
            }
        );
    }

    #[test]
    fn entrypoint_files_must_be_repository_paths() {
        assert_eq!(
            plan_error(
                "file = \"src/workspace.ts\"",
                "file = \"../src/workspace.ts\""
            ),
            InvalidPath {
                at: s("entrypoint[0].match.file"),
                value: s("../src/workspace.ts"),
                reason: RepoPathError::DotDotSegment,
            }
        );
        assert_eq!(
            plan_error(
                "file = \"src/workspace.ts\"",
                "file = \"/src/workspace.ts\""
            ),
            InvalidPath {
                at: s("entrypoint[0].match.file"),
                value: s("/src/workspace.ts"),
                reason: RepoPathError::LeadingSlash,
            }
        );
    }

    #[test]
    fn an_entrypoint_names_exactly_one_of_export_and_symbol() {
        let both = plan_error(
            r#"export = "updateWorkspace""#,
            r#"export = "updateWorkspace", symbol = "updateWorkspace""#,
        );
        let neither = plan_error(r#", export = "updateWorkspace""#, "");
        for error in [both, neither] {
            assert_eq!(
                error,
                ExactlyOneOf {
                    at: s("entrypoint[0].match"),
                    first: "export",
                    second: "symbol",
                }
            );
        }
    }

    #[test]
    fn set_valued_lists_reject_repeats() {
        assert_eq!(
            plan_error(
                r#"["field_write", "alias_mutation", "await"]"#,
                r#"["field_write", "await", "alias_mutation", "await"]"#,
            ),
            DuplicateEntry {
                at: s("predicate[0].invalidated_by[3]"),
                value: s("await"),
            }
        );
        assert_eq!(
            plan_error(
                "principal = \"param:0\" ",
                "context = [\"tenant\", \"tenant\"]\nprincipal = \"param:0\" ",
            ),
            DuplicateEntry {
                at: s("entrypoint[0].context[1]"),
                value: s("tenant"),
            }
        );
    }

    #[test]
    fn the_base_policy_is_unchanged_by_these_helpers() {
        assert!(PLAN_6_2.starts_with("# fixtures/ts/f03_alt_branch_join/policy.toml"));
        accepted(PLAN_6_2);
    }
}
