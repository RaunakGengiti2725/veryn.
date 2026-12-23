//! The imports of a Python file and the project files they lead to.
//!
//! The search path of the interpreter is not in the source. Only folders that
//! enclose the importer, and a `src` folder in one of them, count as roots.
//! Two possible files for one name are reported as unknown, never drawn.

use super::{
    Facts, Lookup, Read, Reader, Resolved, Tree,
    found::{self, Found, Reason},
};
use crate::universal::{Deadline, Grammar};
use std::collections::{BTreeMap, BTreeSet};
use tree_sitter::Node;
use veryn_core::{evidence::UnknownCause, id::RepoPath};

mod declared;
#[cfg(test)]
mod tests;

use declared::Declared;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Form {
    /// `import a.b`
    Module,
    /// `from a import b`
    From,
    /// A call that loads a module by a name computed at run time.
    Dynamic,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Import {
    pub form: Form,
    /// As written, with its leading dots. Empty for a dynamic import.
    pub specifier: String,
    /// The names after `import` in a `from` statement, `*` included.
    pub names: Vec<String>,
    pub line: u32,
}

/// What a name of the module holds after the module has run.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Bound {
    /// The submodule of that name, loaded by the initializer itself.
    Submodule,
    /// Something else.
    Value,
    /// Taken by that name from the module with this absolute name.
    From(String),
    /// Depends on a branch, or is only read.
    Maybe,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Module {
    pub imports: Vec<Import>,
    bound: BTreeMap<String, Bound>,
    /// Can hold names that no statement shows, e.g. after `import *`.
    open: bool,
    /// The strings of a statement that names `__all__`.
    listed: BTreeSet<String>,
}

#[derive(Clone, Copy)]
struct Place {
    /// Inside a function, class, lambda or comprehension.
    inner: bool,
    /// Inside a branch, loop or handler.
    branch: bool,
}

/// Reads one file whose tree has no syntax error.
pub(super) fn read(root: Node<'_>, source: &str) -> Module {
    let mut out = Module::default();
    let mut loaders = BTreeSet::from(["__import__".to_owned(), "import_module".to_owned()]);
    let mut stack = vec![(
        root,
        Place {
            inner: false,
            branch: false,
        },
    )];
    while let Some((node, mut place)) = stack.pop() {
        match node.kind() {
            "import_statement" => {
                for item in fields(node, "name") {
                    let name = dotted(item.child_by_field_name("name").unwrap_or(item), source);
                    if !place.inner {
                        let local = item.child_by_field_name("alias").map_or_else(
                            || name.split('.').next().unwrap_or_default(),
                            |a| text(a, source),
                        );
                        out.bind(local, Bound::Value, place.branch);
                    }
                    out.push(Form::Module, name, vec![], node);
                }
                continue;
            }
            "import_from_statement" => {
                out.names_from(node, source, place, &mut loaders);
                continue;
            }
            "future_import_statement" => {
                out.push(Form::Module, "__future__".to_owned(), vec![], node);
                continue;
            }
            "call" => {
                let name = node.child_by_field_name("function").map(|f| {
                    let last = f.child_by_field_name("attribute").unwrap_or(f);
                    text(last, source)
                });
                if name.is_some_and(|n| loaders.contains(n)) {
                    out.push(Form::Dynamic, String::new(), vec![], node);
                }
                if name.is_some_and(|n| matches!(n, "globals" | "setattr" | "vars" | "exec")) {
                    out.open = true;
                }
            }
            "function_definition" | "class_definition" => {
                if let Some(name) = node.child_by_field_name("name").map(|n| text(n, source))
                    && !place.inner
                {
                    out.open |= name == "__getattr__";
                    out.bind(name, Bound::Value, place.branch);
                }
                place.inner = true;
            }
            "lambda"
            | "list_comprehension"
            | "set_comprehension"
            | "dictionary_comprehension"
            | "generator_expression" => place.inner = true,
            "if_statement"
            | "try_statement"
            | "for_statement"
            | "while_statement"
            | "with_statement"
            | "match_statement"
            | "conditional_expression"
            | "boolean_operator" => place.branch = true,
            "global_statement" | "delete_statement" => {
                for name in identifiers(node, source) {
                    out.bound.insert(name, Bound::Maybe);
                }
                continue;
            }
            // An annotation without a value binds nothing.
            "assignment" if node.child_by_field_name("right").is_none() => continue,
            "assignment" | "augmented_assignment" if !place.inner => {
                if let Some(left) = node.child_by_field_name("left") {
                    let names = identifiers(left, source);
                    if names.iter().any(|n| n == "__all__") {
                        out.listed.extend(strings(node, source));
                    }
                    let plain = matches!(
                        left.kind(),
                        "identifier" | "pattern_list" | "tuple_pattern" | "list_pattern"
                    );
                    let sure = plain;
                    for name in names {
                        out.bind(&name, Bound::Value, place.branch || !sure);
                    }
                }
            }
            // `__all__.extend([...])`
            "expression_statement"
                if !place.inner && identifiers(node, source).iter().any(|n| n == "__all__") =>
            {
                out.listed.extend(strings(node, source));
            }
            "attribute" => {
                // The name after the dot belongs to the object.
                if text(node, source) == "sys.modules" {
                    out.open = true;
                }
                if let Some(object) = node.child_by_field_name("object") {
                    stack.push((object, place));
                }
                continue;
            }
            "keyword_argument" => {
                if let Some(value) = node.child_by_field_name("value") {
                    stack.push((value, place));
                }
                continue;
            }
            "identifier" if !place.inner => {
                out.bound
                    .entry(text(node, source).to_owned())
                    .or_insert(Bound::Maybe);
            }
            _ => {}
        }
        let at = stack.len();
        stack.extend(node.named_children(&mut node.walk()).map(|c| (c, place)));
        stack[at..].reverse();
    }
    out
}

impl Module {
    fn push(&mut self, form: Form, specifier: String, names: Vec<String>, node: Node<'_>) {
        self.imports.push(Import {
            form,
            specifier,
            names,
            line: node.start_position().row as u32 + 1,
        });
    }

    fn bind(&mut self, name: &str, value: Bound, branch: bool) {
        let value = match (self.bound.get(name), value) {
            // Loaded now or loaded by the importer: the same submodule.
            (None | Some(Bound::Submodule), Bound::Submodule) => Bound::Submodule,
            (_, value) if !branch => value,
            (Some(Bound::Value), Bound::Value) => Bound::Value,
            _ => Bound::Maybe,
        };
        self.bound.insert(name.to_owned(), value);
    }

    fn names_from(
        &mut self,
        node: Node<'_>,
        source: &str,
        place: Place,
        loaders: &mut BTreeSet<String>,
    ) {
        let Some(module) = node.child_by_field_name("module_name") else {
            return;
        };
        let specifier = dotted(module, source);
        let own = specifier.strip_prefix('.');
        // `from .b import x` also leaves the submodule b in the package.
        if let Some(first) = own.and_then(|s| s.split('.').next())
            && !first.is_empty()
            && !place.inner
        {
            self.bind(first, Bound::Submodule, place.branch);
        }
        let mut names = Vec::new();
        for item in fields(node, "name") {
            let name = dotted(item.child_by_field_name("name").unwrap_or(item), source);
            let alias = item.child_by_field_name("alias").map(|a| text(a, source));
            let local = alias.unwrap_or(&name);
            if specifier == "importlib" && name == "import_module" {
                loaders.insert(local.to_owned());
            }
            if !place.inner {
                let value = match own {
                    Some("") if local == name => Bound::Submodule,
                    None if local == name => Bound::From(specifier.clone()),
                    _ => Bound::Value,
                };
                self.bind(local, value, place.branch);
            }
            names.push(name);
        }
        if node
            .named_children(&mut node.walk())
            .any(|c| c.kind() == "wildcard_import")
        {
            self.open |= !place.inner;
            names.push("*".to_owned());
        }
        self.push(Form::From, specifier, names, node);
    }
}

fn text<'a>(node: Node<'_>, source: &'a str) -> &'a str {
    source.get(node.byte_range()).unwrap_or_default()
}

fn fields<'a>(node: Node<'a>, name: &str) -> Vec<Node<'a>> {
    node.children_by_field_name(name, &mut node.walk())
        .collect()
}

