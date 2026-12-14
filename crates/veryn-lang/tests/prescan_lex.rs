use veryn_core::{
    evidence::UnknownCause::DepthCap,
    id::{RepoPath, SiteKind},
};
use veryn_lang::{
    frontend::WORKER_STACK_SIZE,
    prescan::{MAX_DEPTH, MAX_TOKENS, check, check_source, measure, measure_source},
    ts::lower,
};

fn verify(s: &str, ok: bool) {
    let result = check(s.as_bytes());
    assert_eq!(
        measure(s.as_bytes()).rejection,
        result.as_ref().err().copied()
    );
    assert_eq!(result, if ok { Ok(s) } else { Err(DepthCap) });
}

fn verify_source(s: &str, jsx: bool, ok: bool) {
    let result = check_source(s.as_bytes(), jsx);
    let stats = measure_source(s.as_bytes(), jsx);
    assert_eq!(stats.rejection, result.as_ref().err().copied());
    assert_eq!(
        result,
        if ok { Ok(s) } else { Err(DepthCap) },
        "{}",
        &s[..s.len().min(90)]
    );
    if jsx {
        assert_eq!(stats, measure(s.as_bytes()));
        verify(s, ok);
    }
}

fn filler() -> String {
    (0..(3 * MAX_TOKENS).div_ceil(5))
        .map(|i| format!("const v{i}={i};\n"))
        .collect()
}

fn function(body: &str) -> String {
    format!("export function f(){{{body}}}")
}

const REGEX_HEADS: &[&str] = &[
    "f(/[;}]/);",
    "a=[/;/];",
    "o={k:/}/};",
    "f(a,/;/);",
    "x=a?/;/:/}/;",
    "x=a&&/;/.test(s);",
    "x=a||/;/;",
    "x=a^/;/;",
    "x=~/;/;",
    "x=a*/;/;",
    "x=a%/;/;",
    "x=a</;/;",
    "x=a==/;/;",
    "x=a>=/;/;",
    "f=()=>/;/;",
    "{/;/.test(s);}",
    ";/;/.test(s);",
    "x=!/;/.test(s);",
    "if(!/;/.test(s))y;",
    "x=!!/;/;",
    "x=a===/;/;",
    "x=a!=/;/;",
    "x=a<=/;/;",
    "x=a&/;/;",
    "x=a|/;/;",
];

#[test]
fn prescan_lex_regex_after_punctuator_passes() {
    for head in REGEX_HEADS {
        verify_source(&function(&format!("{head}{}", filler())), false, true);
    }
}

#[test]
fn prescan_lex_regex_body_boundaries_never_reset() {
    let half = "!".repeat(550);
    for regex in ["/;/", "/[}/]/", r"/\//"] {
        verify_source(&format!("x={half}{regex}+{half}0;"), false, false);
    }
}

#[test]
fn prescan_lex_postfix_bang_slash_stays_ambiguous() {
    let half = "!".repeat(550);
    for head in ["x!", "a++", "a--", "f<T>", "(a)", "{}", "1.", "x+", "x-"] {
        verify_source(&format!("y={head}/1+({half}/;{half}0);"), false, false);
    }
}

fn typed(ty: &str) -> String {
    format!("export async function f(a: number): {ty} {{{}}}", filler())
}

#[test]
fn prescan_lex_union_return_types_pass() {
    for ty in [
        "A | null",
        "A[] | undefined",
        "Promise<A> | B",
        "A & B",
        "ns.A<B | C> | null",
    ] {
        verify_source(&typed(ty), false, true);
    }
}

#[test]
fn prescan_lex_union_return_type_is_charged() {
    verify_source(&typed(&vec!["A"; 1100].join(" | ")), false, false);
}

#[test]
fn prescan_lex_unsupported_return_types_stay_uncertified() {
    for ty in ["(A | B)[]", "A | { a: number }", "() => A", "| A | B"] {
        verify_source(&typed(ty), false, false);
    }
}

#[test]
fn prescan_lex_declaration_closers_pass() {
    for decl in [
        "interface I { a: number }",
        "export interface I<T> extends J<T>, K { a: T }",
        "class A { m() { return 1 } }",
        "export default class { }",
        "export default class extends ns.Base<T> { }",
        "export abstract class A<T> extends B<T> implements C, D { }",
        "declare class A { }",
        "enum E { A, B }",
        "export enum E { A = 1 }",
        "namespace N.M { }",
        "declare namespace N { }",
        "declare module M { }",
    ] {
        let s = format!(
            "{}function g(){{{}}}",
            format!("{decl}\n").repeat(3),
            filler()
        );
        verify_source(&s, false, true);
    }
}

#[test]
fn prescan_lex_unrecognized_headers_keep_todays_verdict() {
    for head in [
        "class A extends mixin(B) { }",
        "module.exports = { a: 1 }",
        "const enum E { A }",
        "declare module \"x\" { }",
        "declare function f(): T;",
    ] {
        verify_source(&format!("{head}{}", filler()), false, true);
    }
}

