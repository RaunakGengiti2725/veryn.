use crate::symbols::{Import, OtherExport};
use oxc_ast::{
    AstKind,
    ast::{
        BindingPattern, ClassElement, Declaration, ExportDefaultDeclarationKind, Expression,
        MemberExpression, ModuleExportName, ObjectPropertyKind, Statement,
    },
};
use oxc_semantic::{AstNodes, NodeId, Scoping, Semantic, SymbolFlags, SymbolId};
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

fn erased_namespaces(scopes: &Scoping) -> BTreeSet<NodeId> {
    let mut erased = BTreeSet::new();
    for id in scopes.iter_bindings_in(scopes.root_scope_id()) {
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
    pub fn imports(
        &mut self,
        scopes: &Scoping,
        record: &ModuleRecord<'_>,
    ) -> BTreeMap<String, Import> {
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
        let erased = erased_namespaces(scopes);
        let module_eval = has_direct_eval
            && semantic
                .nodes()
                .program()
                .body
                .iter()
                .any(|statement| !inert_statement(statement, &erased));
        let stable = scopes
            .iter_bindings_in(scopes.root_scope_id())
            .filter_map(|id| stable_value(scopes, id, module_eval).map(|decl| (id, decl)))
            .collect::<BTreeMap<_, _>>();
        let mut exports = Exports::default();
        let ExportSyntax {
            statements,
            origins,
        } = ExportSyntax::collect(semantic, &mut exports, &erased);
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
}