/// The parts of a dotted name without the spaces and comments between them.
fn dotted(node: Node<'_>, source: &str) -> String {
    let mut out = String::new();
    let mut stack = vec![node];
    while let Some(n) = stack.pop() {
        match n.kind() {
            "identifier" => out.push_str(text(n, source)),
            "." => out.push('.'),
            "import_prefix" if n.child_count() == 0 => {
                out.extend(text(n, source).chars().filter(|c| *c == '.'));
            }
            _ => {
                let at = stack.len();
                stack.extend(n.children(&mut n.walk()));
                stack[at..].reverse();
            }
        }
    }
    out
}

fn leaves(node: Node<'_>, source: &str, kind: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut stack = vec![node];
    while let Some(n) = stack.pop() {
        if n.kind() == kind {
            out.push(text(n, source).to_owned());
        }
        stack.extend(n.named_children(&mut n.walk()));
    }
    out
}

fn identifiers(node: Node<'_>, source: &str) -> Vec<String> {
    leaves(node, source, "identifier")
}

fn strings(node: Node<'_>, source: &str) -> Vec<String> {
    leaves(node, source, "string_content")
}

fn join(dir: &str, name: &str) -> String {
    if dir.is_empty() {
        name.to_owned()
    } else {
        format!("{dir}/{name}")
    }
}

