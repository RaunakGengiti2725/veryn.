use super::*;
use crate::shared::{Kind, Operation, Role};
use std::collections::BTreeMap;

mod static_import;

pub(super) struct Tree<'a> {
    pub(super) grammar: Grammar,
    pub(super) ops: &'a [Operation],
    source: &'a str,
    pub(super) python: bool,
    pub(super) children: Vec<Vec<usize>>,
    names: Vec<Option<Arc<str>>>,
    remaining: usize,
    exhausted: bool,
}

impl<'a> Tree<'a> {
    pub(super) fn syntax(&self, i: usize) -> &'a str {
        &self.ops[i].syntax
    }
    pub(super) fn text(&self, i: usize) -> &'a str {
        &self.source[self.ops[i].span.clone()]
    }
    pub(super) fn name(&self, i: usize) -> Option<Arc<str>> {
        self.names[i].clone()
    }
    pub(super) fn copy(&mut self, s: &str) -> Option<Arc<str>> {
        if s.len() > self.remaining {
            self.exhausted = true;
            return None;
        }
        self.remaining -= s.len();
        Some(Arc::from(s))
    }
    pub(super) fn child(&self, i: usize, role: Role) -> Option<usize> {
        self.children[i]
            .iter()
            .copied()
            .find(|&j| self.ops[j].role == role)
    }
    fn new(m: &'a MappedUnit, bytes: &'a [u8]) -> Result<Self, UnknownCause> {
        let ops = &m.operations;
        let mut tree = Self {
            grammar: m.index.grammar,
            ops,
            source: std::str::from_utf8(bytes).map_err(|_| UnknownCause::ParseError)?,
            python: m.index.grammar == Grammar::Python,
            children: vec![vec![]; ops.len()],
            names: vec![None; ops.len()],
            remaining: MAX_NAME_BYTES,
            exhausted: false,
        };
        let mut count = 0;
        for (i, o) in ops.iter().enumerate() {
            if let Some(p) = o.parent {
                tree.children[p].push(i);
            }
            // Java method names shadow static imports inside the declaring
            // class. Keep their spelling for shadow_sites, while Trivia
            // still prevents a method from declaring a lexical callable.
            let method_name = tree.grammar == Grammar::Java
                && o.parent.is_some_and(|p| {
                    tree.syntax(p) == "method_declaration" && ops[p].kind == Kind::Function
                });
            if (o.kind != Kind::Trivia || method_name)
                && (matches!(
                    tree.syntax(i),
                    "identifier"
                        | "property_identifier"
                        | "shorthand_property_identifier"
                        | "shorthand_property_identifier_pattern"
                ) || matches!(
                    (tree.grammar, tree.syntax(i)),
                    (Grammar::Php, "name") | (Grammar::Go, "package_identifier")
                ))
            {
                count += 1;
                if count > MAX_NAMES {
                    return Err(UnknownCause::BudgetExceeded);
                }
                tree.names[i] = Some(
                    tree.copy(tree.text(i))
                        .ok_or(UnknownCause::BudgetExceeded)?,
                );
            }
        }
        Ok(tree)
    }
}

#[derive(Default)]
struct Group {
    first: Option<usize>,
    declarations: usize,
    references: usize,
    written: bool,
    captured: bool,
}

#[derive(Default)]
struct Table {
    out: Lexical,
    groups: Vec<BTreeMap<Arc<str>, Group>>,
    // Parallel to declarations: earliest byte at which initialization ends.
    ready: Vec<usize>,
    declared_in: Vec<usize>,
    referenced_in: Vec<usize>,
    // Parallel to scopes: owned by a definition inside an `Owner(F)` gap's F.
    confined: Vec<bool>,
}

impl Table {
    fn scope(&mut self, key: ScopeKey, operation: usize, parent: Option<usize>) -> usize {
        let id = self.groups.len();
        self.groups.push(BTreeMap::new());
        self.out.scopes.push(Scope {
            key,
            operation,
            parent,
        });
        id
    }
    fn gap(&mut self, i: usize, reason: Reason) {
        self.out.unsupported.push(Gap {
            operation: Some(i),
            reason,
            reach: Reach::File,
        });
    }
    fn declare(
        &mut self,
        scope: usize,
        name: Arc<str>,
        operation: usize,
        origin: Origin,
        ready: usize,
    ) {
        let group = self.groups[scope].entry(name.clone()).or_default();
        group.first.get_or_insert(self.out.declarations.len());
        let key = NameKey {
            scope: self.out.scopes[scope].key.clone(),
            name,
            ordinal: group.declarations,
        };
        group.declarations += 1;
        self.out.declarations.push(Declaration {
            key,
            operation,
            origin,
            shadows: None,
            invalid: None,
        });
        self.ready.push(ready);
        self.declared_in.push(scope);
    }
    fn lookup(&self, mut scope: Option<usize>, name: &str) -> Option<usize> {
        while let Some(s) = scope {
            if let Some(d) = self.groups[s].get(name).and_then(|g| g.first) {
                return Some(d);
            }
            scope = self.out.scopes[s].parent;
        }
        None
    }
    fn reference(
        &mut self,
        scope: usize,
        name: Arc<str>,
        operation: usize,
        location: Location,
        write: bool,
    ) {
        let group = self.groups[scope].entry(name.clone()).or_default();
        let key = NameKey {
            scope: self.out.scopes[scope].key.clone(),
            name,
            ordinal: group.references,
        };
        group.references += 1;
        self.referenced_in.push(scope);
        self.out.references.push(Reference {
            key,
            operation,
            location,
            write,
            binding: Err(Reason::Unbound),
        });
    }

