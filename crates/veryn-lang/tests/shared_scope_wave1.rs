use std::fmt::Write;
use veryn_core::id::RepoPath;
use veryn_lang::{
    shared::{adapter, scope::resolve},
    universal::Grammar::*,
};

macro_rules! cases {
    ($file:literal) => {
        include_bytes!(concat!("../../../fixtures/conformance/", $file)) as &[u8]
    };
}

// The shared route activates exactly the grammars in WAVE1_ACTIVE.
const WAVE1_ACTIVE: [veryn_lang::universal::Grammar; 6] = [Go, Java, Csharp, Javascript, Php, Ruby];

// The frontend diagnostics of the PHP and Ruby cases files, in order.
const PHP_UNSUPPORTED: &str = "declare_statement declare declare_directive strict_types namespace_definition \
    namespace namespace_name \\ namespace_use_declaration use namespace_use_clause \
    qualified_name namespace_name \\ \\ namespace_use_declaration use \
    namespace_use_clause qualified_name namespace_name \\ \\ \
    namespace_use_declaration use namespace_use_clause qualified_name namespace_name \
    \\ \\ namespace_use_declaration use namespace_use_clause qualified_name \
    namespace_name \\ \\ as namespace_use_declaration use namespace_use_clause \
    qualified_name namespace_name \\ \\ function_definition simple_parameter $ \
    simple_parameter $ primitive_type $ $ $ function_definition simple_parameter $ \
    simple_parameter $ simple_parameter primitive_type bool $ primitive_type $ $ $ $ \
    $ $ function_definition simple_parameter $ simple_parameter $ primitive_type \
    assignment_expression $ $ $ $ $ function_definition simple_parameter $ \
    simple_parameter $ simple_parameter primitive_type array $ primitive_type $ $ \
    foreach_statement foreach $ as $ $ function_definition simple_parameter $ \
    simple_parameter $ primitive_type try_statement try $ $ catch_clause catch \
    type_list named_type $ function_definition simple_parameter $ simple_parameter $ \
    primitive_type $ $ $ function_definition simple_parameter $ simple_parameter $ \
    simple_parameter primitive_type string $ primitive_type $ $ string \
    string_content array_creation_expression [ array_element_initializer $ \
    array_element_initializer $ -> ] function_definition simple_parameter $ \
    simple_parameter primitive_type string $ simple_parameter primitive_type string \
    $ primitive_type assignment_expression $ $ $ $ string string_content \
    array_creation_expression [ array_element_initializer $ \
    array_element_initializer $ ] function_definition simple_parameter $ \
    simple_parameter $ simple_parameter $ primitive_type $ $ $ function_definition \
    simple_parameter $ simple_parameter $ simple_parameter $ primitive_type $ $ $ \
    function_definition simple_parameter $ simple_parameter $ simple_parameter \
    primitive_type bool $ primitive_type $ $ $ $ function_definition \
    simple_parameter $ simple_parameter $ simple_parameter $ primitive_type $ $ \
    assignment_expression $ $ $ function_definition simple_parameter $ \
    simple_parameter $ simple_parameter primitive_type array $ primitive_type $ $ \
    foreach_statement foreach $ as $ $ assignment_expression $ $ function_definition \
    simple_parameter $ simple_parameter $ primitive_type try_statement try $ $ \
    catch_clause catch type_list named_type $ function_definition simple_parameter $ \
    simple_parameter $ simple_parameter primitive_type string $ simple_parameter \
    primitive_type string $ primitive_type $ $ string string_content \
    array_creation_expression [ array_element_initializer $ \
    array_element_initializer $ ] function_definition simple_parameter $ \
    simple_parameter primitive_type string $ simple_parameter primitive_type string \
    $ simple_parameter primitive_type string $ primitive_type assignment_expression \
    $ $ assignment_expression $ $ $ $ string string_content \
    array_creation_expression [ array_element_initializer $ \
    array_element_initializer $ -> ] function_definition simple_parameter $ \
    simple_parameter $ simple_parameter primitive_type array $ simple_parameter \
    primitive_type string $ primitive_type subscript_expression $ [ $ ] $ $ $ \
    function_definition simple_parameter $ simple_parameter $ simple_parameter $ \
    primitive_type assignment_expression $ $ string string_content $ $ $ $ \
    function_definition simple_parameter $ simple_parameter $ simple_parameter $ \
    simple_parameter primitive_type bool $ primitive_type $ $ $ \
    assignment_expression $ $ $ $ assignment_expression $ $ $ function_definition \
    simple_parameter $ simple_parameter $ simple_parameter primitive_type string $ \
    simple_parameter primitive_type string $ primitive_type $ $ $ \
    array_creation_expression [ array_element_initializer $ \
    array_element_initializer $ -> ]";
