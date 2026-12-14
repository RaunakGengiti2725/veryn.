//! Recover direct calls without changing the lexical inventory. A capture
//! edge identifies a declaration, but does not establish a stable value.
use super::*;
use scope::{Import, Origin, Reason};

#[derive(Default)]
pub(super) struct Provenance {
    pub(super) import_values: BTreeSet<usize>,
    pub(super) targets: BTreeMap<usize, Callee>,
    pub(super) skip: BTreeSet<usize>,
    pub(super) shadowed: BTreeSet<usize>,
    pub(super) computed: BTreeMap<usize, (usize, usize)>,
}

pub(in crate::shared) const PY_DYNAMIC: &[&str] = &[
    "eval",
    "exec",
    "globals",
    "locals",
    "vars",
    "setattr",
    "delattr",
    "__dict__",
    "__builtins__",
    "builtins",
    "sys.modules",
    "importlib",
    "__import__",
];
pub(in crate::shared) const TS_DYNAMIC: &[&str] = &[
    "eval",
    "Function",
    "with",
    "globalThis",
    "window",
    "self",
    "Reflect",
    "Object.defineProperty",
    "Object.assign",
    "Object.setPrototypeOf",
    "Proxy",
    "import(",
    "require",
];

struct Direct {
    call: usize,
    callee: usize,
    path: Vec<usize>,
}

