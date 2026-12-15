//! Array-pattern declarations and implicit-only catch payloads lower to
//! fresh Unsupported values instead of stopping the function.
use super::*;

fn lower_at(path: &str, source: &str) -> Lowered {
    let path = RepoPath::new(path).unwrap();
    let out = file(&path, source.as_bytes(), |_| SiteKind::Call).unwrap();
    assert_eq!(
        out,
        file(&path, source.as_bytes(), |_| SiteKind::Call).unwrap()
    );
    out
}

fn function(out: &Lowered) -> &FunctionIr {
    &out.module.functions()[0]
}

fn no_stop(f: &FunctionIr, text: &str) {
    assert!(
        !f.blocks()
            .iter()
            .any(|b| matches!(b.terminator(), Terminator::Unknown(_))),
        "{text}"
    );
}

fn call<'f>(f: &'f FunctionIr, hint: &str) -> Option<&'f Instr> {
    instructions(f).find(|i| matches!(i, Instr::Call { site, .. } if site.callee_hint() == hint))
}

fn call_dst(f: &FunctionIr, hint: &str) -> LocalId {
    match call(f, hint) {
        Some(Instr::Call { dst, .. }) => *dst,
        _ => panic!("no call to {hint}"),
    }
}

// The single plain-assignment source of a local, if there is exactly one.
fn assigned_from(f: &FunctionIr, local: LocalId) -> Option<LocalId> {
    let sources: Vec<_> = instructions(f)
        .filter_map(|i| match i {
            Instr::Assign {
                dst,
                src: Operand::Local(src),
            } if *dst == local => Some(*src),
            _ => None,
        })
        .collect();
    (sources.len() == 1).then(|| sources[0])
}

fn destructured(f: &FunctionIr) -> Vec<(LocalId, Vec<Operand>)> {
    instructions(f)
        .filter_map(|i| match i {
            Instr::Unsupported {
                dst: Some(dst),
                reason: Reason::Destructuring,
                operands,
            } => Some((*dst, operands.clone())),
            _ => None,
        })
        .collect()
}

fn check_array_pattern(out: &Lowered) {
    let text = out.module.to_text();
    let f = function(out);
    no_stop(f, &text);
    let values = destructured(f);
    assert_eq!(values.len(), 3, "{text}");
    // The initializer is lowered once into one source local, the only
    // operand of every element value.
    let load = call_dst(f, "load");
    let Some(Instr::Assign {
        dst: source,
        src: Operand::Local(from),
    }) = instructions(f)
        .find(|i| matches!(i, Instr::Assign { src: Operand::Local(src), .. } if *src == load))
    else {
        panic!("{text}")
    };
    assert_eq!(*from, load);
    for (_, operands) in &values {
        assert_eq!(operands, &vec![Operand::Local(*source)], "{text}");
    }
    let dsts: BTreeSet<_> = values.iter().map(|(d, _)| *d).collect();
    assert_eq!(
        dsts.len(),
        3,
        "element values are pairwise distinct: {text}"
    );
    // The call after the declaration is emitted and reads a, b and r, each
    // bound to its own element value.
    let Some(Instr::Call { args, .. }) = call(f, "after") else {
        panic!("{text}")
    };
    let read: BTreeSet<_> = args
        .iter()
        .map(|a| {
            let Operand::Local(slot) = a else {
                panic!("{text}")
            };
            assigned_from(f, *slot).expect("bound once")
        })
        .collect();
    assert_eq!(read, dsts, "{text}");
}

#[test]
fn array_pattern_binds_fresh_values() {
    check_array_pattern(&lower_at(
        "src/workspace.ts",
        "async function f(){const [a, , b, ...r] = load(); after(a, b, r)}",
    ));
}