    // Resolve only after collecting the whole file. Later lexical declarations
    // shadow earlier reads, and one write invalidates even earlier associations.
    fn bind(&mut self, t: &Tree<'_>, directives: &imports::Directives) -> Result<(), UnknownCause> {
        let mut exclusions = BTreeMap::new();
        for (r, &scope) in self.referenced_in.iter().enumerate() {
            let reference = &self.out.references[r];
            let name = &reference.key.name;
            let folded = (t.grammar == Grammar::Php).then(|| name.to_ascii_lowercase());
            let id = self
                .lookup(Some(scope), name)
                .or_else(|| self.lookup(Some(scope), directives.php_names.get(folded.as_ref()?)?));
            // Resolve duplicate imports as a conflict in either source order,
            // even when the first one is a type and the use is a call.
            if matches!(
                t.grammar,
                Grammar::Java | Grammar::Csharp | Grammar::Go | Grammar::Php | Grammar::Javascript
            ) && id.is_some_and(|d| {
                self.groups[self.declared_in[d]][&self.out.declarations[d].key.name].declarations
                    > 1
            }) {
                exclusions.insert(r, Reason::Conflict);
                continue;
            }
            if let Some(reason) =
                t.exclusion(reference, id.map(|d| &self.out.declarations[d]), directives)
            {
                exclusions.insert(r, reason);
                continue;
            }
            let Some(d) = id else {
                continue;
            };
            let outer = self.declared_in[d];
            let group = self.groups[outer]
                .get_mut(&self.out.declarations[d].key.name)
                .ok_or(UnknownCause::UnsupportedConstruct)?;
            group.written |= reference.write;
            // A Java static import named by an admitted receiverless call
            // in a static method is a member lookup, not a value capture.
            let admitted = t.grammar == Grammar::Java
                && !reference.write
                && matches!(&self.out.declarations[d].origin,
                    Origin::Import { item: Import::Named(m), .. } if **m == **name)
                && t.java_static_import(reference.operation, self.out.declarations[d].operation);
            if !admitted
                && !Arc::ptr_eq(
                    &self.out.scopes[outer].key.owner,
                    &reference.key.scope.owner,
                )
            {
                group.captured = true;
                self.out.captures.push(Capture {
                    reference: r,
                    declaration: d,
                });
            }
            self.out.references[r].binding = Ok(d);
        }
        let file_gap = self.out.file_gap();
        let java_isolated = t.grammar == Grammar::Java && t.java_isolated(&self.out.unsupported);
        for (d, &scope) in self.declared_in.iter().enumerate() {
            let name = &self.out.declarations[d].key.name;
            let shadows = self.lookup(self.out.scopes[scope].parent, name);
            let group = &self.groups[scope][name];
            let decl = &mut self.out.declarations[d];
            decl.shadows = shadows;
            decl.invalid = if group.declarations > 1
                || (t.grammar == Grammar::Php
                    && directives
                        .conflicts
                        .contains(&decl.key.name.to_ascii_lowercase()))
            {
                Some(Reason::Conflict)
            } else if group.written {
                Some(Reason::Written)
            } else if group.captured {
                Some(Reason::Captured)
            } else if (file_gap
                && !(java_isolated
                    && scope == 0
                    && matches!(
                        decl.origin,
                        Origin::Import {
                            item: Import::Named(_),
                            ..
                        }
                    )))
                || self.confined.get(scope) == Some(&true)
            {
                Some(Reason::Unsupported)
            } else {
                None
            };
        }
        for (i, r) in self.out.references.iter_mut().enumerate() {
            if let Some(&reason) = exclusions.get(&i) {
                r.binding = Err(reason);
            } else if let Ok(d) = r.binding {
                if let Some(reason) = self.out.declarations[d].invalid {
                    r.binding = Err(reason);
                } else if r.location.offset < self.ready[d] {
                    r.binding = Err(Reason::BeforeInitialization);
                }
            } else if !self.out.unsupported.is_empty() {
                r.binding = Err(Reason::Unsupported);
            }
        }
        if matches!(
            t.grammar,
            Grammar::Go
                | Grammar::Java
                | Grammar::Csharp
                | Grammar::Php
                | Grammar::Javascript
                | Grammar::Ruby
        ) {
            self.out.captures.retain(|c| {
                let d = &self.out.declarations[c.declaration];
                !matches!(d.origin, Origin::Import { .. })
                    || (d.invalid == Some(Reason::Captured)
                        && self.out.references[c.reference].location.offset
                            >= self.ready[c.declaration])
            });
        }
        Ok(())
    }
}

/// Tokens that keep a gap file-wide wherever they appear in its text.
const MARKERS: &[&str] = &[
    "global",
    "nonlocal",
    "this",
    "arguments",
    "super",
    "module",
    "exports",
    "require",
    "import",
    "__import__",
    "sys",
    "__name__",
    "builtins",
    "__builtins__",
    "__class__",
    "eval",
    "exec",
    "with",
];

/// Identifier-shaped tokens: maximal runs of ASCII letters, digits, `_` and
/// `$` that do not start with a digit.
fn tokens(text: &[u8]) -> impl Iterator<Item = &str> {
    text.split(|b| !(b.is_ascii_alphanumeric() || *b == b'_' || *b == b'$'))
        .filter(|w| w.first().is_some_and(|b| !b.is_ascii_digit()))
        .filter_map(|w| std::str::from_utf8(w).ok())
}

