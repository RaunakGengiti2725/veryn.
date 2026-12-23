//! The imports of a Rust file and the project files they lead to.
//!
//! Paths are followed through the module tree that Cargo and the `mod` items
//! spell out. A path of a dependency is followed only if its manifest entry
//! names a folder of the project. Macros are not expanded.

use super::{
    Facts, Lookup, Read, Reader, Resolved, Tree,
    found::{self, Found, Reason},
};
use crate::universal::{Deadline, Grammar};
use std::collections::{BTreeMap, BTreeSet};
use tree_sitter::Node;
use veryn_core::{evidence::UnknownCause, id::RepoPath};

mod cargo;
#[cfg(test)]
mod tests;

use cargo::{Origin, Package};

/// Names looked up for one path, and how deep they may lead into each other.
const LOOKUPS: usize = 500;
const DEPTH: usize = 40;
/// Modules of one side. A file declared twice at each level doubles them.
const PLACES: usize = 200_000;

/// One path on its way through the modules.
#[derive(Default)]
struct Way {
    /// Files whose `use` forwards a module on the way.
    through: BTreeSet<String>,
    /// Lookups that wait for their own result: a circle of `use` items.
    busy: BTreeSet<(At, String)>,
    lookups: usize,
    /// The search was cut off, so a name that was not found can exist.
    cut: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Form {
    /// `mod a;`
    Mod,
    Use,
    /// A path in an expression, a type or the arguments of a macro.
    Path,
    /// The same, but it can be anything the macro makes of it.
    Token,
    /// `include!`
    Include,
    /// Items that only exist after a macro ran.
    Macro,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Import {
    pub form: Form,
    /// Parts of the path. A last part `*` is a glob.
    pub path: Vec<String>,
    pub line: u32,
    scope: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Child {
    name: String,
    /// The scope of an inline module.
    inline: Option<usize>,
    /// The value of a `path` attribute.
    file: Option<String>,
    /// A `path` that depends on the configuration.
    unsure: bool,
}

/// The file itself is scope 0, each inline module is one more.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Scope {
    name: String,
    parent: Option<usize>,
    children: Vec<Child>,
    items: BTreeSet<String>,
    uses: BTreeMap<String, BTreeSet<Vec<String>>>,
    /// `use` inside a function: seen by this file only.
    inner: BTreeMap<String, BTreeSet<Vec<String>>>,
    globs: BTreeSet<Vec<String>>,
    /// A macro can add names here.
    open: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Module {
    pub imports: Vec<Import>,
    seen: BTreeSet<(bool, usize, Vec<String>)>,
    scopes: Vec<Scope>,
    /// Macros with `#[macro_export]`, which live in the crate root.
    exported: BTreeSet<String>,
}

fn text<'a>(node: Node<'_>, source: &'a str) -> &'a str {
    source.get(node.byte_range()).unwrap_or_default()
}

fn name(node: Node<'_>, source: &str) -> String {
    let text = text(node, source);
    text.strip_prefix("r#").unwrap_or(text).to_owned()
}

fn simple(kind: &str) -> bool {
    matches!(
        kind,
        "identifier" | "type_identifier" | "crate" | "self" | "super" | "metavariable"
    )
}

/// The parts of a path without generic arguments.
fn parts(node: Node<'_>, source: &str) -> Option<Vec<String>> {
    let mut out = Vec::new();
    let mut at = Some(node);
    while let Some(n) = at {
        match n.kind() {
            "scoped_identifier" | "scoped_type_identifier" => {
                out.push(name(n.child_by_field_name("name")?, source));
                at = n.child_by_field_name("path");
                if at.is_none() {
                    // `::name` starts at the crates.
                    out.push("::".to_owned());
                }
            }
            kind if simple(kind) => {
                let part = name(n, source);
                out.push(if part == "$crate" {
                    "crate".to_owned()
                } else {
                    part
                });
                at = None;
            }
            _ => return None,
        }
    }
    out.reverse();
    Some(out)
}

/// Reads one file whose tree has no syntax error.
pub(super) fn read(root: Node<'_>, source: &str) -> Module {
    let mut out = Module {
        scopes: vec![Scope::default()],
        ..Module::default()
    };
    // The node, its scope and whether it stands inside a body.
    let mut stack = vec![(root, 0, false, vec![])];
    while let Some((node, mut scope, mut body, attributes)) = stack.pop() {
        let item = !body;
        match node.kind() {
            "mod_item" => {
                let Some(label) = node.child_by_field_name("name").map(|n| name(n, source)) else {
                    continue;
                };
                let (file, unsure) = path_attribute(&attributes, source);
                let block = node.child_by_field_name("body");
                let inline = block.map(|_| out.scopes.len());
                out.scopes[scope].children.push(Child {
                    name: label.clone(),
                    inline,
                    file,
                    unsure,
                });
                let Some(block) = block else {
                    out.push(Form::Mod, vec![label], scope, node);
                    continue;
                };
                out.scopes.push(Scope {
                    name: label,
                    parent: Some(scope),
                    ..Scope::default()
                });
                stack.push((block, out.scopes.len() - 1, false, vec![]));
                continue;
            }
            "use_declaration" => {
                if let Some(tree) = node.child_by_field_name("argument") {
                    out.use_tree(tree, source, scope, body);
                }
                continue;
            }
            "extern_crate_declaration" => {
                if let Some(id) = node.child_by_field_name("name").map(|n| name(n, source)) {
                    let local = node
                        .child_by_field_name("alias")
                        .map_or(id.clone(), |n| name(n, source));
                    let path = vec!["::".to_owned(), id];
                    out.scopes[scope]
                        .uses
                        .entry(local)
                        .or_default()
                        .insert(path.clone());
                    out.push(Form::Use, path, scope, node);
                }
                continue;
            }
            "macro_definition" => {
                if let Some(id) = node.child_by_field_name("name").map(|n| name(n, source)) {
                    if attributes
                        .iter()
                        .any(|a| text(*a, source).contains("macro_export"))
                    {
                        out.exported.insert(id.clone());
                    }
                    out.scopes[scope].items.insert(id);
                }
                out.tokens(node, source, scope, true);
                continue;
            }
            "macro_invocation" => {
                let called = node.child_by_field_name("macro");
                let path = called.and_then(|m| parts(m, source));
                let last = path.as_ref().and_then(|p| p.last()).map(String::as_str);
                if last == Some("include") {
                    let file = literal(node, source);
                    out.push(Form::Include, file.into_iter().collect(), scope, node);
                    if item {
                        out.scopes[scope].open = true;
                    }
                    continue;
                }
                if let Some(path) = path.filter(|p| p.len() > 1) {
                    out.push(Form::Path, path, scope, node);
                }
                if item {
                    out.scopes[scope].open = true;
                    if mentions(node, &["mod", "use"]) {
                        out.push(Form::Macro, vec![], scope, node);
                        continue;
                    }
                }
                out.tokens(node, source, scope, false);
                continue;
            }
            "scoped_identifier" | "scoped_type_identifier" => {
                if let Some(path) = parts(node, source) {
                    out.push(Form::Path, path, scope, node);
                    continue;
                }
                // Only its head can hold another path.
                let mut head = node;
                while let Some(next) = head
                    .child_by_field_name("path")
                    .filter(|_| head.kind().starts_with("scoped_"))
                {
                    head = next;
                }
                if head.id() != node.id() {
                    stack.push((head, scope, body, vec![]));
                }
                continue;
            }
            "inner_attribute_item" => continue,
            "function_item"
            | "const_item"
            | "static_item"
            | "struct_item"
            | "enum_item"
            | "union_item"
            | "type_item"
            | "trait_item"
            | "function_signature_item" => {
                if let (true, Some(n)) = (item, node.child_by_field_name("name")) {
                    out.scopes[scope].items.insert(name(n, source));
                }
                body = true;
            }
            "impl_item" | "block" => body = true,
            "source_file" => scope = 0,
            _ => {}
        }
        let at = stack.len();
        let mut before = Vec::new();
        for child in node.named_children(&mut node.walk()) {
            match child.kind() {
                "attribute_item" => before.push(child),
                "line_comment" | "block_comment" => {}
                _ => stack.push((child, scope, body, std::mem::take(&mut before))),
            }
        }
        stack[at..].reverse();
    }
    out.seen.clear();
    out
}

fn path_attribute(attributes: &[Node<'_>], source: &str) -> (Option<String>, bool) {
    let (mut file, mut unsure) = (None, false);
    for item in attributes {
        let Some(attribute) = item.named_child(0) else {
            continue;
        };
        let label = attribute.named_child(0).map_or("", |n| text(n, source));
        if label == "path" {
            file = literal(attribute, source);
            unsure |= file.is_none();
        } else if label == "cfg_attr" && text(attribute, source).contains("path") {
            unsure = true;
        }
    }
    (file, unsure)
}

/// The only string inside a node, without escapes.
fn literal(node: Node<'_>, source: &str) -> Option<String> {
    let mut found = None;
    let mut stack = vec![node];
    while let Some(n) = stack.pop() {
        match n.kind() {
            "string_literal" | "raw_string_literal" => {
                let inner = n.named_child(0).filter(|_| n.named_child_count() == 1)?;
                if inner.kind() != "string_content" || found.is_some() {
                    return None;
                }
                found = Some(text(inner, source).to_owned());
            }
            "macro_invocation" if n != node => return None,
            // `include!(concat!(..))` is a token tree with names in it.
            "token_tree" => {
                for child in n.named_children(&mut n.walk()) {
                    if child.kind() == "identifier" {
                        return None;
                    }
                    stack.push(child);
                }
            }
            _ => stack.extend(n.named_children(&mut n.walk())),
        }
    }
    found
}

fn mentions(node: Node<'_>, words: &[&str]) -> bool {
    let mut stack = vec![node];
    while let Some(n) = stack.pop() {
        if words.contains(&n.kind()) {
            return true;
        }
        stack.extend(n.children(&mut n.walk()));
    }
    false
}

impl Module {
    /// A path that is repeated in its module is kept once, with its first line.
    fn push(&mut self, form: Form, path: Vec<String>, scope: usize, node: Node<'_>) {
        if matches!(form, Form::Path | Form::Token)
            && !self.seen.insert((form == Form::Token, scope, path.clone()))
        {
            return;
        }
        self.imports.push(Import {
            form,
            path,
            line: node.start_position().row as u32 + 1,
            scope,
        });
    }

    fn use_tree(&mut self, tree: Node<'_>, source: &str, scope: usize, body: bool) {
        let mut stack = vec![(tree, Vec::new())];
        while let Some((node, prefix)) = stack.pop() {
            let join = |n: Option<Node<'_>>| {
                let mut path: Vec<String> = prefix.clone();
                path.extend(n.and_then(|n| parts(n, source)).unwrap_or_default());
                path
            };
            let (mut path, alias) = match node.kind() {
                "scoped_use_list" => {
                    let path = join(node.child_by_field_name("path"));
                    if let Some(list) = node.child_by_field_name("list") {
                        stack.push((list, path));
                    }
                    continue;
                }
                "use_list" => {
                    let at = stack.len();
                    stack.extend(
                        node.named_children(&mut node.walk())
                            .map(|c| (c, prefix.clone())),
                    );
                    stack[at..].reverse();
                    continue;
                }
                "use_wildcard" => {
                    let mut path = join(node.named_child(0));
                    path.push("*".to_owned());
                    (path, None)
                }
                "use_as_clause" => (
                    join(node.child_by_field_name("path")),
                    node.child_by_field_name("alias").map(|n| name(n, source)),
                ),
                "line_comment" | "block_comment" => continue,
                _ => (join(Some(node)), None),
            };
            // `use a::{self}`
            if path.len() > 1 && path.last().is_some_and(|p| p == "self") {
                path.pop();
            }
            let Some(last) = path.last().cloned() else {
                continue;
            };
            let local = alias.unwrap_or_else(|| last.clone());
            let here = &mut self.scopes[scope];
            if last == "*" {
                here.globs.insert(path[..path.len() - 1].to_vec());
            } else if body {
                here.inner.entry(local).or_default().insert(path.clone());
            } else {
                here.uses.entry(local).or_default().insert(path.clone());
            }
            self.push(Form::Use, path, scope, node);
        }
    }

    /// Paths among the tokens of a macro, e.g. in `assert_eq!`.
    fn tokens(&mut self, node: Node<'_>, source: &str, scope: usize, rooted: bool) {
        let mut stack = vec![node];
        while let Some(tree) = stack.pop() {
            let mut path: Vec<String> = Vec::new();
            let mut first = tree;
            let mut joined = false;
            let children: Vec<_> = tree.children(&mut tree.walk()).collect();
            for child in children.into_iter().map(Some).chain([None]) {
                if let Some(c) = child {
                    if c.kind() == "::" && !path.is_empty() && !joined {
                        joined = true;
                        continue;
                    }
                    if joined && simple(c.kind()) {
                        path.push(name(c, source));
                        joined = false;
                        continue;
                    }
                }
                if path.len() > 1 {
                    if path[0] == "$crate" {
                        path[0] = "crate".to_owned();
                    }
                    if !rooted || path[0] == "crate" {
                        self.push(Form::Token, std::mem::take(&mut path), scope, first);
                    }
                }
                path.clear();
                joined = false;
                if let Some(c) = child {
                    if simple(c.kind()) {
                        path.push(name(c, source));
                        first = c;
                    } else if c.child_count() > 0 {
                        stack.push(c);
                    }
                }
            }
        }
    }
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

/// A relative path inside the project, None above its root.
fn walk(dir: &str, path: &str) -> Option<String> {
    let mut parts: Vec<_> = dir.split('/').filter(|p| !p.is_empty()).collect();
    if path.starts_with('/') {
        return None;
    }
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => _ = parts.pop()?,
            _ => parts.push(part),
        }
    }
    Some(parts.join("/"))
}

/// One module: a scope of a file at one place of one crate.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct At {
    place: usize,
    scope: usize,
}

struct Place<'a> {
    file: &'a str,
    /// The module that declares this file. None for the root of a crate.
    above: Option<At>,
    /// Folder of the files of its child modules.
    dir: String,
    root: usize,
    package: Option<usize>,
    /// Not reached from any root: `crate` and `super` are not known.
    lost: bool,
    children: BTreeMap<(usize, String), Vec<At>>,
}

