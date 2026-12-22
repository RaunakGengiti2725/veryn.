use super::scope::{Bindings, Discovery};
use crate::{
    frontend::Outcome,
    symbols::{Call, Function, Symbols},
};
use oxc_ast::{
    AstKind,
    ast::{Expression, MethodDefinitionKind, ObjectMethodKind, PropertyKey},
};
use oxc_semantic::{AstNodes, NodeId, Semantic, SymbolId};
use oxc_span::GetSpan;
use oxc_syntax::module_record::ModuleRecord;
use std::collections::BTreeMap;
use veryn_core::{
    evidence::UnknownCause,
    id::{RepoPath, SemanticKey, SiteKey, SiteKind},
};

fn property(key: &PropertyKey<'_>) -> String {
    if let PropertyKey::PrivateIdentifier(private) = key {
        return format!("#{}", private.name.as_str());
    }
    let Some(name) = key
        .static_name()
        .and_then(|n| n.as_str().map(str::to_owned))
    else {
        return "<computed>".into();
    };
    // Quote public strings that would otherwise impersonate a private member,
    // an internal marker, a quoted string, or a multi-component owner path.
    // Even a single colon can merge with the separator on either side.
    if name.starts_with(['#', '<', '"']) || name.contains(':') {
        format!("{name:?}")
    } else {
        name
    }
}

fn parent(nodes: &AstNodes<'_>, id: NodeId) -> NodeId {
    nodes
        .ancestor_ids(id)
        .find(|&p| {
            !matches!(
                nodes.kind(p),
                AstKind::ParenthesizedExpression(_)
                    | AstKind::TSAsExpression(_)
                    | AstKind::TSSatisfiesExpression(_)
                    | AstKind::TSTypeAssertion(_)
                    | AstKind::TSNonNullExpression(_)
            )
        })
        .unwrap_or(id)
}

fn binding(nodes: &AstNodes<'_>, id: NodeId) -> Option<(String, Option<SymbolId>)> {
    match nodes.kind(parent(nodes, id)) {
        AstKind::VariableDeclarator(var) => var
            .id
            .get_binding_identifier()
            .map(|b| (b.name.as_str().to_owned(), b.symbol_id.get())),
        AstKind::ExportDefaultDeclaration(_) => Some(("default".into(), None)),
        _ => None,
    }
}

// Follow only direct property values and initializers. A callback inside a
// call argument is still anonymous, even if the call initializes a field.
fn name(nodes: &AstNodes<'_>, id: NodeId) -> String {
    let mut parts = Vec::new();
    let mut current = id;
    loop {
        let p = parent(nodes, current);
        let kind = nodes.kind(current);
        let own = match kind {
            AstKind::Function(f) => f.id.as_ref().map(|b| b.name.as_str()),
            AstKind::Class(c) => c.id.as_ref().map(|b| b.name.as_str()),
            _ => None,
        };
        let (component, class_member) = match nodes.kind(p) {
            AstKind::MethodDefinition(m) if m.value.node_id.get() == current => {
                let modifier = match m.kind {
                    MethodDefinitionKind::Get => "<get>",
                    MethodDefinitionKind::Set => "<set>",
                    _ => "",
                };
                let prefix = if m.r#static { "<static>" } else { "" };
                (format!("{prefix}{modifier}{}", property(&m.key)), true)
            }
            AstKind::PropertyDefinition(m)
                if m.value
                    .as_ref()
                    .is_some_and(|v| v.get_inner_expression().span() == kind.span()) =>
            {
                let prefix = if m.r#static { "<static>" } else { "" };
                (format!("{prefix}{}", property(&m.key)), true)
            }
            AstKind::ObjectMethodProperty(m) if m.value.node_id.get() == current => {
                let modifier = match m.kind {
                    ObjectMethodKind::Get => "<get>",
                    ObjectMethodKind::Set => "<set>",
                    _ => "",
                };
                (format!("{modifier}{}", property(&m.key)), false)
            }
            AstKind::ObjectProperty(m) if m.value.get_inner_expression().span() == kind.span() => {
                (property(&m.key), false)
            }
            _ => {
                let root = match nodes.kind(p) {
                    AstKind::ExportDefaultDeclaration(_) => own.unwrap_or("default").into(),
                    _ => binding(nodes, current)
                        .map(|b| b.0)
                        .unwrap_or_else(|| own.unwrap_or("<anon>").into()),
                };
                parts.push(root);
                break;
            }
        };
        parts.push(component);
        // Object properties are direct children of the object. Class members
        // have an intervening ClassBody.
        current = nodes.parent_id(p);
        if class_member {
            current = nodes.parent_id(current);
        }
    }
    // The enclosing function key already carries its own namespace prefix.
    for ancestor in nodes.ancestor_kinds(id) {
        match ancestor {
            AstKind::Function(_) | AstKind::ArrowFunctionExpression(_) => break,
            AstKind::TSNamespaceDeclaration(ns) => parts.push(ns.id.name.as_str().to_owned()),
            _ => {}
        }
    }
    parts.reverse();
    parts.join("::")
}