impl Tree<'_> {
    // An identifier in a Python except-type position: the whole type of an
    // `except` clause, a direct element of a tuple or parenthesized
    // expression that is the whole type, or the type of `except T as name`.
    // Such a name is read only by the exception-matching step: it cannot be
    // passed to code in this file, aliased or written, so it cannot reach the
    // guard's module object. Attribute, subscript and call types, any other
    // nesting and `except*` are not matched and keep blocking.
    fn except_type(&self, i: usize) -> bool {
        let op = &self.ops[i];
        let Some(p) = op.parent else {
            return false;
        };
        if op.syntax != "identifier" {
            return false;
        }
        let clause = |v: usize| {
            self.ops[v].role == Role::ExceptionType
                && self.ops[v].parent.is_some_and(|c| {
                    self.ops[c].kind == Kind::Handler && self.ops[c].syntax == "except_clause"
                })
        };
        match self.ops[p].syntax.as_str() {
            "except_clause" => op.role == Role::ExceptionType && clause(i),
            "tuple" | "parenthesized_expression" => clause(p),
            "as_pattern" => op.role == Role::ExceptionType && clause(p),
            _ => false,
        }
    }

    fn top_function(&self, i: usize) -> bool {
        let Some(p) = self.ops[i].parent else {
            return false;
        };
        matches!(
            self.ops[i].syntax.as_str(),
            "function_declaration" | "function_definition"
        ) && (p == 0 || scope::exports::function(self.ops, &self.children, p) == Some(i))
    }

    // The top-level statement containing operation `i`: the ancestor whose
    // parent is the module root. The root itself maps to itself.
    fn top_statement(&self, i: usize) -> usize {
        let mut i = i;
        while let Some(p) = self.ops[i].parent {
            if p == 0 {
                break;
            }
            i = p;
        }
        i
    }

    // Whether operation `i` lies in the body of definition `f`, directly or
    // through a nested definition.
    fn within_owner(&self, i: usize, f: usize) -> bool {
        let mut x = Some(i);
        while let Some(j) = x {
            if self.ops[j].owner == Some(f) {
                return true;
            }
            x = self.ops[j].parent;
        }
        false
    }

    // A Python gap that is a plain assignment to one identifier, inside a
    // function (not directly in a class body), with no other gap in its
    // span and no global or nonlocal statement for that name in the file.
    fn function_local_assignment(&self, i: usize, rebound: &BTreeSet<String>) -> bool {
        if self.ops[i].syntax != "assignment"
            || self.children[i]
                .iter()
                .any(|&j| self.ops[j].syntax == "assignment")
        {
            return false;
        }
        let Some(&target) = self.children[i]
            .iter()
            .find(|&&j| self.ops[j].role == Role::Target)
        else {
            return false;
        };
        if self.ops[target].syntax != "identifier" || rebound.contains(self.text(target)) {
            return false;
        }
        let span = &self.ops[i].span;
        let nested = self.inventory.lexical.unsupported.iter().any(|g| {
            g.operation.is_none_or(|k| {
                k != i && {
                    let s = &self.ops[k].span;
                    s.start >= span.start && s.end <= span.end
                }
            })
        });
        if nested {
            return false;
        }
        let mut p = self.ops[i].parent;
        while let Some(q) = p {
            match self.ops[q].syntax.as_str() {
                "function_definition" => return true,
                "class_definition" => return false,
                _ => p = self.ops[q].parent,
            }
        }
        false
    }

    // Admit only a single index expression, and only as a call target
    // or the base of a static path ending in one.
    fn computed_base(
        &mut self,
        c: usize,
        base: usize,
        benign: &mut BTreeSet<usize>,
        imported: &BTreeSet<&str>,
    ) {
        if !matches!(
            self.ops[base].syntax.as_str(),
            "subscript_expression" | "subscript"
        ) {
            return;
        }
        let parts: Vec<_> = self.children[base]
            .iter()
            .copied()
            .filter(|&j| self.ops[j].syntax != "comment")
            .collect();
        let &[object, left, key, right] = parts.as_slice() else {
            return;
        };
        if self.ops[left].syntax != "[" || self.ops[right].syntax != "]" {
            return;
        }
        // A static import supplies a callee identity, not a local value
        // for the object operand. Preserve the original subscript gap.
        let mut receiver = object;
        while self.ops[receiver].kind == Kind::Member {
            let Ok(next) = self.one(receiver, Role::Receiver) else {
                return;
            };
            receiver = next;
        }
        if self.ops[receiver].kind == Kind::Name && imported.contains(self.text(receiver)) {
            return;
        }
        self.proof.skip.extend([left, right]);
        benign.extend([base, left, right]);
        self.proof.computed.insert(base, (object, key));
        if c != base
            && let (Ok(obj), Ok(prop)) = (self.one(c, Role::Receiver), self.one(c, Role::Property))
        {
            self.proof.computed.insert(c, (obj, prop));
        }
    }

    fn direct_calls(&mut self, benign: &mut BTreeSet<usize>) -> BTreeMap<usize, Direct> {
        let imported = self
            .inventory
            .lexical
            .declarations
            .iter()
            .filter(|d| matches!(d.origin, Origin::Import { .. }))
            .map(|d| &*d.key.name)
            .collect();
        let mut uses = BTreeMap::new();
        for call in &self.inventory.lexical.calls {
            let i = call.operation;
            let Ok(c) = self.one(i, Role::Callee) else {
                continue;
            };
            let mut base = c;
            // A type assertion on the callee does not change its value.
            // Keep the outer operation for skipping the whole callee on
            // success. Unproven calls must still evaluate the operand.
            while self.ops[base].kind == Kind::Transparent
                && matches!(
                    self.ops[base].syntax.as_str(),
                    "as_expression"
                        | "satisfies_expression"
                        | "non_null_expression"
                        | "parenthesized_expression"
                )
            {
                let Ok(value) = self.one(base, Role::Value) else {
                    break;
                };
                base = value;
            }
            let mut path = vec![];
            while self.ops[base].kind == Kind::Member {
                let (Ok(obj), Ok(prop)) = (
                    self.one(base, Role::Receiver),
                    self.one(base, Role::Property),
                ) else {
                    break;
                };
                if self.ops[prop].kind != Kind::Name {
                    break;
                }
                path.push(prop);
                base = obj;
            }
            if self.ops[c].kind != Kind::Transparent {
                self.computed_base(c, base, benign, &imported);
            }
            if self.ops[base].kind == Kind::Name {
                path.reverse();
                uses.insert(
                    base,
                    Direct {
                        call: i,
                        callee: c,
                        path,
                    },
                );
            }
        }
        uses
    }

    pub(super) fn prove(&mut self, unsafe_names: &mut BTreeSet<usize>) {
        let l = &self.inventory.lexical;
        let py = self.inventory.mapped.index.grammar == Grammar::Python;
        let mut benign = BTreeSet::new();
        let mut imports = BTreeSet::new();
        let mut enclosing: Vec<Option<usize>> = vec![None; self.ops.len()];
        let mut signatures = BTreeSet::new();
        for (i, o) in self.ops.iter().enumerate() {
            let p = o.parent.unwrap_or(0);
            if p == 0
                && matches!(
                    o.syntax.as_str(),
                    "import_statement" | "import_from_statement"
                )
            {
                enclosing[i] = Some(i);
            } else if let Some(root) = enclosing[p] {
                enclosing[i] = Some(root);
            }
            if p == 0 && o.syntax == "function_signature" {
                signatures.insert(i);
            }
            if signatures.contains(&p) {
                signatures.insert(i);
            }
        }
        let uses = self.direct_calls(&mut benign);
        let mut counts = BTreeMap::new();
        // Declarations that can bind a reference outside one function.
        let mut module_counts = BTreeMap::new();
        let mut conditional = BTreeSet::new();
        let mut candidates = BTreeMap::new();
        let mut blocked = BTreeSet::new();
        let mut modules = BTreeSet::new();
        let mut iteration_bindings = BTreeSet::new();
        // Top-level statements that declare a block-scoped function local,
        // with the local's name.
        let mut confined = BTreeSet::new();
        for (id, d) in l.declarations.iter().enumerate() {
            if self.ops[d.operation].role == Role::Target
                && let Some(p) = self.ops[d.operation].parent
                && self.ops[p].kind == Kind::Loop
            {
                iteration_bindings.insert(id);
                // Lexical loop bindings cannot replace the outer declaration.
                // Association still requires the exact declaration id.
                if matches!(self.loop_keyword(p), Some("const" | "let")) {
                    continue;
                }
            }
            if signatures.contains(&d.operation) {
                continue;
            }
            let name = &*d.key.name;
            *counts.entry(name).or_insert(0usize) += 1;
            // A parameter or plain local in a function's own top scope binds
            // only there: lexical lookup already resolved every reference to
            // it, and a write to the module binding is a resolver write or gap
            // instead. A block-scoped local in a function (a block const, a
            // catch parameter) is confined to its top-level statement, where
            // a same-name call stays a gap; module-level blocks and block
            // functions stay file-wide.
            let function_local = d.key.scope.owner != l.scopes[0].key.owner
                && matches!(d.origin, Origin::Parameter | Origin::Local | Origin::Var);
            if function_local && d.key.scope.block != 0 {
                confined.insert((self.top_statement(d.operation), name));
            } else if !function_local || d.key.scope.block != 0 {
                *module_counts.entry(name).or_insert(0usize) += 1;
            }
            if d.key.scope != l.scopes[0].key {
                if d.key.scope.owner == l.scopes[0].key.owner
                    && matches!(d.origin, Origin::Callable(_))
                {
                    conditional.insert(name);
                }
                continue;
            }
            match d.origin {
                Origin::Import { .. } if enclosing[d.operation].is_some() => {}
                Origin::Callable(_)
                    if self.ops[d.operation].role == Role::Name
                        && self.ops[d.operation]
                            .parent
                            .is_some_and(|f| self.top_function(f)) => {}
                _ => continue,
            }
            candidates.entry(name).or_insert(id);
        }
        let captures: BTreeMap<_, _> = l
            .captures
            .iter()
            .map(|c| (c.reference, c.declaration))
            .collect();
        // A local read supplies an operand, never evidence for the outer
        // target. The uniqueness check below still excludes both declarations.
        for (n, r) in l.references.iter().enumerate() {
            let Some(direct) = uses.get(&r.operation) else {
                continue;
            };
            let name = &*r.key.name;
            if conditional.contains(name) {
                self.proof.shadowed.insert(direct.call);
                continue;
            }
            let Some(&outer) = candidates.get(name) else {
                continue;
            };
            // Inside the statement that declares a block-scoped local of this
            // name, only a call bound to another declaration can avoid a gap.
            if confined.contains(&(self.top_statement(r.operation), name)) {
                let bound = r.binding.ok().or_else(|| captures.get(&n).copied());
                if !bound.is_some_and(|id| id != outer) {
                    self.proof.shadowed.insert(direct.call);
                    continue;
                }
            }
            if counts[name] <= 1 {
                continue;
            }
            let shadowed = match r.binding {
                Ok(id) if iteration_bindings.contains(&id) => false,
                Ok(id) => {
                    let decl = &l.declarations[id];
                    let local = id != outer
                        && direct.path.is_empty()
                        && matches!(decl.origin, Origin::Parameter | Origin::Local)
                        && decl.key.scope.owner != l.scopes[0].key.owner
                        && decl.key.scope.owner == r.key.scope.owner;
                    !local
                }
                Err(reason) => matches!(
                    reason,
                    Reason::Unsupported | Reason::BeforeInitialization | Reason::Written
                ),
            };
            if shadowed {
                self.proof.shadowed.insert(direct.call);
            }
        }
        let syntax_only = l.unsupported.iter().all(|g| {
            g.reason == Reason::Unsupported && g.operation.is_some_and(|i| benign.contains(&i))
        });
        if syntax_only && !l.unsupported.is_empty() {
            for call in &l.calls {
                if let Some(r) = call.reference.map(|n| &l.references[n])
                    && r.binding == Err(Reason::Unsupported)
                    && !counts.contains_key(&*r.key.name)
                {
                    self.unbound[call.operation] = Some(r.operation);
                }
            }
        }
        // A gap can conceal a binding or a write. Inspect its original bytes,
        // including comments and literals. Unknown spans, dynamic operations,
        // wildcard imports and ambiguous identifier spellings fail closed.
        benign.extend(&signatures);
        let markers = if py { PY_DYNAMIC } else { TS_DYNAMIC };
        let mut remaining = 64 * scope::MAX_NAME_BYTES;
        let mut end = 0;
        // Names that a global or nonlocal statement rebinds outside the
        // function that assigns them.
        let rebound: BTreeSet<String> = if py {
            self.ops
                .iter()
                .enumerate()
                .filter(|(_, o)| {
                    matches!(o.syntax.as_str(), "global_statement" | "nonlocal_statement")
                })
                .flat_map(|(i, _)| self.children[i].iter())
                .filter(|&&j| self.ops[j].syntax == "identifier")
                .map(|&j| self.text(j).to_owned())
                .collect()
        } else {
            BTreeSet::new()
        };
        for gap in &l.unsupported {
            let Some(i) = gap.operation else { return };
            if gap.reason != Reason::Unsupported {
                return;
            }
            if benign.contains(&i) {
                continue;
            }
            let op = &self.ops[i];
            let Some(text) = self.source.get(op.span.clone()) else {
                return;
            };
            if text.is_empty()
                || op.kind == Kind::Name
                || (py && op.syntax == "import_from_statement" && text.contains('*'))
            {
                return;
            }
            // Operations are in source preorder, so inner intervals have
            // already been searched with their enclosing unsupported node.
            if op.span.end <= end {
                continue;
            }
            if markers.iter().any(|s| text.contains(s)) {
                return;
            }
            if py && self.function_local_assignment(i, &rebound) {
                // A plain Python assignment in a function binds a local of
                // that function only. Every direct call in its top-level
                // statement, nested functions included, stays a gap. Calls in
                // the confined owner already stop at this gap, which keeps
                // their location.
                let top = self.top_statement(i);
                let owner = match gap.reach {
                    scope::Reach::Owner(f) => Some(f),
                    _ => None,
                };
                for (&r, direct) in &uses {
                    if self.top_statement(r) == top
                        && !owner.is_some_and(|f| self.within_owner(r, f))
                    {
                        self.proof.shadowed.insert(direct.call);
                    }
                }
                continue;
            }
            end = op.span.end;
            for (&name, &id) in &candidates {
                let Some(left) = remaining.checked_sub(text.len()) else {
                    return;
                };
                remaining = left;
                if text.contains(name) {
                    blocked.insert(name);
                    if let Origin::Import { module, .. } = &l.declarations[id].origin {
                        modules.insert(module);
                    }
                }
            }
        }
        for &i in &signatures {
            if self.ops[i].syntax == "function_signature" {
                let Some(name) = self.children[i]
                    .iter()
                    .find(|&&j| self.ops[j].syntax == "identifier")
                else {
                    return;
                };
                let Some(&d) = candidates.get(self.text(*name)) else {
                    return;
                };
                let decl = &l.declarations[d];
                if !matches!(decl.origin, Origin::Callable(_)) || decl.operation <= i {
                    return;
                }
            }
        }
        // Reject escaping references as well as direct writes. This covers
        // member mutation through a helper or alias, including mutation
        // through another import of the same module in this file.
        // A name that is called anywhere in the file is a guard candidate and
        // keeps blocking even as an except type.
        let called: BTreeSet<&str> = l
            .references
            .iter()
            .filter(|r| uses.contains_key(&r.operation))
            .map(|r| &*r.key.name)
            .collect();
        for (n, r) in l.references.iter().enumerate() {
            let name = &*r.key.name;
            if signatures.contains(&r.operation) {
                if r.write {
                    return;
                }
                continue;
            }
            if py
                && matches!(
                    name,
                    "globals" | "builtins" | "__builtins__" | "locals" | "vars"
                )
            {
                return;
            }
            if py
                && !r.write
                && !called.contains(name)
                && let Some(&d) = candidates.get(name)
                && matches!(l.declarations[d].origin, Origin::Import { .. })
                && r.binding.ok().or_else(|| captures.get(&n).copied()) == Some(d)
                && self.except_type(r.operation)
            {
                continue;
            }
            if let Some(&d) = candidates.get(name)
                && (r.write || !uses.contains_key(&r.operation))
            {
                blocked.insert(name);
                if let Origin::Import { module, .. } = &l.declarations[d].origin {
                    modules.insert(module);
                }
            }
        }
        let mut accepted = BTreeSet::new();
        for (&name, &id) in &candidates {
            let d = &l.declarations[id];
            if module_counts.get(name) != Some(&1) || blocked.contains(name) {
                continue;
            }
            if let Origin::Import { module, .. } = &d.origin {
                if modules.contains(module) {
                    continue;
                }
                if let Some(root) = enclosing[d.operation] {
                    imports.insert(root);
                }
            } else {
                unsafe_names.remove(&d.operation);
            }
            accepted.insert(id);
        }
        for (i, root) in enclosing.into_iter().enumerate() {
            if root.is_some_and(|j| imports.contains(&j)) {
                self.proof.skip.insert(i);
            }
        }
        self.associate(&accepted, &uses);
    }

    // Only a successful binding or an explicit capture supplies a target.
    // Recheck initialization separately because capture edges predate the
    // lexical inventory's before-initialization check.
    fn associate(&mut self, accepted: &BTreeSet<usize>, uses: &BTreeMap<usize, Direct>) {
        let l = &self.inventory.lexical;
        let py = self.inventory.mapped.index.grammar == Grammar::Python;
        let captures: BTreeMap<_, _> = l
            .captures
            .iter()
            .map(|c| (c.reference, c.declaration))
            .collect();
        // Bound amplification from repeatedly copying one large key or specifier.
        let mut remaining = scope::MAX_NAME_BYTES;
        for (n, r) in l.references.iter().enumerate() {
            // A coalesced import is a value, never a direct call target.
            if !py
                && !r.write
                && self.ops[r.operation].role == Role::Left
                && self.ops[r.operation]
                    .parent
                    .is_some_and(|p| self.ops[p].kind == Kind::Nullish)
                && let Some(id) = r.binding.ok().or_else(|| captures.get(&n).copied())
                && matches!(l.declarations[id].origin, Origin::Import { .. })
            {
                self.proof.import_values.insert(r.operation);
            }
            let Some(&Direct {
                call: i,
                callee: c,
                ref path,
            }) = uses.get(&r.operation)
            else {
                continue;
            };
            let Some(id) = r.binding.ok().or_else(|| captures.get(&n).copied()) else {
                continue;
            };
            if !accepted.contains(&id) {
                continue;
            }
            let d = &l.declarations[id];
            let mut root = i;
            while let Some(p) = self.ops[root].parent {
                if p == 0 || self.ops[root].kind == Kind::Function {
                    break;
                }
                root = p;
            }
            if let Some(owner) = self.ops[i].owner
                && !self.top_function(root)
            {
                // Only a direct module binding survives the file-wide
                // uniqueness, write and escape checks above. In particular
                // an enclosing local cannot be bypassed by a name lookup.
                if !matches!(
                    self.ops[root].syntax.as_str(),
                    "arrow_function" | "function_expression" | "lambda"
                ) || !matches!(d.origin, Origin::Import { .. })
                    || c != r.operation
                    || !path.is_empty()
                    || d.key.scope != l.scopes[0].key
                    || self.closures.reads.contains_key(&owner)
                {
                    continue;
                }
            }
            let target = match &d.origin {
                Origin::Callable(def) if path.is_empty() => {
                    if py
                        && self.ops[d.operation].span.start > self.ops[root].span.start
                        && self.ops[i].owner != Some(*def)
                    {
                        continue;
                    }
                    let key = &self.inventory.mapped.index.definitions[*def].key;
                    let Some(left) = remaining
                        .checked_sub(key.qualified_symbol().len() + key.repo_path().as_str().len())
                    else {
                        break;
                    };
                    remaining = left;
                    Callee::Local(key.clone())
                }
                Origin::Import { module, item } => {
                    if py && self.ops[d.operation].span.start > self.ops[root].span.start {
                        continue;
                    }
                    let (name, fields) = match item {
                        Import::Named(s) => (&**s, &path[..]),
                        Import::Default => ("default", &path[..]),
                        Import::Namespace => {
                            let Some((&first, rest)) = path.split_first() else {
                                continue;
                            };
                            (self.text(first), rest)
                        }
                    };
                    let Some(left) = remaining.checked_sub(module.len() + name.len()) else {
                        break;
                    };
                    remaining = left;
                    Callee::Import {
                        specifier: module.to_string(),
                        imported_name: name.into(),
                        member_path: fields.iter().map(|&j| Field::new(self.text(j))).collect(),
                    }
                }
                _ => continue,
            };
            // Parentheses around a chain end it. The enclosing invocation
            // consumes a joined value and cannot inherit the inner target.
            if self.chains.ends_inside(c, self) {
                continue;
            }
            self.proof.targets.insert(i, target);
            self.proof.skip.insert(c);
        }
    }
}