enum Step {
    Module(At),
    /// A name in this module that is not a module.
    Item(At),
    Outside,
    Unknown(Reason),
}

/// The Rust files of one side, prepared once for all of its imports.
pub(super) struct Index<'a> {
    files: BTreeMap<&'a str, Option<&'a Module>>,
    packages: Vec<Package>,
    places: Vec<Place<'a>>,
    by_file: BTreeMap<&'a str, Vec<usize>>,
    /// Position of a package by its folder and of a crate by its root file.
    folders: BTreeMap<String, usize>,
    crates: BTreeMap<&'a str, usize>,
    /// Places that export a macro, by crate and name.
    macros: BTreeMap<(usize, &'a str), Vec<usize>>,
    empty: Scope,
}

impl<'a> Index<'a> {
    /// `manifests` are all `Cargo.toml` files of the side.
    pub fn new<'m>(
        files: impl IntoIterator<Item = (&'a str, Option<&'a Module>)>,
        manifests: impl IntoIterator<Item = (&'m str, &'m str)>,
    ) -> Self {
        let files: BTreeMap<_, _> = files
            .into_iter()
            .filter(|(path, _)| path.ends_with(".rs"))
            .collect();
        let packages = cargo::packages(manifests, &files.keys().copied().collect());
        let folders = packages.iter().enumerate();
        let folders = folders.map(|(i, p)| (p.dir.clone(), i)).collect();
        let mut out = Self {
            files,
            packages,
            places: Vec::new(),
            by_file: BTreeMap::new(),
            folders,
            crates: BTreeMap::new(),
            macros: BTreeMap::new(),
            empty: Scope {
                open: true,
                ..Scope::default()
            },
        };
        for package in 0..out.packages.len() {
            for root in out.packages[package].roots.clone() {
                out.crate_from(&root, Some(package), false);
            }
        }
        let rest: Vec<_> = out.files.keys().copied().collect();
        for file in rest {
            if !out.by_file.contains_key(file) {
                let package = out.enclosing(file);
                // A single file without a package is a crate of its own.
                out.crate_from(file, package, package.is_some());
            }
        }
        out
    }

    fn enclosing(&self, file: &str) -> Option<usize> {
        let mut dir = parent(file);
        loop {
            if let Some(i) = self.folders.get(dir).copied() {
                return Some(i);
            }
            if dir.is_empty() {
                return None;
            }
            dir = parent(dir);
        }
    }

    fn crate_from(&mut self, file: &str, package: Option<usize>, lost: bool) {
        let Some((&file, _)) = self.files.get_key_value(file) else {
            return;
        };
        let root = self.places.len();
        self.places.push(Place {
            file,
            above: None,
            dir: if lost {
                folder(file)
            } else {
                parent(file).to_owned()
            },
            root,
            package,
            lost,
            children: BTreeMap::new(),
        });
        self.by_file.entry(file).or_default().push(root);
        self.crates.entry(file).or_insert(root);
        let mut next = root;
        while next < self.places.len() {
            self.declare(next);
            next += 1;
        }
    }

    /// Adds the files that the `mod` items of one place declare.
    fn declare(&mut self, place: usize) {
        let Some(module) = self.files[self.places[place].file] else {
            return;
        };
        let root = self.places[place].root;
        for name in &module.exported {
            self.macros
                .entry((root, name.as_str()))
                .or_default()
                .push(place);
        }
        for (scope, content) in module.scopes.iter().enumerate() {
            for child in &content.children {
                let at = if let Some(scope) = child.inline {
                    vec![At { place, scope }]
                } else {
                    let found = self.child_files(place, scope, child);
                    found
                        .into_iter()
                        .filter_map(|(file, dir)| self.add(place, scope, &file, dir))
                        .collect()
                };
                let known = self.places[place]
                    .children
                    .entry((scope, child.name.clone()))
                    .or_default();
                known.extend(at);
            }
        }
    }

    fn add(&mut self, place: usize, scope: usize, file: &str, dir: String) -> Option<At> {
        let (&file, _) = self.files.get_key_value(file)?;
        if self.places.len() >= PLACES {
            return None;
        }
        // A file that declares itself through `path` would not end.
        let mut above = Some(place);
        while let Some(i) = above {
            if self.places[i].file == file {
                return None;
            }
            above = self.places[i].above.map(|a| a.place);
        }
        let new = self.places.len();
        let (root, package, lost) = {
            let p = &self.places[place];
            (p.root, p.package, p.lost)
        };
        self.places.push(Place {
            file,
            above: Some(At { place, scope }),
            dir,
            root,
            package,
            lost,
            children: BTreeMap::new(),
        });
        self.by_file.entry(file).or_default().push(new);
        Some(At {
            place: new,
            scope: 0,
        })
    }

    /// The files a `mod` item can mean, each with the folder of its children.
    fn child_files(&self, place: usize, scope: usize, child: &Child) -> Vec<(String, String)> {
        let here = &self.places[place];
        let mut inline = Vec::new();
        let mut at = Some(scope);
        while let Some((i, s)) = at.and_then(|i| Some((i, self.scope(At { place, scope: i })?))) {
            if i != 0 {
                inline.push(s.name.as_str());
            }
            at = s.parent;
        }
        inline.reverse();
        let nested = inline.join("/");
        if child.unsure {
            return vec![];
        }
        if let Some(path) = &child.file {
            let base = if nested.is_empty() {
                parent(here.file).to_owned()
            } else {
                join(&here.dir, &nested)
            };
            return walk(&base, path)
                .filter(|f| self.files.contains_key(f.as_str()))
                .map(|f| {
                    let dir = parent(&f).to_owned();
                    (f, dir)
                })
                .into_iter()
                .collect();
        }
        let base = if nested.is_empty() {
            join(&here.dir, &child.name)
        } else {
            join(&join(&here.dir, &nested), &child.name)
        };
        [format!("{base}.rs"), format!("{base}/mod.rs")]
            .into_iter()
            .filter(|f| self.files.contains_key(f.as_str()))
            .map(|f| (f, base.clone()))
            .collect()
    }

    fn scope(&self, at: At) -> Option<&Scope> {
        self.files[self.places[at.place].file]?.scopes.get(at.scope)
    }

    pub fn resolve(&self, importer: &str, import: &Import) -> Found {
        let mut out = Found::default();
        match import.form {
            Form::Macro => _ = out.unknown.insert(Reason::Dynamic),
            Form::Include => {
                let file = import.path.first();
                match file.map(|f| walk(parent(importer), f)) {
                    Some(Some(f)) if self.files.contains_key(f.as_str()) => {
                        out.targets.insert(f);
                    }
                    Some(_) => _ = out.unknown.insert(Reason::Missing),
                    None => _ = out.unknown.insert(Reason::Dynamic),
                }
            }
            _ => {
                for &place in self.by_file.get(importer).into_iter().flatten() {
                    let at = At {
                        place,
                        scope: import.scope,
                    };
                    if import.form == Form::Mod {
                        self.declared(at, &import.path, &mut out);
                    } else {
                        self.path(at, import, &mut out);
                    }
                }
            }
        }
        out.targets.remove(importer);
        out.passages.remove(importer);
        out
    }

    /// `mod a;` makes the file part of the crate but uses nothing of it.
    fn declared(&self, at: At, path: &[String], out: &mut Found) {
        let Some(name) = path.first() else { return };
        let found = self.places[at.place]
            .children
            .get(&(at.scope, name.clone()))
            .map_or(&[][..], Vec::as_slice);
        if found.is_empty() {
            out.unknown.insert(Reason::Missing);
        }
        out.passages
            .extend(found.iter().map(|a| self.places[a.place].file.to_owned()));
    }

    fn path(&self, at: At, import: &Import, out: &mut Found) {
        let glob = import.path.last().is_some_and(|p| p == "*");
        let path = &import.path[..import.path.len() - usize::from(glob)];
        let mut way = Way::default();
        let mut step = self.follow(at, path, import.form, true, &mut way);
        if way.cut {
            step = Some(Step::Unknown(Reason::Ambiguous));
        }
        match step {
            Some(Step::Module(to) | Step::Item(to)) => {
                out.targets.insert(self.places[to.place].file.to_owned());
                out.passages.extend(way.through);
            }
            Some(Step::Unknown(reason)) => {
                out.unknown.insert(reason);
            }
            Some(Step::Outside) => out.external = true,
            None => {}
        }
        out.passages.retain(|p| !out.targets.contains(p));
    }

    /// None if the path starts at a name that says nothing about files.
    fn follow(
        &self,
        at: At,
        path: &[String],
        form: Form,
        own: bool,
        way: &mut Way,
    ) -> Option<Step> {
        let place = &self.places[at.place];
        let (first, mut rest) = path.split_first()?;
        let mut now = match first.as_str() {
            "crate" if place.lost => return Some(Step::Unknown(Reason::Missing)),
            "crate" => At {
                place: place.root,
                scope: 0,
            },
            "self" => at,
            "super" => match self.above(at) {
                Some(up) => up,
                None => return Some(Step::Unknown(Reason::Missing)),
            },
            "::" => {
                let (id, tail) = rest.split_first()?;
                match self.dependency(place, id) {
                    Some(Step::Module(to)) => {
                        rest = tail;
                        to
                    }
                    other => return other.or(Some(Step::Unknown(Reason::Missing))),
                }
            }
            id => {
                // A name of this module wins over a crate of the same name.
                let root = At {
                    place: place.root,
                    scope: 0,
                };
                let found = self
                    .name(at, id, own, way)
                    .or_else(|| self.dependency(place, id))
                    // Before the 2018 edition `use` started at the root.
                    .or_else(|| {
                        (form == Form::Use && root != at)
                            .then(|| self.name(root, id, false, way))
                            .flatten()
                    });
                match found {
                    Some(Step::Module(to)) => to,
                    Some(other) => return Some(other),
                    None if form == Form::Token => return None,
                    None if id.starts_with(|c: char| !c.is_lowercase()) => {
                        return (form == Form::Use).then_some(Step::Unknown(Reason::Missing));
                    }
                    None if form == Form::Path && PRIMITIVE.contains(&id) => return None,
                    None => return Some(Step::Unknown(Reason::Missing)),
                }
            }
        };
        for part in rest {
            if part == "super" {
                match self.above(now) {
                    Some(up) => now = up,
                    None => return Some(Step::Unknown(Reason::Missing)),
                }
                continue;
            }
            match self.name(now, part, false, way) {
                Some(Step::Module(to)) => now = to,
                Some(other) => return Some(other),
                None => {
                    let exported = self.macro_file(now, part);
                    return Some(match exported {
                        Some(file) => Step::Item(file),
                        None if self.scope(now).is_none_or(|s| s.open) => Step::Item(now),
                        None => Step::Unknown(Reason::Missing),
                    });
                }
            }
        }
        Some(Step::Module(now))
    }

    fn above(&self, at: At) -> Option<At> {
        match self.scope(at).and_then(|s| s.parent) {
            Some(scope) => Some(At {
                place: at.place,
                scope,
            }),
            None => self.places[at.place].above,
        }
    }

    /// One name inside a module. None also ends a circle.
    fn name(&self, at: At, id: &str, own: bool, way: &mut Way) -> Option<Step> {
        way.lookups += 1;
        if way.lookups > LOOKUPS || way.busy.len() >= DEPTH {
            way.cut = true;
            return None;
        }
        let key = (at, id.to_owned());
        if !way.busy.insert(key.clone()) {
            return None;
        }
        let step = self.look(at, id, own, way);
        way.busy.remove(&key);
        step
    }

    /// A child, an item, a `use` or a glob.
    fn look(&self, at: At, id: &str, own: bool, way: &mut Way) -> Option<Step> {
        let place = &self.places[at.place];
        let scope = self.scope(at).unwrap_or(&self.empty);
        if let Some(found) = place.children.get(&(at.scope, id.to_owned())) {
            return Some(match found.as_slice() {
                [one] => Step::Module(*one),
                [] => Step::Unknown(Reason::Missing),
                _ => Step::Unknown(Reason::Ambiguous),
            });
        }
        if scope.items.contains(id) {
            return Some(Step::Item(at));
        }
        let inner = scope.inner.get(id).filter(|_| own);
        let mut paths = scope.uses.get(id).into_iter().chain(inner).flatten();
        if let Some(path) = paths.next() {
            if paths.any(|p| p != path) {
                return Some(Step::Unknown(Reason::Ambiguous));
            }
            // `use a::a;` would look up itself through `a`.
            if path.first().is_some_and(|f| f == id) {
                return self.dependency(place, id).map(|step| match step {
                    Step::Module(to) if path.len() > 1 => {
                        self.rest(to, &path[1..], way).unwrap_or(Step::Item(at))
                    }
                    step => step,
                });
            }
            return Some(match self.follow(at, path, Form::Use, own, way) {
                Some(Step::Module(to)) => {
                    way.through.insert(place.file.to_owned());
                    Step::Module(to)
                }
                // The name is taken from this module, whatever stands behind.
                Some(Step::Item(_) | Step::Outside) | None => Step::Item(at),
                Some(unknown) => unknown,
            });
        }
        let mut found = Vec::new();
        for path in &scope.globs {
            if way.cut {
                break;
            }
            let to = match self.follow(at, path, Form::Use, false, way) {
                Some(Step::Module(to)) if to != at => to,
                _ => continue,
            };
            match self.name(to, id, false, way) {
                Some(Step::Module(to)) => found.push(Some(to)),
                Some(Step::Item(_)) => found.push(None),
                _ => {}
            }
        }
        found.sort();
        found.dedup();
        match found.as_slice() {
            [] => None,
            [Some(to)] => Some(Step::Module(*to)),
            [None] => Some(Step::Item(at)),
            _ => Some(Step::Unknown(Reason::Ambiguous)),
        }
    }

    fn rest(&self, to: At, path: &[String], way: &mut Way) -> Option<Step> {
        let mut full = vec!["self".to_owned()];
        full.extend_from_slice(path);
        self.follow(to, &full, Form::Use, false, way)
    }

    fn dependency(&self, place: &Place<'_>, id: &str) -> Option<Step> {
        if matches!(id, "std" | "core" | "alloc" | "proc_macro" | "test") {
            return Some(Step::Outside);
        }
        let package = &self.packages[place.package?];
        let lib = if package.library == id {
            package.lib_root.clone()
        } else {
            match package.dependencies.get(id)? {
                Origin::Outside => return Some(Step::Outside),
                Origin::Unclear => return Some(Step::Unknown(Reason::Ambiguous)),
                Origin::Folder(dir) => {
                    let found = self.folders.get(dir);
                    found.and_then(|i| self.packages[*i].lib_root.clone())
                }
            }
        };
        let root = lib.and_then(|file| self.crates.get(file.as_str()).copied());
        Some(root.map_or(Step::Unknown(Reason::Missing), |place| {
            Step::Module(At { place, scope: 0 })
        }))
    }

    /// The one file of the crate that exports this macro.
    fn macro_file(&self, at: At, id: &str) -> Option<At> {
        if at.scope != 0 || self.places[at.place].above.is_some() {
            return None;
        }
        match self.macros.get(&(at.place, id))?.as_slice() {
            [place] => Some(At {
                place: *place,
                scope: 0,
            }),
            _ => None,
        }
    }
}

