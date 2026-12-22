use crate::symbols::{Import, ImportEligibility, OtherExport};
use oxc_ast::{
    AstKind,
    ast::{
        Argument, BindingPattern, ClassElement, Declaration, ExportDefaultDeclarationKind,
        Expression, IdentifierReference, MemberExpression, ModuleExportName, ObjectPropertyKind,
        Statement, TSEnumDeclaration, TSImportEqualsDeclaration, TSModuleReference,
        TSNamespaceDeclaration, TSNamespaceDeclarationBody, TSTypeName,
    },
};
use oxc_semantic::{AstNodes, NodeId, ScopeId, Scoping, Semantic, SymbolFlags, SymbolId};
use oxc_span::{GetSpan, Span};
use oxc_syntax::module_record::{
    ExportEntry, ExportExportName, ExportImportName, ImportImportName, ModuleRecord,
};
use std::collections::{BTreeMap, BTreeSet};
use veryn_core::{
    id::SemanticKey,
    ir::{Callee, Field},
};

#[derive(Default)]
pub(super) struct Bindings {
    pub locals: BTreeMap<SymbolId, SemanticKey>,
    imports: BTreeMap<SymbolId, Import>,
    eligible_imports: BTreeSet<SymbolId>,
    namespaces: Namespaces,
    loader_unstable: bool,
}

#[derive(Default)]
pub(super) struct Exports {
    pub locals: BTreeMap<String, SemanticKey>,
    pub other: BTreeMap<String, OtherExport>,
    pub star: bool,
}

enum Candidate {
    Local(SemanticKey),
    Other(OtherExport),
}

impl Exports {
    // TypeScript permits duplicate names through parsing. A second explicit
    // runtime candidate makes the name permanently opaque, in either order.
    fn insert(&mut self, name: &str, candidate: Candidate) {
        let other = if self.locals.remove(name).is_some() || self.other.contains_key(name) {
            OtherExport::Opaque
        } else {
            match candidate {
                Candidate::Local(key) => {
                    self.locals.insert(name.to_owned(), key);
                    return;
                }
                Candidate::Other(other) => other,
            }
        };
        self.other.insert(name.to_owned(), other);
    }
}

struct ValueDeclaration {
    node: NodeId,
    span: Span,
}

// Oxc rewrites a local export matching an import, even when the import
// exists only in type space. Keep the original runtime syntax by raw span.
enum Origin {
    Declaration,
    Binding(SymbolId),
    ErasedNamespace,
}

// NamespaceModule is Oxc's uninstantiated namespace. It has neither the
// Type nor Value flag. A merged symbol can also carry a real value.
fn type_only(flags: SymbolFlags) -> bool {
    !flags.is_value() && (flags.is_type() || flags.is_namespace_module())
}

fn type_binding(semantic: &Semantic<'_>, id: SymbolId) -> bool {
    let scopes = semantic.scoping();
    type_only(scopes.symbol_flags(id))
        || matches!(semantic.nodes().kind(scopes.symbol_declaration(id)),
            AstKind::TSImportEqualsDeclaration(alias) if alias.import_kind.is_type())
}

fn erased_namespaces(scopes: &Scoping) -> BTreeSet<NodeId> {
    let mut erased = BTreeSet::new();
    for id in scopes.symbol_ids() {
        let flags = scopes.symbol_flags(id);
        if !flags.is_namespace_module() {
            continue;
        }
        let declarations = scopes.symbol_redeclarations(id);
        if declarations.is_empty() {
            if type_only(flags) {
                erased.insert(scopes.symbol_declaration(id));
            }
        } else {
            for decl in declarations {
                if decl.flags.is_namespace_module() && type_only(decl.flags) {
                    erased.insert(decl.declaration);
                }
            }
        }
    }
    erased
}

// An alias can be a local binding or an entry in a namespace's export list.
// Its source can in turn be a binding or a member of a reopened namespace.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
enum Slot {
    Local(SymbolId),
    Public(SymbolId, String),
    // All owners reachable along this body's public path. A member
    // declared in the body still belongs only to its own public slot.
    Visible(SymbolId),
}

struct Alias {
    scope: ScopeId,
    root: String,
    // Stored right to left, so the next component is at the end.
    suffix: Vec<String>,
    destination: Slot,
}

// Only declared namespaces and enums need to propagate through aliases.
// A subscription (alias index, remaining components) follows new targets
// as well as those seen before the subscription. Cycles without a concrete
// target produce nothing. A later grounded alternative still reaches them.
#[derive(Default)]
struct Links {
    targets: BTreeMap<Slot, BTreeSet<SymbolId>>,
    waiting: BTreeMap<Slot, BTreeSet<(usize, usize)>>,
    work: Vec<(usize, usize, SymbolId)>,
}

impl Links {
    fn add(&mut self, slot: &Slot, id: SymbolId) {
        if self.targets.entry(slot.clone()).or_default().insert(id)
            && let Some(users) = self.waiting.get(slot)
        {
            self.work
                .extend(users.iter().map(|&(index, left)| (index, left, id)));
        }
    }

    fn follow(&mut self, slot: Slot, index: usize, left: usize) {
        if self
            .waiting
            .entry(slot.clone())
            .or_default()
            .insert((index, left))
            && let Some(ids) = self.targets.get(&slot)
        {
            self.work.extend(ids.iter().map(|&id| (index, left, id)));
        }
    }
}

type Members = BTreeMap<SymbolId, BTreeMap<String, BTreeSet<SymbolId>>>;

// Keep declarations separate from derived targets. A private declaration
// cannot become public just because an alias happens to reach it.
#[derive(Default)]
struct Namespaces {
    erased: BTreeSet<NodeId>,
    exports: Members,
    linked: Members,
    enum_members: BTreeMap<SymbolId, BTreeSet<String>>,
    // Direct public children can be declared in distinct lexical bodies.
    // A renamed export is directional and never merges its private spelling.
    groups: BTreeMap<(SymbolId, String), SymbolId>,
    group_of: BTreeMap<SymbolId, SymbolId>,
    owners: BTreeMap<ScopeId, SymbolId>,
    aliases: Vec<Alias>,
}

impl Namespaces {
    fn group(&self, symbol: SymbolId) -> SymbolId {
        self.group_of.get(&symbol).copied().unwrap_or(symbol)
    }