fn marker(token: &str) -> bool {
    MARKERS.contains(&token)
        || crate::shared::lower::PY_DYNAMIC
            .iter()
            .chain(crate::shared::lower::TS_DYNAMIC)
            .any(|m| tokens(m.as_bytes()).any(|t| t == token))
}

/// Only the receiver in a plain local assignment such as
/// `doc = db.load_document(id)` is a read eligible for the exception. The call
/// may sit directly under one `await`: awaiting its result rebinds no name that
/// the plain call could not already affect. Any other wrapper is rejected.
/// Follow direct children so a target base or a nested write cannot qualify.
fn python_read_receiver(t: &Tree<'_>, i: usize, local: impl Fn(&str) -> bool) -> Option<usize> {
    if !t.python || t.syntax(i) != "assignment" {
        return None;
    }
    let &[target, equals, value] = t.children[i].as_slice() else {
        return None;
    };
    let is = |j: usize, role, syntax| t.ops[j].role == role && t.syntax(j) == syntax;
    let call = match t.children[value].as_slice() {
        &[token, operand] if is(value, Role::Value, "await") && is(token, Role::Token, "await") => {
            operand
        }
        _ => value,
    };
    let &[callee, args] = t.children[call].as_slice() else {
        return None;
    };
    let &[receiver, dot, property] = t.children[callee].as_slice() else {
        return None;
    };
    (is(target, Role::Target, "identifier")
        && local(t.text(target))
        && is(equals, Role::Token, "=")
        && is(call, Role::Value, "call")
        && is(callee, Role::Callee, "attribute")
        && is(receiver, Role::Receiver, "identifier")
        && is(dot, Role::Token, ".")
        && is(property, Role::Property, "identifier")
        && is(args, Role::Arguments, "argument_list")
        && t.children[args].iter().all(|&j| {
            is(j, Role::Argument, "identifier")
                || (t.ops[j].role == Role::Token && matches!(t.syntax(j), "(" | "," | ")"))
        }))
    .then_some(receiver)
}

/// Assigns each gap its reach. A gap is `Owner(F)` only when it sits in a
/// plain function F (no method, no class ancestor), names no marker, F's
/// subtree has no `global` or `nonlocal` statement, and every token in its
/// text either is declared nowhere outside F or resolves inside F. A Python assignment
/// may also read an external receiver as described above. A gap is
/// `Value` only for an intrinsic JSX element with literal attributes and
/// text. Everything else stays `File`.
fn reach(t: &Tree<'_>, m: &MappedUnit, table: &mut Table, scopes: &[usize]) {
    let defs = &m.index.definitions;
    let mut def_op = vec![None; defs.len()];
    let mut parent = vec![None; defs.len()];
    for (i, o) in t.ops.iter().enumerate() {
        if o.kind == Kind::Function
            && let Some(d) = o.owner
            && def_op[d].is_none()
        {
            def_op[d] = Some(i);
            parent[d] = o.parent.and_then(|p| t.ops[p].owner);
        }
    }
    let within = |d: Option<usize>, f: usize| {
        let mut d = d;
        for _ in 0..=defs.len() {
            match d {
                Some(x) if x == f => return true,
                Some(x) => d = parent[x],
                None => return false,
            }
        }
        false
    };
    let def_of = |key: &SemanticKey| defs.iter().position(|d| d.key == *key);
    let scope_def: Vec<Option<usize>> = table
        .out
        .scopes
        .iter()
        .map(|s| def_of(&s.key.owner))
        .collect();
    let plain = |f: usize| {
        let Some(i) = def_op[f] else { return false };
        let kind_ok = match t.grammar {
            Grammar::Python => t.syntax(i) == "function_definition",
            Grammar::Typescript | Grammar::Tsx => matches!(
                t.syntax(i),
                "function_declaration"
                    | "function_expression"
                    | "arrow_function"
                    | "generator_function_declaration"
                    | "generator_function"
            ),
            _ => false,
        };
        let mut a = t.ops[i].parent;
        while let Some(p) = a {
            if matches!(
                t.syntax(p),
                "class_declaration"
                    | "abstract_class_declaration"
                    | "class"
                    | "class_definition"
                    | "class_body"
            ) {
                return false;
            }
            a = t.ops[p].parent;
        }
        kind_ok
    };
    let scope_statement = |f: usize| {
        t.ops.iter().any(|o| {
            matches!(o.syntax.as_str(), "global_statement" | "nonlocal_statement")
                && within(o.owner, f)
        })
    };
    let mut reaches = vec![];
    for g in &table.out.unsupported {
        let owner = match (g.reason, g.operation) {
            (Reason::Unsupported | Reason::Written, Some(i)) if i != 0 => t.ops[i].owner,
            _ => None,
        };
        let confined = owner.filter(|&f| {
            let i = g.operation.unwrap_or(0);
            let local = |name: &str| {
                table
                    .lookup(Some(scopes[i]), name)
                    .is_some_and(|d| within(scope_def[table.declared_in[d]], f))
            };
            let receiver = if g.reason == Reason::Unsupported {
                python_read_receiver(t, i, local)
            } else {
                None
            };
            plain(f)
                && !scope_statement(f)
                && tokens(&t.source.as_bytes()[t.ops[i].span.clone()]).all(|tok| {
                    if marker(tok) {
                        return false;
                    }
                    let outside = table.out.declarations.iter().enumerate().any(|(d, decl)| {
                        &*decl.key.name == tok && !within(scope_def[table.declared_in[d]], f)
                    });
                    !outside
                        || local(tok)
                        // Both slices borrow the source. Match the exact occurrence,
                        // not another token with the same spelling.
                        || receiver.is_some_and(|j| std::ptr::eq(tok, t.text(j)))
                })
        });
        reaches.push(match confined {
            Some(f) => Reach::Owner(f),
            None if g.reason == Reason::Unsupported
                && g.operation.is_some_and(|i| jsx_value(t, i)) =>
            {
                Reach::Value
            }
            None => Reach::File,
        });
    }
    // A gap strictly inside an intrinsic JSX value is part of that value:
    // `jsx_value` already admitted the element's whole subtree.
    let values: Vec<usize> = table
        .out
        .unsupported
        .iter()
        .zip(&reaches)
        .filter(|(_, r)| **r == Reach::Value)
        .filter_map(|(g, _)| g.operation)
        .collect();
    for (g, r) in table.out.unsupported.iter().zip(reaches.iter_mut()) {
        if *r == Reach::File
            && g.reason == Reason::Unsupported
            && let Some(j) = g.operation
        {
            let mut a = t.ops[j].parent;
            while let Some(p) = a {
                if values.contains(&p) {
                    *r = Reach::Value;
                    break;
                }
                a = t.ops[p].parent;
            }
        }
    }
    let mut confined = vec![false; table.out.scopes.len()];
    for (g, r) in table.out.unsupported.iter_mut().zip(reaches) {
        g.reach = r;
        if let Reach::Owner(f) = r {
            for (s, d) in scope_def.iter().enumerate() {
                confined[s] |= within(*d, f);
            }
        }
    }
    table.confined = confined;
}