fn parent(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(dir, _)| dir)
}

/// What stands under one name in a folder, in the order of the interpreter.
enum Unit {
    Package(String),
    File(String),
    /// A folder with Python files and without an initializer.
    Folder,
}

/// The Python files of one side, prepared once for all of its imports.
pub(super) struct Index<'a> {
    /// None for a file that is there but was not parsed.
    files: BTreeMap<&'a str, Option<&'a Module>>,
    folders: BTreeSet<&'a str>,
    /// Names that a folder outside of any package offers.
    offered: BTreeSet<&'a str>,
    declared: Declared,
}

impl<'a> Index<'a> {
    /// `manifests` are the files that name packages from outside.
    pub fn new<'m>(
        files: impl IntoIterator<Item = (&'a str, Option<&'a Module>)>,
        manifests: impl IntoIterator<Item = (&'m str, &'m str)>,
    ) -> Self {
        let files: BTreeMap<_, _> = files
            .into_iter()
            .filter(|(path, _)| path.ends_with(".py"))
            .collect();
        let mut folders = BTreeSet::from([""]);
        for path in files.keys() {
            let mut dir = parent(path);
            while folders.insert(dir) {
                dir = parent(dir);
            }
        }
        let mut out = Self {
            files,
            folders,
            offered: BTreeSet::new(),
            declared: Declared::new(manifests),
        };
        let mut offered = BTreeSet::new();
        for path in out.files.keys().chain(out.folders.iter()) {
            if !path.is_empty() && !out.package(parent(path)) {
                let name = path.rsplit('/').next().unwrap_or_default();
                offered.insert(name.strip_suffix(".py").unwrap_or(name));
            }
        }
        out.offered = offered;
        out
    }

    fn package(&self, dir: &str) -> bool {
        self.files.contains_key(join(dir, "__init__.py").as_str())
    }

    fn unit(&self, dir: &str, name: &str) -> Option<Unit> {
        let base = join(dir, name);
        let init = format!("{base}/__init__.py");
        let file = format!("{base}.py");
        if self.files.contains_key(init.as_str()) {
            Some(Unit::Package(init))
        } else if self.files.contains_key(file.as_str()) {
            Some(Unit::File(file))
        } else {
            self.folders.contains(base.as_str()).then_some(Unit::Folder)
        }
    }

    pub fn resolve(&self, importer: &str, import: &Import) -> Found {
        let mut out = Found::default();
        let tail = import.specifier.trim_start_matches('.');
        let dots = import.specifier.len() - tail.len();
        let parts: Vec<_> = tail.split('.').filter(|p| !p.is_empty()).collect();
        // The interpreter normalizes such names, a file name is taken as it is.
        let exact = import.specifier.is_ascii() && import.names.iter().all(|n| n.is_ascii());
        if import.form == Form::Dynamic {
            out.unknown.insert(Reason::Dynamic);
        } else if dots > 0 {
            let mut dir = Some(parent(importer));
            for _ in 1..dots {
                dir = dir.filter(|d| !d.is_empty()).map(parent);
            }
            match dir.filter(|_| exact) {
                Some(dir) => self.follow(dir, &parts, import, &mut out),
                None => _ = out.unknown.insert(Reason::Missing),
            }
        } else if let Some(first) = parts.first() {
            self.absolute(importer, first, &parts, import, exact, &mut out);
        }
        // `from . import b` in the initializer itself.
        out.targets.remove(importer);
        out.names.remove(importer);
        out.passages.remove(importer);
        out
    }

    fn absolute(
        &self,
        importer: &str,
        first: &str,
        parts: &[&str],
        import: &Import,
        exact: bool,
        out: &mut Found,
    ) {
        let mut roots = BTreeSet::new();
        let mut dir = parent(importer);
        loop {
            for root in [dir.to_owned(), join(dir, "src")] {
                if !self.package(&root) {
                    roots.insert(root);
                }
            }
            if dir.is_empty() {
                break;
            }
            dir = parent(dir);
        }
        let (mut solid, mut loose) = (Vec::new(), Vec::new());
        for root in &roots {
            match self.unit(root, first) {
                Some(Unit::Folder) => loose.push(root),
                Some(_) => solid.push(root),
                None => {}
            }
        }
        let standard = STANDARD.contains(&first);
        // An installed module wins over a folder without an initializer.
        if standard && solid.is_empty() {
            out.external = true;
            return;
        }
        // Another first match on the search path would hide this one.
        if standard || solid.len() > 1 {
            out.unknown.insert(Reason::Ambiguous);
            return;
        }
        let candidates = if solid.is_empty() { loose } else { solid };
        if candidates.is_empty() {
            // Next to the importer, inside its package: only a script finds it.
            let beside = self.unit(parent(importer), first).is_some();
            // Without evidence that it comes from outside it stays unknown.
            if beside || self.offered.contains(first) || !self.declared.has(importer, first) {
                out.unknown.insert(Reason::Missing);
            } else {
                out.external = true;
            }
            return;
        }
        if !exact {
            out.unknown.insert(Reason::Missing);
            return;
        }
        let mut found: Vec<Found> = Vec::new();
        for root in candidates {
            let mut one = Found::default();
            self.follow(root, parts, import, &mut one);
            if !one.targets.is_empty() || found.is_empty() {
                found.retain(|f| !f.targets.is_empty());
                found.push(one);
            }
        }
        if found.len() > 1 {
            out.unknown.insert(Reason::Ambiguous);
        } else if let Some(one) = found.pop() {
            *out = one;
        }
    }

    /// Walks from a folder down the dotted name, then to the imported names.
    fn follow(&self, start: &str, parts: &[&str], import: &Import, out: &mut Found) {
        let mut dir = start.to_owned();
        let mut last = None;
        for (i, part) in parts.iter().enumerate() {
            match self.unit(&dir, part) {
                Some(Unit::File(file)) if i + 1 == parts.len() => {
                    for name in &import.names {
                        out.take(&file, name);
                    }
                    out.targets.insert(file);
                    return;
                }
                Some(Unit::Package(init)) => last = Some(init),
                Some(Unit::Folder) => last = None,
                _ => {
                    out.unknown.insert(Reason::Missing);
                    return;
                }
            }
            if i + 1 < parts.len() {
                out.passages.extend(last.clone());
            }
            dir = join(&dir, part);
        }
        let own = parts.is_empty();
        if own {
            let init = join(&dir, "__init__.py");
            last = self.files.contains_key(init.as_str()).then_some(init);
        }
        if import.form == Form::Module {
            match last {
                Some(init) => _ = out.targets.insert(init),
                None => _ = out.unknown.insert(Reason::Missing),
            }
            return;
        }
        let module = last.as_ref().map(|init| self.files[init.as_str()]);
        for name in &import.names {
            self.member(&dir, name, last.as_deref(), module, out);
        }
        if let Some(init) = last
            && !own
            && !out.targets.contains(&init)
        {
            out.passages.insert(init);
        }
    }

    /// One name after `from package import`.
    fn member(
        &self,
        dir: &str,
        name: &str,
        init: Option<&str>,
        module: Option<Option<&Module>>,
        out: &mut Found,
    ) {
        let below = match self.unit(dir, name) {
            Some(Unit::Package(path) | Unit::File(path)) => Some(path),
            // A folder has no file of its own to lead to.
            Some(Unit::Folder) | None => None,
        };
        let Some(init) = init else {
            match below {
                Some(path) => _ = out.targets.insert(path),
                None => _ = out.unknown.insert(Reason::Missing),
            }
            return;
        };
        let open = module.flatten().is_none_or(|m| m.open);
        if name == "*" {
            out.take(init, name);
            // `__all__` can name submodules, and the star then loads them.
            if let Some(m) = module.flatten()
                && m.listed.iter().any(|n| {
                    !matches!(m.bound.get(n), Some(Bound::Value))
                        && matches!(self.unit(dir, n), Some(Unit::Package(_) | Unit::File(_)))
                })
            {
                out.unknown.insert(Reason::Ambiguous);
            }
            return;
        }
        let bound = module.flatten().and_then(|m| m.bound.get(name));
        let itself = match bound {
            Some(Bound::Submodule) => true,
            Some(Bound::From(from)) => {
                let from = from.replace('.', "/");
                dir == from || dir.ends_with(&format!("/{from}"))
            }
            _ => false,
        };
        match (below, bound) {
            (Some(path), None) if !open => _ = out.targets.insert(path),
            (Some(path), _) if itself && !open => _ = out.targets.insert(path),
            (_, Some(Bound::Value | Bound::From(_))) if !itself => out.take(init, name),
            (Some(_), _) => _ = out.unknown.insert(Reason::Ambiguous),
            // The initializer shows no such name, and no file has it.
            (None, None | Some(Bound::Submodule)) if !open => {
                out.unknown.insert(Reason::Missing);
            }
            (None, _) if itself => _ = out.unknown.insert(Reason::Missing),
            (None, _) => out.take(init, name),
        }
    }
}

