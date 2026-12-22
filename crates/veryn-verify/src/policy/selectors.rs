//! Relative callee selectors must denote one resolved module.
//!
//! Policy rules match calls by the import text as written. A relative
//! specifier such as `./auth` names a different module from each directory,
//! so a guard, loader or non-guard rule keyed by one is kept for analysis only
//! when every file that may import that text reaches the same module and the
//! rule's named export. Otherwise the rule is left out of the policy used for
//! analysis and its calls stay opaque. Sink rules are always kept, because an
//! extra obligation is sound. Bare package names and absolute Python modules
//! keep raw matching under the model assumption of one copy per package name.
//!
//! Each importer names one lexical target: its directory joined with the
//! specifier (Python counts leading dots as package levels). Importers with
//! different targets make the selector ambiguous. When every importer names
//! the same target and no file is there, the module is outside the snapshot
//! and raw matching is kept under the same one-copy assumption.
//!
//! Importers are found by a superset scan: any file that mentions the
//! specifier as a quoted literal or as a whitespace-delimited word. A file the
//! resolver cannot follow (a Python file, a file of another language, a failed
//! or unsupported resolution) makes the selector ambiguous.

use super::{CalleePattern, Policy};
use std::collections::{BTreeMap, BTreeSet};
use veryn_core::{
    id::RepoPath,
    snapshot::{FileEntry, Language, PolicySource, ProjectSnapshot, Snapshot},
};
use veryn_lang::{
    resolve::{
        Failure, Request, Resolver,
        graph::{ExportFailure, ExportGraph},
    },
    symbols::OtherExport,
};

/// Named forwarding hops allowed when the export is checked.
const HOP_LIMIT: usize = 8;

/// How one relative specifier resolves across the snapshot.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Selector {
    /// Every file that may import the specifier text.
    pub importers: BTreeSet<RepoPath>,
    /// The modules it resolves to from those files.
    pub modules: BTreeSet<RepoPath>,
    /// Importers whose resolution failed or cannot be followed.
    pub unresolved: BTreeSet<RepoPath>,
    /// Lexical targets of importers whose target file is absent.
    pub absent: BTreeSet<String>,
    /// Rules left out of the analysis policy.
    pub removed: BTreeSet<CalleePattern>,
}

impl Selector {
    /// Every importer resolved, and all of them to the same module.
    pub fn single(&self) -> bool {
        self.unresolved.is_empty() && self.modules.len() == 1 && self.absent.is_empty()
    }

    /// Every importer names the same path and no file is there: the module is
    /// outside the snapshot, and raw matching applies as for a bare package.
    pub fn external(&self) -> bool {
        self.unresolved.is_empty() && self.modules.is_empty() && self.absent.len() == 1
    }
}

/// Each relative specifier of a guard, loader or non-guard rule and of a declared loader, by
/// text.
pub type SelectorReport = BTreeMap<String, Selector>;

/// Restrict `policy` for analysis of `snapshot`.
pub fn restrict(policy: &Policy, snapshot: &Snapshot) -> (Policy, SelectorReport) {
    restrict_with(policy, snapshot, &[])
}

/// Restrict `policy` over every captured source of a project. TypeScript,
/// JavaScript and Python sources are resolved; any other readable source
/// that mentions a specifier makes it ambiguous. `source` is the policy file
/// of the analyzed snapshot; resolution never reads it.
pub fn restrict_project(
    policy: &Policy,
    project: &ProjectSnapshot,
    source: &PolicySource,
) -> (Policy, SelectorReport) {
    let mut files = BTreeMap::new();
    let mut others = Vec::new();
    for (captured, entry) in project.entries() {
        let Some(text) = entry.source().and_then(|file| file.text()) else {
            continue;
        };
        // `ProjectSnapshot::new` rejects a source entry whose path is not a
        // repository path, so this skips no source.
        let Ok(path) = RepoPath::from_bytes(&captured.to_bytes()) else {
            continue;
        };
        match language(&path) {
            Some(language) => {
                files.insert(path, FileEntry::new(text, language));
            }
            None => others.push((path, text)),
        }
    }
    let view = Snapshot::new(
        files,
        Default::default(),
        Default::default(),
        source.clone(),
    );
    restrict_with(policy, &view, &others)
}

fn language(path: &RepoPath) -> Option<Language> {
    let (_, ext) = path.as_str().rsplit_once('.')?;
    match ext {
        "ts" | "mts" | "cts" | "tsx" => Some(Language::TypeScript),
        "js" | "jsx" | "mjs" | "cjs" => Some(Language::JavaScript),
        "py" => Some(Language::Python),
        _ => None,
    }
}

/// The specifier as a quoted literal, or as a word between whitespace (a
/// Python `from .auth import x`).
fn mentions(text: &str, spec: &str) -> bool {
    ['"', '\'', '`']
        .iter()
        .any(|q| text.contains(&format!("{q}{spec}{q}")))
        || text.split_whitespace().any(|word| word == spec)
}