/// An intrinsic JSX element whose subtree holds only JSX structure, literal
/// string attributes, text and punctuation.
fn jsx_value(t: &Tree<'_>, i: usize) -> bool {
    if !matches!(t.grammar, Grammar::Tsx)
        || !matches!(t.syntax(i), "jsx_element" | "jsx_self_closing_element")
    {
        return false;
    }
    let mut stack = vec![i];
    while let Some(j) = stack.pop() {
        let ok = match t.syntax(j) {
            "jsx_element"
            | "jsx_self_closing_element"
            | "jsx_opening_element"
            | "jsx_closing_element"
            | "jsx_attribute"
            | "jsx_text"
            | "string"
            | "string_fragment"
            | "property_identifier" => true,
            "identifier" => {
                let text = t.source.as_bytes()[t.ops[j].span.clone()].to_vec();
                text.first().is_some_and(u8::is_ascii_lowercase) && !text.contains(&b'.')
            }
            s => !s.bytes().any(|b| b.is_ascii_alphanumeric() || b == b'_'),
        };
        if !ok {
            return false;
        }
        stack.extend(&t.children[j]);
    }
    true
}

/// A subscript callee (or one of its brackets) inside a function body.
fn local_callee(t: &Tree<'_>, i: usize, function: &[usize]) -> bool {
    let callee = |j: usize| {
        matches!(
            (t.syntax(j), t.ops[j].parent.map(|p| t.syntax(p))),
            ("subscript", Some("call")) | ("subscript_expression", Some("call_expression"))
        ) && t.ops[j].role == Role::Callee
    };
    function[i] != 0
        && (callee(i)
            || (matches!(t.syntax(i), "[" | "]")
                && t.ops[i].role == Role::Token
                && t.ops[i].parent.is_some_and(callee)))
}

fn pattern_node(syntax: &str) -> bool {
    matches!(
        syntax,
        "object_pattern"
            | "array_pattern"
            | "pair_pattern"
            | "rest_pattern"
            | "assignment_pattern"
            | "object_assignment_pattern"
            | "shorthand_property_identifier_pattern"
    )
}

