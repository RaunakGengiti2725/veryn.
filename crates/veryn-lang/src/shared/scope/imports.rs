//! Static import forms have no baseline mapping rule. Inspect only the
//! retained production edges. Reject unfamiliar children, including
//! wildcards and escaped specifiers, without guessing local names.
use super::{Grammar, Import, Origin, resolve::Tree};
use crate::shared::{Kind, Role};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

type Bindings = Vec<(usize, Origin)>;

impl Tree<'_> {
    fn parts(&self, i: usize) -> Vec<usize> {
        self.children[i]
            .iter()
            .copied()
            .filter(|&j| {
                !matches!(
                    self.syntax(j),
                    "comment" | "," | ";" | "(" | ")" | "{" | "}"
                )
            })
            .collect()
    }

    pub(super) fn imports(&mut self, i: usize) -> Option<Bindings> {
        if self.python {
            return self.python_imports(i);
        }
        let parts = self.parts(i);
        let (keyword, clause, from, source, erased) = match *parts.as_slice() {
            [k, c, f, s] => (k, c, f, s, false),
            [k, t, c, f, s] if self.syntax(t) == "type" => (k, c, f, s, true),
            _ => return None,
        };
        if (
            self.syntax(keyword),
            self.syntax(clause),
            self.syntax(from),
            self.syntax(source),
        ) != ("import", "import_clause", "from", "string")
        {
            return None;
        }
        let raw = self.text(source);
        if !super::exports::valid_source(raw) {
            return None;
        }
        if erased {
            return Some(vec![]);
        }
        let module = self.copy(&raw[1..raw.len() - 1])?;
        let mut result = vec![];
        let origin = |item| Origin::Import {
            module: module.clone(),
            item,
        };
        for j in self.parts(clause) {
            match self.syntax(j) {
                "identifier" => result.push((j, origin(Import::Default))),
                "namespace_import" => {
                    let p = self.parts(j);
                    let &[star, alias, local] = p.as_slice() else {
                        return None;
                    };
                    if self.syntax(star) != "*" || self.syntax(alias) != "as" {
                        return None;
                    }
                    self.name(local)?;
                    result.push((local, origin(Import::Namespace)));
                }
                "named_imports" => {
                    for spec in self.parts(j) {
                        if self.syntax(spec) != "import_specifier" {
                            return None;
                        }
                        let p = self.parts(spec);
                        let (original, local) = match *p.as_slice() {
                            [t, id]
                                if self.syntax(t) == "type" && self.syntax(id) == "identifier" =>
                            {
                                continue;
                            }
                            [t, id, a, l]
                                if self.syntax(t) == "type"
                                    && self.syntax(id) == "identifier"
                                    && self.syntax(a) == "as"
                                    && self.syntax(l) == "identifier" =>
                            {
                                continue;
                            }
                            [id] => (id, id),
                            [id, a, l] if self.syntax(a) == "as" => (id, l),
                            _ => return None,
                        };
                        self.name(local)?;
                        result.push((local, origin(Import::Named(self.name(original)?))));
                    }
                }
                _ => return None,
            }
        }
        Some(result)
    }

    fn dotted(&mut self, i: usize) -> Option<Arc<str>> {
        if self.syntax(i) != "dotted_name" {
            return None;
        }
        let s = self.text(i);
        if !s
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'.'))
        {
            return None;
        }
        self.copy(s)
    }

    fn python_imports(&mut self, i: usize) -> Option<Bindings> {
        let parts = self.parts(i);
        let (from, items) = match parts.as_slice() {
            [f, m, k, items @ ..] if self.syntax(*f) == "from" && self.syntax(*k) == "import" => {
                (Some(self.dotted(*m)?), items)
            }
            [k, items @ ..] if self.syntax(*k) == "import" => (None, items),
            _ => return None,
        };
        let mut result = vec![];
        for &j in items {
            let (path, alias) = match self.syntax(j) {
                "dotted_name" => (j, None),
                "aliased_import" => {
                    let p = self.parts(j);
                    let &[path, a, local] = p.as_slice() else {
                        return None;
                    };
                    if self.syntax(a) != "as" {
                        return None;
                    }
                    (path, Some(local))
                }
                _ => return None,
            };
            let first = *self.parts(path).first()?;
            let local = alias.unwrap_or(first);
            self.name(local)?;
            let (module, item) = if let Some(module) = &from {
                if self.syntax(path) != "dotted_name" || self.parts(path).len() != 1 {
                    return None;
                }
                (module.clone(), Import::Named(self.name(first)?))
            } else {
                // import a.b binds a, import a.b as c binds a.b.
                let module = if alias.is_some() {
                    self.dotted(path)?
                } else {
                    self.name(first)?
                };
                (module, Import::Namespace)
            };
            result.push((local, Origin::Import { module, item }));
        }
        Some(result)
    }
}

