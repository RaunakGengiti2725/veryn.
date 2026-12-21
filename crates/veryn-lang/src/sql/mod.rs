//! Policy-independent SQL shapes. Inspect the target and kind before asking
//! for a binding, so an unmapped statement need not have a usable WHERE key.
mod extract;
mod parse;
pub mod pyformat;
pub mod relations;

pub use extract::{extract, extract_parent};
pub use parse::parse;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dialect {
    Postgres,
    Sqlite,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Update,
    Delete,
    Select,
    Insert,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    Syntax,
    UnsupportedSql,
    MissingKey,
    UnsupportedMarker,
}

#[derive(Debug)]
pub struct Parsed {
    kind: Kind,
    table: Vec<String>,
    // The tables a SELECT joins onto its primary table, in written order.
    joined: Vec<Vec<String>>,
    slots: usize,
    // Keep *all* top-level column equalities, including those with a
    // non-marker counterpart. Policy supplies the key only after discovery.
    equalities: Result<Vec<(String, Option<usize>)>, Error>,
    // The column of every SET assignment of a supported UPDATE, as written.
    assigned: Vec<String>,
    // The statement is supported, takes no row lock, and calls or casts only
    // through the built-in lists.
    plain: bool,
    // The statement is supported and calls or casts outside the built-in lists.
    opaque: bool,
}

impl Parsed {
    pub fn kind(&self) -> Kind {
        self.kind
    }

    /// Exact unquoted components, in written order.
    pub fn table(&self) -> &[String] {
        &self.table
    }

    /// Exact unquoted components of every joined table, in written order.
    /// Empty unless the statement is a SELECT with admitted joins.
    pub fn joined(&self) -> &[Vec<String>] {
        &self.joined
    }

    /// Required parameter count after successful extraction. Includes SET,
    /// projection and non-key markers, including PostgreSQL index gaps.
    pub fn slots(&self) -> usize {
        self.slots
    }

    /// Whether the statement only reads its own table: a supported SELECT with
    /// no join, no row lock, and no function call or cast outside a short
    /// list of built-ins. False for every statement key extraction rejects as
    /// unsupported.
    pub fn plain_read(&self) -> bool {
        self.kind == Kind::Select && self.joined.is_empty() && self.plain
    }

    /// Whether the statement is supported, takes no row lock, and calls or casts
    /// only through the built-in lists. Unlike [`Self::plain_read`] it says
    /// nothing about the kind or the joins.
    pub fn plain(&self) -> bool {
        self.plain
    }

    /// Whether a supported UPDATE assigns `column`, whatever the new value is.
    /// ASCII case is ignored: SQLite ignores it and PostgreSQL folds unquoted
    /// names. False for a statement key extraction rejects, which yields no
    /// binding, and for every other statement kind.
    pub fn assigns(&self, column: &str) -> bool {
        self.assigned
            .iter()
            .any(|name| name.eq_ignore_ascii_case(column))
    }

    /// Whether a supported statement of any kind calls a function or casts to
    /// a type outside the built-in lists. Such a call can run user-defined
    /// code that reads or writes other rows. A row lock does not count. False
    /// for a statement key extraction rejects, which yields no binding.
    pub fn opaque_call(&self) -> bool {
        self.opaque
    }
}
