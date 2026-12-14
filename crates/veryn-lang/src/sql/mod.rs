//! Policy-independent SQL shapes. Inspect the target and kind before asking
//! for a binding, so an unmapped statement need not have a usable WHERE key.
mod extract;
mod parse;
pub mod pyformat;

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
    slots: usize,
    // Keep *all* top-level column equalities, including those with a
    // non-marker counterpart. Policy supplies the key only after discovery.
    equalities: Result<Vec<(String, Option<usize>)>, Error>,
}

impl Parsed {
    pub fn kind(&self) -> Kind {
        self.kind
    }

    /// Exact unquoted components, in written order.
    pub fn table(&self) -> &[String] {
        &self.table
    }

    /// Required parameter count after successful extraction. Includes SET,
    /// projection and non-key markers, including PostgreSQL index gaps.
    pub fn slots(&self) -> usize {
        self.slots
    }
}