// Import roots without a mapping row still retain every child edge. Only
// consume a recognized directive, never an enclosing class or function.

#[derive(Default)]
pub(super) struct Directives {
    pub(super) shadows: BTreeMap<Arc<str>, BTreeSet<usize>>,
    pub(super) rejected: BTreeSet<usize>,
    pub(super) roots: BTreeMap<usize, Bindings>,
    pub(super) common: BTreeMap<usize, Origin>,
    pub(super) loaders: BTreeSet<usize>,
    pub(super) open: bool,
    pub(super) unknown_package: bool,
    pub(super) multiple: bool,
    pub(super) poisoned: BTreeSet<String>,
    pub(super) types: BTreeSet<usize>,
    pub(super) php_names: BTreeMap<String, Arc<str>>,
    pub(super) conflicts: BTreeSet<String>,
    pub(super) restricted: BTreeMap<usize, std::ops::Range<usize>>,
}

fn quoted(s: &str) -> Option<&str> {
    let quote = *s.as_bytes().first()?;
    if !matches!(quote, b'"' | b'\'' | b'`')
        || s.as_bytes().last() != Some(&quote)
        || s.len() <= 2
        || s.contains(['\\', '\n', '\r'])
    {
        return None;
    }
    Some(&s[1..s.len() - 1])
}