pub(super) fn collect(m: &MappedUnit, bytes: &[u8]) -> Result<Lexical, UnknownCause> {
    if m.operations.is_empty() {
        return Err(m
            .unsupported
            .first()
            .map_or(UnknownCause::UnsupportedConstruct, |u| u.cause));
    }
    let mut t = Tree::new(m, bytes)?;
    let mut table = Table::default();
    let incomplete = !m.index.complete
        || m.unsupported
            .iter()
            .any(|u| u.cause == UnknownCause::ParseError);
    let mut directives = if incomplete {
        imports::Directives::default()
    } else {
        t.directives()
    };
    for &i in &directives.rejected {
        table.gap(i, Reason::Unsupported);
    }
    if t.exhausted {
        return Err(UnknownCause::BudgetExceeded);
    }
    if incomplete {
        table.gap(0, Reason::Unsupported);
    }
    // Java decodes a Unicode escape before it recognizes comments and tokens
    // (JLS 3.3), so one escape anywhere can end a comment or a literal and
    // turn the text after it into code that this parse does not show. No
    // operation holds that code, so the gap names none and reaches the file.
    // A Python encoding declaration can do the same to a comment (PEP 263).
    if t.grammar == Grammar::Java && bytes.windows(2).any(|w| w == b"\\u")
        || t.python && !python_encoding_is_transparent(bytes)
    {
        table.out.unsupported.push(Gap {
            operation: None,
            reason: Reason::Unsupported,
            reach: Reach::File,
        });
    }
    let root = ScopeKey {
        owner: Arc::new(m.index.module.clone()),
        block: 0,
    };
    table.scope(root, 0, None);
    let mut scopes = vec![0; t.ops.len()];
    let mut function = vec![0; t.ops.len()];
    let mut blocks = vec![0; t.ops.len() + 1];
    let mut in_iterator = vec![false; t.ops.len()];
    let mut conditional = vec![false; t.ops.len()];
    let mut imported = vec![false; t.ops.len()];
    let mut erased = vec![false; t.ops.len()];
    // Patterns are unsupported for emission, but a local pattern still
    // shadows outer names. Defaults and computed keys are expressions.
    let mut binding = vec![None; t.ops.len()];
    // Preserve existing scopes for rejected heads without local shorthand.
    let mut shorthand_head = vec![false; t.ops.len()];
    for (i, op) in t.ops.iter().enumerate().rev() {
        if let Some(p) = op.parent
            && (t.syntax(i) == "shorthand_property_identifier_pattern" || shorthand_head[i])
            && pattern_node(t.syntax(i))
        {
            shorthand_head[p] = true;
        }
    }
    let mut refs = vec![None; t.ops.len()];
    for (i, o) in t.ops.iter().enumerate() {
        let p = o.parent.unwrap_or(0);
        if o.kind == Kind::Trivia {
            continue;
        }
        let outer = scopes[p];
        scopes[i] = outer;
        function[i] = function[p];
        conditional[i] = t.ops[p].kind != Kind::Function
            && (conditional[p] || matches!(t.ops[p].kind, Kind::Conditional | Kind::Loop));
        in_iterator[i] =
            t.ops[p].kind != Kind::Function && (in_iterator[p] || t.syntax(p) == "for_statement");
        // Only the declaration or default identifier participates in scope.
        // Export lists and re-exports have no local binding effects.
        if erased[i] || erased[p] {
            erased[i] = true;
            continue;
        }
        if !t.python
            && t.syntax(i) == "export_statement"
            && let Some(form) = exports::classify(t.ops, &t.children, i, t.source)
        {
            for &j in &t.children[i] {
                erased[j] = form != exports::Form::Keep(j);
            }
            continue;
        }
        // Reassigning an existing parameter introduces no conditional name.
        // Keep collecting the assignment as a declaration for conflict checks.
        let parameter_write = t.python
            && in_iterator[i]
            && t.syntax(i) == "assignment"
            && t.child(i, Role::Target).is_some_and(|j| {
                t.syntax(j) == "identifier"
                    && table.groups[function[i]]
                        .get(t.text(j))
                        .and_then(|g| g.first)
                        .is_some_and(|d| table.out.declarations[d].origin == Origin::Parameter)
            });
        if conditional[i]
            && !parameter_write
            && ((t.python
                && matches!(
                    t.syntax(i),
                    "function_definition"
                        | "import_statement"
                        | "import_from_statement"
                        | "assignment"
                ))
                || (!t.python
                    && (t.syntax(i) == "variable_declaration"
                        || (t.syntax(i) == "function_declaration"
                            && t.ops[p].kind != Kind::Block))))
        {
            table.gap(i, Reason::Unsupported);
        }
        if let Some(name) = &t.names[i]
            && (name.contains('\\') || (t.python && !name.is_ascii()))
        {
            // Escapes and Python NFKC can alias a different spelling.
            table.gap(i, Reason::Unsupported);
        }
        if imported[p] {
            imported[i] = true;
            continue;
        }
        if let Some(bindings) = directives.roots.remove(&i) {
            imported[i] = true;
            for (j, origin) in bindings {
                table.declare(
                    0,
                    t.name(j).ok_or(UnknownCause::UnsupportedConstruct)?,
                    j,
                    origin,
                    0,
                );
            }
            continue;
        }
        if matches!(t.syntax(i), "import_statement" | "import_from_statement") {
            imported[i] = true;
            if (!t.python && p != 0)
                || (t.python
                    && t.syntax(p) == "block"
                    && (t.ops[p].role != Role::Body
                        || t.ops[p]
                            .parent
                            .is_some_and(|q| matches!(t.ops[q].kind, Kind::Try | Kind::Handler))))
            {
                table.gap(i, Reason::Unsupported);
            }
            if let Some(bindings) = t.imports(i) {
                for (j, origin) in bindings {
                    table.declare(
                        outer,
                        t.name(j).ok_or(UnknownCause::UnsupportedConstruct)?,
                        j,
                        origin,
                        if t.python { o.span.end } else { 0 },
                    );
                }
            } else {
                table.gap(i, Reason::Unsupported);
            }
            if t.exhausted {
                return Err(UnknownCause::BudgetExceeded);
            }
            continue;
        }
        match o.kind {
            Kind::Function => {
                let d = o.owner.ok_or(UnknownCause::UnsupportedConstruct)?;
                let key = ScopeKey {
                    owner: Arc::new(m.index.definitions[d].key.clone()),
                    block: 0,
                };
                scopes[i] = table.scope(key, i, Some(outer));
                function[i] = scopes[i];
                if t.syntax(i) == "method_definition"
                    && !(t.syntax(p) == "object" && t.ops[p].kind == Kind::Arguments)
                {
                    table.gap(i, Reason::Unsupported);
                }
            }
            // A rejected head with local bindings still needs its own
            // scope so it cannot hide a later outer-slot write.
            kind if !t.python
                && ((matches!(kind, Kind::Block | Kind::Loop | Kind::Handler)
                    && t.ops[p].kind != Kind::Function)
                    || (kind == Kind::Unsupported
                        && shorthand_head[i]
                        && matches!(t.syntax(i), "catch_clause" | "for_in_statement"))) =>
            {
                blocks[function[i]] += 1;
                let owner = table.out.scopes[outer].key.owner.clone();
                scopes[i] = table.scope(
                    ScopeKey {
                        owner,
                        block: blocks[function[i]],
                    },
                    i,
                    Some(outer),
                );
                if kind == Kind::Unsupported {
                    table.gap(i, Reason::Unsupported);
                }
            }
            Kind::Unsupported
                if t.syntax(i) == "variable_declarator"
                    && t.children[i]
                        .iter()
                        .filter(|&&j| t.ops[j].kind != Kind::Trivia)
                        .count()
                        == 1
                    && t.child(i, Role::Target)
                        .is_some_and(|j| t.syntax(j) == "identifier") => {}
            // A computed callee inside a function has no binding effect.
            // The function itself still lowers it as a dynamic call.
            Kind::Unsupported if local_callee(&t, i, &function) => {}
            Kind::Unsupported => table.gap(i, Reason::Unsupported),
            _ => {}
        }
        if o.kind == Kind::Loop
            && t.child(i, Role::Target).is_some()
            && (t.child(i, Role::Else).is_some()
                || (!t.python && !t.children[i].iter().any(|&j| t.syntax(j) == "of")))
        {
            table.gap(i, Reason::Unsupported);
        }
        if o.role == Role::Target && t.syntax(i) != "identifier" {
            table.gap(i, Reason::Written);
        }
        if !directives.loaders.contains(&i)
            && matches!(t.syntax(i), "identifier" | "import")
            && o.role != Role::Property
            && matches!(
                t.text(i),
                "eval" | "exec" | "__import__" | "require" | "import"
            )
        {
            table.gap(i, Reason::Dynamic);
        }
        if !t.python && pattern_node(t.syntax(i)) {
            binding[i] = match t.syntax(p) {
                "required_parameter" | "optional_parameter"
                    if o.role == Role::Parameter || o.span.start == t.ops[p].span.start =>
                {
                    Some(Origin::Parameter)
                }
                "catch_clause" => Some(Origin::Local),
                "variable_declarator"
                    if o.role == Role::Target || o.span.start == t.ops[p].span.start =>
                {
                    Some(Origin::Local)
                }
                "for_in_statement"
                    if o.role == Role::Target
                        && t.children[p]
                            .iter()
                            .any(|&j| matches!(t.syntax(j), "let" | "const" | "var")) =>
                {
                    Some(Origin::Local)
                }
                "assignment_pattern" | "object_assignment_pattern"
                    if o.span.start != t.ops[p].span.start =>
                {
                    None
                }
                _ => binding[p].clone(),
            };
        }
        if t.grammar == Grammar::Php
            && t.syntax(i) == "name"
            && t.syntax(p) == "function_call_expression"
            && o.role == Role::Callee
        {
            refs[i] = Some(table.out.references.len());
            table.reference(
                outer,
                t.name(i).ok_or(UnknownCause::UnsupportedConstruct)?,
                i,
                o.location.clone(),
                false,
            );
            continue;
        }
        let shorthand = t.syntax(i) == "shorthand_property_identifier";
        let pattern = t.syntax(i) == "shorthand_property_identifier_pattern";
        if !shorthand && !pattern && (t.syntax(i) != "identifier" || o.role == Role::Property) {
            continue;
        }
        let name = t.name(i).ok_or(UnknownCause::UnsupportedConstruct)?;
        if pattern {
            if let Some(origin) = binding[i].clone() {
                table.declare(outer, name, i, origin, o.span.end);
            } else {
                refs[i] = Some(table.out.references.len());
                table.reference(outer, name, i, o.location.clone(), true);
            }
            continue;
        }
        // Non-arrow functions introduce an implicit arguments binding.
        if !t.python && function[i] != 0 && &*name == "arguments" {
            table.gap(i, Reason::Unsupported);
        }
        let parent = &t.ops[p];
        match o.role {
            Role::Binding => table.declare(
                if t.python { function[i] } else { outer },
                name,
                i,
                Origin::Local,
                o.span.end,
            ),
            Role::Parameter => table.declare(outer, name, i, Origin::Parameter, 0),
            Role::Name if parent.kind == Kind::Function => {
                // A method key never declares a lexical binding.
                if t.syntax(p) == "method_definition" {
                    continue;
                }
                let scope = if matches!(t.syntax(p), "function_expression" | "generator_function") {
                    outer
                } else {
                    table.out.scopes[outer]
                        .parent
                        .ok_or(UnknownCause::UnsupportedConstruct)?
                };
                let ready = if t.python { parent.span.end } else { 0 };
                table.declare(
                    scope,
                    name,
                    i,
                    Origin::Callable(parent.owner.ok_or(UnknownCause::UnsupportedConstruct)?),
                    ready,
                );
            }
            Role::Target if parent.kind == Kind::Loop => {
                let keyword = t.children[p]
                    .iter()
                    .map(|&j| t.syntax(j))
                    .find(|k| matches!(*k, "let" | "const" | "var"));
                if t.python || keyword.is_some() {
                    let var = keyword == Some("var");
                    let scope = if var { function[i] } else { outer };
                    // A lexical target shadows its outer names even while
                    // the iterable is evaluated, before its first binding.
                    let ready = if var {
                        0
                    } else {
                        t.child(p, Role::Body)
                            .map_or(parent.span.end, |j| t.ops[j].span.start)
                    };
                    table.declare(
                        scope,
                        name,
                        i,
                        if var { Origin::Var } else { Origin::Local },
                        ready,
                    );
                } else {
                    refs[i] = Some(table.out.references.len());
                    table.reference(outer, name, i, o.location.clone(), true);
                }
            }
            Role::Target if matches!(t.syntax(p), "variable_declarator" | "assignment") => {
                let var = parent
                    .parent
                    .is_some_and(|a| t.syntax(a) == "variable_declaration");
                let scope = if var { function[i] } else { outer };
                let value = t.child(p, Role::Value);
                let def = value
                    .filter(|&v| t.ops[v].kind == Kind::Function)
                    .and_then(|v| t.ops[v].owner);
                let origin = def.map_or(
                    if var { Origin::Var } else { Origin::Local },
                    Origin::Callable,
                );
                let ready = if var && def.is_none() {
                    0
                } else {
                    parent.span.end
                };
                table.declare(
                    scope,
                    name,
                    i,
                    directives.common.remove(&i).unwrap_or(origin),
                    ready,
                );
            }
            _ => {
                refs[i] = Some(table.out.references.len());
                table.reference(outer, name, i, o.location.clone(), o.role == Role::Target);
            }
        }
    }
    reach(&t, m, &mut table, &scopes);
    table.bind(&t, &directives)?;
    for (i, o) in t.ops.iter().enumerate() {
        if let Some(site) = o.call {
            table
                .out
                .calls
                .push(t.invocation(i, site, &refs, &table.out));
        } else if t.syntax(i) == "call_expression"
            && t.child(i, Role::Callee)
                .is_some_and(|c| t.syntax(c) == "import")
        {
            table.out.calls.push(Invocation {
                operation: i,
                site: None,
                reference: None,
                property: None,
                target: Err(Reason::Dynamic),
            });
        }
    }
    Ok(table.out)
}