    fn record(&mut self, semantic: &Semantic<'_>, ns: &TSNamespaceDeclaration<'_>) {
        let (Some(symbol), Some(scope)) = (ns.id.symbol_id.get(), ns.scope_id.get()) else {
            return;
        };
        let scopes = semantic.scoping();
        let name = ns.id.name.as_str();
        let group = if let Some(&parent) = self.owners.get(&scopes.symbol_scope_id(symbol))
            && self
                .children(parent, name)
                .is_some_and(|ids| ids.contains(&symbol))
        {
            *self
                .groups
                .entry((parent, name.to_owned()))
                .or_insert(symbol)
        } else {
            symbol
        };
        self.group_of.insert(symbol, group);
        self.owners.insert(scope, group);
        let ambient = ns.declare
            || semantic.nodes().ancestor_kinds(ns.node_id.get()).any(
                |kind| matches!(kind, AstKind::TSNamespaceDeclaration(outer) if outer.declare),
            );
        let members = self.exports.entry(group).or_default();
        // Even an unresolved export can hide the name. Only a known
        // symbol can contribute members of its own farther down the path.
        let mut expose = |name: &str, target: Option<SymbolId>| {
            members.entry(name.to_owned()).or_default().extend(target);
        };
        let block = match &ns.body {
            TSNamespaceDeclarationBody::TSNamespaceDeclaration(child) => {
                if !self.erased.contains(&child.node_id.get()) {
                    expose(child.id.name.as_str(), child.id.symbol_id.get());
                }
                return;
            }
            TSNamespaceDeclarationBody::TSModuleBlock(block) => block,
        };
        // An export list (even an empty one) controls just this ambient
        // body. An ordinary exported declaration does not have that effect.
        let implicit = ambient
            && !block.body.iter().any(|s| {
                matches!(
                    s,
                    Statement::ExportNamedDeclaration(_)
                        | Statement::ExportFromDeclaration(_)
                        | Statement::ExportAllDeclaration(_)
                        | Statement::TSExportAssignment(_)
                        | Statement::ExportDefaultDeclaration(_)
                )
            });
        for statement in &block.body {
            let decl = match statement {
                Statement::ExportDeclaration(export) => &export.declaration,
                Statement::ExportNamedDeclaration(named) if !named.export_kind.is_type() => {
                    for spec in &named.specifiers {
                        if spec.export_kind.is_type() {
                            continue;
                        }
                        let ModuleExportName::IdentifierReference(local) = &spec.local else {
                            expose(spec.exported.name().as_str(), None);
                            continue;
                        };
                        let target = scopes.get_binding(scope, local.name);
                        if target.is_some_and(|id| type_binding(semantic, id)) {
                            continue;
                        }
                        let public = spec.exported.name();
                        expose(public.as_str(), target);
                        // A rename also follows any public alternatives of
                        // its source, once all reopenings are known. For
                        // export {X}, a local X is already seeded above.
                        // Without one, start outside this body so its own
                        // new export cannot hide an enclosing X.
                        let source = if local.name.as_str() != public.as_str() {
                            Some(scope)
                        } else if target.is_none() {
                            scopes.scope_parent_id(scope)
                        } else {
                            None
                        };
                        if let Some(scope) = source {
                            self.aliases.push(Alias {
                                scope,
                                root: local.name.as_str().to_owned(),
                                suffix: Vec::new(),
                                destination: Slot::Public(group, public.as_str().to_owned()),
                            });
                        }
                    }
                    continue;
                }
                // Even in an ambient body, an import needs an explicit export.
                Statement::TSImportEqualsDeclaration(_) => continue,
                other if implicit => {
                    let Some(declaration) = other.as_declaration() else {
                        continue;
                    };
                    declaration
                }
                _ => continue,
            };
            if decl.is_type()
                || self.erased.contains(&decl.node_id())
                || matches!(decl, Declaration::TSImportEqualsDeclaration(alias) if alias.import_kind.is_type())
            {
                continue;
            }
            if let Declaration::VariableDeclaration(vars) = decl {
                for var in &vars.declarations {
                    for binding in var.id.get_binding_identifiers() {
                        expose(binding.name.as_str(), binding.symbol_id.get());
                    }
                }
            } else if let Some(binding) = decl.id() {
                expose(binding.name.as_str(), binding.symbol_id.get());
            }
        }
    }

    fn children(&self, parent: SymbolId, name: &str) -> Option<&BTreeSet<SymbolId>> {
        self.exports.get(&self.group(parent))?.get(name)
    }

    // An inner scope can acquire additional public names through its
    // owners. Keep outer candidates until those nearer names are known.
    fn roots(&self, semantic: &Semantic<'_>, alias: &Alias) -> Vec<Slot> {
        let scopes = semantic.scoping();
        let name = alias.root.as_str();
        let mut roots = Vec::new();
        for scope in scopes.scope_ancestors(alias.scope) {
            let local = scopes
                .get_binding(scope, name.into())
                .filter(|&id| !type_binding(semantic, id));
            if let Some(&owner) = self.owners.get(&scope) {
                let public = self.children(owner, name);
                if let Some(id) = local
                    && public.is_none_or(|ids| !ids.contains(&id))
                {
                    roots.push(Slot::Local(id));
                    break;
                }
                roots.push(Slot::Visible(owner));
                if public.is_some() {
                    break;
                }
            } else if let Some(id) = local {
                roots.push(Slot::Local(id));
                break;
            }
        }
        roots
    }

    // For fixed lexical search limits, all edges only add facts. Each
    // subscription consumes a fixed written path, never a generated one.
    fn closure(&self, roots: &[Vec<Slot>], limits: &[usize]) -> Links {
        let mut links = Links::default();
        let mut routes = Vec::new();
        for ((alias, sources), &limit) in self.aliases.iter().zip(roots).zip(limits) {
            let mut path = alias.suffix.clone();
            path.push(alias.root.clone());
            for source in &sources[..limit] {
                // A lexical binding already names the root. Each visible
                // owner must first project its public member of that name.
                let left = if matches!(source, Slot::Local(_)) {
                    alias.suffix.len()
                } else {
                    path.len()
                };
                links.follow(source.clone(), routes.len(), left);
            }
            routes.push((alias.destination.clone(), path));
        }
        // Only directly public children inherit alternative owners. A
        // private child's path starts over, without stopping lexical ascent.
        for (&id, &group) in &self.group_of {
            links.add(&Slot::Visible(group), id);
        }
        for ((parent, name), &child) in &self.groups {
            links.follow(Slot::Visible(*parent), routes.len(), 1);
            routes.push((Slot::Visible(child), vec![name.clone()]));
        }
        // Publishing a binding, including an import-equals alias, forwards
        // its targets to the public name without consuming a component.
        for (&owner, members) in &self.exports {
            for (name, ids) in members {
                for &id in ids {
                    links.follow(Slot::Local(id), routes.len(), 0);
                    routes.push((Slot::Public(owner, name.clone()), Vec::new()));
                }
            }
        }
        for &id in self.group_of.keys().chain(self.enum_members.keys()) {
            links.add(&Slot::Local(id), id);
        }
        while let Some((index, left, id)) = links.work.pop() {
            let (destination, suffix) = &routes[index];
            if left == 0 {
                links.add(destination, id);
            } else {
                let name = &suffix[left - 1];
                if self.children(id, name).is_some() {
                    links.follow(Slot::Public(self.group(id), name.clone()), index, left - 1);
                }
            }
        }
        links
    }

    // Search through the first scope declaring the name, including a
    // scalar or unresolved runtime export with no namespace target. Check
    // every candidate independently of which fallbacks this pass allowed.
    fn limits(&self, roots: &[Vec<Slot>], links: &Links) -> Vec<usize> {
        self.aliases
            .iter()
            .zip(roots)
            .map(|(alias, sources)| {
                sources
                    .iter()
                    .position(|source| {
                        links.targets.get(source).is_some_and(|ids| {
                            ids.iter()
                                .any(|&id| self.children(id, &alias.root).is_some())
                        })
                    })
                    .map_or(sources.len(), |i| i + 1)
            })
            .collect()
    }