/// The last name of a callee, also behind `?.`, a cast or a string in brackets.
fn callee_name(call: AstKind<'_>) -> Option<String> {
    let callee = match call {
        AstKind::CallExpression(c) => &c.callee,
        AstKind::NewExpression(n) => &n.callee,
        _ => return None,
    };
    if let Expression::Identifier(ident) = callee.get_inner_expression() {
        return Some(ident.name.as_str().to_owned());
    }
    let name = callee.get_member_expr()?.static_property_name()?;
    name.as_str().map(str::to_owned)
}

pub(super) fn collect(
    path: &RepoPath,
    offset: u32,
    semantic: &Semantic<'_>,
    record: &ModuleRecord<'_>,
    bindings: &mut Bindings,
) -> Outcome {
    let nodes = semantic.nodes();
    let imports = bindings.imports(semantic, record);
    let mut functions = Vec::new();
    let mut owners = BTreeMap::new();
    let mut counts = BTreeMap::new();
    let mut calls = Vec::new();
    let mut has_direct_eval = false;
    // Oxc visits parents before children. Resolve calls only after collecting all
    // declarations, including hoisted functions occurring later in the file.
    for (id, node) in nodes.iter_enumerated() {
        bindings.record_loader_effect(semantic.scoping(), node.kind());
        let enclosing = nodes.ancestor_ids(id).find_map(|p| owners.get(&p));
        let symbol = match node.kind() {
            AstKind::Program(_) => "<module>".into(),
            AstKind::TSNamespaceDeclaration(ns) => {
                bindings.record_namespace(semantic, ns);
                continue;
            }
            AstKind::TSImportEqualsDeclaration(decl) => {
                bindings.record_alias(semantic.scoping(), decl);
                continue;
            }
            AstKind::TSEnumDeclaration(decl) => {
                bindings.record_enum(decl);
                continue;
            }
            AstKind::Function(f) if f.body.is_none() || f.declare => continue,
            AstKind::Function(_) | AstKind::ArrowFunctionExpression(_) => {
                let local = name(nodes, id);
                match enclosing.map(SemanticKey::qualified_symbol) {
                    None | Some("<module>") => local,
                    Some(outer) => format!("{outer}::{local}"),
                }
            }
            AstKind::CallExpression(_) | AstKind::NewExpression(_) => {
                if let Some(owner) = enclosing {
                    // A nested body may run during module initialization.
                    // Record direct eval without inspecting its arguments.
                    if let AstKind::CallExpression(call) = node.kind()
                        && !call.optional
                        && let Expression::Identifier(ident) = call.callee.get_inner_expression()
                        && ident.name.as_str() == "eval"
                        && ident
                            .reference_id
                            .get()
                            .and_then(|r| semantic.scoping().get_reference(r).symbol_id())
                            .is_none()
                    {
                        has_direct_eval = true;
                    }
                    calls.push((node.kind(), owner.clone()));
                }
                continue;
            }
            _ => continue,
        };
        let ordinal = counts.entry(symbol.clone()).or_insert(0);
        let key = SemanticKey::new(path.clone(), symbol, *ordinal)
            .map_err(|_| UnknownCause::UnsupportedConstruct)?;
        *ordinal += 1;
        if let AstKind::Function(f) = node.kind()
            && let Some(id) = f.id.as_ref().and_then(|b| b.symbol_id.get())
        {
            bindings.locals.insert(id, key.clone());
        }
        if let Some((_, Some(symbol))) = binding(nodes, id) {
            bindings.locals.insert(symbol, key.clone());
        }
        owners.insert(id, key.clone());
        functions.push(Function {
            start: node.kind().span().start + offset,
            key,
        });
    }
    bindings.link_namespaces(semantic);
    let exports = bindings.exports(semantic, record, &owners, has_direct_eval);
    let mut symbols = Symbols {
        exports: exports.locals,
        other_exports: exports.other,
        export_star: exports.star,
        functions,
        imports,
        calls: Vec::new(),
    };
    let discovery = Discovery::new(bindings, semantic, has_direct_eval);
    for (call, owner) in calls {
        let (hint, resolved) = match call {
            AstKind::NewExpression(new) => {
                let (hint, _) = bindings.resolve(semantic.scoping(), &new.callee);
                (format!("new {hint}"), None)
            }
            AstKind::CallExpression(c) if !c.optional => {
                bindings.resolve(semantic.scoping(), &c.callee)
            }
            _ => ("<dynamic>".into(), None),
        };
        let optional_import = match call {
            AstKind::CallExpression(c) if resolved.is_none() => {
                bindings.optional_import(semantic.scoping(), &c.callee)
            }
            _ => None,
        };
        let (builtin_receiver, unproven_target) = match call {
            AstKind::CallExpression(c) => {
                let target = resolved.as_ref().or(optional_import.as_ref());
                (
                    discovery.builtin_receiver(semantic, &c.callee),
                    target.is_some_and(|t| {
                        discovery.unproven(bindings, semantic, c.node_id.get(), &c.callee, t)
                    }),
                )
            }
            _ => (false, false),
        };
        symbols.calls.push(Call {
            name: callee_name(call),
            optional_import,
            builtin_receiver,
            unproven_target,
            import_eligibility: bindings.import_eligibility(semantic, call, resolved.as_ref()),
            start: call.span().start + offset,
            construction: matches!(call, AstKind::NewExpression(_)),
            site: SiteKey::new(owner, SiteKind::Call, hint, 0),
            resolved,
        });
    }
    symbols.classify(|_| SiteKind::Call);
    Ok(symbols)
}