impl Tree<'_> {
    fn invocation(
        &self,
        i: usize,
        site: usize,
        refs: &[Option<usize>],
        out: &Lexical,
    ) -> Invocation {
        let callee = self.child(i, Role::Callee);
        let member = callee.filter(|&c| self.ops[c].kind == Kind::Member);
        let property = member.and_then(|c| self.child(c, Role::Property));
        let base = if let Some(c) = member {
            self.child(c, Role::Receiver)
        } else {
            callee
        };
        let reference = base.and_then(|b| refs[b]);
        let target = reference
            .ok_or(Reason::Dynamic)
            .and_then(|r| out.references[r].binding)
            .and_then(|d| match (&out.declarations[d].origin, property) {
                (
                    Origin::Import {
                        item: Import::Namespace,
                        ..
                    },
                    Some(_),
                )
                | (
                    Origin::Import {
                        item: Import::Named(_) | Import::Default,
                        ..
                    }
                    | Origin::Callable(_),
                    None,
                ) => Ok(d),
                _ => Err(Reason::UnknownValue),
            });
        Invocation {
            operation: i,
            site: Some(site),
            reference,
            property,
            target,
        }
    }
}

impl Tree<'_> {
    // Reject an association before constructing a capture. A capture can
    // supply provenance even if the reference is later marked invalid.
    fn exclusion(
        &self,
        r: &Reference,
        d: Option<&Declaration>,
        directives: &imports::Directives,
    ) -> Option<Reason> {
        use Grammar::*;
        let i = r.operation;
        let name = &*r.key.name;
        let direct = self.ops[i].role == Role::Callee;
        let import = d.filter(|d| matches!(d.origin, Origin::Import { .. }));
        if self.grammar == Php && directives.conflicts.contains(&name.to_ascii_lowercase()) {
            return Some(Reason::Conflict);
        }
        // A receiverless Ruby call always calls a method, even when a local
        // or parameter of the same name is in scope. Never bind it to one.
        if self.grammar == Ruby && direct && self.ruby_receiverless_method(i) {
            return Some(Reason::Dynamic);
        }
        if d.is_some() && import.is_none() {
            return None;
        }
        // An unresolved base can supply a method or a field even when
        // a module import has the same spelling. Do not capture that import.
        if matches!(self.grammar, Java | Csharp)
            && matches!(self.ops[i].role, Role::Callee | Role::Receiver)
        {
            let mut parent = self.ops[i].parent;
            while let Some(p) = parent {
                if self.syntax(p) == "class_declaration" && self.ops[p].kind == Kind::Block {
                    if self.children[p].iter().any(|&j| {
                        matches!(
                            self.syntax(j),
                            "superclass" | "super_interfaces" | "base_list"
                        )
                    }) {
                        return Some(Reason::Dynamic);
                    }
                    break;
                }
                parent = self.ops[p].parent;
            }
        }
        if let Some(decl) = import {
            if directives
                .restricted
                .get(&decl.operation)
                .is_some_and(|span| !span.contains(&r.location.offset))
                || (direct && directives.types.contains(&decl.operation))
            {
                return Some(Reason::Dynamic);
            }
            if self.grammar == Java
                && direct
                && (!self.java_static_allowed(i, name)
                    || self.ops[i]
                        .parent
                        .is_some_and(|p| self.children[p].iter().any(|&j| self.syntax(j) == ".")))
            {
                return Some(Reason::Dynamic);
            }
            if matches!(self.grammar, Go | Csharp | Java)
                && directives.shadows.get(name).is_some_and(|sites| {
                    let mut parent = self.ops[i].parent;
                    while let Some(j) = parent {
                        if sites.contains(&j) {
                            return true;
                        }
                        parent = self.ops[j].parent;
                    }
                    false
                })
            {
                return Some(Reason::Dynamic);
            }
            if self.grammar == Go && directives.poisoned.contains(name) {
                return Some(Reason::Unsupported);
            }
        } else if directives.open || directives.multiple {
            return Some(Reason::Dynamic);
        } else if directives.unknown_package {
            return Some(Reason::Unsupported);
        }
        match self.grammar {
            Php if direct
                && (import.is_none()
                    || directives.poisoned.contains(&name.to_ascii_lowercase())) =>
            {
                Some(Reason::Dynamic)
            }
            Csharp if direct => Some(Reason::Dynamic),
            Ruby if self.ruby_receiverless_method(i) => Some(Reason::Dynamic),
            _ => None,
        }
    }
    fn ruby_receiverless_method(&self, i: usize) -> bool {
        self.ops[i]
            .parent
            .is_some_and(|p| self.syntax(p) == "call" && self.children[p].first() == Some(&i))
    }
    fn java_static_allowed(&self, i: usize, name: &str) -> bool {
        if matches!(
            name,
            "equals"
                | "hashCode"
                | "toString"
                | "getClass"
                | "clone"
                | "finalize"
                | "notify"
                | "notifyAll"
                | "wait"
        ) {
            return false;
        }
        let mut current = self.ops[i].parent;
        while let Some(j) = current {
            if self.syntax(j) == "class_declaration" {
                return self.ops[j].parent == Some(0)
                    && !self.children[j]
                        .iter()
                        .any(|&c| matches!(self.syntax(c), "superclass" | "super_interfaces"));
            }
            if matches!(
                self.syntax(j),
                "object_creation_expression"
                    | "interface_declaration"
                    | "enum_declaration"
                    | "record_declaration"
            ) {
                return false;
            }
            current = self.ops[j].parent;
        }
        false
    }
}