const RUBY_UNSUPPORTED: &str = "call string string_content call string string_content module module constant \
    module module constant constant call do_block do block_parameters | | begin \
    begin rescue rescue exceptions scope_resolution constant :: constant \
    scope_resolution constant :: constant scope_resolution constant :: constant \
    string string_content array [ call ] scope_resolution constant :: constant \
    scope_resolution constant :: constant string string_content array [ ] \
    if_modifier call do_block do block_parameters | | begin begin rescue rescue \
    exceptions scope_resolution constant :: constant nil nil scope_resolution \
    constant :: constant string string_content array [ ] scope_resolution constant \
    :: constant scope_resolution constant :: constant scope_resolution constant :: \
    constant string string_content array [ call ] simple_symbol scope_resolution \
    constant :: constant array [ call ]";

#[test]
fn wave1_registry_stays_inactive() {
    let path = RepoPath::new("demo").unwrap();
    for (g, b) in [
        (Go, cases!("go/cases.go")),
        (Java, cases!("java/cases.java")),
        (Csharp, cases!("csharp/cases.cs")),
        (Javascript, cases!("javascript/cases.js")),
        (Php, cases!("php/cases.php")),
        (Ruby, cases!("ruby/cases.rb")),
    ] {
        let v = resolve(g, &path, b).unwrap();
        if !WAVE1_ACTIVE.contains(&g) {
            assert!(adapter(g).is_none());
            assert!(
                v.mapped.operations.is_empty()
                    && v.lexical.declarations.is_empty()
                    && v.lexical.calls.is_empty()
            );
            continue;
        }
        assert!(adapter(g).is_some());
        let counts = (
            v.mapped.operations.len(),
            v.lexical.declarations.len(),
            v.lexical.calls.len(),
            v.lexical.unsupported.len(),
        );
        if matches!(g, Go | Java | Csharp) {
            // Measured on the merged base: (operations, declarations, calls,
            // lexical unsupported) for the grammar's cases file.
            let pinned = match g {
                // Go parameters declare and the package clause, `func` and
                // type identifiers no longer report (was (1932, 1, 46, 568)).
                Go => (1932, 61, 46, 398),
                Java => (1338, 74, 52, 39),
                Csharp => (1351, 66, 46, 73),
                _ => unreachable!("{g:?}"),
            };
            assert!(!v.mapped.operations.is_empty());
            assert_eq!(counts, pinned, "{g:?}");
        } else if g == Javascript {
            assert!(!v.mapped.operations.is_empty());
            // JS-ARRAY admits array literals: 15 array records leave the
            // unsupported list (28 before). SH-TAINT: the three subscript
            // callees inside function bodies are owned by their functions and
            // leave it too (13 before); every other count is unchanged.
            // JS-TRY-FOR admits try/catch/finally/throw and for-in/for-of:
            // the two for-of targets (`_channel`, `item`) now declare and the
            // ten records from the two try and two loop functions leave the
            // list (was
            // (1006, 90, 46, 10)).
            // JS-AWAIT: the two loader functions became async and await their
            // record load, adding 8 operations (2 `async` and 3 `await`
            // tokens, 3 await expressions) on their lines only. With every
            // number masked, the lexical inventory, exports and export
            // diagnostics are identical to before (was (1006, 92, 46, 0)).
            // Sixteen more functions are async and load their rows, nineteen loads: one
            // declaration, one call and 17 operations each, and the 16 `async` tokens
            // (was (1014, 92, 46, 0)).
            assert_eq!(counts, (1353, 111, 65, 0));
        } else {
            // Receiver calls now include a member operation. Pin all remaining
            // diagnostics, including unsupported Ruby blocks, in source order.
            let (pinned, kinds) = match g {
                Php => ((1527, 5, 46, 377), PHP_UNSUPPORTED),
                Ruby => ((871, 87, 52, 111), RUBY_UNSUPPORTED),
                _ => unreachable!("{g:?}"),
            };
            assert_eq!(counts, pinned, "{g:?}");
            assert!(!v.mapped.complete);
            assert!(
                v.mapped
                    .unsupported
                    .iter()
                    .all(|u| u.cause == veryn_core::evidence::UnknownCause::UnsupportedConstruct)
            );
            assert_eq!(
                v.mapped
                    .unsupported
                    .iter()
                    .map(|u| u.syntax.as_str())
                    .collect::<Vec<_>>(),
                kinds.split(' ').collect::<Vec<_>>(),
                "{g:?}"
            );
        }
    }
}