/// Folder of the child modules of a file that is not a crate root.
fn folder(file: &str) -> String {
    if file.ends_with("/mod.rs") {
        parent(file).to_owned()
    } else {
        file.trim_end_matches(".rs").to_owned()
    }
}

const PRIMITIVE: &[&str] = &[
    "bool", "char", "f32", "f64", "i8", "i16", "i32", "i64", "i128", "isize", "str", "u8", "u16",
    "u32", "u64", "u128", "usize",
];

pub(super) struct Rust;

impl Reader for Rust {
    fn grammars(&self) -> &'static [Grammar] {
        &[Grammar::Rust]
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
                    module: if import.path.is_empty() {
                        super::Module::Dynamic
                    } else {
                        super::Module::Literal(import.path.join("::"))
                    },
                    names: vec![],
                    index,
                })
                .collect(),
            facts: Facts::Rust(module),
        })
    }

    fn index<'t>(
        &self,
        tree: &'t Tree,
        facts: &'t BTreeMap<&'t RepoPath, &'t Facts>,
    ) -> Box<dyn Lookup + 't> {
        let files = tree.files().keys().map(|path| {
            let module = match facts.get(path) {
                Some(Facts::Rust(module)) => Some(module),
                _ => None,
            };
            (path.as_str(), module)
        });
        let manifests = tree.files().iter().filter_map(|(path, bytes)| {
            let name = path.as_str().rsplit('/').next()?;
            let wanted = name == "Cargo.toml";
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
            Some(Facts::Rust(module)) => module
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
