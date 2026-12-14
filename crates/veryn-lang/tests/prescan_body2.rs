use veryn_core::{
    evidence::UnknownCause::DepthCap,
    id::{RepoPath, SiteKind},
};
use veryn_lang::{
    frontend::WORKER_STACK_SIZE,
    prescan::{MAX_DEPTH, MAX_TOKENS, check_source, measure_source},
    ts::lower,
};

fn verify(s: &str, ok: bool) {
    let result = check_source(s.as_bytes(), false);
    let stats = measure_source(s.as_bytes(), false);
    assert_eq!(stats.rejection, result.as_ref().err().copied());
    assert_eq!(
        result.err(),
        (!ok).then_some(DepthCap),
        "{stats:?}: {}",
        &s[..s.len().min(90)]
    );
}

fn filler() -> String {
    (0..(3 * MAX_TOKENS).div_ceil(5))
        .map(|i| format!("const v{i}={i};\n"))
        .collect()
}

fn members(end: &str) -> String {
    let fields: String = (0..350).map(|i| format!("x{i} = {i}{end}\n")).collect();
    format!("m() {{ return 1; }} get value() {{ return 2; }} {fields}")
}

#[test]
fn prescan_class_body_members_reset() {
    for head in [
        "class A",
        "const A = class",
        "class A<T> extends ns.B<T> implements C, D",
    ] {
        verify(&format!("{head} {{ {} }};", members(";")), true);
    }
    let methods: String = (0..300)
        .map(|i| format!("m{i}() {{ return 1; }} get x{i}() {{ return 2; }}"))
        .collect();
    verify(&format!("class A {{ {methods} }}"), true);
    verify(&format!("class A extends mixin(B) {{ {methods} }}"), false);
}

#[test]
fn prescan_class_heritage_keeps_body_plain() {
    for base in ["mixin({a: 1})", "class {}", "(() => B)()", "f(/x/)"] {
        verify(
            &format!("class A extends {base} {{ {} }}", members(";")),
            false,
        );
    }
}

#[test]
fn prescan_class_property_without_semicolon_keeps_cost() {
    verify(&format!("class A {{ {} }}", members("")), false);
    let half = "!".repeat(550);
    for (head, end) in [("class A", ""), ("class A extends mixin(B)", ";")] {
        let body = format!("x = {half}0{end}\ny = {half}0{end}");
        verify(&format!("{head} {{ {body} }}"), false);
        verify(
            &format!("function f() {{ {head} {{ x = {half}0{end} }} {half}0; }}"),
            false,
        );
        for keyword in ["return", "throw"] {
            let anonymous = head.replace("class A", "class");
            verify(
                &format!("function f() {{ {keyword} {anonymous} {{ {body} }}; }}"),
                false,
            );
        }
    }
}

#[test]
fn prescan_body2_keeps_expression_ancestors() {
    let half = "!".repeat(550);
    for expr in ["class { x=1; m() {} }", "function () { x; }"] {
        verify(&format!("const x={half}({expr})+{half}0;"), false);
        verify(
            &format!("function f() {{ return {half}({expr})+{half}0; }}"),
            false,
        );
    }
    for key in ["[key]", "static x", "accessor x", "@dec x"] {
        verify(&format!("class C {{ a={half}0\n{key}={half}0; }}"), false);
    }
}

#[test]
fn prescan_body2_uncertain_headers_keep_charging() {
    for head in [
        "switch(x]".to_string(),
        "const f = function (x]".to_string(),
        "function f<T extends {a: T]>()".to_string(),
        "function f<T = () => U>()".to_string(),
        "namespace\nN".to_string(),
        format!("function f<T{}>()", " ".repeat(4096)),
    ] {
        verify(&format!("{head} {{ {} }}", filler()), false);
    }
    for base in ["B<{a: T}>".to_string(), format!("B{}", " ".repeat(4096))] {
        verify(
            &format!("class A extends {base} {{ {} }}", members(";")),
            false,
        );
    }
}

#[test]
fn prescan_switch_cases_reset() {
    let cases: String = (0..350).map(|i| format!("case {i}: x(); break;")).collect();
    verify(&format!("switch(x) {{ {cases} }}"), true);
    verify(
        &format!("switch(x) {{ case 0: {}0; }}", "!".repeat(MAX_DEPTH)),
        false,
    );
}

fn shape(head: &str, n: usize) -> String {
    format!("{head}{}0; }}", "!".repeat(n))
}

#[test]
fn prescan_switch_case_frame_is_charged() {
    for (head, n) in [("if(x){x;", 1018), ("switch(x){case 0:x;", 1017)] {
        verify(&shape(head, n), true);
        verify(&shape(head, n + 1), false);
    }
}

#[test]
fn prescan_function_expression_body_resets() {
    for (head, tail) in [
        ("const f = function ()", ";"),
        ("call(function named()", ");"),
        ("const f = async function ()", ";"),
        ("const f = function* g()", ";"),
        ("const f = function (): { a: T }", ";"),
    ] {
        verify(&format!("{head} {{ {} }}{tail}", filler()), true);
    }
    verify(
        &format!("const f = function (): [T, U] {{ {} }};", filler()),
        false,
    );
}

#[test]
fn prescan_generic_function_declaration_resets() {
    for prefix in ["", "export ", "export default ", "async ", "declare "] {
        verify(
            &format!(
                "{prefix}function f<T extends {{a: string}}, U = Map<K, V>>(x: T): U {{ {} }}",
                filler()
            ),
            true,
        );
    }
    for params in [
        "<T".to_string(),
        format!("<T = {}V{}>", "A<".repeat(128), ">".repeat(128)),
    ] {
        verify(&format!("function f{params}() {{ {} }}", filler()), false);
    }
}

#[test]
fn prescan_namespace_body_resets() {
    for head in [
        "namespace A.B",
        "module A",
        "declare namespace X",
        "declare module \"x\"",
        "declare global",
        "export namespace N",
    ] {
        verify(&format!("{head} {{ {} }}", filler()), true);
    }
}

#[test]
fn prescan_module_expression_is_not_namespace() {
    verify(
        &format!("module.exports = {{ {} }}", "x: 1,".repeat(350)),
        false,
    );
    for head in ["namespace(x)", "module\nA", "namespace.X", "module = X"] {
        verify(&format!("{head} {{ {} }}", filler()), false);
    }
}

#[test]
fn prescan_body2_worker_stack() {
    for (head, n) in [
        ("class A { x=1; y=", 1017),
        ("switch(x){case 0:x;", 1017),
        ("const f=function(){x;", 1016),
        ("function f<T>(){x;", 1015),
        ("namespace N {x;", 1019),
    ] {
        let s = shape(head, n);
        verify(&s, true);
        verify(&shape(head, n + 1), false);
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