    fn link(&mut self, semantic: &Semantic<'_>) {
        if self.aliases.is_empty() {
            return;
        }
        let roots: Vec<_> = self
            .aliases
            .iter()
            .map(|a| self.roots(semantic, a))
            .collect();
        // More enabled fallbacks can only reveal more names, so the next
        // search limits can only shrink. Applying this antitone map twice
        // descends from the longest possible prefixes in a finite product.
        // Rebuild from direct seeds each time to discard stale outer edges.
        let mut possible: Vec<_> = roots.iter().map(Vec::len).collect();
        let upper = loop {
            let upper = self.closure(&roots, &possible);
            let definite = self.limits(&roots, &upper);
            if definite == possible {
                break upper;
            }
            let lower = self.closure(&roots, &definite);
            let next = self.limits(&roots, &lower);
            if next == possible {
                // A cycle through absence may retain two different bounds.
                // Only members reachable in the upper one can compete.
                break upper;
            }
            debug_assert!(next.iter().zip(&possible).all(|(new, old)| new <= old));
            possible = next;
        };
        for (slot, ids) in upper.targets {
            if let Slot::Public(owner, name) = slot {
                self.linked.entry(owner).or_default().insert(name, ids);
            }
        }
    }

    fn eligibility(&self, nodes: &AstNodes<'_>, call: NodeId, base: &str) -> ImportEligibility {
        use ImportEligibility::*;
        let mut path = Vec::new();
        let mut decorator = false;
        for ancestor in nodes.ancestor_kinds(call) {
            if erased_context(ancestor, decorator) {
                return Erased;
            }
            decorator = matches!(ancestor, AstKind::Decorator(_));
            match ancestor {
                AstKind::TSNamespaceDeclaration(ns) => path.push((&ns.id, false)),
                AstKind::TSEnumDeclaration(decl) => path.push((&decl.id, true)),
                _ => {}
            }
        }

        // Each step consumes one actual enclosing declaration. Even cyclic
        // aliases cannot expand this path, and each symbol occurs at most
        // once per level. A private child starts a fresh lexical group.
        let mut parent = None;
        let mut visible = BTreeSet::new();
        for (binding, is_enum) in path.into_iter().rev() {
            let Some(id) = binding.symbol_id.get() else {
                return UnprovenBinding;
            };
            let name = binding.name.as_str();
            if parent
                .and_then(|p| self.children(p, name))
                .is_some_and(|ids| ids.contains(&id))
            {
                visible = visible
                    .into_iter()
                    .filter_map(|p| {
                        self.linked
                            .get(&self.group(p))
                            .and_then(|m| m.get(name))
                            .or_else(|| self.children(p, name))
                    })
                    .flatten()
                    .copied()
                    .collect();
            } else {
                visible.clear();
                visible.insert(id);
            }
            if is_enum {
                if visible.iter().any(|s| {
                    self.enum_members
                        .get(s)
                        .is_some_and(|set| set.contains(base))
                }) {
                    return EnumShadow;
                }
                parent = None;
            } else {
                if visible.iter().any(|&s| self.children(s, base).is_some()) {
                    return NamespaceShadow;
                }
                parent = Some(id);
            }
        }
        Eligible
    }
}

