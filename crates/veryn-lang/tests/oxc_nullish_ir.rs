use veryn_core::{
    evidence::UnknownCause,
    id::{RepoPath, SiteKind},
    ir::{Instr, Terminator},
};
use veryn_lang::ts::lower::{Lowered, file};

fn lower(body: &str) -> Result<Lowered, UnknownCause> {
    let source = format!("function test(a,b,B,x,y,h,f,g,k){{{body}}}");
    file(&RepoPath::new("a.ts").unwrap(), source.as_bytes(), |_| {
        SiteKind::Call
    })
}

// Compare the entire block list so an extra evaluation on any path fails.
fn blocks(body: &str) -> String {
    let text = lower(body).unwrap().module.to_text();
    text.split_once("bb0:\n").unwrap().1.trim_end().to_owned()
}

fn expr(e: &str) -> String {
    blocks(&format!("return {e};"))
}

#[test]
fn ir_nullish_join() {
    assert_eq!(
        blocks("const id = a.x ?? b.y; return id;"),
        r#"  %t0 = proj a.x
  %t1 = is_nullish %t0
  branch %t1 -> bb1, bb2
bb1:
  %t2 = proj b.y
  <join> = %t2
  goto bb3
bb2:
  <join> = %t0
  goto bb3
bb3:
  id = <join>
  return id"#
    );
}

#[test]
fn ir_nullish_right_calls_on_one_arm() {
    assert_eq!(
        blocks("const r = a ?? f(x); return r;"),
        r##"  %t0 = is_nullish a
  branch %t0 -> bb1, bb2
bb1:
  %t1 = call dynamic(f)(x) @call/"f"#0
  <join> = %t1
  goto bb3
bb2:
  <join> = a
  goto bb3
bb3:
  r = <join>
  return r"##
    );
}

#[test]
fn ir_optional_member() {
    assert_eq!(
        expr("a?.b"),
        r#"  %t0 = is_nullish a
  branch %t0 -> bb1, bb2
bb1:
  <join> = undefined
  goto bb3
bb2:
  %t1 = proj a.b
  <join> = %t1
  goto bb3
bb3:
  return <join>"#
    );
    assert_eq!(expr("a?.b!"), expr("a?.b"));
    assert_eq!(expr("a?.['b']"), expr("a?.b"));
    assert_eq!(expr("a?.b!.c"), expr("a?.b.c"));
    assert!(expr("a?.b.c").contains("proj %t1.c\n  <join>"));
    assert!(expr("(a?.b).c").contains("bb3:\n  %t2 = proj <join>.c"));
    assert_eq!(
        expr("a?.[g(x)]"),
        r##"  %t0 = is_nullish a
  branch %t0 -> bb1, bb2
bb1:
  <join> = undefined
  goto bb3
bb2:
  %t1 = call dynamic(g)(x) @call/"g"#0
  %t2 = unsupported ComputedRead(a, %t1)
  <join> = %t2
  goto bb3
bb3:
  return <join>"##
    );
}

#[test]
fn ir_optional_call_and_arguments_bypassed() {
    for (e, base, callee) in [
        ("h?.m(g(x))", "h", "opaque.method(h).m"),
        ("f?.(g(x))", "f", "dynamic(f)"),
    ] {
        assert_eq!(
            expr(e),
            format!(
                r##"  %t0 = is_nullish {base}
  branch %t0 -> bb1, bb2
bb1:
  <join> = undefined
  goto bb3
bb2:
  %t1 = call dynamic(g)(x) @call/"g"#0
  %t2 = call {callee}(%t1) @call/"<dynamic>"#0
  <join> = %t2
  goto bb3
bb3:
  return <join>"##
            )
        );
    }
    assert_eq!(
        expr("a?.b?.c"),
        r#"  %t0 = is_nullish a
  branch %t0 -> bb1, bb2
bb1:
  <join> = undefined
  goto bb4
bb2:
  %t1 = proj a.b
  %t2 = is_nullish %t1
  branch %t2 -> bb1, bb3
bb3:
  %t3 = proj %t1.c
  <join> = %t3
  goto bb4
bb4:
  return <join>"#
    );
    assert!(
        expr("a?.b?.(g(x))")
            .contains("is_nullish %t1\n  branch %t2 -> bb1, bb3\nbb3:\n  %t3 = call dynamic(g)")
    );
    assert!(expr("a?.m(a=b)").contains("%t1 = a\n  a = b\n  %t2 = call opaque.method(%t1).m(a)"));
    assert_eq!(expr("f()?.m(x)").matches("call dynamic(f)").count(), 1);
}

#[test]
fn ir_pure_operators() {
    for op in [
        "-", "*", "/", "%", "**", "<", ">", "<=", ">=", "==", "!=", "===", "!==", "&", "|", "^",
        "<<", ">>", ">>>",
    ] {
        assert_eq!(
            expr(&format!("f(x) {op} g(y)")),
            r##"  %t0 = call dynamic(f)(x) @call/"f"#0
  %t1 = call dynamic(g)(y) @call/"g"#0
  %t2 = unsupported Operator()
  return %t2"##,
            "{op}"
        );
        assert_eq!(
            expr(&format!("a {op} (a=b)")),
            "  %t0 = a\n  a = b\n  %t1 = unsupported Operator()\n  return %t1",
            "{op}"
        );
    }
    for op in ["-", "+", "~", "typeof", "void"] {
        assert_eq!(
            expr(&format!("{op} f(x)")),
            r##"  %t0 = call dynamic(f)(x) @call/"f"#0
  %t1 = unsupported Operator()
  return %t1"##,
            "{op}"
        );
    }
}

#[test]
fn ir_unchanged_forms() {
    for (e, reason, args) in [
        ("a + b", "Operator", "a, b"),
        ("a in b", "Expression", "a, b"),
        ("a instanceof B", "Expression", "a, B"),
    ] {
        assert_eq!(
            expr(e),
            format!("  %t0 = unsupported {reason}({args})\n  return %t0")
        );
        let out = lower(&format!("return {e};")).unwrap();
        let map = &out.locations[out.module.functions()[0].key()];
        assert_eq!(map.non_literal_strings.len(), usize::from(e == "a + b"));
    }
    for e in ["delete a.b", "delete a?.b", "x ??= y"] {
        assert_eq!(expr(e), "  unknown Expression");
    }
    assert_eq!(
        lower("return a?.b = y;").unwrap_err(),
        UnknownCause::ParseError
    );
}

#[test]
fn previously_rejected_chains_keep_surrounding_calls() {
    for (body, count) in [
        ("x?.run(); save(x)", 2),
        ("label: {x?.run()} save(x)", 2),
        ("start(); if(x){const y=x ? x?.m() : x;} save(x)", 3),
    ] {
        let out = lower(body).unwrap();
        let f = &out.module.functions()[0];
        assert_eq!(
            f.blocks()
                .iter()
                .flat_map(|b| b.instrs())
                .filter(|i| matches!(i, Instr::Call { .. }))
                .count(),
            count
        );
        assert!(
            f.blocks()
                .iter()
                .all(|b| !matches!(b.terminator(), Terminator::Unknown(_)))
        );
    }
}
