//! The imports of a Go file and the project files they lead to.
//!
//! Go imports a folder. The files that define a name the importer uses are
//! targets, the other files of the package are only passed. Files of one
//! package see each other without an import and get no edge here.

use super::{
    Facts, Lookup, Read, Reader, Resolved, Tree,
    found::{self, Found, Reason},
};
use crate::universal::{Deadline, Grammar};
use std::collections::{BTreeMap, BTreeSet};
use tree_sitter::Node;
use veryn_core::{evidence::UnknownCause, id::RepoPath};

#[cfg(test)]
mod tests;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Import {
    pub path: String,
    /// The name before the path, `.` and `_` included.
    alias: Option<String>,
    pub line: u32,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Module {
    pub imports: Vec<Import>,
    package: String,
    defined: BTreeSet<String>,
    /// The names B of `a.B` by a.
    used: BTreeMap<String, BTreeSet<String>>,
}

fn text<'a>(node: Node<'_>, source: &'a str) -> &'a str {
    source.get(node.byte_range()).unwrap_or_default()
}

/// Reads one file whose tree has no syntax error.
pub(super) fn read(root: Node<'_>, source: &str) -> Module {
    let mut out = Module::default();
    // The node and whether it stands outside of any body.
    let mut stack = vec![(root, true)];
    while let Some((node, mut top)) = stack.pop() {
        let field = |name| node.child_by_field_name(name).map(|n| text(n, source));
        match node.kind() {
            "package_clause" => {
                let name = node.named_children(&mut node.walk()).next();
                out.package = name.map_or("", |n| text(n, source)).to_owned();
            }
            "import_spec" => {
                if let Some(path) = field("path") {
                    out.imports.push(Import {
                        path: path.trim_matches(['"', '`']).to_owned(),
                        alias: field("name").map(str::to_owned),
                        line: node.start_position().row as u32 + 1,
                    });
                }
                continue;
            }
            "function_declaration" | "type_spec" | "type_alias" | "const_spec" | "var_spec" => {
                if top {
                    let mut cursor = node.walk();
                    let names = node.children_by_field_name("name", &mut cursor);
                    out.defined.extend(
                        names
                            .filter(|n| n.kind() != ",")
                            .map(|n| text(n, source).to_owned()),
                    );
                }
                top = false;
            }
            "method_declaration" => top = false,
            "selector_expression" => {
                if let Some(object) = node.child_by_field_name("operand")
                    && object.kind() == "identifier"
                    && let Some(name) = field("field")
                {
                    out.used
                        .entry(text(object, source).to_owned())
                        .or_default()
                        .insert(name.to_owned());
                }
            }
            "qualified_type" => {
                if let (Some(package), Some(name)) = (field("package"), field("name")) {
                    out.used
                        .entry(package.to_owned())
                        .or_default()
                        .insert(name.to_owned());
                }
            }
            _ => {}
        }
        stack.extend(node.named_children(&mut node.walk()).map(|c| (c, top)));
    }
    // The order of the source, the stack turned it around.
    out.imports.reverse();
    out
}

fn parent(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(dir, _)| dir)
}

/// A relative path inside the project, None above its root.
fn walk(dir: &str, path: &str) -> Option<String> {
    let mut parts: Vec<_> = dir.split('/').filter(|p| !p.is_empty()).collect();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => _ = parts.pop()?,
            _ => parts.push(part),
        }
    }
    Some(parts.join("/"))
}

/// A package of the standard library, or `C`.
fn standard(path: &str) -> bool {
    STANDARD.contains(&path.split('/').next().unwrap_or_default())
}

/// The top folders of the standard library, Go 1.25.
const STANDARD: &[&str] = &[
    "C",
    "archive",
    "bufio",
    "builtin",
    "bytes",
    "cmp",
    "compress",
    "container",
    "context",
    "crypto",
    "database",
    "debug",
    "embed",
    "encoding",
    "errors",
    "expvar",
    "flag",
    "fmt",
    "go",
    "hash",
    "html",
    "image",
    "index",
    "io",
    "iter",
    "log",
    "maps",
    "math",
    "mime",
    "net",
    "os",
    "path",
    "plugin",
    "reflect",
    "regexp",
    "runtime",
    "slices",
    "sort",
    "strconv",
    "strings",
    "structs",
    "sync",
    "syscall",
    "testing",
    "text",
    "time",
    "unicode",
    "unique",
    "unsafe",
    "weak",
];