/// The path a relative specifier names from `importer`, before extension
/// probing: the importer's directory joined with the specifier. Python counts
/// leading dots as package levels. `None` when it climbs above the root.
fn lexical(importer: &RepoPath, spec: &str, python: bool) -> Option<String> {
    let mut parts: Vec<&str> = importer.as_str().split('/').collect();
    parts.pop();
    let rest: Vec<&str> = if python {
        let dots = spec.len() - spec.trim_start_matches('.').len();
        for _ in 1..dots {
            parts.pop()?;
        }
        spec[dots..].split('.').filter(|p| !p.is_empty()).collect()
    } else {
        spec.split('/').collect()
    };
    for part in rest {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            part => parts.push(part),
        }
    }
    Some(parts.join("/"))
}

/// `module` itself lists `name` as an explicit non-function export.
fn explicit_value(graph: &ExportGraph<'_>, module: &RepoPath, name: &str) -> bool {
    matches!(
        graph.index(module),
        Some(Ok(symbols)) if matches!(symbols.other_exports.get(name), Some(OtherExport::Opaque))
    )
}

fn relative(spec: &str) -> bool {
    spec.starts_with('.')
}

fn restrict_with(
    policy: &Policy,
    snapshot: &Snapshot,
    others: &[(RepoPath, &str)],
) -> (Policy, SelectorReport) {
    let rules: Vec<&CalleePattern> = policy
        .guards()
        .iter()
        .map(|rule| &rule.callee)
        .chain(policy.loaders().iter().map(|rule| &rule.callee))
        .chain(policy.non_guards().iter().map(|rule| &rule.callee))
        .filter(|callee| relative(&callee.import))
        .collect();
    // The analysis of this language has no rule for these loaders, but it asks whether the
    // policy declares them.
    let declared: Vec<CalleePattern> = policy
        .declared_loaders()
        .filter(|callee| relative(&callee.import) && !rules.contains(&callee))
        .collect();
    let patterns: Vec<&CalleePattern> = rules.iter().copied().chain(&declared).collect();
    let mut report = SelectorReport::new();
    if patterns.is_empty() {
        return (policy.clone(), report);
    }
    let resolver = Resolver::new(snapshot);
    for callee in &patterns {
        let spec = callee.import.as_str();
        if report.contains_key(spec) {
            continue;
        }
        let mut selector = Selector::default();
        for (path, file) in snapshot.files() {
            if !mentions(file.text(), spec) {
                continue;
            }
            selector.importers.insert(path.clone());
            let python = file.language() == Language::Python;
            let request = if python {
                Request::Python(spec)
            } else {
                Request::Script(spec)
            };
            match resolver.resolve(path, request).target {
                Ok(module) => {
                    selector.modules.insert(module);
                }
                Err(Failure::Missing) => match lexical(path, spec, python) {
                    Some(target) => {
                        selector.absent.insert(target);
                    }
                    None => {
                        selector.unresolved.insert(path.clone());
                    }
                },
                Err(_) => {
                    selector.unresolved.insert(path.clone());
                }
            }
        }
        for (path, text) in others {
            if mentions(text, spec) {
                selector.importers.insert(path.clone());
                selector.unresolved.insert(path.clone());
            }
        }
        report.insert(spec.to_owned(), selector);
    }
    let graph = report
        .values()
        .any(Selector::single)
        .then(|| ExportGraph::new(snapshot));
    for callee in patterns {
        // Every pattern got its row in the loop above.
        let selector = report.entry(callee.import.clone()).or_default();
        // A specifier no file mentions matches no call, and a module outside
        // the snapshot named by one path keeps raw matching.
        if selector.importers.is_empty() || selector.external() {
            continue;
        }
        // Without a rule only the module counts: the export index does not read every language.
        let exported = if !rules.contains(&callee) {
            selector.single()
        } else if selector.single()
            && let (Some(graph), Some(module)) = (graph.as_ref(), selector.modules.first())
        {
            let mut keys = selector.importers.iter().map(|importer| {
                match graph
                    .resolve(importer, &callee.import, &callee.name, HOP_LIMIT)
                    .target
                {
                    Ok(key) => Some(Some(key)),
                    // The module itself explicitly exports the name as a
                    // value that is not a local function (an object such
                    // as `export const db = {..}` for a method selector).
                    // An opaque result from `export *` or from a later
                    // forwarding module is not accepted.
                    Err(ExportFailure::Opaque) if explicit_value(graph, module, &callee.name) => {
                        Some(None)
                    }
                    Err(_) => None,
                }
            });
            let first = keys.next().flatten();
            first.is_some() && keys.all(|key| key.is_some() && key == first)
        } else {
            false
        };
        if !exported {
            selector.removed.insert(callee.clone());
        }
    }
    let removed: BTreeSet<&CalleePattern> = report.values().flat_map(|s| &s.removed).collect();
    if removed.is_empty() {
        return (policy.clone(), report);
    }
    let restricted = policy.without_roles(&removed);
    (restricted, report)
}

#[cfg(test)]
mod tests;