impl Tree<'_> {
    // A call through an accepted import target is named by the imported
    // binding (the called member, else the imported name), so a local alias
    // does not change its site identity. Optional calls are never trusted
    // targets and keep their token. Occurrence ordinals are recounted in
    // physical order within every function whose names change.
    pub(super) fn import_keys(&self) -> Result<Vec<veryn_core::id::SiteKey>, UnknownCause> {
        use veryn_core::id::SiteKey;
        let calls = &self.inventory.mapped.index.calls;
        let mut keys: Vec<SiteKey> = calls.iter().map(|c| c.key.clone()).collect();
        let optional = self.chains.linked_calls(self.ops);
        let mut renamed = BTreeMap::new();
        let mut remaining = scope::MAX_NAME_BYTES;
        for (&i, target) in &self.proof.targets {
            let Callee::Import {
                imported_name,
                member_path,
                ..
            } = target
            else {
                continue;
            };
            let Some(c) = self.ops[i].call else { continue };
            if self.proof.shadowed.contains(&i) || optional.contains(&c) {
                continue;
            }
            let hint = member_path.last().map_or(&**imported_name, |f| f.as_str());
            if hint == keys[c].callee_hint() {
                continue;
            }
            remaining = remaining.checked_sub(hint.len()).ok_or(UNSUPPORTED)?;
            renamed.insert(c, hint);
        }
        if renamed.is_empty() {
            return Ok(keys);
        }
        let touched: BTreeSet<_> = renamed
            .keys()
            .map(|&c| keys[c].function().clone())
            .collect();
        let mut ordinals: BTreeMap<(_, String), u32> = BTreeMap::new();
        for (c, key) in keys.iter_mut().enumerate() {
            if !touched.contains(key.function()) {
                continue;
            }
            let hint = renamed
                .get(&c)
                .copied()
                .unwrap_or(key.callee_hint())
                .to_owned();
            let ordinal = ordinals
                .entry((key.function().clone(), hint.clone()))
                .or_insert(0);
            *key = SiteKey::new(key.function().clone(), key.kind(), &hint, *ordinal);
            *ordinal += 1;
        }
        Ok(keys)
    }
}