/// What `go.mod` or `go.work` says about folders.
#[derive(Debug, Default)]
struct Manifest {
    module: Option<String>,
    /// Module path to a folder of the project.
    replaced: BTreeMap<String, String>,
    /// Folders of a workspace.
    together: BTreeSet<String>,
    /// Modules from outside.
    required: BTreeSet<String>,
}

impl Manifest {
    fn read(dir: &str, source: &str) -> Self {
        let mut out = Self::default();
        let mut block = String::new();
        for line in source.lines() {
            let line = line.split("//").next().unwrap_or_default().trim();
            if line == ")" {
                block.clear();
                continue;
            }
            let mut words: Vec<_> = line
                .split_whitespace()
                .map(|w| w.trim_matches(['"', '`']))
                .collect();
            if words.last() == Some(&"(") {
                block = words[0].to_owned();
                continue;
            }
            if !block.is_empty() {
                words.insert(0, &block);
            }
            match words.as_slice() {
                ["require", path, ..] => _ = out.required.insert((*path).to_owned()),
                ["module", path] => out.module = Some((*path).to_owned()),
                ["use", folder] => out.together.extend(walk(dir, folder)),
                ["replace", from, rest @ ..] => {
                    let to = rest.iter().skip_while(|w| **w != "=>").nth(1);
                    if let Some(to) = to.filter(|t| t.starts_with("./") || t.starts_with("../"))
                        && let Some(folder) = walk(dir, to)
                    {
                        out.replaced.insert((*from).to_owned(), folder);
                    }
                }
                _ => {}
            }
        }
        out
    }
}

/// The Go files of one side, prepared once for all of its imports.
pub(super) struct Index<'a> {
    files: BTreeMap<&'a str, Option<&'a Module>>,
    /// The files of each folder without its tests.
    folders: BTreeMap<&'a str, Vec<&'a str>>,
    modules: BTreeMap<String, Manifest>,
    workspaces: Vec<BTreeSet<String>>,
}

impl<'a> Index<'a> {
    /// `manifests` are all `go.mod` and `go.work` files of the side.
    pub fn new<'m>(
        files: impl IntoIterator<Item = (&'a str, Option<&'a Module>)>,
        manifests: impl IntoIterator<Item = (&'m str, &'m str)>,
    ) -> Self {
        let files: BTreeMap<_, _> = files
            .into_iter()
            .filter(|(path, _)| path.ends_with(".go"))
            .collect();
        let mut folders: BTreeMap<_, Vec<_>> = BTreeMap::new();
        for path in files.keys().filter(|p| !p.ends_with("_test.go")) {
            folders.entry(parent(path)).or_default().push(*path);
        }
        let (mut modules, mut workspaces) = (BTreeMap::new(), Vec::new());
        for (path, source) in manifests {
            let read = Manifest::read(parent(path), source);
            match path.rsplit('/').next() {
                Some("go.mod") => _ = modules.insert(parent(path).to_owned(), read),
                Some("go.work") => workspaces.push(read.together),
                _ => {}
            }
        }
        Self {
            files,
            folders,
            modules,
            workspaces,
        }
    }

    /// The folder of the module that a file belongs to.
    fn home(&self, file: &str) -> Option<&str> {
        let mut dir = parent(file);
        loop {
            if let Some((home, _)) = self.modules.get_key_value(dir) {
                return Some(home);
            }
            if dir.is_empty() {
                return None;
            }
            dir = parent(dir);
        }
    }

    /// The folder an import path means. Ok(None): outside of the project.
    fn folder(&self, importer: &str, path: &str) -> Result<Option<String>, Reason> {
        let below = |module: &str| {
            path.strip_prefix(module)
                .filter(|rest| rest.is_empty() || rest.starts_with('/'))
        };
        let Some(home) = self.home(importer) else {
            // Without go.mod the place of the sources is not known.
            return if standard(path) {
                Ok(None)
            } else {
                Err(Reason::Missing)
            };
        };
        let own = &self.modules[home];
        // The longest module path wins.
        let mut best: Option<(usize, Result<String, Reason>)> = None;
        let mut offer = |module: &str, found: Result<String, Reason>| {
            if best.as_ref().is_none_or(|(len, _)| module.len() > *len) {
                best = Some((module.len(), found));
            }
        };
        for (module, dir) in &own.replaced {
            if let Some(rest) = below(module) {
                offer(module, walk(dir, rest).ok_or(Reason::Missing));
            }
        }
        for (dir, manifest) in &self.modules {
            let Some(module) = &manifest.module else {
                continue;
            };
            let Some(rest) = below(module) else { continue };
            let near = dir == home
                || self
                    .workspaces
                    .iter()
                    .any(|w| w.contains(home) && w.contains(dir));
            // Another module of the project is taken from its published
            // version unless a manifest says otherwise.
            let found = if near {
                walk(dir, rest).ok_or(Reason::Missing)
            } else {
                Err(Reason::Ambiguous)
            };
            offer(module, found);
        }
        if let Some((_, found)) = best {
            return found.map(Some);
        }
        let vendored = walk(home, &format!("vendor/{path}"));
        if let Some(dir) = vendored.filter(|dir| self.folders.contains_key(dir.as_str())) {
            return Ok(Some(dir));
        }
        if standard(path) || own.required.iter().any(|m| below(m).is_some()) {
            Ok(None)
        } else {
            Err(Reason::Missing)
        }
    }

    pub fn resolve(&self, importer: &str, import: &Import) -> Found {
        let mut out = Found::default();
        // "." only works without modules.
        if import.path.starts_with('.') {
            out.unknown.insert(Reason::Missing);
            return out;
        }
        let dir = match self.folder(importer, &import.path) {
            Ok(None) => {
                out.external = true;
                return out;
            }
            Ok(Some(dir)) => dir,
            Err(reason) => {
                out.unknown.insert(reason);
                return out;
            }
        };
        let Some(files) = self.folders.get(dir.as_str()) else {
            out.unknown.insert(Reason::Missing);
            return out;
        };
        let this = self.files.get(importer).copied().flatten();
        for &file in files {
            let Some(module) = self.files[file] else {
                // Not parsed: it can define the name.
                out.passages.insert(file.to_owned());
                continue;
            };
            let local = import.alias.as_deref().unwrap_or(&module.package);
            let named = local == "."
                || this
                    .and_then(|t| t.used.get(local))
                    .is_some_and(|names| !names.is_disjoint(&module.defined));
            let list = if named {
                &mut out.targets
            } else {
                &mut out.passages
            };
            list.insert(file.to_owned());
        }
        out.targets.remove(importer);
        out.passages.remove(importer);
        out
    }
}