/// The modules of the standard library, Python 3.8 to 3.14. They are found
/// before or after a file of the project, depending on how the program starts.
const STANDARD: &[&str] = &[
    "abc",
    "annotationlib",
    "antigravity",
    "argparse",
    "array",
    "ast",
    "asyncio",
    "atexit",
    "base64",
    "bdb",
    "binascii",
    "bisect",
    "builtins",
    "bz2",
    "cProfile",
    "calendar",
    "cmath",
    "cmd",
    "code",
    "codecs",
    "codeop",
    "collections",
    "colorsys",
    "compileall",
    "compression",
    "concurrent",
    "configparser",
    "contextlib",
    "contextvars",
    "copy",
    "copyreg",
    "csv",
    "ctypes",
    "curses",
    "dataclasses",
    "datetime",
    "dbm",
    "decimal",
    "difflib",
    "dis",
    "doctest",
    "email",
    "encodings",
    "ensurepip",
    "enum",
    "errno",
    "faulthandler",
    "fcntl",
    "filecmp",
    "fileinput",
    "fnmatch",
    "fractions",
    "ftplib",
    "functools",
    "gc",
    "genericpath",
    "getopt",
    "getpass",
    "gettext",
    "glob",
    "graphlib",
    "grp",
    "gzip",
    "hashlib",
    "heapq",
    "hmac",
    "html",
    "http",
    "idlelib",
    "imaplib",
    "importlib",
    "inspect",
    "io",
    "ipaddress",
    "itertools",
    "json",
    "keyword",
    "linecache",
    "locale",
    "logging",
    "lzma",
    "mailbox",
    "marshal",
    "math",
    "mimetypes",
    "mmap",
    "modulefinder",
    "msvcrt",
    "multiprocessing",
    "netrc",
    "nt",
    "ntpath",
    "nturl2path",
    "numbers",
    "opcode",
    "operator",
    "optparse",
    "os",
    "pathlib",
    "pdb",
    "pickle",
    "pickletools",
    "pkgutil",
    "platform",
    "plistlib",
    "poplib",
    "posix",
    "posixpath",
    "pprint",
    "profile",
    "pstats",
    "pty",
    "pwd",
    "py_compile",
    "pyclbr",
    "pydoc",
    "pydoc_data",
    "pyexpat",
    "queue",
    "quopri",
    "random",
    "re",
    "readline",
    "reprlib",
    "resource",
    "rlcompleter",
    "runpy",
    "sched",
    "secrets",
    "select",
    "selectors",
    "shelve",
    "shlex",
    "shutil",
    "signal",
    "site",
    "smtplib",
    "socket",
    "socketserver",
    "sqlite3",
    "sre_compile",
    "sre_constants",
    "sre_parse",
    "ssl",
    "stat",
    "statistics",
    "string",
    "stringprep",
    "struct",
    "subprocess",
    "symtable",
    "sys",
    "sysconfig",
    "syslog",
    "tabnanny",
    "tarfile",
    "tempfile",
    "termios",
    "textwrap",
    "this",
    "threading",
    "time",
    "timeit",
    "tkinter",
    "token",
    "tokenize",
    "tomllib",
    "trace",
    "traceback",
    "tracemalloc",
    "tty",
    "turtle",
    "turtledemo",
    "types",
    "typing",
    "unicodedata",
    "unittest",
    "urllib",
    "uuid",
    "venv",
    "warnings",
    "wave",
    "weakref",
    "webbrowser",
    "winreg",
    "winsound",
    "wsgiref",
    "xml",
    "xmlrpc",
    "zipapp",
    "zipfile",
    "zipimport",
    "zlib",
    "zoneinfo",
    "__future__",
    "asynchat",
    "asyncore",
    "distutils",
    "imp",
    "smtpd",
];

pub(super) struct Python;

impl Reader for Python {
    fn grammars(&self) -> &'static [Grammar] {
        &[Grammar::Python]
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
                    module: if import.form == Form::Dynamic {
                        super::Module::Dynamic
                    } else {
                        super::Module::Literal(import.specifier.clone())
                    },
                    names: import.names.clone(),
                    index,
                })
                .collect(),
            facts: Facts::Python(module),
        })
    }

    fn index<'t>(
        &self,
        tree: &'t Tree,
        facts: &'t BTreeMap<&'t RepoPath, &'t Facts>,
    ) -> Box<dyn Lookup + 't> {
        let files = tree.files().keys().map(|path| {
            let module = match facts.get(path) {
                Some(Facts::Python(module)) => Some(module),
                _ => None,
            };
            (path.as_str(), module)
        });
        let manifests = tree.files().iter().filter_map(|(path, bytes)| {
            let wanted = declared::manifest(path.as_str());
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
            Some(Facts::Python(module)) => module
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
