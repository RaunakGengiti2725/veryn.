use veryn_core::{
    evidence::UnknownCause::{DepthCap, SkippedFile},
    id::{RepoPath, SiteKind},
};
use veryn_lang::{
    frontend::WORKER_STACK_SIZE,
    prescan::{MAX_BYTES, MAX_DEPTH, check, measure},
    ts::lower,
};

fn accepted(s: &str) {
    assert_eq!(check(s.as_bytes()), Ok(s));
    assert_eq!(measure(s.as_bytes()).rejection, None);
}
fn capped(s: &str) {
    assert_eq!(check(s.as_bytes()), Err(DepthCap));
    assert_eq!(measure(s.as_bytes()).rejection, Some(DepthCap));
}

fn flat(n: usize, extras: bool) -> String {
    let mut s = String::new();
    for i in 0..n {
        if extras {
            s.push_str("// () ; {}\n/* {} [] */\n");
        }
        s.push_str(&format!("export function pad{i}(v: number) {{ "));
        if extras {
            s.push_str(r#"const a = "};{"; const b = `[];`; const c = /[(){};]/; "#);
        }
        s.push_str(&format!("return v + {i}; }}\n"));
    }
    s
}

#[test]
fn prescan_flat_file_passes() {
    for n in [200, 5000] {
        accepted(&flat(n, false));
    }
    let s: String = (0..10_000)
        .map(|i| format!("const v{i} = {i};\n"))
        .collect();
    accepted(&s);
    assert_eq!(measure(s.as_bytes()).max_chain, 5);
}

#[test]
fn prescan_flat_siblings_with_comments_strings_regex_pass() {
    for n in [200, 5000] {
        accepted(&flat(n, true));
    }
}

// Last whole repetition that fits, including the fixed wrapper costs.
const FAMILIES: &[(&str, &str, &str, &str, usize)] = &[
    ("unary", "!", "x", "", 1017),
    ("prefix", "void ", "x", "", 1017),
    ("then", "x?", "x", ":x", 254),
    ("else", "x?x:", "x", "", 254),
    ("assign", "x=", "x", "", 508),
    ("arrow", "()=>", "x", "", 339),
    ("power", "x**", "x", "", 339),
    ("generic", "A<", "X", ">", 339),
    ("template", "`${", "x", "}`", 254),
    ("member", "", "x", ".x", 508),
    ("call", "", "x", "()", 1017),
    ("new", "new ", "X", "", 1017),
    ("tsx", "<X>", "x", "</X>", 145),
    ("paren", "(", "0", ")", 1024),
    ("array", "[", "0", "]", 1017),
    ("object", "({a:", "0", "})", 254),
    ("if", "if(x)", "x;", "", 340),
    ("block", "{", "x;", "}", 1022),
    ("binary", "", "x", "+x", 508),
];
fn families(extra: usize, mut visit: impl FnMut(&str, String)) {
    for &(name, left, base, right, n) in FAMILIES {
        let expr = format!(
            "{}{base}{}",
            left.repeat(n + extra),
            right.repeat(n + extra)
        );
        let source = match name {
            "generic" => format!("type T={expr};"),
            "if" | "block" | "paren" => expr,
            _ => format!("function f(){{return {expr};}}"),
        };
        visit(name, source);
    }
}

fn parse(name: &str, s: &str) {
    accepted(s);
    std::thread::scope(|scope| {
        std::thread::Builder::new()
            .stack_size(WORKER_STACK_SIZE)
            .spawn_scoped(scope, || {
                if name == "tsx" {
                    // TypeScript::handles excludes .tsx, so exercise Oxc directly.
                    let arena = oxc_allocator::Allocator::default();
                    let parsed =
                        oxc_parser::Parser::new(&arena, s, oxc_span::SourceType::tsx()).parse();
                    assert!(!parsed.fatal_error && parsed.diagnostics.is_empty());
                    let built = oxc_semantic::SemanticBuilder::new()
                        .with_build_nodes(true)
                        .with_check_syntax_error(true)
                        .build(&parsed.program);
                    assert!(built.diagnostics.is_empty());
                } else {
                    let path = RepoPath::new("src/sample.ts").unwrap();
                    lower::file_on_worker(&path, s.as_bytes(), |_| SiteKind::Call).unwrap();
                }
            })
            .unwrap()
            .join()
            .unwrap();
    });
}

#[test]
fn prescan_each_family_at_bound_parses_on_worker_stack() {
    families(0, |name, s| parse(name, &s));
}
#[test]
fn prescan_each_family_over_bound_is_depth_cap() {
    families(1, |_, s| capped(&s));
}
#[test]
fn prescan_mixed_chain_at_bound_parses_on_worker_stack() {
    let s = format!(
        "function f(){{return !!!!!{}x{};}}",
        "([({a:new (()=>".repeat(92),
        ")})])".repeat(92)
    );
    assert_eq!(measure(s.as_bytes()).max_chain, MAX_DEPTH);
    parse("mixed", &s);
    capped(&s.replace("!!!!!", "!!!!!!"));
}
#[test]
fn prescan_measure_agrees_with_check() {
    for bytes in [&[0xff][..], &vec![b' '; MAX_BYTES + 1]] {
        assert_eq!(measure(bytes).rejection, Some(SkippedFile));
        assert_eq!(check(bytes).err(), measure(bytes).rejection);
    }
    accepted("\u{feff}const a=1;");
    capped(&"x".repeat(64 * (MAX_DEPTH + 1) + 1));
    let deep = "(".repeat(MAX_DEPTH + 1);
    capped(&deep);
    let m = measure(deep.as_bytes());
    assert_eq!(m.max_bracket_depth, MAX_DEPTH + 1);
    assert_eq!(m.max_chain, MAX_DEPTH);
    capped(&")".repeat(veryn_lang::prescan::MAX_TOKENS + 1));
}
#[test]
fn prescan_semicolon_inside_open_construct_does_not_reset() {
    capped(&format!("{}x;", "if(x)y;else ".repeat(180)));
}
#[test]
fn prescan_comma_inside_open_call_does_not_reset() {
    capped(&format!("{}x{}", "f(a,".repeat(260), ")".repeat(260)));
}

#[test]
fn prescan_typed_functions_and_nested_templates_are_siblings() {
    let s: String = (0..500)
        .map(|i| {
            format!("// —\u{2028}function f{i}(x: number): string {{return `a${{`b${{x}}`}};`;}}\n")
        })
        .collect();
    accepted(&s);
}

#[test]
fn prescan_uncertain_boundaries_keep_the_cost() {
    for part in [
        "const v=1 / 2;",
        "const v=(];",
        "const v=\";const x=0;",
        "const f=()=>{if(x)y;else ",
    ] {
        capped(&format!("{part}{}", "const x=1;".repeat(300)));
    }
    accepted(&format!("function f(){{return {};}}", "f(x);".repeat(300)));
}