pub(super) struct Go;

impl Reader for Go {
    fn grammars(&self) -> &'static [Grammar] {
        &[Grammar::Go]
    }

    fn implicit(&self) -> bool {
        true
    }

    fn read(
        &self,
        grammar: Grammar,
        _: &RepoPath,
        bytes: &[u8],
        deadline: &Deadline,
    ) -> Result<Read, UnknownCause> {
        let module = found::parse(grammar, bytes, deadline, read)?;
        let imports = module.imports.iter().enumerate();
        Ok(Read {
            imports: imports
                .map(|(index, import)| super::Import {
                    line: import.line,
                    module: super::Module::Literal(import.path.clone()),
                    names: vec![],
                    index,
                })
                .collect(),
            facts: Facts::Go(module),
        })
    }

    fn index<'t>(
        &self,
        tree: &'t Tree,
        facts: &'t BTreeMap<&'t RepoPath, &'t Facts>,
    ) -> Box<dyn Lookup + 't> {
        let files = tree.files().keys().map(|path| {
            let module = match facts.get(path) {
                Some(Facts::Go(module)) => Some(module),
                _ => None,
            };
            (path.as_str(), module)
        });
        let manifests = tree.files().iter().filter_map(|(path, bytes)| {
            let name = path.as_str().rsplit('/').next()?;
            let wanted = matches!(name, "go.mod" | "go.work");
            Some((
                path.as_str(),
                std::str::from_utf8(bytes).ok().filter(|_| wanted)?,
            ))
        });
        Box::new(Lookups {
            index: Index::new(files, manifests),
            facts,
        })
    }
}

struct Lookups<'t> {
    index: Index<'t>,
    facts: &'t BTreeMap<&'t RepoPath, &'t Facts>,
}

impl Lookup for Lookups<'_> {
    fn resolve(&self, importer: &RepoPath, import: &super::Import) -> Resolved {
        match self.facts.get(importer) {
            Some(Facts::Go(module)) => module
                .imports
                .get(import.index)
                .map(|import| {
                    let path = importer.as_str();
                    self.index.resolve(path, import).or_own(path).into()
                })
                .unwrap_or_default(),
            _ => Resolved::default(),
        }
    }
}