// A computed key can contain nested calls. Oxc's type-reference flag
// applies to the first identifier only, so inspect the entire ancestry.
fn erased_context(kind: AstKind<'_>, decorator: bool) -> bool {
    match kind {
        AstKind::TSInterfaceDeclaration(_)
        | AstKind::TSTypeAliasDeclaration(_)
        | AstKind::TSTypeAnnotation(_)
        | AstKind::TSTypeLiteral(_)
        | AstKind::TSPropertySignature(_)
        | AstKind::TSMethodSignature(_)
        | AstKind::TSIndexSignature(_)
        | AstKind::TSFunctionType(_)
        | AstKind::TSConstructorType(_)
        | AstKind::TSImportType(_)
        | AstKind::TSExternalModuleDeclaration(_)
        | AstKind::TSGlobalDeclaration(_) => true,
        AstKind::Class(c) => c.declare,
        AstKind::Function(f) => f.is_typescript_syntax(),
        AstKind::VariableDeclaration(v) => v.declare,
        AstKind::TSEnumDeclaration(e) => e.declare,
        AstKind::TSNamespaceDeclaration(ns) => ns.declare,
        // Member decorators can execute independently of the key.
        AstKind::MethodDefinition(m) => {
            !decorator && (m.r#type.is_abstract() || m.value.body.is_none())
        }
        AstKind::PropertyDefinition(p) => !decorator && (p.declare || p.r#type.is_abstract()),
        AstKind::AccessorProperty(a) => !decorator && a.r#type.is_abstract(),
        _ => false,
    }
}

fn inert_value(expression: &Expression<'_>) -> bool {
    let value = expression.get_inner_expression();
    match value {
        Expression::Identifier(_) => true,
        Expression::ObjectExpression(object) => object.properties.iter().all(|property| {
            matches!(property, ObjectPropertyKind::MethodProperty(method) if !method.key.is_computed())
        }),
        _ => value.is_literal() || value.is_function(),
    }
}

// With direct eval anywhere in the file, require evidence that initialization
// cannot invoke a nested body. Calls alone miss implicit execution such as
// getters, tags, destructuring and coercion. An unrelated executable statement
// can therefore also cost a mutable key. This is not a call graph.
fn inert_statement(statement: &Statement<'_>, erased: &BTreeSet<NodeId>) -> bool {
    let declaration = match statement {
        Statement::EmptyStatement(_)
        | Statement::ImportDeclaration(_)
        | Statement::ExportAllDeclaration(_)
        | Statement::ExportFromDeclaration(_)
        | Statement::ExportNamedDeclaration(_) => return true,
        Statement::ExportDefaultDeclaration(default) => {
            return match &default.declaration {
                ExportDefaultDeclarationKind::FunctionDeclaration(_)
                | ExportDefaultDeclarationKind::TSInterfaceDeclaration(_) => true,
                other => other.as_expression().is_some_and(inert_value),
            };
        }
        Statement::ExportDeclaration(export) => &export.declaration,
        other => {
            let Some(declaration) = other.as_declaration() else {
                return false;
            };
            declaration
        }
    };
    match declaration {
        Declaration::FunctionDeclaration(_) => true,
        Declaration::TSNamespaceDeclaration(ns) => ns.declare || erased.contains(&ns.node_id.get()),
        Declaration::VariableDeclaration(vars) => {
            !vars.kind.is_using()
                && vars.declarations.iter().all(|var| {
                    matches!(var.id, BindingPattern::BindingIdentifier(_))
                        && var.init.as_ref().is_none_or(inert_value)
                })
        }
        Declaration::ClassDeclaration(class) => {
            class.decorators.is_empty()
                && class.heritage.is_none()
                && class.body.body.iter().all(|element| {
                    matches!(element, ClassElement::MethodDefinition(method)
                    if !method.key.is_computed() && method.decorators.is_empty()
                        && method.value.params.items.iter().all(|p| p.decorators.is_empty()))
                })
        }
        other => other.declare() || other.is_type(),
    }
}

// Oxc can merge type and value declarations under one SymbolId. When
// merged, the redeclarations include the original declaration too. Select
// exactly one runtime declaration, regardless of which came first.
fn stable_value(scopes: &Scoping, id: SymbolId, module_eval: bool) -> Option<ValueDeclaration> {
    // symbol_is_mutated short-circuits for const, even if there are writes.
    let flags = scopes.symbol_flags(id);
    if !flags.is_value()
        || (module_eval && !flags.intersects(SymbolFlags::ConstVariable | SymbolFlags::Import))
        || scopes.get_resolved_references(id).any(|r| r.is_write())
    {
        return None;
    }
    let declarations = scopes.symbol_redeclarations(id);
    if declarations.is_empty() {
        return Some(ValueDeclaration {
            node: scopes.symbol_declaration(id),
            span: scopes.symbol_span(id),
        });
    }
    let mut values = declarations.iter().filter(|d| !type_only(d.flags));
    let value = values.next()?;
    values.next().is_none().then_some(ValueDeclaration {
        node: value.declaration,
        span: value.span,
    })
}

fn top_level(nodes: &AstNodes<'_>, declaration: NodeId) -> bool {
    let parent = nodes.parent_id(declaration);
    match nodes.kind(parent) {
        AstKind::Program(_) => true,
        AstKind::ExportDeclaration(_) | AstKind::ExportDefaultDeclaration(_) => {
            matches!(nodes.parent_kind(parent), AstKind::Program(_))
        }
        _ => false,
    }
}

// Only direct function declarations and unconditional initializers can
// identify an exported function. The owner map contains no ambient functions.
// All comparisons are between original parser spans, before BOM adjustment.
fn local_function(
    nodes: &AstNodes<'_>,
    id: SymbolId,
    capture: Option<u32>,
    stable: &BTreeMap<SymbolId, ValueDeclaration>,
) -> Option<NodeId> {
    let declaration = stable.get(&id)?.node;
    match nodes.kind(declaration) {
        AstKind::Function(f) if f.is_declaration() && top_level(nodes, declaration) => {
            Some(declaration)
        }
        AstKind::VariableDeclarator(var) => {
            let AstKind::VariableDeclaration(parent) = nodes.parent_kind(declaration) else {
                return None;
            };
            if parent.declare || parent.kind.is_using() || !top_level(nodes, parent.node_id.get()) {
                return None;
            }
            let BindingPattern::BindingIdentifier(binding) = &var.id else {
                return None;
            };
            // `export default f` captures the value now. A named alias
            // (even `export {f as default}`) is a live binding.
            if binding.symbol_id.get() != Some(id)
                || capture.is_some_and(|start| var.span.end > start)
            {
                return None;
            }
            Some(var.init.as_ref()?.get_inner_expression().node_id())
        }
        _ => None,
    }
}

struct ExportSyntax<'a> {
    statements: BTreeMap<Span, &'a Statement<'a>>,
    origins: BTreeMap<Span, Origin>,
}

impl<'a> ExportSyntax<'a> {
    // Keep only top-level module statements. Record stars and names omitted
    // from the module record here, then reconcile the remaining entries.
    fn collect(semantic: &Semantic<'a>, exports: &mut Exports, erased: &BTreeSet<NodeId>) -> Self {
        let scopes = semantic.scoping();
        let mut statements = BTreeMap::new();
        let mut origins = BTreeMap::new();
        for statement in &semantic.nodes().program().body {
            match statement {
                Statement::ExportAllDeclaration(all) => {
                    if !all.export_kind.is_type() {
                        if let Some(name) = &all.exported {
                            exports.insert(
                                name.name().as_str(),
                                Candidate::Other(OtherExport::Opaque),
                            );
                        } else {
                            exports.star = true;
                        }
                    }
                    continue;
                }
                // Oxc omits the entire entry when the source has a lone surrogate.
                Statement::ExportFromDeclaration(from) if from.source.value.as_str().is_none() => {
                    for spec in &from.specifiers {
                        if !from.export_kind.is_type() && !spec.export_kind.is_type() {
                            exports.insert(
                                spec.exported.name().as_str(),
                                Candidate::Other(OtherExport::Opaque),
                            );
                        }
                    }
                    continue;
                }
                Statement::ExportNamedDeclaration(named) => {
                    // Rewritten import aliases retain the export specifier span,
                    // but statement_span now points at the import declaration.
                    for spec in &named.specifiers {
                        if !named.export_kind.is_type()
                            && !spec.export_kind.is_type()
                            && let ModuleExportName::IdentifierReference(local) = &spec.local
                            && let Some(reference) = local.reference_id.get()
                            && let Some(id) = scopes.get_reference(reference).symbol_id()
                        {
                            origins.insert(spec.span, Origin::Binding(id));
                        }
                    }
                }
                Statement::ExportDeclaration(decl) if !decl.export_kind().is_type() => {
                    let origin = if erased.contains(&decl.declaration.node_id()) {
                        Origin::ErasedNamespace
                    } else {
                        Origin::Declaration
                    };
                    origins.insert(decl.declaration.span(), origin);
                }
                Statement::ExportDefaultDeclaration(default) => {
                    let binding = match &default.declaration {
                        ExportDefaultDeclarationKind::FunctionDeclaration(f)
                            if f.body.is_some() && !f.declare =>
                        {
                            f.id.as_ref()
                        }
                        ExportDefaultDeclarationKind::ClassDeclaration(c) if !c.declare => {
                            c.id.as_ref()
                        }
                        _ => None,
                    };
                    if let Some(id) = binding.and_then(|b| b.symbol_id.get()) {
                        origins.insert(default.declaration.span(), Origin::Binding(id));
                    }
                }
                Statement::ExportFromDeclaration(_) | Statement::ImportDeclaration(_) => {}
                _ => continue,
            }
            statements.insert(statement.span(), statement);
        }
        Self {
            statements,
            origins,
        }
    }
}

impl Bindings {
    pub fn new(scopes: &Scoping) -> Self {
        Self {
            namespaces: Namespaces {
                erased: erased_namespaces(scopes),
                ..Namespaces::default()
            },
            ..Self::default()
        }
    }

    /// Called in parent-first order, before looking up any call sites.
    pub fn record_namespace(&mut self, semantic: &Semantic<'_>, ns: &TSNamespaceDeclaration<'_>) {
        // An unresolved host name can also be hidden by a merged member
        // in a script with no ES imports.
        self.namespaces.record(semantic, ns);
    }

    pub fn record_alias(&mut self, scopes: &Scoping, decl: &TSImportEqualsDeclaration<'_>) {
        if decl.import_kind.is_type() {
            return;
        }
        let Some(id) = decl.id.symbol_id.get() else {
            return;
        };
        let mut suffix = Vec::new();
        let root = match &decl.module_reference {
            TSModuleReference::ExternalModuleReference(_) => return,
            TSModuleReference::IdentifierReference(ident) => ident.name,
            TSModuleReference::QualifiedName(path) => {
                let mut part = path.as_ref();
                loop {
                    suffix.push(part.right.name.as_str().to_owned());
                    match &part.left {
                        TSTypeName::IdentifierReference(ident) => break ident.name,
                        TSTypeName::QualifiedName(next) => part = next.as_ref(),
                        TSTypeName::ThisExpression(_) => return,
                    }
                }
            }
        };
        self.namespaces.aliases.push(Alias {
            scope: scopes.symbol_scope_id(id),
            root: root.as_str().to_owned(),
            suffix,
            destination: Slot::Local(id),
        });
    }

    // A later write, including one inside a nested body, may precede a
    // call at runtime. A bound eval can still hold the intrinsic function.
    pub fn record_loader_effect(&mut self, scopes: &Scoping, kind: AstKind<'_>) {
        if self.loader_unstable {
            return;
        }
        let (ident, delete) = match kind {
            AstKind::CallExpression(call) if !call.optional => {
                if matches!(call.callee.get_inner_expression(),
                    Expression::Identifier(id) if id.name.as_str() == "eval")
                {
                    self.loader_unstable = true;
                }
                return;
            }
            AstKind::UnaryExpression(expr) if expr.operator.is_delete() => {
                let Expression::Identifier(id) = expr.argument.get_inner_expression() else {
                    return;
                };
                (id.as_ref(), true)
            }
            AstKind::IdentifierReference(id) => (id, false),
            _ => return,
        };
        if ident.name.as_str() == "require" {
            self.loader_unstable = ident.reference_id.get().is_none_or(|id| {
                let reference = scopes.get_reference(id);
                reference.symbol_id().is_none() && (delete || reference.is_write())
            });
        }
    }

    pub fn loader_scope_clear(&self, nodes: &AstNodes<'_>, call: NodeId) -> bool {
        !self.loader_unstable
            && self.namespaces.eligibility(nodes, call, "require") == ImportEligibility::Eligible
    }

    pub fn link_namespaces(&mut self, semantic: &Semantic<'_>) {
        self.namespaces.link(semantic);
    }

    pub fn record_enum(&mut self, decl: &TSEnumDeclaration<'_>) {
        if let Some(id) = decl.id.symbol_id.get() {
            // The regular semantic pass binds each body separately and
            // does not enable optional enum constant evaluation.
            let members = self.namespaces.enum_members.entry(id).or_default();
            for member in &decl.body.members {
                if let Some(name) = member.id.static_name().as_str() {
                    members.insert(name.to_owned());
                }
            }
        }
    }

    pub fn imports(
        &mut self,
        semantic: &Semantic<'_>,
        record: &ModuleRecord<'_>,
    ) -> BTreeMap<String, Import> {
        let scopes = semantic.scoping();
        let nodes = semantic.nodes();
        let mut table = BTreeMap::new();
        for entry in &record.import_entries {
            if entry.is_type {
                continue;
            }
            let name = entry.local_name.name.as_str();
            let Some(id) = scopes.get_root_binding(name.into()) else {
                continue;
            };
            if !scopes.symbol_flags(id).contains(SymbolFlags::Import) {
                continue;
            }
            let imported_name = match &entry.import_name {
                ImportImportName::Name(n) => Some(n.name.as_str().to_owned()),
                ImportImportName::Default(_) => Some("default".into()),
                ImportImportName::NamespaceObject => None,
                ImportImportName::Source(_) => continue,
            };
            let binding = Import {
                specifier: entry.module_request.name.as_str().to_owned(),
                imported_name,
            };
            // Keep discovery intact even when the value origin is ambiguous.
            // Match the local specifier, since two aliases can request the
            // same export under different import attributes.
            if let Some(value) = stable_value(scopes, id, false)
                && value.span == entry.local_name.span
                && let AstKind::ImportDeclaration(import) = nodes.parent_kind(value.node)
                && import.span == entry.statement_span
                && matches!(nodes.parent_kind(import.node_id.get()), AstKind::Program(_))
                && import.with_clause.is_none()
                && import.phase.is_none()
            {
                self.eligible_imports.insert(id);
            }
            table.insert(name.to_owned(), binding.clone());
            self.imports.insert(id, binding);
        }
        table
    }

    pub fn exports(
        &self,
        semantic: &Semantic<'_>,
        record: &ModuleRecord<'_>,
        owners: &BTreeMap<NodeId, SemanticKey>,
        has_direct_eval: bool,
    ) -> Exports {
        if !record.has_module_syntax {
            return Exports::default();
        }
        let scopes = semantic.scoping();
        let erased = &self.namespaces.erased;
        let module_eval = has_direct_eval
            && semantic
                .nodes()
                .program()
                .body
                .iter()
                .any(|statement| !inert_statement(statement, erased));
        let stable = scopes
            .iter_bindings_in(scopes.root_scope_id())
            .filter_map(|id| stable_value(scopes, id, module_eval).map(|decl| (id, decl)))
            .collect::<BTreeMap<_, _>>();
        let mut exports = Exports::default();
        let ExportSyntax {
            statements,
            origins,
        } = ExportSyntax::collect(semantic, &mut exports, erased);
        let local = |id, capture| {
            local_function(semantic.nodes(), id, capture, &stable)
                .and_then(|node| owners.get(&node))
                .cloned()
                .map(Candidate::Local)
        };

        for entry in record
            .local_export_entries
            .iter()
            .chain(&record.indirect_export_entries)
        {
            let Some(&statement) = statements.get(&entry.statement_span) else {
                continue;
            };
            let name = match &entry.export_name {
                ExportExportName::Name(n) => n.name.as_str(),
                ExportExportName::Default(_) => "default",
                ExportExportName::Null => continue,
            };
            let original = match origins.get(&entry.span) {
                Some(Origin::ErasedNamespace) => continue,
                Some(Origin::Binding(id)) => Some(*id),
                Some(Origin::Declaration) => scopes.get_root_binding(name.into()),
                None => None,
            };
            let candidate = if entry.is_type {
                // Explicit type exports have no runtime origin. A type-only
                // import can, however, share its name with a local value.
                let Some(id) = original else { continue };
                let flags = scopes.symbol_flags(id);
                if !matches!(statement, Statement::ImportDeclaration(_))
                    || !flags.is_type_import()
                    || !flags.is_value()
                {
                    continue;
                }
                local(id, None)
            } else if entry.module_request.is_some() {
                let alias = original.and_then(|id| stable.get(&id).map(|value| (id, value.span)));
                self.forward(entry, statement, alias).map(Candidate::Other)
            } else if let Some(binding) = entry.local_name.name() {
                let id = scopes.get_root_binding(binding.as_str().into());
                if id.is_some_and(|id| type_only(scopes.symbol_flags(id))) {
                    continue;
                }
                let capture = entry
                    .local_name
                    .is_default()
                    .then_some(entry.statement_span.start);
                id.and_then(|id| local(id, capture))
            } else if let Statement::ExportDefaultDeclaration(default) = statement {
                let decl = &default.declaration;
                let node = match decl.as_expression() {
                    Some(expr) => expr.get_inner_expression().node_id(),
                    None => decl.node_id(),
                };
                owners.get(&node).cloned().map(Candidate::Local)
            } else {
                None
            };
            exports.insert(
                name,
                candidate.unwrap_or(Candidate::Other(OtherExport::Opaque)),
            );
        }
        exports
    }

    fn forward(
        &self,
        entry: &ExportEntry<'_>,
        statement: &Statement<'_>,
        alias: Option<(SymbolId, Span)>,
    ) -> Option<OtherExport> {
        let ExportImportName::Name(imported) = &entry.import_name else {
            return None;
        };
        let specifier = entry.module_request.as_ref()?.name.as_str();
        let imported_name = imported.name.as_str();
        match statement {
            Statement::ExportFromDeclaration(from) if from.with_clause.is_none() => {}
            Statement::ImportDeclaration(import)
                if import.with_clause.is_none() && import.phase.is_none() =>
            {
                let (id, declaration) = alias?;
                let binding = self.imports.get(&id)?;
                if !import.span.contains_inclusive(declaration)
                    || binding.specifier != specifier
                    || binding.imported_name.as_deref() != Some(imported_name)
                {
                    return None;
                }
            }
            _ => return None,
        }
        Some(OtherExport::Forward {
            specifier: specifier.to_owned(),
            imported_name: imported_name.to_owned(),
        })
    }

    pub fn resolve(&self, scopes: &Scoping, expr: &Expression<'_>) -> (String, Option<Callee>) {
        self.resolve_path(scopes, expr, false)
    }

    pub fn import_eligibility(
        &self,
        semantic: &Semantic<'_>,
        site: AstKind<'_>,
        resolved: Option<&Callee>,
    ) -> ImportEligibility {
        use ImportEligibility::*;
        let (AstKind::CallExpression(call), Some(Callee::Import { member_path, .. })) =
            (site, resolved)
        else {
            return NoResolvedImport;
        };
        // A method or a spread can still match a policy. Check its actual
        // local root before recording any graph-only restriction.
        let mut base = call.callee.get_inner_expression();
        while let Expression::StaticMemberExpression(member) = base {
            base = member.object.get_inner_expression();
        }
        let ident = match base {
            Expression::Identifier(ident) => ident,
            Expression::ComputedMemberExpression(_) => return Computed,
            _ => return UnprovenBinding,
        };
        let stable = ident
            .reference_id
            .get()
            .and_then(|r| semantic.scoping().get_reference(r).symbol_id())
            .is_some_and(|id| self.eligible_imports.contains(&id));
        if !stable {
            return UnprovenBinding;
        }
        let origin =
            self.namespaces
                .eligibility(semantic.nodes(), call.node_id.get(), ident.name.as_str());
        if origin != Eligible {
            return origin;
        }
        if !member_path.is_empty() {
            Projection
        } else if call
            .arguments
            .iter()
            .any(|arg| matches!(arg, Argument::SpreadElement(_)))
        {
            Spread
        } else {
            Eligible
        }
    }

    /// Called only for unresolved sites. Ignore optional links while
    /// checking the import identity, but still reject dynamic keys.
    pub fn optional_import(&self, scopes: &Scoping, expr: &Expression<'_>) -> Option<Callee> {
        self.resolve_path(scopes, expr, true)
            .1
            .filter(|c| matches!(c, Callee::Import { .. }))
    }

    fn resolve_path(
        &self,
        scopes: &Scoping,
        expr: &Expression<'_>,
        discovery: bool,
    ) -> (String, Option<Callee>) {
        let mut base = expr.get_inner_expression();
        let mut members = Vec::new();
        loop {
            let member = if discovery {
                base.get_member_expr()
            } else {
                base.as_member_expression()
            };
            let (object, name) = match member {
                Some(MemberExpression::StaticMemberExpression(m)) if discovery || !m.optional => {
                    (&m.object, m.property.name.as_str())
                }
                Some(MemberExpression::ComputedMemberExpression(m)) if discovery || !m.optional => {
                    // Oxc supplies the cooked value only for a single static
                    // quasi. Do not try to evaluate even literal substitutions.
                    let key = match m.expression.get_inner_expression() {
                        Expression::StringLiteral(lit) => Some(lit.value),
                        Expression::TemplateLiteral(template) => template.single_quasi(),
                        _ => None,
                    };
                    let Some(name) = key.and_then(|value| value.as_str()) else {
                        return ("<dynamic>".into(), None);
                    };
                    (&m.object, name)
                }
                _ => break,
            };
            members.push(name);
            base = object.get_inner_expression();
        }
        let Expression::Identifier(ident) = base else {
            return ("<dynamic>".into(), None);
        };
        let hint = members.first().copied().unwrap_or(ident.name.as_str());
        let Some(id) = ident
            .reference_id
            .get()
            .and_then(|r| scopes.get_reference(r).symbol_id())
        else {
            return (hint.to_owned(), None);
        };
        if scopes.symbol_is_mutated(id) {
            return (hint.to_owned(), None);
        }
        if let Some(import) = self.imports.get(&id) {
            let Some(name) = import.imported_name.as_deref().or_else(|| members.pop()) else {
                return (hint.to_owned(), None);
            };
            let hint = members.first().copied().unwrap_or(name);
            let callee = Callee::Import {
                specifier: import.specifier.clone(),
                imported_name: name.to_owned(),
                member_path: members.into_iter().rev().map(Field::new).collect(),
            };
            return (hint.to_owned(), Some(callee));
        }
        let local = if members.is_empty() {
            self.locals.get(&id).cloned().map(Callee::Local)
        } else {
            None
        };
        (hint.to_owned(), local)
    }
}

/// The methods of the built-in containers. A name that is not here, such as `query`,
/// is no method of the container, so something else must have put it there.
fn builtin_method(class: &str, method: &str) -> bool {
    let methods: &[&str] = match class {
        "FormData" => &[
            "append", "delete", "entries", "forEach", "get", "getAll", "has", "keys", "set",
            "values",
        ],
        "Headers" => &[
            "append",
            "delete",
            "entries",
            "forEach",
            "get",
            "getSetCookie",
            "has",
            "keys",
            "set",
            "values",
        ],
        "Map" => &[
            "clear", "delete", "entries", "forEach", "get", "has", "keys", "set", "values",
        ],
        "Set" => &[
            "add",
            "clear",
            "delete",
            "difference",
            "entries",
            "forEach",
            "has",
            "intersection",
            "isDisjointFrom",
            "isSubsetOf",
            "isSupersetOf",
            "keys",
            "symmetricDifference",
            "union",
            "values",
        ],
        "URL" => &["toJSON", "toString"],
        "URLSearchParams" => &[
            "append", "delete", "entries", "forEach", "get", "getAll", "has", "keys", "set",
            "sort", "toString", "values",
        ],
        "WeakMap" => &["delete", "get", "has", "set"],
        "WeakSet" => &["add", "delete", "has"],
        _ => return false,
    };
    methods.contains(&method)
}

/// What the file may change behind a resolved name. It only decides which calls are
/// listed as possible sinks. No resolved callee and no verdict depends on it.
pub(super) struct Discovery {
    /// Modules of which the file writes a member through some import.
    written: BTreeSet<String>,
    direct_eval: bool,
}

impl Discovery {
    pub fn new(bindings: &Bindings, semantic: &Semantic<'_>, direct_eval: bool) -> Self {
        let written = bindings
            .imports
            .iter()
            .filter(|(id, _)| member_written(semantic.scoping(), **id))
            .map(|(_, import)| import.specifier.clone())
            .collect();
        Self {
            written,
            direct_eval,
        }
    }

    /// Whether the resolved target of this callee may be another object at runtime.
    pub fn unproven(
        &self,
        bindings: &Bindings,
        semantic: &Semantic<'_>,
        call: NodeId,
        callee: &Expression<'_>,
        target: &Callee,
    ) -> bool {
        if self.direct_eval {
            return true;
        }
        let mut base = callee.get_inner_expression();
        while let Some(member) = base.get_member_expr() {
            base = member.object().get_inner_expression();
        }
        let Expression::Identifier(ident) = base else {
            return true;
        };
        let scopes = semantic.scoping();
        let Some(id) = symbol(scopes, ident) else {
            return true;
        };
        match target {
            // A second `var` or function of the same name can hold the sink.
            Callee::Local(_) => stable_value(scopes, id, false).is_none(),
            Callee::Import { specifier, .. } => {
                use ImportEligibility::{EnumShadow, NamespaceShadow};
                let name = ident.name.as_str();
                self.written.contains(specifier)
                    || !bindings.eligible_imports.contains(&id)
                    || matches!(
                        bindings
                            .namespaces
                            .eligibility(semantic.nodes(), call, name),
                        EnumShadow | NamespaceShadow
                    )
            }
            Callee::Opaque { .. } | Callee::Dynamic(_) => true,
        }
    }

    /// Whether the callee is a method of a built-in container, called directly on a
    /// `const x = new C()` that the file does not patch. A class of the file never
    /// counts: its constructor can return another object, and its fields can hold a
    /// method of that object.
    pub fn builtin_receiver(&self, semantic: &Semantic<'_>, callee: &Expression<'_>) -> bool {
        let scopes = semantic.scoping();
        let Some(MemberExpression::StaticMemberExpression(member)) =
            callee.get_inner_expression().get_member_expr()
        else {
            return false;
        };
        let Expression::Identifier(receiver) = member.object.get_inner_expression() else {
            return false;
        };
        let Some(id) = symbol(scopes, receiver) else {
            return false;
        };
        let nodes = semantic.nodes();
        let declaration = scopes.symbol_declaration(id);
        let AstKind::VariableDeclarator(var) = nodes.kind(declaration) else {
            return false;
        };
        let AstKind::VariableDeclaration(list) = nodes.parent_kind(declaration) else {
            return false;
        };
        let direct = var
            .id
            .get_binding_identifier()
            .is_some_and(|b| b.symbol_id.get() == Some(id));
        let Some(Expression::NewExpression(new)) =
            var.init.as_ref().map(|e| e.get_inner_expression())
        else {
            return false;
        };
        let Expression::Identifier(class) = new.callee.get_inner_expression() else {
            return false;
        };
        let class = class.name.as_str();
        // `Map = Store` and `Map.prototype.get = query` replace the global itself.
        let patched = scopes
            .root_unresolved_references()
            .get(class)
            .is_some_and(|ids| {
                ids.iter().any(|&r| {
                    let flags = scopes.get_reference(r).flags();
                    flags.is_write() || flags.is_member_write_target()
                })
            });
        !self.direct_eval
            && direct
            && list.kind.is_const()
            && builtin_method(class, member.property.name.as_str())
            && !member_written(scopes, id)
            && !patched
            && scopes.symbol_names().all(|name| name != class)
    }
}

fn symbol(scopes: &Scoping, ident: &IdentifierReference<'_>) -> Option<SymbolId> {
    scopes.get_reference(ident.reference_id.get()?).symbol_id()
}

/// Whether the file writes or deletes a member of this name, at any depth.
fn member_written(scopes: &Scoping, id: SymbolId) -> bool {
    scopes
        .get_resolved_references(id)
        .any(|r| r.flags().is_member_write_target())
}

#[cfg(test)]
mod tests {
    use super::super::test_index;
    use super::*;

    #[test]
    fn export_names_follow_the_root_function_binding_only() {
        for public in ["run", "alt"] {
            let s = test_index(&format!(
                "function f(){{function f(){{}}}} export {{f as {public}}}"
            ));
            assert_eq!(s.exports.len(), 1);
            assert_eq!(s.exports[public], s.functions[1].key);
        }
        for source in [
            "export default () => 1",
            "export default function(){}",
            "function f(){} export default f",
            "export default function f(){}",
        ] {
            let s = test_index(source);
            assert_eq!(s.exports["default"], s.functions[1].key);
        }
        let direct = test_index("export function run(){}");
        assert_eq!(direct.exports["run"], direct.functions[1].key);
        for source in [
            "       function run(){}",
            "function run(){} export type {run}",
            "function run(){} export {type run}",
            "function run(){} export {run} from './other'",
            "import {run} from './other'; export {run}",
            "export let run = () => {}; run = () => {}",
            "var run = () => {}; var run = () => {}; export {run}",
        ] {
            assert!(test_index(source).exports.is_empty(), "{source}");
        }
    }

    #[test]
    fn local_shadows_import_even_before_declaration() {
        let index = test_index(
            r#"
            import { requireAdmin } from "./auth";
            function outer() { requireAdmin(); function requireAdmin() {} }
            requireAdmin();
            function parameter(requireAdmin: any) {requireAdmin()}
        "#,
        );
        assert_eq!(
            index.calls[0].resolved,
            Some(Callee::Local(index.functions[2].key.clone()))
        );
        assert!(matches!(
            index.calls[1].resolved,
            Some(Callee::Import { .. })
        ));
        assert_eq!(index.calls[2].resolved, None);
    }

    #[test]
    fn type_only_imports_have_no_runtime_binding() {
        let index = test_index(
            r#"import type {requireAdmin} from "./auth";
            import {type other, real} from "./auth"; requireAdmin(); other(); real();"#,
        );
        assert_eq!(index.imports.keys().collect::<Vec<_>>(), ["real"]);
        assert_eq!(index.calls[0].resolved, None);
        assert_eq!(index.calls[1].resolved, None);
        assert!(matches!(
            index.calls[2].resolved,
            Some(Callee::Import { .. })
        ));
    }

    #[test]
    fn alias_namespace_default_and_dynamic() {
        let index = test_index(
            r#"import d, {requireAdmin as check} from "p";
            import * as ns from "p"; check(); ns.requireAdmin(); d.db.query(); ns[x](); check?.();"#,
        );
        for call in &index.calls[..2] {
            assert_eq!(
                call.resolved,
                Some(Callee::Import {
                    specifier: "p".into(),
                    imported_name: "requireAdmin".into(),
                    member_path: vec![]
                })
            );
            assert_eq!(call.site.callee_hint(), "requireAdmin");
        }
        assert_eq!(
            index.calls[2].resolved,
            Some(Callee::Import {
                specifier: "p".into(),
                imported_name: "default".into(),
                member_path: vec![Field::new("db"), Field::new("query")]
            })
        );
        assert_eq!(index.calls[3].resolved, None);
        assert_eq!(index.calls[4].resolved, None);
    }
    #[test]
    fn string_members_and_dot_members_share_import_identity() {
        for (dot, literal, name, path) in [
            ("ns.guard", r#"ns["guard"]"#, "guard", vec![]),
            (
                "ns.db.ops.guard",
                "ns['db'].ops['guard']",
                "db",
                vec!["ops", "guard"],
            ),
            (
                "d.ops.guard",
                "d['ops'].guard",
                "default",
                vec!["ops", "guard"],
            ),
            (
                "alias.ops.guard",
                r#"alias.ops['gu\u0061rd' as const]"#,
                "db",
                vec!["ops", "guard"],
            ),
        ] {
            let index = test_index(&format!(
                "import * as ns from 'p'; import d, {{db as alias}} from 'p'; {dot}(); {literal}();"
            ));
            assert_eq!(index.calls.len(), 2);
            let expected = Callee::Import {
                specifier: "p".into(),
                imported_name: name.into(),
                member_path: path.into_iter().map(Field::new).collect(),
            };
            for (ordinal, c) in index.calls.iter().enumerate() {
                assert_eq!(c.resolved.as_ref(), Some(&expected));
                assert_eq!(c.site.callee_hint(), "guard");
                assert_eq!(c.site.ordinal(), ordinal as u32);
            }
        }
    }

    #[test]
    fn cooked_template_keys_match_dot_and_string_members() {
        for (dot, literal, template) in [
            ("ns.guard", "ns['guard']", "ns[`guard`]"),
            (
                "ns.db.ops.guard",
                "ns['db'].ops.guard",
                r"ns[`db`]['ops'][`gu\u0061rd`]",
            ),
            ("d.ops.guard", "d.ops['guard']", r"d[`o\x70s`].guard"),
            (
                "alias.ops.guard",
                "alias['ops'].guard",
                "alias.ops[(`guard` as const)]",
            ),
        ] {
            let index = test_index(&format!(
                "import * as ns from 'p'; import d, {{db as alias}} from 'p'; {dot}(); {literal}(); {template}();"
            ));
            assert_eq!(index.calls.len(), 3);
            let expected = &index.calls[0].resolved;
            assert!(matches!(expected, Some(Callee::Import { .. })));
            for (ordinal, call) in index.calls.iter().enumerate() {
                assert_eq!(&call.resolved, expected);
                assert_eq!(call.site.callee_hint(), "guard");
                assert_eq!(call.site.ordinal(), ordinal as u32);
            }
        }
    }

    #[test]
    fn template_members_do_not_bypass_dynamic_or_lexical_checks() {
        let index = test_index(
            r#"import * as ns from "p";
            ns[`gu${"ard"}`](); ns[`${key}`].guard();
            ns?.[`guard`](); ns[`guard`]?.(); ns[`db`]?.guard();
            function f(ns: any) { ns[`guard`](); ns[`db`].guard(); }
        "#,
        );
        assert_eq!(index.calls.len(), 7);
        assert!(index.calls.iter().all(|call| call.resolved.is_none()));
    }

    #[test]
    fn optional_dynamic_and_shadowed_members_stay_unresolved() {
        let index = test_index(
            "import * as ns from 'p'; ns?.['guard'](); ns['guard']?.(); ns[key](); ns['g'+'uard'](); ns[key].guard(); function f(ns:any){ns.guard(); ns['guard']()}",
        );
        assert_eq!(index.calls.len(), 7);
        assert!(index.calls.iter().all(|c| c.resolved.is_none()));
        for (i, call) in index.calls.iter().enumerate() {
            assert_eq!(call.optional_import.is_some(), i < 2);
        }
    }

    /// The facts for possible sinks. `resolved` stays as it is in every row.
    #[test]
    fn a_target_that_the_file_can_replace_is_unproven() {
        let last = |source: &str| {
            let calls = test_index(source).calls;
            let call = calls.last().unwrap();
            assert!(call.resolved.is_some(), "{source}");
            call.unproven_target
        };
        let import = "import {app, other} from './app'; import * as ns from './app';";
        for write in [
            "app.query = q;",
            "app.db = q;",
            "app.db.query = q;",
            "(app as any).query = q;",
            "(app.db as any).query = q;",
            "app!.query = q;",
            "app['query'] = q;",
            "app[key] = q;",
            "app.query ||= q;",
            "[app.query] = [q];",
            "({q: app.query} = {q});",
            "for (app.query of [q]) {}",
            "delete app.query;",
            "other.query = q;",
            "ns.app.query = q;",
            "function later() { app.query = q; }",
            "eval('app.query = q');",
        ] {
            assert!(last(&format!("{import} {write} app.query();")), "{write}");
        }
        for read in [
            "",
            "q = app.query;",
            "q[app.id] = 1;",
            "elsewhere.query = q;",
        ] {
            assert!(!last(&format!("{import} {read} app.query();")), "{read}");
        }
        assert!(!last("function query() {} query();"));
        assert!(!last("const query = () => 1; query();"));
        assert!(last("function query() {} var query = q; query();"));
        assert!(last("function query() {} function query() {} query();"));
    }

    #[test]
    fn only_an_unpatched_builtin_is_a_builtin_receiver() {
        let last = |source: &str| test_index(source).calls.last().unwrap().builtin_receiver;
        for source in [
            "const m = new Map(); m.get(1);",
            "const m = new Map<string, number>(); m?.delete(1);",
            "const s = new URLSearchParams(q); function f() { s.get('a'); }",
        ] {
            assert!(last(source), "{source}");
        }
        for source in [
            "const m = new Map(); m.query(1);",
            "let m = new Map(); m.get(1);",
            "const m = new Map(); m.get = q; m.get(1);",
            "const m = new Map(); (m as any).get = q; m.get(1);",
            "const m = Object.assign(new Map(), q); m.get(1);",
            "const {m} = new Map(); m.get(1);",
            "const m = new Store(); m.get(1);",
            "class Map {} const m = new Map(); m.get(1);",
            "import {Map} from './map'; const m = new Map(); m.get(1);",
            "const m = new Map(); m.get(1); function f(Map) {} m.get(1);",
            "Map.prototype.get = q; const m = new Map(); m.get(1);",
            "Map = q; const m = new Map(); m.get(1);",
            "eval(q); const m = new Map(); m.get(1);",
            "function f(m: Map<string, number>) { m.get(1); }",
        ] {
            assert!(!last(source), "{source}");
        }
        // Calls are indexed from the outside in: a value of the Map is no Map.
        let calls = test_index("const m = new Map(); m.get('a').get(1);").calls;
        let methods: Vec<_> = calls.iter().filter(|c| !c.construction).collect();
        assert!(!methods[0].builtin_receiver, "the outer call");
        assert!(methods[1].builtin_receiver, "the inner call");
        assert_eq!(methods.len(), 2);
    }
}
