use super::{FileEntry, Language, PROBES, PolicySource, Snapshot, path, paths};
use veryn_core::{evidence::UnknownCause, id::SemanticKey};
use veryn_lang::{
    resolve::{
        Failure,
        graph::{ExportFailure, ExportGraph},
    },
    symbols::OtherExport,
};

const MAIN: &str = "src/main.ts";

fn sources(files: &[(&str, &str)]) -> Snapshot {
    let files = files
        .iter()
        .copied()
        .chain([(MAIN, "")])
        .map(|(name, text)| {
            let language = if name.ends_with(".js") {
                Language::JavaScript
            } else {
                Language::TypeScript
            };
            (path(name), FileEntry::new(text, language))
        })
        .collect();
    Snapshot::new(
        files,
        Default::default(),
        Default::default(),
        PolicySource::new(path("policy.toml"), ""),
    )
}

fn key(module: &str, name: &str) -> SemanticKey {
    SemanticKey::new(path(module), name, 0).unwrap()
}

enum Expected {
    Local(&'static str),
    Forward(&'static str),
    Opaque,
    Missing,
}

// Check the owned symbol index as well as the graph. A bad local key would
// also leak to existing callers that do not follow forwarding edges.
fn check(source: &str, public: &str, expected: Expected) {
    let snapshot = sources(&[
        ("src/unit.ts", source),
        (
            "src/b.ts",
            "export function f(){} export function g(){} export default function(){}",
        ),
    ]);
    let graph = ExportGraph::new(&snapshot);
    let symbols = graph
        .index(&path("src/unit.ts"))
        .unwrap()
        .as_ref()
        .unwrap_or_else(|e| panic!("{source}: {e:?}"));
    let local = symbols.exports.get(public);
    let other = symbols.other_exports.get(public);
    let lookup = graph.resolve(&path(MAIN), "./unit", public, 1);
    let target = match expected {
        Expected::Local(name) => {
            let key = key("src/unit.ts", name);
            assert_eq!(local, Some(&key), "{source}");
            assert_eq!(other, None, "{source}");
            Ok(key)
        }
        Expected::Forward(name) => {
            assert_eq!(local, None, "{source}");
            assert_eq!(
                other,
                Some(&OtherExport::Forward {
                    specifier: "./b".into(),
                    imported_name: name.into()
                }),
                "{source}"
            );
            Ok(key("src/b.ts", name))
        }
        Expected::Opaque => {
            assert_eq!(local, None, "{source}");
            assert_eq!(other, Some(&OtherExport::Opaque), "{source}");
            Err(ExportFailure::Opaque)
        }
        Expected::Missing => {
            assert_eq!((local, other), (None, None), "{source}");
            Err(ExportFailure::MissingExport)
        }
    };
    assert_eq!(lookup.target, target, "{source}");
}

#[test]
fn runtime_candidates_compete_by_public_name_in_either_order() {
    use Expected::*;
    for (source, want) in [
        ("function f(){} export {f as x}", Local("f")),
        (
            "export {g as x} from './b';function f(){} export {f as x}",
            Opaque,
        ),
        (
            "function f(){} export {f as x};export {g as x} from './b'",
            Opaque,
        ),
        (
            "function f(){} function g(){} export {f as x,g as x}",
            Opaque,
        ),
        (
            "function f(){} function g(){} export {g as x,f as x}",
            Opaque,
        ),
        ("export {f as x,g as x} from './b'", Opaque),
        ("export {g as x,f as x} from './b'", Opaque),
        ("export const x=0; export {f as x} from './b'", Opaque),
        ("export {f as x} from './b'; export const x=0", Opaque),
        ("const g=1; function f(){} export {g as x,f as x}", Opaque),
        ("const g=1; function f(){} export {f as x,g as x}", Opaque),
        (
            "function f(){} export {f as x};export type {g as x} from './b'",
            Local("f"),
        ),
        (
            "function f(){} export {f as x};export * from './b'",
            Local("f"),
        ),
        (
            "export * from './b'; export {type g as x, f as x} from './b'",
            Forward("f"),
        ),
        ("namespace N {export function x(){}}", Missing),
        ("function f(){} export type {f as x}", Missing),
        ("import type {f} from './b';export {f as x}", Missing),
        ("export type {g as x} from './b'", Missing),
        ("export {type f as x} from './b'", Missing),
        ("export type * from './b'", Missing),
        ("export * as x from './b'", Opaque),
        ("import * as ns from './b'; export {ns as x}", Opaque),
        ("export const x=42", Opaque),
    ] {
        check(source, "x", want);
    }
}

#[test]
fn type_and_value_declarations_can_share_one_root_symbol_in_either_order() {
    use Expected::*;
    for source in [
        "export type f = number; export const f = () => 1",
        "export const f = () => 1; export type f = number",
    ] {
        check(source, "f", Local("f"));
    }
    for (source, want) in [
        ("interface f {} function f(){} export {f as x}", Local("f")),
        ("function f(){} interface f {} export {f as x}", Local("f")),
        (
            "type f=number; import {f} from './b'; export {f as x}",
            Forward("f"),
        ),
        (
            "import {f} from './b'; type f=number; export {f as x}",
            Forward("f"),
        ),
        (
            "type f=number; const f=()=>1; f=other; export {f as x}",
            Opaque,
        ),
        (
            "var f=()=>1; interface f {} var f=()=>2; export {f as x}",
            Opaque,
        ),
        (
            "type f=number; var f=()=>1; for(var f of xs){} export {f as x}",
            Opaque,
        ),
        (
            "interface f {} function f(){} export {f as x}; export {g as x} from './b'",
            Opaque,
        ),
    ] {
        check(source, "x", want);
    }
}

#[test]
fn type_imports_do_not_erase_same_named_local_values() {
    use Expected::*;
    for import in [
        "import type {f} from './types';",
        "import {type f} from './types';",
    ] {
        check(&format!("{import} export {{f}}"), "f", Missing);
        check(
            &format!("{import} const f=()=>1; export {{f}}"),
            "f",
            Local("f"),
        );
        check(&format!("{import} export const f=()=>1"), "f", Local("f"));
        check(
            &format!("function f(){{}} {import} export {{f as x}}"),
            "x",
            Local("f"),
        );
        check(
            &format!("{import} export default function f(){{}}"),
            "default",
            Local("f"),
        );
        check(
            &format!("{import} const f=()=>1; export type {{f}}"),
            "f",
            Missing,
        );
        check(
            &format!("{import} const f=()=>1; f=other; export {{f}}"),
            "f",
            Opaque,
        );
    }
}

#[test]
fn direct_eval_in_module_code_invalidates_mutable_roots_only() {
    use Expected::*;
    for (source, want) in [
        ("let f=()=>1; eval(text); export {f}", Opaque),
        ("var f=()=>1; (eval)(text); export {f}", Opaque),
        ("function f(){} if(flag){eval(text)} export {f}", Opaque),
        ("let f=()=>1; (0,eval)(text); export {f}", Local("f")),
        ("let f=()=>1; obj.eval(text); export {f}", Local("f")),
        ("let f=()=>1; eval?.(text); export {f}", Local("f")),
        ("const f=()=>1; eval(text); export {f}", Local("f")),
        ("export function f(text){eval(text)}", Local("f")),
    ] {
        check(source, "f", want);
    }
}

#[test]
fn invoked_nested_eval_withholds_mutable_keys_during_initialization() {
    use Expected::*;
    for (source, want) in [
        ("let f=()=>1; (()=>eval(text))(); export {f}", Opaque),
        (
            "var f=()=>1; function init(){eval(text)} init(); export {f}",
            Opaque,
        ),
        (
            "let f=()=>1; function init(x=eval(text)){} init(); export {f}",
            Opaque,
        ),
        (
            "function f(){} const o={init(){eval(text)}};o.init();export {f}",
            Opaque,
        ),
        (
            "let f=()=>0; const o={get x(){eval(text);return 1}}; const a=o.x; export {f}",
            Opaque,
        ),
        (
            "let f=()=>0; function tag(){eval(text)} tag`hi`; export {f}",
            Opaque,
        ),
        (
            "let f=()=>0; class A{constructor(){eval(text)}} new A(); export {f}",
            Opaque,
        ),
        (
            "let f=()=>0; class A{static {eval(text)}} export {f}",
            Opaque,
        ),
        (
            "let f=()=>0; const o={get x(){eval(text)}}; const {x}=o; export {f}",
            Opaque,
        ),
        (
            "let f=()=>0; const init=()=>eval(text); const run=init; run(); export {f}",
            Opaque,
        ),
        ("let f=()=>1; (eval as any)(text); export {f}", Opaque),
        // No per-call reachability or shadow analysis of dynamic source.
        (
            "let f=()=>0; (()=>{let f=()=>1;eval(text)})(); export {f}",
            Opaque,
        ),
        ("const f=()=>1; (()=>eval(text))(); export {f}", Local("f")),
        (
            "const f=()=>0; const o={get x(){eval(text);return 1}}; const a=o.x;export {f}",
            Local("f"),
        ),
        (
            "import {f} from './b'; (()=>eval(text))(); export {f}",
            Forward("f"),
        ),
        (
            "let f=()=>1; (()=>obj.eval(text))(); export {f}",
            Local("f"),
        ),
        ("let f=()=>1; (()=>eval?.(text))(); export {f}", Local("f")),
        (
            "let f=()=>1; (()=>(0,eval)(text))(); export {f}",
            Local("f"),
        ),
    ] {
        check(source, "f", want);
    }
}

#[test]
fn defining_a_body_does_not_invoke_it_or_reassign_sites() {
    for declaration in [
        "function init(){eval(text)}",
        "const init=()=>eval(text);",
        "function tag(){eval(text)}",
        "const o={get x(){eval(text);return 1}};",
        "class A {constructor(){eval(text)}}",
    ] {
        check(
            &format!("let f=()=>0; {declaration} export {{f}}"),
            "f",
            Expected::Local("f"),
        );
    }
    let dormant = "\u{feff}let f=()=>0; function init(x=eval(text)){eval(x)} export {f};";
    let active = format!("{dormant} init();");
    let path = path("src/unit.ts");
    let index = |source: &str| {
        let snapshot = sources(&[("src/unit.ts", source)]);
        ExportGraph::new(&snapshot)
            .index(&path)
            .unwrap()
            .as_ref()
            .unwrap()
            .clone()
    };
    let before = index(dormant);
    let after = index(&active);
    assert_eq!(before.exports["f"], key("src/unit.ts", "f"));
    assert_eq!(after.other_exports["f"], OtherExport::Opaque);
    assert!(!after.exports.contains_key("f"));
    assert_eq!(before.functions, after.functions);
    assert_eq!(before.calls.len(), 2);
    assert_eq!(after.calls.len(), 3);
    assert_eq!(before.calls, after.calls[..2]);
    for (ordinal, call) in before.calls.iter().enumerate() {
        assert_eq!(call.site.function(), &key("src/unit.ts", "init"));
        assert_eq!(call.site.ordinal(), ordinal as u32);
        assert!(dormant[call.start as usize..].starts_with("eval("));
    }
}

#[test]
fn erased_namespaces_neither_create_nor_mask_runtime_exports() {
    use Expected::*;
    for (source, want) in [
        (
            "function f(){} namespace f{export type T=number} export {f}",
            Local("f"),
        ),
        (
            "namespace f{export type T=number} function f(){} export {f}",
            Local("f"),
        ),
        ("export namespace f{export type T=number}", Missing),
        (
            "export function f(){} export namespace f {export type T=number}",
            Local("f"),
        ),
        (
            "export namespace f {export type T=number} export function f(){}",
            Local("f"),
        ),
        (
            "export namespace f {export type T=number} export {f} from './b'",
            Forward("f"),
        ),
        (
            "export {f} from './b';export namespace f {export type T=number}",
            Forward("f"),
        ),
        ("declare namespace f {type T=string} export {f}", Missing),
        (
            "function f(){} namespace f {export namespace b {export type T=string}} export {f}",
            Local("f"),
        ),
        (
            "function f(){} namespace f{export const n=1} export {f}",
            Opaque,
        ),
        ("namespace f { export const x=0 } export {f}", Opaque),
        (
            "export {f} from './b';export namespace f {export const T=1}",
            Opaque,
        ),
        (
            "export namespace f {export const T=1} export {f} from './b'",
            Opaque,
        ),
        (
            "function f(){} namespace f {export namespace b {export const n=1}} export {f}",
            Opaque,
        ),
        (
            "function f(){} namespace f{export type T=string} export {f}; export {f} from './b'",
            Opaque,
        ),
        (
            "let f=()=>1; namespace f{export type T=string} f=other; export {f}",
            Opaque,
        ),
        ("export namespace N {export function f(){}}", Missing),
    ] {
        check(source, "f", want);
    }
    check("interface f{};export {f as default}", "default", Missing);
    check(
        "namespace f{export type T=string} export {f as x}",
        "x",
        Missing,
    );
    check(
        "function f(){} namespace f{export type T=string} export {f as x}",
        "x",
        Local("f"),
    );
}

#[test]
fn forwarded_parse_failure_keeps_the_winning_file_and_cause() {
    let snapshot = sources(&[
        ("src/a.ts", "export {f} from './b'"),
        ("src/b.ts", "export function f("),
        ("src/b/index.ts", "export function f(){}"),
    ]);
    let graph = ExportGraph::new(&snapshot);
    assert_eq!(
        graph.index(&path("src/b.ts")),
        Some(&Err(UnknownCause::ParseError))
    );
    let result = graph.resolve(&path(MAIN), "./a", "f", 1);
    assert_eq!(result.trace.len(), 2);
    assert_eq!(result.trace[1].resolution.target, Ok(path("src/b.ts")));
    assert_eq!(
        result.target,
        Err(ExportFailure::Unindexable(UnknownCause::ParseError))
    );
}

#[test]
fn root_function_must_be_initialized_stable_and_unambiguous() {
    use Expected::*;
    for (source, want) in [
        ("const f=()=>1; f=()=>2; export {f as x}", Opaque),
        ("const f=()=>1; export {f as x}", Local("f")),
        ("if(flag){var f=()=>1} export {f as x}", Opaque),
        ("var f=()=>1;export {f as x}", Local("f")),
        ("var f=()=>1; for(var f of xs){} export {f as x}", Opaque),
        (
            "var f=()=>1; for(var g of xs){} export {f as x}",
            Local("f"),
        ),
        ("var f=()=>1; for(var f in xs){} export {f as x}", Opaque),
        (
            "var f=()=>1; for(var g in xs){} export {f as x}",
            Local("f"),
        ),
        ("var f=()=>1; var f=()=>2; export {f as x}", Opaque),
        ("var f=()=>1; function h(){f=other} export {f as x}", Opaque),
        (
            "var f=()=>1; function h(f){f=other} export {f as x}",
            Local("f"),
        ),
        ("const f=flag ? ()=>1 : ()=>2; export {f as x}", Opaque),
        (
            "const f=(function inner(){} as any); export {f as x}",
            Local("f"),
        ),
        ("export const x=()=>1, other=()=>2", Local("x")),
    ] {
        check(source, "x", want);
    }
}

#[test]
fn default_capture_has_different_timing_from_a_live_export() {
    use Expected::*;
    for (source, want) in [
        ("export default f;var f=()=>1", Opaque),
        ("var f=()=>1;export default f", Local("f")),
        ("export {f as default};var f=()=>1", Local("f")),
        ("export default f;function f(){}", Local("f")),
        ("export default () => 1", Local("default")),
        ("export default function(){}", Local("default")),
        ("export default function f(){}", Local("f")),
        ("export default make()", Opaque),
        ("import f from './b'; export default f", Opaque),
        (
            "import f from './b'; export {f as default}",
            Forward("default"),
        ),
        ("export {f as default} from './b'", Forward("f")),
        ("export * from './b'", Missing),
        ("\u{feff}export default f; const f=()=>1", Opaque),
        ("\u{feff}const f=()=>1; export default f", Local("f")),
    ] {
        check(source, "default", want);
    }
}

#[test]
fn imported_aliases_use_the_original_reference_and_reject_unsupported_requests() {
    use Expected::*;
    for (source, want) in [
        ("import {f as g} from './b';export {g as x}", Forward("f")),
        ("import d from './b';export {d as x}", Forward("default")),
        ("import {f as g} from './b';g=other;export {g as x}", Opaque),
        (
            "import {f as g} from './b';var g=()=>0;export {g as x}",
            Opaque,
        ),
        ("export {g as x}; import {f as g} from './b'", Forward("f")),
        (
            "import {f as g} from './b';function h(g){g=other} export {g as x}",
            Forward("f"),
        ),
        ("export {f as x} from './b' with {type:'json'}", Opaque),
        ("import {f} from './b' with {}; export {f as x}", Opaque),
        (r"export {f as x} from './\uD800'", Opaque),
        (r"import {f} from './\uD800'; export {f as x}", Opaque),
    ] {
        check(source, "x", want);
    }
    for specifiers in ["a as bad, b as good", "b as good, a as bad"] {
        let source = format!(
            "\u{feff}import {{f as a, f as b}} from './b'; a=other; export {{{specifiers}}}"
        );
        check(&source, "bad", Opaque);
        check(&source, "good", Forward("f"));
    }
}

#[test]
fn ambiguous_exports_leave_ordinary_calls_and_function_keys_intact() {
    let source = "import {g} from './b'; function f(){g()} f(); export {f as x};";
    let conflict = format!("{source} export {{g as x}};");
    let first = sources(&[("src/unit.ts", source)]);
    let second = sources(&[("src/unit.ts", &conflict)]);
    let before = ExportGraph::new(&first);
    let after = ExportGraph::new(&second);
    let module = path("src/unit.ts");
    let a = before.index(&module).unwrap().as_ref().unwrap();
    let b = after.index(&module).unwrap().as_ref().unwrap();
    assert_eq!(a.functions, b.functions);
    assert_eq!(a.imports, b.imports);
    assert_eq!(a.calls, b.calls);
    assert_eq!(a.calls.len(), 2);
    assert!(a.calls.iter().all(|call| call.resolved.is_some()));
    assert!(b.exports.is_empty());
    assert_eq!(
        after.resolve(&path(MAIN), "./unit", "x", 1).target,
        Err(ExportFailure::Opaque)
    );
    assert_eq!(
        before.resolve(&path(MAIN), "./unit", "x", 1).target,
        Ok(key("src/unit.ts", "f"))
    );
}

#[test]
fn each_edge_is_relative_to_its_exporter_and_costs_one_hop() {
    let snapshot = sources(&[
        (
            "src/auth/index.ts",
            "export {default as check} from '../../lib/barrel'",
        ),
        (
            "lib/barrel.ts",
            "import {run as action} from '../api/handler.mts'; export {action as default}",
        ),
        (
            "api/handler.mts",
            "{const execute=()=>0} const execute=()=>1; export {execute as run}",
        ),
        ("api/handler.ts", "export function run(){}"),
        ("src/barrel.ts", "export default function wrong(){}"),
    ]);
    let graph = ExportGraph::new(&snapshot);
    let lookup = |limit| graph.resolve(&path(MAIN), "./auth", "check", limit);
    let terminal = SemanticKey::new(path("api/handler.mts"), "execute", 1).unwrap();
    let result = lookup(2);
    assert_eq!(result.target, Ok(terminal.clone()));
    assert_eq!(result, lookup(usize::MAX));
    assert_eq!(result.trace.len(), 3);
    for (step, (importer, specifier, name, selected)) in result.trace.iter().zip([
        (MAIN, "./auth", "check", "src/auth/index.ts"),
        (
            "src/auth/index.ts",
            "../../lib/barrel",
            "default",
            "lib/barrel.ts",
        ),
        (
            "lib/barrel.ts",
            "../api/handler.mts",
            "run",
            "api/handler.mts",
        ),
    ]) {
        assert_eq!(step.importer, path(importer));
        assert_eq!(step.specifier, specifier);
        assert_eq!(step.name, name);
        assert_eq!(step.resolution.target, Ok(path(selected)));
    }
    assert_eq!(result.trace[0].resolution.missing, paths(&PROBES[..6]));
    assert!(
        result.trace[1..]
            .iter()
            .all(|s| s.resolution.missing.is_empty())
    );
    for limit in [0, 1] {
        let short = lookup(limit);
        assert_eq!(short.target, Err(ExportFailure::HopLimit));
        assert_eq!(short.trace, result.trace[..=limit]);
    }
    let direct = graph.resolve(&path(MAIN), "../api/handler.mts", "run", 0);
    assert_eq!(direct.target, Ok(terminal));
    assert_eq!(direct.trace.len(), 1);
    assert_eq!(
        ExportGraph::new(&snapshot).resolve(&path(MAIN), "./auth", "check", 2),
        result
    );
}

#[test]
fn cycle_identity_includes_the_requested_name() {
    let snapshot = sources(&[
        (
            "src/a.ts",
            "export {b as start, c as loop} from './b'; export function end(){}",
        ),
        ("src/b.ts", "export {end as b, loop as c} from './a'"),
    ]);
    let graph = ExportGraph::new(&snapshot);
    let finite = graph.resolve(&path(MAIN), "./a", "start", 2);
    assert_eq!(finite.target, Ok(key("src/a.ts", "end")));
    assert_eq!(
        finite
            .trace
            .iter()
            .map(|s| s.name.as_str())
            .collect::<Vec<_>>(),
        ["start", "b", "end"]
    );
    let cycle = graph.resolve(&path(MAIN), "./a", "loop", usize::MAX);
    assert_eq!(cycle.target, Err(ExportFailure::Cycle));
    assert_eq!(
        cycle
            .trace
            .iter()
            .map(|s| s.name.as_str())
            .collect::<Vec<_>>(),
        ["loop", "c", "loop"]
    );
    assert_eq!(
        graph.resolve(&path(MAIN), "./a", "loop", 1).target,
        Err(ExportFailure::HopLimit)
    );
}

#[test]
fn a_selected_module_never_falls_through_to_an_index_file() {
    use ExportFailure::*;
    let fallback = ("src/auth/index.ts", "export function check(){}");
    let first = sources(&[fallback]);
    let graph = ExportGraph::new(&first);
    let original = graph.resolve(&path(MAIN), "./auth", "check", 0);
    assert_eq!(original.target, Ok(key(fallback.0, "check")));
    for (file, source, failure) in [
        ("src/auth.ts", "export function wrong(){}", MissingExport),
        (
            "src/auth.ts",
            "export function check(",
            Unindexable(UnknownCause::ParseError),
        ),
        ("src/auth.ts", "export const check=0", Opaque),
        ("src/auth.ts", "export * from './b'", Opaque),
        (
            "src/auth.ts",
            "export function check(){} export {f as check} from './b'",
            Opaque,
        ),
        (
            "src/auth.tsx",
            "export function check(){}",
            Unindexable(UnknownCause::SkippedFile),
        ),
        (
            "src/auth.js",
            "export function check(){}",
            Unindexable(UnknownCause::SkippedFile),
        ),
    ] {
        let snapshot = sources(&[
            fallback,
            (file, source),
            ("src/b.ts", "export function f(){}"),
        ]);
        let updated = ExportGraph::new(&snapshot);
        let result = updated.resolve(&path(MAIN), "./auth", "check", 8);
        assert_eq!(result.target, Err(failure), "{file} {source}");
        assert_eq!(result.trace.len(), 1);
        assert_eq!(result.trace[0].resolution.target, Ok(path(file)));
        let probe = PROBES.iter().position(|p| *p == file).unwrap();
        assert_eq!(result.trace[0].resolution.missing, paths(&PROBES[..probe]));
        assert_eq!(graph.resolve(&path(MAIN), "./auth", "check", 0), original);
    }
}

#[test]
fn a_forwarded_wrong_name_stops_at_the_selected_sibling() {
    let snapshot = sources(&[
        ("src/auth.ts", "export {run as check} from '../api/unit'"),
        ("api/unit.ts", "export function check(){}"),
        ("api/unit/index.ts", "export function run(){}"),
        ("src/unit.ts", "export function run(){}"),
    ]);
    let graph = ExportGraph::new(&snapshot);
    let result = graph.resolve(&path(MAIN), "./auth", "check", 3);
    assert_eq!(result.target, Err(ExportFailure::MissingExport));
    assert_eq!(result.trace.len(), 2);
    assert_eq!(result.trace[1].name, "run");
    assert_eq!(result.trace[1].resolution.target, Ok(path("api/unit.ts")));
    assert!(result.trace[1].resolution.missing.is_empty());
}

#[test]
fn failures_retain_the_selected_prefix_and_the_exact_failed_request() {
    for (request, failure) in [
        ("./auth", Failure::Missing),
        ("bare", Failure::BareSpecifier),
        ("../../outside", Failure::EscapesRoot),
        ("./bad?raw", Failure::InvalidSpecifier),
        ("./types.d.ts", Failure::Declaration),
    ] {
        let source = format!("export {{run as start}} from '{request}'");
        let snapshot = sources(&[("src/barrel.ts", &source)]);
        let graph = ExportGraph::new(&snapshot);
        let result = graph.resolve(&path(MAIN), "./barrel", "start", 1);
        assert_eq!(result.target, Err(ExportFailure::Path(failure.clone())));
        assert_eq!(result.trace.len(), 2);
        assert_eq!(result.trace[0].resolution.target, Ok(path("src/barrel.ts")));
        let last = &result.trace[1];
        assert_eq!(last.importer, path("src/barrel.ts"));
        assert_eq!(last.specifier, request);
        assert_eq!(last.name, "run");
        assert_eq!(last.resolution.target, Err(failure.clone()));
        if failure == Failure::Missing {
            assert_eq!(last.resolution.missing, paths(&PROBES));
        } else {
            assert!(last.resolution.missing.is_empty());
        }
    }
}
