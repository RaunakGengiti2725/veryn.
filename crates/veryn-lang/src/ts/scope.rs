use crate::symbols::Import;
use oxc_ast::ast::{Expression, MemberExpression};
use oxc_semantic::{Scoping, SymbolFlags, SymbolId};
use oxc_syntax::module_record::{ExportExportName, ImportImportName, ModuleRecord};
use std::collections::BTreeMap;
use veryn_core::{
    id::SemanticKey,
    ir::{Callee, Field},
};

#[derive(Default)]
pub(super) struct Bindings {
    pub locals: BTreeMap<SymbolId, SemanticKey>,
    imports: BTreeMap<SymbolId, Import>,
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

    /// Resolve only local runtime entries. In particular an alias is the public
    /// name of a symbol, not necessarily the name of any function in this file.
    pub fn exports(
        &self,
        scopes: &Scoping,
        record: &ModuleRecord<'_>,
        default_function: Option<&SemanticKey>,
    ) -> BTreeMap<String, SemanticKey> {
        let mut exports = BTreeMap::new();
        for entry in &record.local_export_entries {
            if entry.is_type || entry.module_request.is_some() {
                continue;
            }
            let exported = match &entry.export_name {
                ExportExportName::Name(n) => n.name.as_str(),
                ExportExportName::Default(_) => "default",
                ExportExportName::Null => continue,
            };
            let key = if let Some(name) = entry.local_name.name() {
                let Some(id) = scopes.get_root_binding(name.as_str().into()) else {
                    continue;
                };
                if scopes.symbol_is_mutated(id) || !scopes.symbol_redeclarations(id).is_empty() {
                    continue;
                }
                self.locals.get(&id)
            } else if entry.export_name.is_default() {
                // An anonymous default function has no local SymbolId.
                default_function
            } else {
                None
            };
            if let Some(key) = key {
                exports.insert(exported.to_owned(), key.clone());
            }
        }
        exports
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
