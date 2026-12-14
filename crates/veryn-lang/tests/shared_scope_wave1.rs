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
    qualified_name namespace_name \\ \\ namespace_use_declaration use namespace_use_clause \
    qualified_name namespace_name \\ \\ namespace_use_declaration use namespace_use_clause \
    qualified_name namespace_name \\ \\ namespace_use_declaration use namespace_use_clause \
    qualified_name namespace_name \\ \\ as namespace_use_declaration use \
    namespace_use_clause qualified_name namespace_name \\ \\ function_definition \
    simple_parameter $ simple_parameter $ primitive_type $ $ $ function_definition \
    simple_parameter $ simple_parameter $ simple_parameter primitive_type bool $ \
    primitive_type $ $ $ $ $ $ function_definition simple_parameter $ simple_parameter $ \
    primitive_type assignment_expression $ $ $ $ $ function_definition simple_parameter \
    $ simple_parameter $ simple_parameter primitive_type array $ primitive_type $ $ \
    foreach_statement foreach $ as $ $ function_definition simple_parameter $ \
    simple_parameter $ primitive_type try_statement try $ $ catch_clause catch type_list \
    named_type $ function_definition simple_parameter $ simple_parameter $ \
    primitive_type $ $ $ function_definition simple_parameter $ simple_parameter $ \
    simple_parameter primitive_type string $ primitive_type $ $ scoped_call_expression \
    :: string string_content array_creation_expression [ array_element_initializer $ \
    array_element_initializer $ -> ] function_definition simple_parameter $ \
    simple_parameter primitive_type string $ simple_parameter primitive_type string $ \
    primitive_type assignment_expression $ scoped_call_expression :: $ $ $ \
    scoped_call_expression :: string string_content array_creation_expression [ \
    array_element_initializer $ array_element_initializer $ ] function_definition \
    simple_parameter $ simple_parameter $ simple_parameter $ primitive_type $ $ $ \
    function_definition simple_parameter $ simple_parameter $ simple_parameter $ \
    primitive_type $ $ $ function_definition simple_parameter $ simple_parameter $ \
    simple_parameter primitive_type bool $ primitive_type $ $ $ $ function_definition \
    simple_parameter $ simple_parameter $ simple_parameter $ primitive_type $ $ \
    assignment_expression $ $ $ function_definition simple_parameter $ simple_parameter \
    $ simple_parameter primitive_type array $ primitive_type $ $ foreach_statement \
    foreach $ as $ $ assignment_expression $ $ function_definition simple_parameter $ \
    simple_parameter $ primitive_type try_statement try $ $ catch_clause catch type_list \
    named_type $ function_definition simple_parameter $ simple_parameter $ \
    simple_parameter primitive_type string $ simple_parameter primitive_type string $ \
    primitive_type $ $ scoped_call_expression :: string string_content \
    array_creation_expression [ array_element_initializer $ array_element_initializer $ \
    ] function_definition simple_parameter $ simple_parameter primitive_type string $ \
    simple_parameter primitive_type string $ simple_parameter primitive_type string $ \
    primitive_type assignment_expression $ scoped_call_expression :: $ \
    assignment_expression $ scoped_call_expression :: $ $ $ scoped_call_expression :: \
    string string_content array_creation_expression [ array_element_initializer $ \
    array_element_initializer $ -> ] function_definition simple_parameter $ \
    simple_parameter $ simple_parameter primitive_type array $ simple_parameter \
    primitive_type string $ primitive_type subscript_expression $ [ $ ] $ $ $ \
    function_definition simple_parameter $ simple_parameter $ simple_parameter $ \
    primitive_type assignment_expression $ member_call_expression $ -> string \
    string_content $ $ $ $ function_definition simple_parameter $ simple_parameter $ \
    simple_parameter $ simple_parameter primitive_type bool $ primitive_type $ $ $ \
    assignment_expression $ $ $ $ assignment_expression $ $ $ function_definition \
    simple_parameter $ simple_parameter $ simple_parameter primitive_type string $ \
    simple_parameter primitive_type string $ primitive_type $ $ scoped_call_expression \
    :: $ array_creation_expression [ array_element_initializer $ \
    array_element_initializer $ -> ]";