/// Whether Python reads this source as the UTF-8 text that was parsed.
///
/// A comment on line 1 or 2 can declare the encoding (PEP 263), and some
/// encodings decode plain ASCII text to a line end or a quote. Only names
/// known to be harmless pass. Latin-1 and ASCII agree with UTF-8 on ASCII
/// bytes alone, so they pass only in a file without any other byte. Python
/// ignores line 2 after a line of code; it counts here all the same.
fn python_encoding_is_transparent(bytes: &[u8]) -> bool {
    let ascii = bytes.is_ascii();
    let mut rest = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
    for _ in 0..2 {
        // Python ends a line at LF, CRLF and a lone CR.
        let end = rest
            .iter()
            .position(|b| matches!(b, b'\n' | b'\r'))
            .unwrap_or(rest.len());
        let (line, tail) = rest.split_at(end);
        if !declared_encodings(line).all(|name| {
            let name = name.to_ascii_lowercase();
            match name.replace('_', "-").as_str() {
                "utf-8" | "utf8" => true,
                "ascii" | "us-ascii" | "latin-1" | "latin1" | "iso-8859-1" => ascii,
                _ => false,
            }
        }) {
            return false;
        }
        rest = tail
            .strip_prefix(b"\r\n")
            .or_else(|| tail.get(1..))
            .unwrap_or_default();
    }
    true
}