#[cfg(test)]
mod tests {
    use super::super::test_index;
    use super::*;

    #[test]
    fn key_table() {
        let index = test_index(
            r#"
            declare function ignored(): void;
            type Callback = () => void;
            interface I { f(): number; }
            export function named() {}
            const arrow = () => 1, expr = function () {};
            class C {
                constructor() {}
                run() {}
                static run() {}
                get x() { return 1; }
                set x(v: number) {}
            }
            const api = { m() {} };
            function outer() {function inner() {} use(() => 1, function () {}); }
            function overload(v: number): void;
            function overload(v: string): void;
            function overload(v: unknown) {}
            export default function () {}
        "#,
        );
        let table: String = index
            .functions
            .iter()
            .map(|f| format!("{}#{}\n", f.key.qualified_symbol(), f.key.disambiguator()))
            .collect();
        assert_eq!(table, include_str!("../../tests/keys.txt"));
        for (source, name) in [
            ("export default function f() {}", "f"),
            ("export default () => 1", "default"),
        ] {
            assert_eq!(test_index(source).functions[1].key.qualified_symbol(), name);
        }
    }

    #[test]
    fn named_churn_zero_anonymous_shift_by_one() {
        let base = "function f(){function g(){} use(()=>1,()=>2)} const h=()=>0;";
        let before = test_index(base);
        let after = test_index(&format!(
            "function extra(){{}} use(()=>3); {}",
            base.replace("use(", "use(()=>0,")
        ));
        for f in &before.functions {
            if !f.key.qualified_symbol().contains("<anon>") {
                assert!(after.functions.iter().any(|g| g.key == f.key));
            }
        }
        let ordinals = |s: &Symbols| {
            s.functions
                .iter()
                .filter(|f| f.key.qualified_symbol() == "f::<anon>")
                .map(|f| f.key.disambiguator())
                .collect::<Vec<_>>()
        };
        assert_eq!(ordinals(&before), [0, 1]);
        assert_eq!(ordinals(&after), [0, 1, 2]);
        let unrelated = test_index(&format!("use(()=>4); {base}"));
        for f in &before.functions {
            assert!(unrelated.functions.iter().any(|g| g.key == f.key));
        }
    }

    #[test]
    fn independent_site_counters() {
        let mut index = test_index("function f(){a(); b(); a(); a(); a(); a()} function g(){a()}");
        let ordinals = |s: &Symbols| s.calls.iter().map(|c| c.site.ordinal()).collect::<Vec<_>>();
        assert_eq!(ordinals(&index), [0, 0, 1, 2, 3, 4, 0]);
        let mut kinds = [
            SiteKind::Guard,
            SiteKind::Guard,
            SiteKind::Sink,
            SiteKind::Loader,
            SiteKind::Guard,
            SiteKind::Sink,
            SiteKind::Guard,
        ]
        .into_iter();
        index.classify(|_| kinds.next().unwrap());
        assert_eq!(ordinals(&index), [0, 0, 0, 0, 1, 1, 0]);
        assert_eq!(index.calls[6].site.function().qualified_symbol(), "g");
    }
    fn stable_site(before: &str, after: &str, expected: &str) {
        let original = test_index(before);
        let edited = test_index(after);
        let site = &original.calls.last().unwrap().site;
        assert_eq!(site.function().qualified_symbol(), expected);
        assert_eq!(&edited.calls.last().unwrap().site, site);
        for index in [original, edited] {
            let mut keys = std::collections::BTreeSet::new();
            for f in index.functions {
                assert!(keys.insert(f.key.clone()));
                assert_eq!(
                    f.key.disambiguator(),
                    0,
                    "unexpected collision: {:?}",
                    f.key
                );
            }
        }
    }