impl Tree<'_> {
    // Require an unshadowed loader throughout the file, including rejected
    // parameter patterns and writes. Other uses of require fail closed.
    fn common_js(&mut self, out: &mut Directives) {
        for i in 0..self.ops.len() {
            if self.syntax(i) != "lexical_declaration" {
                continue;
            }
            let parts = self.parts(i);
            let &[k, d] = parts.as_slice() else { continue };
            if self.syntax(k) != "const" || self.syntax(d) != "variable_declarator" {
                continue;
            }
            let (Some(id), Some(call)) = (self.child(d, Role::Target), self.child(d, Role::Value))
            else {
                continue;
            };
            if self.syntax(id) != "identifier"
                || self.syntax(call) != "call_expression"
                || self.ops[call].kind != Kind::Call
            {
                continue;
            }
            let p = self.parts(call);
            let &[f, a] = p.as_slice() else { continue };
            if self.ops[f].role != Role::Callee
                || self.syntax(f) != "identifier"
                || self.text(f) != "require"
                || self.syntax(a) != "arguments"
            {
                continue;
            }
            let args = self.parts(a);
            let &[lit] = args.as_slice() else { continue };
            if self.syntax(lit) != "string" {
                continue;
            }
            if let Some(module) = quoted(self.text(lit)).and_then(|s| self.copy(s)) {
                out.common.insert(
                    id,
                    Origin::Import {
                        module,
                        item: Import::Namespace,
                    },
                );
                out.loaders.insert(f);
            }
        }
        if !out.common.is_empty()
            && self.ops.iter().enumerate().any(|(i, o)| {
                (o.syntax.contains("identifier")
                    && (self.text(i).contains('\\')
                        || (matches!(self.text(i), "eval" | "require")
                            && !out.loaders.contains(&i))))
                    || matches!(self.syntax(i), "with_statement" | "ERROR")
            })
        {
            out.common.clear();
            out.loaders.clear();
        }
    }

    fn go_spec(&mut self, i: usize, out: &mut Directives) -> Option<(usize, Origin)> {
        let parts = self.parts(i);
        let &[local, path] = parts.as_slice() else {
            out.unknown_package = true;
            return None;
        };
        match self.syntax(local) {
            "dot" => {
                out.open = true;
                return None;
            }
            "blank_identifier" => return None,
            "package_identifier" => {}
            _ => return None,
        }
        if !matches!(
            self.syntax(path),
            "interpreted_string_literal" | "raw_string_literal"
        ) {
            return None;
        }
        let Some(module) = quoted(self.text(path)).and_then(|s| self.copy(s)) else {
            out.rejected.insert(i);
            out.poisoned.insert(self.text(local).to_owned());
            return None;
        };
        Some((
            local,
            Origin::Import {
                module,
                item: Import::Namespace,
            },
        ))
    }

    // Split at the terminal identifier of the qualified name. Reject
    // escapes, generic arguments, comments and missing path components.
    fn qualified(&mut self, q: usize, alias: Option<usize>, sep: char) -> Option<(usize, Origin)> {
        let &last = self.children[q].last()?;
        let (module, name) = self.text(q).rsplit_once(sep)?;
        if self.text(last) != name
            || !matches!(self.syntax(last), "identifier" | "name")
            || !module.split(sep).all(|s| {
                !s.is_empty()
                    && s.chars()
                        .all(|c| c.is_alphanumeric() || matches!(c, '_' | '$'))
            })
        {
            return None;
        }
        let module = self.copy(module)?;
        let item = Import::Named(self.name(last)?);
        Some((alias.unwrap_or(last), Origin::Import { module, item }))
    }

    fn directive(&mut self, i: usize, out: &mut Directives) -> Bindings {
        let parts = self.parts(i);
        match self.grammar {
            Grammar::Go => {
                let Some(&node) = parts.get(1) else {
                    return vec![];
                };
                let specs = if self.syntax(node) == "import_spec_list" {
                    self.parts(node)
                } else {
                    vec![node]
                };
                let mut bindings = vec![];
                for j in specs {
                    if self.syntax(j) == "import_spec"
                        && let Some(pair) = self.go_spec(j, out)
                    {
                        bindings.push(pair);
                    }
                }
                bindings
            }
            Grammar::Java => {
                if parts.iter().any(|&j| self.syntax(j) == "asterisk") {
                    out.open = true;
                    return vec![];
                }
                let (q, ty) = match *parts.as_slice() {
                    [_, k, q] if self.syntax(k) == "static" => (q, false),
                    [_, q] => (q, true),
                    _ => return vec![],
                };
                if self.syntax(q) != "scoped_identifier" {
                    return vec![];
                }
                let Some(pair) = self.qualified(q, None, '.') else {
                    return vec![];
                };
                if ty {
                    out.types.insert(pair.0);
                }
                vec![pair]
            }
            Grammar::Csharp => {
                let &[_, alias, eq, q] = parts.as_slice() else {
                    out.open = true;
                    return vec![];
                };
                if self.syntax(alias) != "identifier"
                    || self.syntax(eq) != "="
                    || self.syntax(q) != "qualified_name"
                {
                    out.open = true;
                    return vec![];
                }
                out.types.insert(alias);
                self.qualified(q, Some(alias), '.').into_iter().collect()
            }
            Grammar::Php => {
                let mut bindings = vec![];
                for j in parts {
                    if self.syntax(j) == "namespace_use_group" {
                        for clause in self.parts(j) {
                            if self.syntax(clause) == "namespace_use_clause"
                                && let Some(&last) = self.parts(clause).last()
                            {
                                let n = self.text(last).rsplit('\\').next().unwrap_or_default();
                                out.poisoned.insert(n.to_ascii_lowercase());
                            }
                        }
                        continue;
                    }
                    if self.syntax(j) != "namespace_use_clause" {
                        continue;
                    }
                    let p = self.parts(j);
                    let function = p.first().is_some_and(|&k| self.syntax(k) == "function");
                    let (q, alias) = match p[usize::from(function)..] {
                        [q] => (q, None),
                        [q, a, n] if self.syntax(a) == "as" && self.syntax(n) == "name" => {
                            (q, Some(n))
                        }
                        _ => continue,
                    };
                    if self.syntax(q) == "qualified_name"
                        && let Some(pair) = self.qualified(q, alias, '\\')
                    {
                        if !function {
                            out.types.insert(pair.0);
                        }
                        bindings.push(pair);
                    }
                }
                bindings
            }
            _ => vec![],
        }
    }
    // Unsupported declaration rows can still hide an import. Index their
    // names by enclosing function or type, so unrelated methods do not
    // poison one another. Conservatively include the entire owner.
    fn shadow_sites(&self, out: &mut Directives) {
        for (i, o) in self.ops.iter().enumerate() {
            let Some(p) = o.parent else { continue };
            if self.syntax(i) != "identifier" {
                continue;
            }
            if !matches!(
                self.syntax(p),
                "method_declaration"
                    | "variable_declarator"
                    | "formal_parameter"
                    | "spread_parameter"
                    | "parameter"
                    | "parameter_declaration"
                    | "variadic_parameter_declaration"
                    | "var_spec"
                    | "const_spec"
                    | "type_spec"
                    | "identifier_list"
                    | "expression_list"
                    | "lambda_expression"
                    | "inferred_parameters"
                    | "catch_formal_parameter"
                    | "enhanced_for_statement"
                    | "type_parameter_declaration"
                    | "class_declaration"
                    | "type_parameter"
                    | "range_clause"
                    | "type_switch_statement"
            ) {
                continue;
            }
            let mut owner = self.ops[p].parent.unwrap_or(0);
            while owner != 0
                && !matches!(
                    self.syntax(owner),
                    "method_declaration"
                        | "function_declaration"
                        | "class_declaration"
                        | "constructor_declaration"
                )
            {
                owner = self.ops[owner].parent.unwrap_or(0);
            }
            if let Some(name) = self.name(i) {
                out.shadows.entry(name).or_default().insert(owner);
            }
        }
    }

    pub(super) fn directives(&mut self) -> Directives {
        let mut out = Directives::default();
        use Grammar::*;
        let root = match self.grammar {
            Javascript => {
                self.common_js(&mut out);
                return out;
            }
            Go | Java => "import_declaration",
            Csharp => "using_directive",
            Php => "namespace_use_declaration",
            _ => return out,
        };
        if matches!(self.grammar, Go | Java | Csharp) {
            self.shadow_sites(&mut out);
        }
        let namespaces = self
            .ops
            .iter()
            .enumerate()
            .filter(|(_, o)| {
                matches!(
                    o.syntax.as_str(),
                    "namespace_declaration"
                        | "namespace_definition"
                        | "file_scoped_namespace_declaration"
                )
            })
            .map(|(i, _)| i)
            .collect::<Vec<_>>();
        out.multiple = namespaces.len() > 1;
        for i in 0..self.ops.len() {
            if self.syntax(i) != root {
                continue;
            }
            let mut bindings = self.directive(i, &mut out);
            if bindings.is_empty() && !out.open && !matches!(self.grammar, Go | Php) {
                out.rejected.insert(i);
            }
            if out.multiple {
                bindings.clear();
            }
            for &(j, _) in &bindings {
                if self.grammar == Php
                    && let Some(name) = self.name(j)
                {
                    let key = name.to_ascii_lowercase();
                    if out.php_names.insert(key.clone(), name).is_some() {
                        out.conflicts.insert(key);
                    }
                }
                if let Some(&n) = namespaces.first() {
                    let span = &self.ops[n].span;
                    if span.contains(&self.ops[i].span.start) {
                        out.restricted.insert(j, span.clone());
                    } else if self.grammar == Php && self.ops[i].span.start >= span.end {
                        out.restricted.insert(j, span.end..usize::MAX);
                    } else if self.grammar == Php {
                        out.restricted.insert(j, 0..span.start);
                    }
                }
            }
            out.roots.insert(i, bindings);
        }
        if self.grammar == Php {
            for (i, o) in self.ops.iter().enumerate() {
                if self.syntax(i) == "name"
                    && o.parent
                        .is_some_and(|p| self.syntax(p) == "function_definition")
                {
                    let key = self.text(i).to_ascii_lowercase();
                    if out.php_names.contains_key(&key) {
                        out.conflicts.insert(key);
                    }
                }
            }
        }
        out
    }
}