// Frozen shared_scope inputs, including the name and byte budget boundaries.
// Keep their order independent of the test runner and its thread count.
#[test]
fn wave1_baseline_scope_unchanged() {
    let ts:Vec<String>=vec!["import('pkg')".into(),
"import('pkg'); ordinary();".into(),
"ordinary()".into(),
"if(flag){var go=()=>1;} go();".into(),
"obj[key]()".into(),
"import('pkg')".into(),
"import {go} from 'lib'; eval(code); go();".into(),
"import {go} from 'lib'; with(obj){go();}".into(),
"function f(x){x();x();}".into(),
"/* 雪 */ function unrelated(){}\r\nfunction f(x){x();x();}".into(),
"import {run as go, other} from 'pkg'; import * as api from 'lib'; go(); api.run(); other();".into(),
"import run from 'lib'; obj.run(); run();".into(),
"import type {run} from 'lib'; run();".into(),
"go(); function go(){}".into(),
"import {go} from 'lib'; {let go=1; go();} go();".into(),
"import {go} from 'lib'; function f(){go(); {var go;} go();}".into(),
"x\n".repeat(4096),
"x\n".repeat(4096)+"x",
"x".repeat(262144),
"x".repeat(262145),
format!("import x from '{}'; x();","m".repeat(262142)),
format!("import x from '{}'; x();","m".repeat(262143)),
format!("go()\n{}","x".repeat(262143)),
"function go(){} go();".into(),
"function f(xs){for(var x of xs){}return x;}".into(),
"function f(xs){for(const x of xs){}return x;}".into(),
"function f(xs,x){for(let x of xs){show(x);}return x;}".into(),
"function f(x){for(let x of x){show(x);}}".into(),
"function f(xs){for(const x of xs){return x;}}".into(),
"function f(xs){for(let x of xs){return x;}}".into(),
"function f(xs){for(var x of xs){return x;}}".into(),
"function f(x,xs){for(x of xs)show(x);}".into(),
"function f(xs){let x=1;for(x of xs)show(x);}".into(),
"function f(xs,x){for(const {a} of xs){show(x);}}".into(),
"function f(xs,x){for(const [a,b] of xs){show(x);}}".into(),
"function f(xs,x){for(x.attr of xs){show(x);}}".into(),
"function f(xs,x){for(xs[0] of xs){show(x);}}".into(),
"function f(){function go(){} function inner(){go();} go(); return inner;}".into(),
"const f=()=>1; f();".into(),
"function f(x){x(x());} f(1);".into(),
"go()\nbroken(".into(),
"import {go} from 'lib'; go(); go=other; go();".into(),
"function go(){} function go(){} go();".into(),
"import {go} from 'lib'; function f(go){go();} go();".into(),
"import {go} from 'lib'; function f(){go(); let go=0; go();} go();".into()];
    let py: Vec<String> = vec![
        "from m import check\ndef f(T,u):\n check(u)\n try: work()\n except T as check: check(u)"
            .into(),
        "__import__('pkg')\nordinary()".into(),
        "ordinary()".into(),
        "while flag:\n from lib import go\ngo()".into(),
        "obj[key]()".into(),
        "__import__('pkg')".into(),
        "from lib import go\nexec(code)\ngo()".into(),
        "from lib import go\ndef f():\n global go\n go()".into(),
        "def f(x):\n x()\n x()".into(),
        "# 雪\r\ndef unrelated():\r\n return 1\r\ndef f(x):\r\n x()\r\n x()".into(),
        "from pkg import run as go, other\nimport lib as api\ngo()\napi.run()\nother()".into(),
        "from lib import run\nobj.run()\nrun()".into(),
        "from lib import *\nrun()".into(),
        "go()\ndef go():\n return 1".into(),
        "from lib import go\nif True:\n go=1\n go()\ngo()".into(),
        "x\n".repeat(4096),
        "x\n".repeat(4096) + "x",
        "x".repeat(262144),
        "x".repeat(262145),
        format!("go()\n{}", "x".repeat(262143)),
        "def go():\n return 1\ngo()".into(),
        "def f(xs):\n for x in xs: show(x)\n return x".into(),
        "def f(xs):\n for x in xs: return x".into(),
        "def f(xs,x):\n for a,b in xs: show(x)".into(),
        "def f(xs,x):\n for x.attr in xs: show(x)".into(),
        "def f(xs,x):\n for xs[0] in xs: show(x)".into(),
        "def f():\n def go():\n  return 1\n def inner():\n  go()\n go()\n return inner".into(),
        "f=lambda: 1\nf()".into(),
        "def f(x):\n x(x())\nf(1)".into(),
        "go()\nbroken(".into(),
        "from lib import go\ngo()\ngo=other\ngo()".into(),
        "def go():\n return 1\ndef go():\n return 2\ngo()".into(),
        "from lib import go\ndef f(go):\n go()\ngo()".into(),
        "from lib import go\ndef f():\n go()\n go=0\n go()\ngo()".into(),
    ];
    // SH-TAINT B re-pinned 712d8733, ea4c2fdb, 37400a78, 60cd36dc, b0816ab1,
    // 41fb63c6, 06beb908, 54713311, 4c746d31, 74480960 (old prefixes): a gap now records its reach (Owner or
    // File), shown in the Gap Debug output, and a module-scope declaration
    // of a function is no longer invalidated by a gap owned by that function.
    // SH-TAINT moved only the case-file digests (`cases`, `case_diag`) of
    // the three lanes: function-body subscript callees left the lexical
    // unsupported list, so `incomplete_at` moved later (TSX, Python) or
    // cleared (TypeScript, whose exports now carry their operations). The
    // `unit` and `diag` digests of the small inputs are unchanged.
    // LOADER-ROW re-pinned cb45d915, f124ed64, 49bd8cf5, d01d2455, 7d9a8b61,
    // b96f2709 (old prefixes): the loader scenarios became async and await
    // their record load, so later byte offsets and operation indices shift.
    // With every number masked, the inventories and export diagnostics of
    // all three case files are identical to before; `unit` and `diag` are
    // unchanged.
    // Sixteen more functions of each case file load their rows (JavaScript above counts what
    // that adds), so `cases` and `case_diag` moved again: 4132a673, ebb74ee0, 59b28d67,
    // cbe6a296, 73e8aa2a, 380e6a7d (old prefixes). `unit` and `diag` are unchanged.
    for (g, inputs, bytes, unit, cases, diag, case_diag) in [
        (
            Typescript,
            &ts,
            cases!("typescript/cases.ts"),
            "064133b0e29520b60e7c6402e7ff25cc55fe2811114a20fb77fc63ce526cfd6a",
            "efac1013bbe7e95060360e740ea127eddd754f957b5c137d43c426b54df4c1d0",
            "d06481e26f0a031919eed4c4daeb2d16eb5d2e71ba8449dce79b1aca64699a09",
            "83d3183572d8b48173a2ae28d5a7a1dec3e88d3714b1e0e9fa531c9dddc727a6",
        ),
        (
            Tsx,
            &ts,
            cases!("tsx/cases.tsx"),
            "d616aa93c145e494a5717629a9cc3e8f7d166cb13c4403659c76c41c4f07d094",
            "e8a1a708ed2b84c210cbe0a6a4c053a91f03a3d74937002b7ccffacd0cac63f0",
            "8e6df725594b87b1dbed9ef1a0aaafdf8c0d7edc015a81114cb453cba993ad90",
            "386543af6fd7c40f93137466883904a514e13791442a49171e743a26767ac0a8",
        ),
        (
            Python,
            &py,
            cases!("python/cases.py"),
            "de5968bdc7be43675bf1a8cbd04b7d1d95a8a785d6785147df423e19ba5fbe0d",
            "3fc685a0f29a28bc5b64eb3d4b02364084eb10991c74e9b2cdd912724405f623",
            "2595543be6c87116d781e94f05c0c114dc1a4847ccd409980c8fbcbae95cd4de",
            "101b795f93bc17906922cd6450a3ca5fa9516f99b5b95f0a94032c2d97c5068a",
        ),
    ] {
        let mut log = String::new();
        let mut diagnostics = String::new();
        for s in inputs {
            let inv = resolve(g, &RepoPath::new("src/a").unwrap(), s.as_bytes()).unwrap();
            writeln!(
                log,
                "E2INV {g:?} {s:?} Inventory {{ mapped: {:?}, lexical: {:?}, exports: {:?} }}",
                inv.mapped, inv.lexical, inv.exports
            )
            .unwrap();
            writeln!(
                diagnostics,
                "E2DIAG {g:?} {s:?} {:?}",
                inv.export_diagnostics
            )
            .unwrap();
        }
        assert_eq!(sha256(log.as_bytes()), unit, "{g:?}");
        let v = resolve(g, &RepoPath::new("demo").unwrap(), bytes).unwrap();
        assert_eq!(sha256(diagnostics.as_bytes()), diag, "{g:?}");
        assert_eq!(
            sha256(format!("{:?}", v.export_diagnostics).as_bytes()),
            case_diag,
            "{g:?}"
        );
        assert_eq!(
            sha256(format!("{:?} {:?}", v.lexical, v.exports).as_bytes()),
            cases,
            "{g:?}"
        );
    }
}
#[path = "shared_scope_wave1/digest.rs"]
mod digest;
use digest::sha256;