#[test]
fn prescan_lex_class_expression_is_not_a_declaration() {
    let half = "!".repeat(550);
    for prefix in [
        "class A extends class { x =",
        "export default class extends { x:",
    ] {
        let s = format!("{prefix} {half}0 }} {{ y = {half}0; }}");
        verify_source(&s, false, false);
    }
    verify_source(
        &format!("const A={half}class{{}}+{half}0;{}", filler()),
        false,
        false,
    );
    verify_source(&format!("f(class{{}},{half}{half}0);"), false, false);
}

#[test]
fn prescan_lex_declaration_body_is_not_a_list() {
    let half = "!".repeat(550);
    verify_source(
        &format!("class A {{ x = {half}0; y = {half}0; }}"),
        false,
        false,
    );
    verify_source(
        &format!("class A {{ m() {{ {half}{half}0; }} }}"),
        false,
        false,
    );
}

#[test]
fn prescan_lex_nested_declaration_does_not_reset() {
    let half = "!".repeat(550);
    verify_source(
        &function(&format!("class A {{ x = {half}0; }} {half}0;")),
        false,
        false,
    );
}

#[test]
fn prescan_lex_at_bound_parses_on_worker_stack() {
    for (head, tail, overhead) in [
        ("const r = !/;/.test('x') + ", "0;", 16),
        ("function f(): A | B { const x = ", "0; }", 13),
        ("class C { x = 1; } const x = ", "0;", 5),
    ] {
        let shape = |n| format!("{head}{}{tail}", "!".repeat(n));
        let n = MAX_DEPTH - overhead;
        let s = shape(n);
        verify_source(&s, false, true);
        verify_source(&shape(n + 1), false, false);
        std::thread::Builder::new()
            .stack_size(WORKER_STACK_SIZE)
            .spawn(move || {
                let path = RepoPath::new("src/sample.ts").unwrap();
                lower::file_on_worker(&path, s.as_bytes(), |_| SiteKind::Call).unwrap();
            })
            .unwrap()
            .join()
            .unwrap();
    }
}

#[test]
fn prescan_lex_measure_agrees_with_check() {
    // Every case above also checks the rejection against its own source mode.
    for head in REGEX_HEADS {
        let s = function(&format!("{head}{}", filler()));
        verify_source(&s, true, head.contains("=/") && !head.contains('<'));
    }
}

#[test]
fn prescan_lex_object_return_types_pass() {
    for ty in [
        "{ a: number }",
        "Promise<{ a: number; b: string }>",
        "Promise<{ nested: { value: ns.A[] }; other?: B | null }>",
    ] {
        verify_source(&typed(ty), false, true);
    }
}

#[test]
fn prescan_lex_object_return_requires_function_header() {
    let half = "!".repeat(550);
    let ternary = format!("const v = c ? f(x) : {{ a: 1 }}\n{{ {half}0; }}\n{half}0;");
    verify_source(&ternary, false, false);
    for ty in ["A", "{ a: number }"] {
        let arrow = format!("const f = (): {ty} => {{{}}};", filler());
        verify_source(&arrow, false, true);
    }
}

#[test]
fn prescan_lex_object_return_requires_separate_body() {
    for signature in [
        "function f(): { a: number };",
        "export async function f(a: number): Promise<{ a: number }>;",
    ] {
        verify_source(&format!("{signature}{}", filler()), false, false);
    }
    for ty in [
        "{ a: number ]",
        "Promise<{ a: number >}",
        "{ a: number } | B",
    ] {
        verify_source(&typed(ty), false, false);
    }
}

#[test]
fn prescan_lex_object_type_fields_are_charged() {
    let fields = "a: number;".repeat(550);
    verify_source(&typed(&format!("Promise<{{{fields}}}>")), false, false);
    let nested = format!("{}number{}", "{a:".repeat(550), "}".repeat(550));
    verify_source(&typed(&nested), false, false);
}

#[test]
fn prescan_lex_unbroken_return_expression_keeps_cost() {
    let expression = vec!["f(x)"; 300].join("+");
    verify(&format!("function f(){{return {expression};}}"), false);
}

#[test]
fn prescan_lex_return_and_throw_require_list_semicolon() {
    let half = "!".repeat(550);
    for keyword in ["return", "throw"] {
        let grouped = format!("{keyword} class {{ x = {half}0; y = {half}0; }};");
        verify_source(&function(&grouped), false, false);
        let asi = format!("{keyword} x\n{half}0\n{half}0;");
        verify_source(&function(&asi), false, false);
        let sticky = format!("if(a)x; else let y; {keyword} x; {}", filler());
        verify_source(&function(&sticky), false, false);
    }
    let block = format!("return\n{{ {half}0; {half}0; }}");
    verify_source(&function(&block), false, false);
}