/// Every encoding name that a comment line declares: `coding`, then `:` or
/// `=`, then spaces or tabs, then the name.
fn declared_encodings(line: &[u8]) -> impl Iterator<Item = String> + '_ {
    let start = line
        .iter()
        .position(|b| !matches!(b, b' ' | b'\t' | b'\x0c'))
        .unwrap_or(line.len());
    let comment = if line[start..].starts_with(b"#") {
        &line[start..]
    } else {
        &[]
    };
    const WORD: &[u8] = b"coding";
    comment
        .windows(WORD.len() + 1)
        .enumerate()
        .filter(|(_, w)| w.starts_with(WORD) && matches!(w[WORD.len()], b':' | b'='))
        .map(move |(i, w)| {
            comment[i + w.len()..]
                .iter()
                .skip_while(|b| matches!(b, b' ' | b'\t'))
                .take_while(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
                .map(|&b| char::from(b))
                .collect::<String>()
        })
        .filter(|name| !name.is_empty())
}

#[cfg(test)]
mod tests {
    use super::python_encoding_is_transparent;

    /// The parser refuses a Python file with a lone carriage return, so no
    /// mapped file reaches this rule; the function is tested directly.
    #[test]
    fn python_source_encoding_line_ends() {
        for (first, transparent) in [
            ("\n", false),
            ("\r\n", false),
            ("\r", false),
            ("#\r", false),
            ("\n\n", true),
            ("\r\n\r\n", true),
            ("\r\r", true),
        ] {
            let src = format!("{first}# coding: utf-7\nx = 1\n");
            assert_eq!(
                python_encoding_is_transparent(src.as_bytes()),
                transparent,
                "{src:?}"
            );
        }
    }
}
