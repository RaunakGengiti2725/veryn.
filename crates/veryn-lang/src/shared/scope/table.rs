//! A module's own bindings are assumed to change only through syntax the
//! resolver sees or the dynamic spellings below. Writes from other files
//! and self-imports are outside the model, as for import resolution.
use super::super::Operation;
use super::{Arc, Grammar, Lexical, MappedUnit, Origin, UnknownCause, exports};
use std::collections::{BTreeMap, BTreeSet};

/// Public runtime names. The default empty, incomplete table means unknown.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct ExportTable {
    pub names: BTreeMap<Arc<str>, Exported>,
    /// A star can supply additional names.
    pub star: bool,
    /// All public names are listed apart from names supplied by a star.
    pub complete: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Exported {
    /// Index into mapped.index.definitions.
    Definition(usize),
    Opaque(ExportGap),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub enum ExportGap {
    Incomplete,
    Dynamic,
    Conflict,
    Unbound,
    Redeclared,
    Forward,
    NotFunction,
    NotTopLevel,
    Invalid,
    Written,
}

#[derive(Clone, Copy)]
enum Source<'a> {
    Local(&'a str),
    Forward,
    Conflict,
}

#[derive(Default)]
struct Names<'a> {
    entries: BTreeMap<&'a str, Source<'a>>,
    star: bool,
}

impl<'a> Names<'a> {
    fn add(&mut self, public: &'a str, source: Source<'a>) {
        self.entries
            .entry(public)
            .and_modify(|e| *e = Source::Conflict)
            .or_insert(source);
    }
}

struct Syntax<'a> {
    ops: &'a [Operation],
    children: Vec<Vec<usize>>,
    text: &'a str,
}

impl<'a> Syntax<'a> {
    fn name(&self, i: usize) -> &'a str {
        &self.text[self.ops[i].span.clone()]
    }

    // Only inspect forms whose full wrapper the lexical resolver recognizes.
    fn statement(&self, p: usize, names: &mut Names<'a>) -> Option<()> {
        let form = exports::classify(self.ops, &self.children, p, self.text);
        let parts = &self.children[p];
        let kind = |i: usize| self.ops[i].syntax.as_str();
        let default = kind(*parts.get(1)?) == "default";
        // Named generators have a public name even though their bodies
        // are unsupported by lexical collection.
        if let &[keyword, g] = parts.as_slice()
            && kind(keyword) == "export"
            && kind(g) == "generator_function_declaration"
            && let &[f, star, id, ..] = self.children[g].as_slice()
            && (kind(f), kind(star), kind(id)) == ("function", "*", "identifier")
        {
            let name = self.name(id);
            names.add(name, Source::Local(name));
            return Some(());
        }
        let form = form?;
        let local = |names: &mut Names<'a>, i| {
            let name = self.name(i);
            names.add(if default { "default" } else { name }, Source::Local(name));
        };
        if let exports::Form::Keep(d) = form {
            match kind(d) {
                "interface_declaration" | "type_alias_declaration" => (),
                "identifier" => local(names, d),
                "lexical_declaration" | "variable_declaration" => {
                    // Reject the entire statement if any target is a pattern.
                    let ids = self.children[d]
                        .iter()
                        .copied()
                        .filter(|&i| kind(i) == "variable_declarator")
                        .map(|i| {
                            self.children[i]
                                .first()
                                .copied()
                                .filter(|&j| kind(j) == "identifier")
                        })
                        .collect::<Option<Vec<_>>>()?;
                    if ids.is_empty() {
                        return None;
                    }
                    for id in ids {
                        local(names, id);
                    }
                }
                "function_declaration"
                | "class_declaration"
                | "abstract_class_declaration"
                | "enum_declaration" => {
                    let id = self.children[d]
                        .iter()
                        .copied()
                        .find(|&i| matches!(kind(i), "identifier" | "type_identifier"))?;
                    local(names, id);
                }
                _ => return None,
            }
            return Some(());
        }
        let c = parts[1];
        match kind(c) {
            "type" => (),
            "*" => names.star = true,
            "namespace_export" => names.add(self.name(self.children[c][2]), Source::Forward),
            "export_clause" => {
                let from = parts.iter().any(|&i| kind(i) == "from");
                for &s in &self.children[c] {
                    if kind(s) != "export_specifier" {
                        continue;
                    }
                    let tokens = &self.children[s];
                    if kind(tokens[0]) == "type" {
                        continue;
                    }
                    let public = self.name(*tokens.last()?);
                    names.add(
                        public,
                        if from {
                            Source::Forward
                        } else {
                            Source::Local(self.name(tokens[0]))
                        },
                    );
                }
            }
            _ => return None,
        }
        Some(())
    }
}

struct Bindings<'a> {
    lexical: &'a Lexical,
    ops: &'a [Operation],
    module: BTreeMap<&'a str, Vec<usize>>,
    writes: BTreeSet<&'a str>,
    python: bool,
    dynamic: bool,
}