const RUBY_UNSUPPORTED: &str = "call string string_content call string string_content module module constant module \
    module constant constant call constant call constant call constant call do_block do \
    block_parameters | | call constant begin begin rescue rescue exceptions \
    scope_resolution constant :: constant call constant call scope_resolution constant \
    :: constant call constant call scope_resolution constant :: constant string \
    string_content array [ call ] call scope_resolution constant :: constant call \
    scope_resolution constant :: constant string string_content array [ ] call constant \
    call constant if_modifier call constant call constant call do_block do \
    block_parameters | | call constant begin begin rescue rescue exceptions \
    scope_resolution constant :: constant nil nil call constant call scope_resolution \
    constant :: constant string string_content array [ ] call scope_resolution constant \
    :: constant call scope_resolution constant :: constant call scope_resolution \
    constant :: constant string string_content array [ call ] call constant call \
    constant call simple_symbol call call constant call constant call scope_resolution \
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
                Java => (1320, 10, 52, 295),
                Csharp => (1351, 1, 46, 313),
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
            assert_eq!(counts, (1006, 92, 46, 0));
        } else {
            // The node-local fallback makes PHP member and scoped calls and
            // Ruby do blocks reject only the owner that contains them, so
            // neither cases file is a root-level Unknown any more (it was
            // (0, 0, 0, 1) with one `program` diagnostic). Pin the counts and
            // every frontend diagnostic exactly, in order.
            let (pinned, kinds) = match g {
                Php => ((1518, 5, 37, 395), PHP_UNSUPPORTED),
                Ruby => ((844, 87, 52, 154), RUBY_UNSUPPORTED),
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
    // SH-TAINT moved only the case-file digests (`cases`, `case_diag`) of
    // the three lanes: function-body subscript callees left the lexical
    // unsupported list, so `incomplete_at` moved later (TSX, Python) or
    // cleared (TypeScript, whose exports now carry their operations). The
    // `unit` and `diag` digests of the small inputs are unchanged.
    for (g, inputs, bytes, unit, cases, diag, case_diag) in [
        (
            Typescript,
            &ts,
            cases!("typescript/cases.ts"),
            "712d8733cd7099d4bad0bd590592ac50e1c1ec83617b7f14fccd72a7c67bb78f",
            "cb45d915eb0b5ad653665373cd7a786455e36bd7226320c5261ea87e809659c3",
            "ea4c2fdbf5bc28dbc3d06a4c48c99d59170ceabfad6ee9172ddd089a052bb717",
            "f124ed644bf76721c5129f795f918b501d07c86bd4a7188dbd8e5e0fbd51e06a",
        ),
        (
            Tsx,
            &ts,
            cases!("tsx/cases.tsx"),
            "37400a783ae7364a81dce40dc9dd819477d1315d78ba7a562a18c62bb8e3e2b4",
            "41fb63c6197260879c69c072354146d76b397b0abe953091a0e5dbc853117abe",
            "60cd36dcace04a1e2e06bd960c3aa87fae1d6be43381fbf02d05c02af4921f7e",
            "b0816ab126933450168853f3584e5bac4987fb40fcf22fe5ac03b7fa0a9e487a",
        ),
        (
            Python,
            &py,
            cases!("python/cases.py"),
            "06beb90835be0aa1eb2b7cb4c08b10168cd685ba4a147c31fce834e247debf4a",
            "7448096024c04fe5b0e0621593a9b482aa2fcf523781ef454bcf97e8c8c135a4",
            "54713311092b6272057bdf93714c1fe3a1657b574f996cf889a652313e1ec623",
            "4c746d31bec61d4e5f76464073d773cfd12f9cf08388c0da3988855d4f634d20",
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