#[test]
fn array_pattern_twins_still_stop() {
    for body in [
        "const [a = 1] = x; after(a)",
        "const [[a]] = x; after(a)",
        "var [a] = x; after(a)",
        "let a, b; [a, b] = x; after(a)",
        "const [a, ...[b]] = x; after(a)",
        "const [a, {b}] = x; after(a)",
    ] {
        let out = lower_at("src/workspace.ts", &format!("function f(x){{{body}}}"));
        let f = function(&out);
        assert!(
            f.blocks()
                .iter()
                .any(|b| b.terminator() == &Terminator::Unknown(Reason::Destructuring)),
            "{body}\n{}",
            out.module.to_text()
        );
        assert!(call(f, "after").is_none(), "{body}");
        // At most today's single stop record, never per-element values.
        assert!(destructured(f).len() <= 1, "{body}");
    }
}

fn check_catch_payload(out: &Lowered) {
    let text = out.module.to_text();
    let f = function(out);
    no_stop(f, &text);
    let payloads: Vec<_> = instructions(f)
        .filter_map(|i| match i {
            Instr::Unsupported {
                dst: Some(dst),
                reason: Reason::ExceptionHandling,
                operands,
            } => Some((*dst, operands.clone())),
            _ => None,
        })
        .collect();
    assert_eq!(payloads.len(), 1, "{text}");
    let (payload, operands) = &payloads[0];
    assert!(operands.is_empty(), "{text}");
    let Some(Instr::Call { args, .. }) = call(f, "log") else {
        panic!("{text}")
    };
    assert_eq!(args, &vec![Operand::Local(*payload)], "{text}");
    // Never a constant: no instruction writes a constant into the payload.
    assert!(
        !instructions(f)
            .any(|i| matches!(i, Instr::Assign { dst, src: Operand::Const(_) } if dst == payload)),
        "{text}"
    );
    assert!(call(f, "after").is_some(), "{text}");
}

#[test]
fn catch_implicit_payload_is_fresh_value() {
    check_catch_payload(&lower_at(
        "src/workspace.ts",
        "async function f(){try { await risky() } catch (e) { log(e) } after()}",
    ));
}

#[test]
fn catch_mixed_paths_still_fail_closed() {
    // Today's outcome: an explicit throw and an implicit failure share the
    // handler, so the binding stays opaque and reading it ends the catch
    // entry in Unknown(ControlFlow) before `log` is emitted.
    let out = lower_at(
        "src/workspace.ts",
        "async function f(c, x){try { if (c) throw x; await risky() } catch (e) { log(e) } after()}",
    );
    assert_eq!(out.module.to_text(), MIXED);
}

// Measured with the handler code before this change: the explicit throw
// and the await share one handler, the binding stays opaque and the read
// of `e` stops the catch entry.
const MIXED: &str = "module \"src/workspace.ts\"\n\nfn src/workspace.ts::f [d=0] (c, x) partial\nbb0:\n  branch c -> bb1, bb2\nbb1:\n  <throw> = x\n  goto bb3\nbb2:\n  %t0 = call opaque.global().risky() @call/\"risky\"#0\n  %t1 = await %t0\n  region [0, 1] normal bb4, unwind bb3\nbb3:\n  unknown ControlFlow\nbb4:\n  unknown ControlFlow\n";

#[test]
fn js_array_pattern_and_catch_payload_twins() {
    // JavaScript files never reach the Oxc lowering (they take the shared
    // tree-sitter route), so the fixes apply to TypeScript module forms.
    let js = RepoPath::new("src/r.js").unwrap();
    assert_eq!(
        file(&js, b"function f(){}", |_| SiteKind::Call),
        Err(UnknownCause::SkippedFile)
    );
    check_array_pattern(&lower_at(
        "src/r.mts",
        "async function f(){const [a, , b, ...r] = load(); after(a, b, r)}",
    ));
    check_catch_payload(&lower_at(
        "src/r.mts",
        "async function f(){try { await risky() } catch (e) { log(e) } after()}",
    ));
}