impl Bindings<'_> {
    fn classify(&self, source: Source<'_>) -> Result<usize, ExportGap> {
        use ExportGap::*;
        if !self.lexical.unsupported.is_empty() {
            return Err(Incomplete);
        }
        if self.dynamic {
            return Err(Dynamic);
        }
        let name = match source {
            Source::Conflict => return Err(Conflict),
            Source::Forward => return Err(Forward),
            Source::Local(name) => name,
        };
        let group = self.module.get(name).ok_or(Unbound)?;
        let &[index] = group.as_slice() else {
            return Err(Redeclared);
        };
        let decl = &self.lexical.declarations[index];
        if decl.shadows.is_some() {
            return Err(Redeclared);
        }
        if matches!(decl.origin, Origin::Import { .. }) {
            return Err(Forward);
        }
        let Origin::Callable(d) = decl.origin else {
            return Err(NotFunction);
        };
        let function = &self.ops[self.ops[decl.operation].parent.ok_or(NotFunction)?];
        let syntax = if self.python {
            "function_definition"
        } else {
            "function_declaration"
        };
        if function.syntax != syntax {
            return Err(NotFunction);
        }
        let p = function.parent.ok_or(NotTopLevel)?;
        if p != 0
            && (self.python
                || self.ops[p].syntax != "export_statement"
                || self.ops[p].parent != Some(0))
        {
            return Err(NotTopLevel);
        }
        if decl.invalid.is_some() {
            return Err(Invalid);
        }
        if self.writes.contains(name) {
            return Err(Written);
        }
        Ok(d)
    }
}

pub(super) fn build(
    grammar: Grammar,
    mapped: &MappedUnit,
    lexical: &Lexical,
    bytes: &[u8],
) -> Result<ExportTable, UnknownCause> {
    let python = grammar == Grammar::Python;
    if !matches!(
        grammar,
        Grammar::Python | Grammar::Typescript | Grammar::Tsx
    ) {
        return Ok(ExportTable::default());
    }
    let root = &lexical
        .scopes
        .iter()
        .find(|s| s.parent.is_none())
        .ok_or(UnknownCause::ParseError)?
        .key;
    let ops = &mapped.operations;
    let mut tree = Syntax {
        ops,
        children: vec![vec![]; ops.len()],
        text: std::str::from_utf8(bytes).map_err(|_| UnknownCause::ParseError)?,
    };
    let mut names = Names::default();
    let mut dynamic = false;
    for (i, o) in ops.iter().enumerate() {
        if let Some(p) = o.parent
            && o.syntax != "comment"
        {
            tree.children[p].push(i);
        }
        // Both builtins and __builtins__ can expose exec and eval through
        // aliases or attributes without a direct reference to either name.
        // Functions and frames also expose the module namespace directly.
        if matches!(
            o.syntax.as_str(),
            "identifier"
                | "property_identifier"
                | "shorthand_property_identifier"
                | "shorthand_property_identifier_pattern"
        ) && matches!(
            tree.name(i),
            "globals"
                | "builtins"
                | "__builtins__"
                | "__globals__"
                | "f_globals"
                | "vars"
                | "locals"
                | "setattr"
                | "delattr"
                | "__dict__"
                | "modules"
                | "import_module"
                | "exports"
                | "module"
        ) {
            dynamic = true;
        }
    }
    let mut parsed = true;
    for &p in &tree.children[0] {
        if python
            && ops[p].syntax == "import_from_statement"
            && tree.children[p]
                .iter()
                .any(|&i| ops[i].syntax == "wildcard_import")
        {
            names.star = true;
        } else if !python
            && ops[p].syntax == "export_statement"
            && tree.statement(p, &mut names).is_none()
        {
            parsed = false;
        }
    }
    dynamic |= python && names.star;
    let mut module = BTreeMap::<&str, Vec<usize>>::new();
    for (i, d) in lexical.declarations.iter().enumerate() {
        if d.key.scope == *root {
            module.entry(&d.key.name).or_default().push(i);
        }
    }
    if python {
        for &name in module.keys() {
            names.add(name, Source::Local(name));
        }
    }
    let mut writes = BTreeSet::new();
    for r in &lexical.references {
        if r.write
            && !r.binding.is_ok_and(|i| {
                lexical.declarations[i].key.scope != *root
                    || lexical.declarations[i].key.name != r.key.name
            })
        {
            writes.insert(r.key.name.as_ref());
        }
    }
    let bindings = Bindings {
        lexical,
        ops,
        module,
        writes,
        python,
        dynamic,
    };
    Ok(ExportTable {
        star: names.star,
        complete: lexical.unsupported.is_empty() && !dynamic && parsed,
        names: names
            .entries
            .into_iter()
            .map(|(public, source)| {
                let entry = bindings
                    .classify(source)
                    .map_or_else(Exported::Opaque, Exported::Definition);
                (Arc::from(public), entry)
            })
            .collect(),
    })
}
