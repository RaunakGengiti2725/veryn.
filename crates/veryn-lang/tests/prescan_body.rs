use veryn_core::{
    evidence::UnknownCause::DepthCap,
    id::{RepoPath, SiteKind},
};
use veryn_lang::{
    frontend::WORKER_STACK_SIZE,
    prescan::{MAX_DEPTH, MAX_TOKENS, check, measure},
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
fn filler() -> String {
    (0..(3 * MAX_TOKENS).div_ceil(5))
        .map(|i| format!("const v{i}={i};\n"))
        .collect()
}
fn function(body: &str) -> String {
    format!("export function f(){{{body}}}")
}
#[test]
fn prescan_body_long_function_passes() {
    verify(&function(&filler()), true);
}
#[test]
fn prescan_body_sibling_closures_pass() {
    verify(
        &function(&r#"app.get("/x", async (req) => { const a = req; });"#.repeat(120)),
        true,
    );
}
#[test]
fn prescan_module_expression_statements_pass() {
    verify(&r#"router.get("/x", h);"#.repeat(400), true);
}
#[test]
fn prescan_body_after_return_keeps_cost_control() {
    verify(&function(&"f(x);".repeat(300)), true);
}
#[test]
fn prescan_body_generic_return_type_passes() {
    for ty in [
        "Promise<Array<number>>",
        "ns.Promise<A<B<C[] | D & E>,F>>[]",
        "Promise<void>",
    ] {
        verify(
            &format!("export async function f(a: number): {ty} {{{}}}", filler()),
            true,
        );
    }
}
#[test]
fn prescan_return_type_literal_with_separate_body_passes() {
    verify(
        &format!(
            "export async function f(a: number): Promise<{{ a: number }}> {{{}}}",
            filler()
        ),
        true,
    );
}

fn chain(n: usize) -> String {
    function(&format!(
        "{}const a={}x;",
        "f();".repeat(100),
        "!".repeat(n)
    ))
}
fn arrows(n: usize) -> String {
    format!("{}x;{}", "const f=()=>{a();b();".repeat(n), "};".repeat(n))
}
fn blocks(n: usize) -> String {
    format!("{}x;", "if(a){} else ".repeat(n))
}
fn naked(n: usize) -> String {
    format!("{}x;", "if(a)x; else ".repeat(n))
}
fn loops(n: usize) -> String {
    format!("{}x;{}", "do ".repeat(n), " while(a);".repeat(n))
}

type Shape = fn(usize) -> String;
fn boundary(shape: Shape, n: usize) {
    verify(&shape(n), true);
    verify(&shape(n + 1), false);
}
// Non-closer costs: 10 fixed tokens around the unary chain, 7 per
// arrow header plus a 4-token call, and 2 for the terminal statement.
// A braced conditional or do/while costs 5, an unbraced conditional 6.
const CHAIN: usize = MAX_DEPTH - 10;
const ARROWS: usize = (MAX_DEPTH - 4) / 7;
const BLOCKS: usize = (MAX_DEPTH - 2) / 5;
const NAKED: usize = (MAX_DEPTH - 2) / 6;
const LOOPS: usize = (MAX_DEPTH - 2) / 5;
#[test]
fn prescan_body_single_statement_still_capped() {
    boundary(chain, CHAIN);
}
#[test]
fn prescan_body_reset_is_to_baseline_not_zero() {
    boundary(arrows, ARROWS);
}
#[test]
fn prescan_else_if_chain_accumulates() {
    boundary(blocks, BLOCKS);
    boundary(naked, NAKED);
    verify(
        &naked(NAKED + 1).replace("; else", "; /* gap */ else"),
        false,
    );
}
#[test]
fn prescan_do_while_chain_accumulates() {
    boundary(loops, LOOPS);
}
#[test]
fn prescan_fake_boundaries_do_not_reset() {
    // Counting the object's contents puts this chain over the limit by
    // two. Mistaking it for a block drops three non-closing tokens.
    verify(
        &format!(
            "{}({{a:1}}){};",
            "!".repeat(MAX_DEPTH / 2),
            ".b".repeat(MAX_DEPTH / 4 - 2)
        ),
        false,
    );
    for middle in [
        "';}'",
        "\";}\"",
        "\u{60}x${a};}\u{60}",
        "/* ;} */x",
        "// ;}\nx",
        "(/[;}]/)",
        "({a:1})",
        "foo(x,y)",
        "foo(x;y)",
        "({a:1;b:2})",
    ] {
        verify(
            &format!(
                "{}{}{};",
                "!".repeat(MAX_DEPTH / 2),
                middle,
                ".b".repeat(MAX_DEPTH / 4)
            ),
            false,
        );
    }
    verify(
        &format!("const r=/[;}}]/{};", " .b".repeat(MAX_DEPTH / 2 - 3)),
        false,
    );
}
#[test]
fn prescan_ambiguous_slash_stops_certification() {
    for head in ["f() / y;", "x / y;", "{} / y;", "x = <T/>;", "x = (];"] {
        verify(&function(&format!("{head}{}", filler())), false);
    }
}
#[test]
fn prescan_asi_is_not_a_boundary() {
    for prefix in ["return x;", "throw x;"] {
        verify(&function(&format!("{prefix}{}", filler())), true);
    }
    for prefix in ["if(a)x; else let y;", "if(a)x; else class Y{}"] {
        verify(&function(&format!("{prefix}{}", filler())), false);
    }
    for prefix in ["type T=()=>{", "const f:()=>{"] {
        verify(
            &format!("{prefix}{}}};", "a:number;".repeat(MAX_TOKENS)),
            false,
        );
    }
    verify(&function(&filler().replace(';', "")), false);
}
#[test]
fn prescan_body_at_bound_parses_on_worker_stack() {
    for (shape, n) in [
        (chain as Shape, CHAIN),
        (arrows, ARROWS),
        (blocks, BLOCKS),
        (naked, NAKED),
        (loops, LOOPS),
    ] {
        let s = shape(n);
        verify(&s, true);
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
fn prescan_body_measure_agrees_with_check() {
    // Every case in this file uses verify, including both sides of each boundary.
    for s in [
        String::new(),
        filler(),
        function(&filler()),
        arrows(ARROWS + 1),
        chain(CHAIN + 1),
    ] {
        assert_eq!(measure(s.as_bytes()).rejection, check(s.as_bytes()).err());
    }
}

fn verify_source(s: &str, jsx: bool, ok: bool) {
    use veryn_lang::prescan::{check_source, measure_source};
    let result = check_source(s.as_bytes(), jsx);
    let stats = measure_source(s.as_bytes(), jsx);
    assert_eq!(stats.rejection, result.as_ref().err().copied());
    assert_eq!(result, if ok { Ok(s) } else { Err(DepthCap) });
    if jsx {
        assert_eq!(stats, measure(s.as_bytes()));
        verify(s, ok);
    }
}

#[test]
fn prescan_ts_generics_keep_certifying() {
    let source = format!("const m = new Map<string, number>();{}", filler());
    std::thread::Builder::new()
        .stack_size(WORKER_STACK_SIZE)
        .spawn(move || {
            for file in ["src/generic.ts", "src/generic.mts", "src/generic.cts"] {
                let path = RepoPath::new(file).unwrap();
                lower::file_on_worker(&path, source.as_bytes(), |_| SiteKind::Call).unwrap();
            }
        })
        .unwrap()
        .join()
        .unwrap();
    for head in [
        "const m = new Map<string, number>();",
        "many<Row>(items);",
        "const x: Foo<T> = y;",
        "if (n < max) work();",
    ] {
        verify_source(&format!("{head}{}", filler()), false, true);
    }
}
#[test]
fn prescan_jsx_mode_angle_stops() {
    verify_source(
        &format!("const m = new Map<string, number>();{}", filler()),
        true,
        false,
    );
}
#[test]
fn prescan_jsx_text_semicolons_never_reset() {
    // Few closing tags so a wrong grammar cannot fail on the suffix alone.
    verify_source(
        &format!("const v=<a><a>{}</a></a>;", ";".repeat(MAX_TOKENS)),
        true,
        false,
    );
    let n = MAX_TOKENS / 4;
    verify_source(
        &format!("const v={}text{};", "<a>;".repeat(n), "</a>".repeat(n)),
        true,
        false,
    );
}
#[test]
fn prescan_typed_arrow_bodies_are_lists() {
    let body =
        "app.get('/x', async (req: A, res: B): Promise<void> => { const a=req; });".repeat(120);
    verify_source(&function(&body), false, true);
    for (start, end) in [
        ("const f=(req: A,res: B)=>{", "};"),
        ("const f=async(x): Promise<void> => {", "};"),
        ("const o={handler:async(req)=>{", "}};"),
    ] {
        verify_source(&format!("{start}{}{end}", filler()), false, true);
    }
}

#[test]
fn prescan_division_after_word_is_not_regex() {
    for word in [
        "typeof",
        "instanceof",
        "in",
        "of",
        "new",
        "delete",
        "void",
        "case",
        "do",
        "else",
        "yield",
        "await",
    ] {
        verify_source(&format!("{word} /[;}}]/;{}", filler()), false, true);
    }
    for head in ["a / b;", "const v=1 / 2;", "a[0] / b;"] {
        verify_source(&format!("{head}{}", filler()), false, true);
    }
}
#[test]
fn prescan_division_after_paren_still_stops() {
    verify_source(&format!("f() / b;{}", filler()), false, true);
    verify_source(&format!("{{}} / b;{}", filler()), false, false);
}

#[test]
fn prescan_ts_mode_uncertain_boundaries() {
    for (part, ok) in [
        ("const v=1 / 2;", true),
        ("const v=(];", false),
        ("const v=\";const x=0;", false),
        // An unbraced lexical declaration after else requires recovery.
        // No sibling boundary is certified for the remaining open list.
        ("const f=()=>{if(x)y;else ", false),
    ] {
        verify_source(&format!("{part}{}", "const x=1;".repeat(300)), false, ok);
    }
}

#[test]
fn prescan_ts_mode_deep_type_literal_caps() {
    let n = MAX_DEPTH + 1;
    verify_source(
        &format!("let x: {}number{};", "{a:".repeat(n), "}".repeat(n)),
        false,
        false,
    );
}

#[test]
fn prescan_ts_mode_paren_and_brace_slash_stay_ambiguous() {
    verify_source(&format!("(x) / b;{}", filler()), false, true);
    verify_source(&format!("const v={{}} / b;{}", filler()), false, false);
}
