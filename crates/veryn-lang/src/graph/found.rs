//! What the readers of the tree-sitter languages share.

use super::Resolved;
use crate::universal::{self, Deadline, Grammar};
use std::collections::BTreeSet;
use tree_sitter::Node;
use veryn_core::{evidence::UnknownCause, id::RepoPath};

/// Why an import does not lead to one file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Reason {
    Ambiguous,
    Dynamic,
    Missing,
}

/// Where one import leads. Nothing at all: it stays in its own file.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct Found {
    /// The files that the statement names.
    pub targets: BTreeSet<String>,
    /// The names that it takes from a target, if the reader tells them.
    pub names: std::collections::BTreeMap<String, BTreeSet<String>>,
    /// Files that the import passes or only declares: the initializer of a
    /// Python package, `mod a;` in Rust. An edge, but no way to a second hop.
    pub passages: BTreeSet<String>,
    pub unknown: BTreeSet<Reason>,
    /// A package from outside of the project.
    pub external: bool,
}

impl Found {
    /// The import takes one name, or [`super::ALL`], from a file.
    pub fn take(&mut self, path: &str, name: &str) {
        self.targets.insert(path.to_owned());
        let names = self.names.entry(path.to_owned()).or_default();
        names.insert(name.to_owned());
    }

    /// An import that stays in its own file leads to that file.
    pub fn or_own(mut self, importer: &str) -> Self {
        if self == Self::default() {
            self.targets.insert(importer.to_owned());
        }
        self
    }
}

impl From<Found> for Resolved {
    fn from(found: Found) -> Self {
        let mut unknown = found.unknown;
        let mut paths = |set: BTreeSet<String>| {
            set.iter()
                .filter_map(|path| {
                    let path = RepoPath::new(path).ok();
                    if path.is_none() {
                        unknown.insert(Reason::Missing);
                    }
                    path
                })
                .collect()
        };
        let names = found.names.into_iter();
        Self {
            targets: paths(found.targets),
            names: names
                .filter_map(|(path, names)| Some((RepoPath::new(&path).ok()?, names)))
                .collect(),
            passages: paths(found.passages),
            external: usize::from(found.external),
            unknown: unknown
                .into_iter()
                .map(|reason| match reason {
                    Reason::Ambiguous => super::Reason::AmbiguousImport,
                    Reason::Dynamic => super::Reason::DynamicImport,
                    Reason::Missing => super::Reason::UnresolvedImport,
                })
                .collect(),
        }
    }
}

/// Parses one file and reads it, unless its tree has a syntax error.
pub(super) fn parse<T>(
    grammar: Grammar,
    bytes: &[u8],
    deadline: &Deadline,
    read: impl FnOnce(Node<'_>, &str) -> T,
) -> Result<T, UnknownCause> {
    let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
    let text = universal::check(bytes)?;
    let tree = super::parse(grammar, bytes, deadline)?;
    if tree.root_node().has_error() {
        return Err(UnknownCause::ParseError);
    }
    Ok(read(tree.root_node(), text))
}
