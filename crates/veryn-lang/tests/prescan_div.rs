use veryn_core::evidence::UnknownCause::DepthCap;
use veryn_lang::prescan::{MAX_TOKENS, check_source, measure_source};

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

fn divisions() -> impl Iterator<Item = String> {
    [
        "const v = Math.round((a - b) * 10) / 10;",
        "f(x) / 2;",
        "(a + b) / 2;",
        "x[0](y) / 2;",
        "f(a)(b) / 2;",
        "g<T>(x) / 2;",
        "typeof (x) / 2;",
        "if (a) (b) / 2;",
        "tag`t`(x) / 2;",
    ]
    .into_iter()
    .map(|head| format!("{head}{}", filler()))
    .chain([format!("function f() {{ return (a) / 2; {} }}", filler())])
}

#[test]
fn prescan_div_after_call_and_group_resets() {
    for source in divisions() {
        verify(&source, true);
    }
}

#[test]
fn prescan_div_after_statement_head_stays_ambiguous() {
    for head in [
        "if (a) /x/.test(b);",
        "for (;;) /x/.test(b);",
        "for (x of y) /x/.test(b);",
        "for await (x of y) /x/.test(b);",
        "with (a) /x/.test(b);",
        "do x; while (a) /x/.test(b);",
        "do x; while (a)\n/x/.test(b);",
        "while (a) /x/.test(b);",
        "if /* c */ (a) /x/.test(b);",
        "if\n(a) /x/.test(b);",
        "if // c\n(a) /x/.test(b);",
        "x.if(a) / 2;",
        "switch (a) /x/.test(b);",
        "catch (a) /x/.test(b);",
        "function (a) /x/.test(b);",
        "const f = function f(a) /x/.test(b);",
        "if ((a)) /x/.test(b);",
    ] {
        verify(&format!("{head}{}", filler()), false);
    }
}

#[test]
fn prescan_div_regex_misread_cannot_reset() {
    let prefix = "a+".repeat(450);
    let depth = "!".repeat(600);
    for statement in ["if (a) /})/.test(b);", "g(a);"] {
        verify(
            &format!("x = {prefix}(function () {{ {statement} {depth}0; }});"),
            false,
        );
    }
}

#[test]
fn prescan_div_measure_matches_multiplication() {
    for source in divisions() {
        assert_eq!(
            measure_source(source.as_bytes(), false),
            measure_source(source.replace('/', "*").as_bytes(), false)
        );
    }
}

#[test]
fn prescan_div_jsx_unchanged() {
    let s = format!("f(x) / 2;{}", filler());
    assert_eq!(check_source(s.as_bytes(), true), Err(DepthCap));
    assert_eq!(measure_source(s.as_bytes(), true).rejection, Some(DepthCap));
}