    #[test]
    fn punctuation_cannot_move_a_named_site_in_either_insertion_order() {
        stable_site(
            r#"const api={x:{":run"(){save()}}}"#,
            r#"const api={"x:":{run(){other()}},x:{":run"(){save()}}}"#,
            r#"api::x::":run""#,
        );
        stable_site(
            r#"const api={"x:":{run(){save()}}}"#,
            r#"const api={x:{":run"(){other()}},"x:":{run(){save()}}}"#,
            r#"api::"x:"::run"#,
        );
        let index = test_index(
            r#"const api={
            x:{run(){}}, "x::run"(){}, "x:run"(){}, '"x:run"'(){},
            [key](){}, "<computed>"(){}, '"<computed>"'(){}
        }"#,
        );
        let names: std::collections::BTreeSet<_> = index
            .functions
            .iter()
            .map(|f| f.key.qualified_symbol())
            .collect();
        assert_eq!(names.len(), 8);
        assert!(names.contains("api::x::run"));
        assert!(names.contains("api::<computed>"));
        assert!(names.contains(r#"api::"<computed>""#));
    }

    #[test]
    fn private_methods_keep_names_and_modifiers() {
        let extra = r##"class C { #other(){} run(){} "#run"(){} [key](){} static get #x(){return 0} static set #x(v){} #run(){go()} }"##;
        stable_site("class C { #run(){go()} }", extra, "C::#run");
        let index = test_index(extra);
        assert_eq!(
            index
                .functions
                .iter()
                .map(|f| f.key.qualified_symbol())
                .collect::<Vec<_>>(),
            [
                "<module>",
                "C::#other",
                "C::run",
                "C::\"#run\"",
                "C::<computed>",
                "C::<static><get>#x",
                "C::<static><set>#x",
                "C::#run"
            ]
        );
    }

    #[test]
    fn static_owners_survive_unrelated_insertions() {
        for (source, prefix, expected) in [
            (
                "export function f(){save()}",
                "namespace Extra { export function f(){other()} }",
                "f",
            ),
            (
                "const a={x:{run(){save()}}};",
                "const b={y:{run(){other()}}};",
                "a::x::run",
            ),
            (
                "class A { run=()=>save(); }",
                "class B { other=()=>other(); }",
                "A::run",
            ),
            (
                "namespace A.B { export function f(){function inner(){save()}} }",
                "namespace B {export function f(){function inner(){other()}}}",
                "A::B::f::inner",
            ),
            (
                "function outer(){class C {static #run=()=>save()}}",
                "class C {static #run=()=>other()}",
                "outer::C::<static>#run",
            ),
            (
                "const a={x:({run:()=>save()} as any)};",
                "const a2={x:{run:()=>other()}};",
                "a::x::run",
            ),
        ] {
            stable_site(source, &format!("{prefix}\n{source}"), expected);
        }
    }

    #[test]
    fn constructors_are_opaque_and_keep_ordinary_counters() {
        let source = "\u{feff}// α\nimport {X} from 'p'; function f(){new X(); X(); new X(); X();} function g(X:any){new X(); X()}";
        let mut index = test_index(source);
        let calls = &index.calls;
        assert_eq!(
            calls
                .iter()
                .map(|c| (c.site.callee_hint(), c.site.ordinal()))
                .collect::<Vec<_>>(),
            [
                ("new X", 0),
                ("X", 0),
                ("new X", 1),
                ("X", 1),
                ("new X", 0),
                ("X", 0)
            ]
        );
        let starts = source
            .match_indices("X()")
            .map(|(start, _)| start as u32)
            .collect::<Vec<_>>();
        for (i, c) in calls.iter().enumerate() {
            assert_eq!(c.construction, i % 2 == 0);
            assert_eq!(c.start + if c.construction { 4 } else { 0 }, starts[i]);
            assert_eq!(c.resolved.is_some(), i == 1 || i == 3);
        }
        index.classify(|_| SiteKind::Guard);
        for c in index.calls {
            assert_eq!(
                c.site.kind(),
                if c.construction {
                    SiteKind::Call
                } else {
                    SiteKind::Guard
                }
            );
        }
    }
}
