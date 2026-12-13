//! Wave 1 grammar contracts for Kotlin, Rust and Swift. The shared checks
//! run unchanged; local assertions cover what a grammar does not expose as
//! a field: positional receivers, safe navigation and optional chaining,
//! argument labels, trailing lambdas, the question mark operator and macros.
//! These are syntax contracts only, never semantic verdicts.
use crate::{
    Case, Check, Op, Owned, Profile, Role, char_column, check_all, check_calls, check_fields,
    check_operands, check_operands_used, children, coords, grammar_of, locate, parse,
    parse_error_only, remove_subtree, resolve,
};
use std::collections::BTreeMap;
use tree_sitter::Node;
use veryn_core::{evidence::UnknownCause, id::RepoPath};
use veryn_lang::universal::{self, Grammar, SyntaxIndex};

fn wave_profiles() -> [&'static Profile; 3] {
    [
        &super::kotlin::PROFILE,
        &super::rust::PROFILE,
        &super::swift::PROFILE,
    ]
}

macro_rules! need {
    ($cond:expr, $($msg:tt)+) => {
        if !$cond {
            return Err(format!($($msg)+));
        }
    };
}

/// Grammars whose member access has no receiver field: the receiver is the
/// first named child of that node kind.
const POSITIONAL: &[(&str, &str)] = &[("kotlin", "navigation_expression")];

fn first_named(n: Node<'_>) -> Option<Node<'_>> {
    let mut cursor = n.walk();
    n.named_children(&mut cursor).find(|c| !c.is_extra())
}

fn positional<'t>(p: &Profile, n: Node<'t>) -> Option<Node<'t>> {
    if POSITIONAL.contains(&(p.id, n.kind())) {
        first_named(n)
    } else {
        None
    }
}

/// Every Receiver occurrence is the receiver child its operation actually
/// has, by field or by position, and every positional receiver the tree
/// provides is selected exactly once.
fn check_receivers(p: &Profile, case: &Case<'_>) -> Result<usize, String> {
    let language = (p.language)();
    let tree = parse(&language, case.source)?;
    let nodes = resolve(&language, &tree, case)?;
    let id = case.id;
    let mut checked = 0;
    for (i, occ) in case.ops.iter().enumerate() {
        if occ.role != Role::Receiver {
            continue;
        }
        let j = occ
            .of
            .ok_or_else(|| format!("{id} #{i}: receiver without an operation"))?;
        let top = nodes[j].0;
        let actual = p
            .receivers
            .iter()
            .filter(|(k, _)| *k == top.kind())
            .find_map(|(_, f)| top.child_by_field_name(f))
            .or_else(|| positional(p, top));
        need!(
            actual.is_some_and(|a| a.id() == nodes[i].0.id()),
            "{id} #{i}: receiver is not the actual receiver child of {}",
            top.kind()
        );
        checked += 1;
    }
    for (i, (node, _)) in nodes.iter().enumerate() {
        let Some(receiver) = positional(p, *node) else {
            continue;
        };
        let hits: Vec<_> = children(case, i)
            .filter(|(_, o)| o.role == Role::Receiver)
            .map(|(k, _)| k)
            .collect();
        need!(
            hits.len() == 1 && nodes[hits[0]].0.id() == receiver.id(),
            "{id} #{i}: positional receiver {:?} of {} is not selected exactly, found {hits:?}",
            &case.source[receiver.byte_range()],
            node.kind()
        );
        checked += 1;
    }
    Ok(checked)
}

/// Whether `n` has an anonymous child spelled `token`, optionally in `field`.
fn has_token(n: Node<'_>, token: &str, field: Option<&str>) -> bool {
    let mut cursor = n.walk();
    if !cursor.goto_first_child() {
        return false;
    }
    loop {
        let c = cursor.node();
        if !c.is_named() && c.kind() == token && (field.is_none() || cursor.field_name() == field) {
            return true;
        }
        if !cursor.goto_next_sibling() {
            return false;
        }
    }
}

/// Grammar-specific shapes on the precise nodes, counted by name.
fn check_shapes(p: &Profile, case: &Case<'_>) -> Result<BTreeMap<&'static str, usize>, String> {
    let language = (p.language)();
    let tree = parse(&language, case.source)?;
    let nodes = resolve(&language, &tree, case)?;
    let id = case.id;
    let selected = |n: Node<'_>| nodes.iter().position(|(m, _)| m.id() == n.id());
    let mut counts = BTreeMap::new();
    let mut bump = |k: &'static str| *counts.entry(k).or_insert(0) += 1;
    for (i, (occ, (node, range))) in case.ops.iter().zip(&nodes).enumerate() {
        match (p.id, node.kind()) {
            // Safe navigation is a distinct token, and only it is a gap.
            ("kotlin", "navigation_expression") => {
                let safe = has_token(*node, "?.", None);
                need!(
                    safe != has_token(*node, ".", None),
                    "{id} #{i}: navigation is neither normal nor safe"
                );
                need!(
                    safe == occ.gap,
                    "{id} #{i}: safe navigation {safe} but gap {}",
                    occ.gap
                );
                bump(if safe { "safe" } else { "plain" });
            }
            // The Elvis fallback keeps its argument as a selected operand.
            ("kotlin", "binary_expression") if occ.gap => {
                let op = node
                    .child_by_field_name("operator")
                    .map(|o| &case.source[o.byte_range()]);
                if op == Some("?:") {
                    let right = node
                        .child_by_field_name("right")
                        .ok_or_else(|| format!("{id} #{i}: Elvis without fallback"))?;
                    let k = selected(right)
                        .ok_or_else(|| format!("{id} #{i}: Elvis fallback not selected"))?;
                    need!(
                        case.ops[k].op == Op::Call
                            && case.ops[k].of == Some(i)
                            && children(case, k).any(|(a, _)| {
                                children(case, a).any(|(_, o)| o.role == Role::Argument)
                            }),
                        "{id} #{i}: Elvis fallback call or its argument is not preserved"
                    );
                    bump("elvis");
                }
            }
            ("kotlin" | "swift", "lambda_literal") => {
                let owner = node.parent().map(|q| q.kind());
                let call = node.parent().and_then(|q| q.parent());
                need!(
                    call.is_some_and(|c| c.kind() == "call_expression")
                        && owner
                            == Some(if p.id == "kotlin" {
                                "annotated_lambda"
                            } else {
                                "call_suffix"
                            }),
                    "{id} #{i}: trailing lambda owner {owner:?}"
                );
                bump("trailing");
            }
            ("rust", "call_expression") if occ.op == Op::Call => {
                let callee = node
                    .child_by_field_name("function")
                    .ok_or_else(|| format!("{id} #{i}: call without function"))?;
                bump(match callee.kind() {
                    "scoped_identifier" => "path",
                    "field_expression" => "method",
                    "identifier" => "plain",
                    _ => "dynamic",
                });
            }
            ("rust", "closure_expression") => bump("closure"),
            // The question mark operand is the selected call, ending at `?`.
            ("rust", "try_expression") => {
                let operand =
                    first_named(*node).ok_or_else(|| format!("{id} #{i}: try without operand"))?;
                let k = selected(operand)
                    .ok_or_else(|| format!("{id} #{i}: try operand not selected"))?;
                need!(
                    case.ops[k].op == Op::Call
                        && operand.start_byte() == range.start
                        && &case.source[operand.end_byte()..range.end] == "?",
                    "{id} #{i}: try operand is not the call before `?`"
                );
                bump("try");
            }
            ("rust", "macro_invocation") => {
                need!(occ.gap, "{id} #{i}: macro is not a gap");
                bump("macro");
            }
            ("swift", "navigation_expression") => {
                let optional = has_token(*node, "?", Some("target"));
                need!(
                    optional == occ.gap,
                    "{id} #{i}: optional chaining {optional} but gap {}",
                    occ.gap
                );
                bump(if optional { "optional" } else { "plain" });
            }
            _ => {}
        }
        // A labeled argument: the operand is the value, never the label.
        if p.id == "swift" && node.parent().is_some_and(|q| q.kind() == "value_argument") {
            let arg = node.parent().unwrap_or(*node);
            need!(
                arg.child_by_field_name("value")
                    .is_some_and(|v| v.id() == node.id()),
                "{id} #{i}: selected operand is not the argument value"
            );
            if let Some(label) = arg.child_by_field_name("name") {
                need!(
                    label.kind() == "value_argument_label"
                        && label.end_byte() < node.start_byte()
                        && selected(label).is_none(),
                    "{id} #{i}: label is not separate from the value"
                );
                bump("labeled");
                if occ.op == Op::Call {
                    bump("labeled_call");
                }
            }
        }
    }
    Ok(counts)
}

fn index_of(case: &Case<'_>) -> SyntaxIndex {
    let path = RepoPath::new(case.path).unwrap();
    universal::index(
        grammar_of(case.path).unwrap(),
        &path,
        case.source.as_bytes(),
    )
    .unwrap()
}

/// Grammar id, routed extensions and the expected shape counts.
type Expected = (
    &'static str,
    &'static [&'static str],
    &'static [(&'static str, usize)],
);

#[test]
fn wave1_fields() {
    let expected: [Expected; 3] = [
        (
            "kotlin",
            &["kt", "kts"],
            &[("safe", 1), ("plain", 4), ("elvis", 1), ("trailing", 1)],
        ),
        (
            "rust",
            &["rs"],
            &[
                ("path", 2),
                ("method", 2),
                ("plain", 7),
                ("dynamic", 1),
                ("closure", 1),
                ("try", 1),
                ("macro", 1),
            ],
        ),
        (
            "swift",
            &["swift"],
            &[
                ("optional", 1),
                ("plain", 4),
                ("labeled", 2),
                ("labeled_call", 1),
                ("trailing", 1),
            ],
        ),
    ];
    for (p, (id, extensions, shapes)) in wave_profiles().into_iter().zip(expected) {
        assert_eq!(p.id, id);
        let grammar = grammar_of(&format!("probe.{}", p.extension)).unwrap();
        assert_eq!((grammar.id(), grammar.version()), (p.id, p.version));
        for ext in extensions {
            assert_eq!(grammar_of(&format!("probe.{ext}")).unwrap(), grammar);
        }
        let language = (p.language)();
        let (mut ops, mut gaps, mut unsupported) = (0, 0, 0);
        let mut counts = BTreeMap::new();
        for case in p.records {
            assert_eq!(grammar_of(case.path).unwrap(), grammar, "{}", case.id);
            check_fields(&language, case).unwrap();
            ops += case.ops.len();
            gaps += case.ops.iter().filter(|o| o.gap).count();
            unsupported += case.ops.iter().filter(|o| o.op == Op::Unsupported).count();
            assert!(
                case.ops.iter().all(|o| o.op != Op::Unsupported || o.gap),
                "{}",
                case.id
            );
            for (k, n) in check_shapes(p, case).unwrap() {
                *counts.entry(k).or_insert(0) += n;
            }
        }
        eprintln!(
            "{}: records {} occurrences {ops} gaps {gaps} unsupported {unsupported} shapes {counts:?}",
            p.id,
            p.records.len()
        );
        assert!(unsupported > 0, "{} has no unsupported form", p.id);
        let want: BTreeMap<_, _> = shapes.iter().copied().collect();
        assert_eq!(counts, want, "{}", p.id);
    }
}

#[test]
fn wave1_operands() {
    for p in wave_profiles() {
        let language = (p.language)();
        let kind = |k: &str| {
            language.id_for_node_kind(k, true) != 0 || language.id_for_node_kind(k, false) != 0
        };
        for e in p.edges {
            assert!(kind(e.parent), "{}: {e:?}", p.id);
            for s in e.path {
                let (sel, k) = s.split_once(':').unwrap_or((s, ""));
                assert!(k.is_empty() || kind(k), "{}: {e:?}", p.id);
                assert!(
                    sel.starts_with('#') || language.field_id_for_name(sel).is_some(),
                    "{}: {e:?}",
                    p.id
                );
            }
        }
        for (k, f) in p.receivers {
            assert!(
                kind(k) && language.field_id_for_name(f).is_some(),
                "{}",
                p.id
            );
        }
        for (g, k) in POSITIONAL {
            assert!(*g != p.id || kind(k), "{}", p.id);
        }
        let mut used = vec![false; p.edges.len()];
        let mut receivers = 0;
        for case in p.records {
            for r in check_operands_used(p, case).unwrap() {
                used[r] = true;
            }
            receivers += check_receivers(p, case).unwrap();
        }
        let dead: Vec<_> = p.edges.iter().zip(&used).filter(|(_, u)| !**u).collect();
        assert!(dead.is_empty(), "{}: unused rules {dead:?}", p.id);
        // Each grammar records receivers, and Kotlin only by position.
        assert!(receivers > 0, "{}", p.id);
        assert_eq!(p.receivers.is_empty(), p.id == "kotlin", "{}", p.id);
        let calls = p
            .records
            .iter()
            .flat_map(|c| c.ops)
            .filter(|o| o.op == Op::Call)
            .count();
        eprintln!(
            "{}: call occurrences {calls} receivers checked {receivers}",
            p.id
        );
    }
}

/// Unique site identities per path and owner, ordinals that count each
/// owner and callee in physical order, and repeated spellings at their own
/// positions.
fn check_identities(case: &Case<'_>, index: &SyntaxIndex) -> Check {
    let id = case.id;
    let mut keys = vec![];
    let mut next = BTreeMap::<(String, String), (u32, usize)>::new();
    for c in &index.calls {
        need!(
            !keys.contains(&c.key),
            "{id}: duplicate site key {:?}",
            c.key
        );
        keys.push(c.key.clone());
        let owner = c.key.function().qualified_symbol().to_owned();
        let slot = next
            .entry((owner, c.key.callee_hint().to_owned()))
            .or_insert((0, 0));
        need!(
            c.key.ordinal() == slot.0 && (slot.0 == 0 || c.location.offset > slot.1),
            "{id}: ordinal {} at {} out of physical order",
            c.key.ordinal(),
            c.location.offset
        );
        if let Some(name) = &c.name {
            need!(
                case.source[c.location.offset..].starts_with(name.as_str()),
                "{id}: {name} is not spelled at its own position"
            );
        }
        *slot = (slot.0 + 1, c.location.offset);
    }
    Ok(())
}

#[test]
fn wave1_owners() {
    for p in wave_profiles() {
        let language = (p.language)();
        for case in p.records {
            check_calls(&language, case).unwrap();
            let index = index_of(case);
            check_identities(case, &index).unwrap();
            // The identity check rejects a duplicate key, a repeated spelling
            // out of physical order or at the other occurrence, and a name
            // not spelled at its own position.
            let second = index
                .calls
                .iter()
                .position(|c| c.key.ordinal() == 1)
                .unwrap();
            let first = index
                .calls
                .iter()
                .position(|c| {
                    c.key.ordinal() == 0
                        && c.key.callee_hint() == index.calls[second].key.callee_hint()
                        && c.key.function() == index.calls[second].key.function()
                })
                .unwrap();
            let mut bad = vec![];
            let mut m = index.clone();
            m.calls.push(m.calls[0].clone());
            bad.push(("duplicate key", "duplicate site key", m));
            let mut m = index.clone();
            m.calls.swap(first, second);
            bad.push(("swapped ordinals", "out of physical order", m));
            let mut m = index.clone();
            m.calls[second].location = m.calls[first].location.clone();
            bad.push(("other occurrence", "out of physical order", m));
            let mut m = index.clone();
            m.calls[first].name = Some("fake".to_owned());
            bad.push(("respelled", "not spelled at its own position", m));
            for (what, reason, m) in bad {
                let err = check_identities(case, &m).expect_err(what);
                assert!(err.contains(reason), "{}: {what}: {err}", case.id);
            }
            // Lookalikes in comments, strings and macro tokens never become calls.
            assert!(
                index
                    .calls
                    .iter()
                    .all(|c| !matches!(c.name.as_deref(), Some("fake"))),
                "{}",
                case.id
            );
            assert!(case.source.contains("fake(") || case.id.ends_with("pick"));
        }
        let sites: Vec<_> = p.records.iter().flat_map(|c| c.sites).collect();
        let dynamic = sites.iter().filter(|s| s.name.is_none()).count();
        let repeated = sites.iter().filter(|s| s.ordinal > 0).count();
        let qualified = sites.iter().filter(|s| s.qualifier.is_some()).count();
        let nested = sites.iter().filter(|s| s.owner.contains("::")).count();
        let defs: usize = p.records.iter().map(|c| c.defs.len()).sum();
        eprintln!(
            "{}: definitions {defs} sites {} dynamic {dynamic} repeated {repeated} qualified {qualified} nested {nested}",
            p.id,
            sites.len()
        );
        assert!(
            dynamic > 0 && repeated > 0 && qualified > 0 && nested > 0,
            "{}",
            p.id
        );
    }

    let find = |id: &str| {
        wave_profiles()
            .into_iter()
            .find_map(|p| p.records.iter().find(|c| c.id == id))
            .unwrap()
    };
    let span = |case: &Case<'_>, text: &str| locate(case.source, text, 0).unwrap();

    // Kotlin, lambda after an argument list: owned by the nested callable,
    // outside every call span, and the outer invocation is not a site.
    let kt = find("kotlin-run");
    let index = index_of(kt);
    let lambda = span(kt, "{ acc, x -> add(acc, x) }");
    let outer = span(kt, "items.fold(total) { acc, x -> add(acc, x) }");
    let def = index.definitions.iter().find(|d| d.span == lambda).unwrap();
    assert_eq!(def.key.qualified_symbol(), "run::<anon>");
    assert!(index.calls.iter().all(|c| c.span != outer
        && !(c.span.start <= lambda.start && lambda.end <= c.span.end)));
    let fold = index
        .calls
        .iter()
        .find(|c| c.name.as_deref() == Some("fold"))
        .unwrap();
    assert_eq!(fold.span, span(kt, "items.fold(total)"));
    assert!(fold.span.end < lambda.start);

    // Kotlin, lambda alone: the invocation span covers it. annotated_lambda
    // and lambda_literal share one range, which the shared document order
    // cannot select twice, so this shape is pinned here.
    let source = "fun f() {\n    items.forEach { add(it) }\n}\n";
    let path = RepoPath::new("svc/Each.kt").unwrap();
    let tree = parse(&(super::kotlin::PROFILE.language)(), source).unwrap();
    let head = locate(source, "items.forEach", 0).unwrap();
    let call = tree
        .root_node()
        .named_descendant_for_byte_range(head.start, head.end)
        .and_then(|n| n.parent())
        .unwrap();
    assert_eq!(call.kind(), "call_expression");
    let wrapper = call.named_child(1).unwrap();
    let lambda_node = wrapper.named_child(0).unwrap();
    assert_eq!(
        (wrapper.kind(), lambda_node.kind()),
        ("annotated_lambda", "lambda_literal")
    );
    assert_eq!(wrapper.byte_range(), lambda_node.byte_range());
    let index = universal::index(Grammar::Kotlin, &path, source.as_bytes()).unwrap();
    let got: Vec<_> = index
        .calls
        .iter()
        .map(|c| {
            (
                c.key.function().qualified_symbol().to_owned(),
                c.name.clone(),
                c.qualifier.clone(),
                c.span.clone(),
            )
        })
        .collect();
    assert_eq!(
        got,
        [
            (
                "f".to_owned(),
                Some("forEach".to_owned()),
                Some("items".to_owned()),
                call.byte_range()
            ),
            (
                "f::<anon>".to_owned(),
                Some("add".to_owned()),
                None,
                locate(source, "add(it)", 0).unwrap()
            ),
        ]
    );

    // Swift, trailing closure: owned by the call suffix, inside the call span.
    let sw = find("swift-run");
    let index = index_of(sw);
    let closure = span(sw, "{ add(total, $0) }");
    let map = index
        .calls
        .iter()
        .find(|c| c.name.as_deref() == Some("map"))
        .unwrap();
    assert!(map.span.start < closure.start && closure.end == map.span.end);
    assert!(
        index
            .definitions
            .iter()
            .any(|d| d.span == closure && d.key.qualified_symbol() == "run::<anon>")
    );

    // A bracketed Swift call suffix is a subscript, not an invocation.
    let source = "func f() -> Int {\n    return fns[0]\n}\n";
    let path = RepoPath::new("app/Sub.swift").unwrap();
    let index = universal::index(Grammar::Swift, &path, source.as_bytes()).unwrap();
    assert!(index.complete && index.diagnostics.is_empty() && index.calls.is_empty());

    // Rust, macro tokens: `inc(note)` is spelled inside the macro and `inc`
    // is called elsewhere, yet no site starts inside the macro.
    let rs = find("rust-run");
    let index = index_of(rs);
    let mac = span(rs, "println!(\"{}\", inc(note))");
    assert!(rs.source[mac.clone()].contains("inc(note)"));
    assert!(index.calls.iter().any(|c| c.name.as_deref() == Some("inc")));
    assert!(
        index
            .calls
            .iter()
            .all(|c| !mac.contains(&c.location.offset) && !mac.contains(&c.span.start))
    );
    // Path-qualified, method and closure owners stay distinct.
    let quals: Vec<_> = index
        .calls
        .iter()
        .map(|c| {
            (
                c.key.function().qualified_symbol(),
                c.name.as_deref().unwrap_or(""),
                c.qualifier.as_deref(),
            )
        })
        .collect();
    for want in [
        ("run", "read", Some("std::fs")),
        ("run", "len", Some("path")),
        ("run::<anon>", "add", None),
    ] {
        assert!(quals.contains(&want), "{want:?}");
    }
    // The question mark call range stops before the operator.
    let read = index
        .calls
        .iter()
        .find(|c| c.name.as_deref() == Some("read"))
        .unwrap();
    let tried = span(rs, "std::fs::read(path)?");
    assert_eq!(read.span, tried.start..tried.end - 1);
}

#[test]
fn wave1_neighbors() {
    let mut everything = vec![];
    for p in wave_profiles() {
        let grammar = grammar_of(&format!("probe.{}", p.extension)).unwrap();
        let entries = [
            (p.records[0].path, p.records[0].source),
            (p.records[1].path, p.records[1].source),
            (p.malformed.path, p.malformed.source),
            (p.sibling.path, p.sibling.source),
        ];
        let paths = entries.map(|(path, _)| RepoPath::new(path).unwrap());
        for path in &paths {
            assert_eq!(grammar_of(path.as_str()).unwrap(), grammar);
        }
        let batch: Vec<_> = (0..4)
            .map(|i| (grammar, &paths[i], entries[i].1.as_bytes()))
            .collect();
        let single: Vec<_> = batch
            .iter()
            .map(|(g, path, bytes)| universal::index(*g, path, bytes))
            .collect();
        assert_eq!(universal::index_batch(&batch), single, "{}: forward", p.id);
        let reversed: Vec<_> = batch.iter().rev().copied().collect();
        let mut got = universal::index_batch(&reversed);
        got.reverse();
        assert_eq!(got, single, "{}: reversed", p.id);
        for r in 1..4 {
            let mut rotated = batch.clone();
            rotated.rotate_left(r);
            let mut got = universal::index_batch(&rotated);
            got.rotate_right(r);
            assert_eq!(got, single, "{}: rotated {r}", p.id);
        }

        let [Ok(run), Ok(pick), Ok(bad), Ok(other)] = &single[..] else {
            panic!("{}: unexpected outcome {single:?}", p.id);
        };
        crate::check_completeness(p.records[0].id, p.records[0].source, run).unwrap();
        for good in [pick, other] {
            assert!(good.complete && good.diagnostics.is_empty(), "{}", p.id);
        }
        // The malformed neighbor is explicitly incomplete, located exactly.
        assert!(!bad.complete, "{}: malformed neighbor complete", p.id);
        let missing = locate(p.malformed.source, p.missing_after.0, p.missing_after.1)
            .unwrap()
            .end;
        assert_eq!(
            parse_error_only(bad),
            [(UnknownCause::ParseError, missing)],
            "{}",
            p.id
        );
        let (line, column) = coords(p.malformed.source, missing);
        assert_eq!(
            (
                bad.diagnostics[0].location.line,
                bad.diagnostics[0].location.column
            ),
            (line, column),
            "{}",
            p.id
        );
        // One terminal spelling on distinct paths keeps distinct keys.
        let pick_one = |index: &SyntaxIndex| {
            let hits: Vec<_> = index
                .calls
                .iter()
                .filter(|c| c.name.as_deref() == Some(p.shared))
                .cloned()
                .collect();
            assert_eq!(hits.len(), 1, "{}", p.id);
            hits[0].clone()
        };
        let (x, y) = (pick_one(pick), pick_one(other));
        assert_ne!(x.key, y.key, "{}", p.id);
        assert_eq!(
            (x.key.callee_hint(), x.key.ordinal()),
            (y.key.callee_hint(), y.key.ordinal())
        );
        assert_eq!(x.key.function().repo_path(), &paths[1]);
        assert_eq!(y.key.function().repo_path(), &paths[3]);
        assert_ne!(x.location, y.location, "{}", p.id);
        // Records stay clean beside the malformed neighbor.
        for case in p.records {
            check_all(p, case).unwrap();
        }
        everything.extend(entries.map(|(path, source)| (grammar, path, source)));
    }
    // One mixed batch over all three grammars agrees with single indexing.
    let paths: Vec<_> = everything
        .iter()
        .map(|(_, path, _)| RepoPath::new(path).unwrap())
        .collect();
    let batch: Vec<_> = everything
        .iter()
        .zip(&paths)
        .map(|((g, _, source), path)| (*g, path, source.as_bytes()))
        .collect();
    let single: Vec<_> = batch
        .iter()
        .map(|(g, path, bytes)| universal::index(*g, path, bytes))
        .collect();
    for r in 0..batch.len() {
        let mut rotated = batch.clone();
        rotated.rotate_left(r);
        let mut got = universal::index_batch(&rotated);
        got.rotate_right(r);
        assert_eq!(got, single, "mixed rotation {r}");
    }
    let reversed: Vec<_> = batch.iter().rev().copied().collect();
    let mut got = universal::index_batch(&reversed);
    got.reverse();
    assert_eq!(got, single, "mixed reversed");
    // Kotlin, Rust and Swift malformed neighbors, plus the rust-run macro.
    let incomplete_paths: Vec<_> = single
        .iter()
        .zip(&paths)
        .filter(|(r, _)| !r.as_ref().unwrap().complete)
        .map(|(_, path)| path.as_str())
        .collect();
    let incomplete = incomplete_paths.len();
    assert_eq!(incomplete, 4);
    assert_eq!(
        incomplete_paths,
        ["svc/Bad.kt", "src/demo.rs", "src/bad.rs", "app/Bad.swift"]
    );
}

/// The shared checks plus the local receiver and shape assertions.
fn check_wave(p: &Profile, case: &Case<'_>) -> Check {
    check_all(p, case)?;
    check_receivers(p, case)?;
    check_shapes(p, case).map(|_| ())
}

#[test]
fn wave1_rejects_drift() {
    let all = wave_profiles();
    for p in all {
        let language = (p.language)();
        let main = &p.records[0];
        let pick = &p.records[1];
        let mut killed = vec![];
        let mut expect = |name: &'static str, reasons: &[&str], result: Check| {
            let Err(reason) = result else {
                panic!("{}: mutation {name} was not rejected", p.id);
            };
            assert!(
                reasons.iter().any(|r| reason.contains(r)),
                "{}: {name} rejected for another reason: {reason}",
                p.id
            );
            eprintln!("{}: {name} rejected: {reason}", p.id);
            killed.push(name);
        };
        // Unchanged controls pass every check.
        for case in p.records {
            check_wave(p, case).unwrap();
        }

        // Grammar: foreign grammars reject the record, and the path of
        // another grammar no longer matches the index.
        for other in all.iter().filter(|o| o.id != p.id) {
            expect(
                "foreign grammar",
                &["not in this grammar", "does not parse cleanly"],
                check_fields(&(other.language)(), main),
            );
        }
        let foreign = format!(
            "{}.{}",
            main.path,
            all.iter().find(|o| o.id != p.id).unwrap().extension
        );
        let m = Owned::of(main);
        expect(
            "foreign path",
            &["index incomplete"],
            check_calls(
                &language,
                &Case {
                    path: &foreign,
                    ..m.case(main)
                },
            ),
        );

        // Immediate field: a real field of this grammar on an unfielded node,
        // and a fielded node claimed to have none.
        let used: Vec<_> = main.ops.iter().filter_map(|o| o.field).collect();
        let mut m = Owned::of(main);
        let k = m
            .ops
            .iter()
            .position(|o| o.of.is_some() && o.field.is_none())
            .unwrap();
        m.ops[k].field = Some(used[0]);
        expect(
            "field added",
            &["field "],
            check_fields(&language, &m.case(main)),
        );
        let mut m = Owned::of(main);
        let k = m.ops.iter().position(|o| o.field.is_some()).unwrap();
        m.ops[k].field = None;
        expect(
            "field dropped",
            &["field "],
            check_fields(&language, &m.case(main)),
        );

        // Role: a decided target claimed as the value.
        let mut m = Owned::of(main);
        let k = m.ops.iter().position(|o| o.role == Role::Target).unwrap();
        m.ops[k].role = Role::Value;
        check_fields(&language, &m.case(main)).unwrap();
        expect("role", &["grammar side"], check_operands(p, &m.case(main)));

        // Receiver omitted on a member that is not a call, so the qualifier
        // cannot catch it, then receiver and property exchanged.
        let mut m = Owned::of(main);
        let k = (0..main.ops.len())
            .find(|&k| {
                main.ops[k].role == Role::Receiver
                    && main.ops[k].of.is_some_and(|j| {
                        main.ops[j].op == Op::Member && main.ops[j].role == Role::Target
                    })
            })
            .unwrap();
        remove_subtree(&mut m, k);
        check_fields(&language, &m.case(main)).unwrap();
        expect(
            "receiver omitted",
            &["receiver"],
            check_operands(p, &m.case(main))
                .and_then(|()| check_receivers(p, &m.case(main)).map(|_| ())),
        );
        let mut m = Owned::of(main);
        let j = main.ops[k].of.unwrap();
        let prop = children(main, j)
            .find(|(_, o)| o.role == Role::Property)
            .map(|(q, _)| q)
            .unwrap();
        (m.ops[k].role, m.ops[prop].role) = (Role::Property, Role::Receiver);
        check_fields(&language, &m.case(main)).unwrap();
        expect(
            "receiver exchanged",
            &["grammar side"],
            check_operands(p, &m.case(main)),
        );
        // A qualifier taken from another call's receiver.
        let mut m = Owned::of(main);
        let q: Vec<_> = (0..m.sites.len())
            .filter(|&s| m.sites[s].qualifier.is_some())
            .collect();
        let (a, b) = (q[0], q[q.len() - 1]);
        assert_ne!(m.sites[a].qualifier, m.sites[b].qualifier, "{}", p.id);
        m.sites[a].qualifier = m.sites[b].qualifier;
        expect(
            "qualifier exchanged",
            &[": calls ["],
            check_calls(&language, &m.case(main)),
        );

        // Nested argument order: two arguments of different lists swapped.
        let mut m = Owned::of(main);
        let args: Vec<_> = (0..m.ops.len())
            .filter(|&i| m.ops[i].role == Role::Argument)
            .collect();
        let (a, b) = args
            .iter()
            .flat_map(|&a| args.iter().map(move |&b| (a, b)))
            .find(|&(a, b)| {
                let (x, y) = (m.ops[a], m.ops[b]);
                a < b && x.kind == y.kind && x.parent == y.parent && x.of != y.of
            })
            .unwrap();
        let (ta, na) = (m.ops[a].text, m.ops[a].nth);
        (m.ops[a].text, m.ops[a].nth) = (m.ops[b].text, m.ops[b].nth);
        (m.ops[b].text, m.ops[b].nth) = (ta, na);
        check_fields(&language, &m.case(main)).unwrap();
        expect(
            "nested argument order",
            &["document order", "nearest selected ancestor"],
            check_operands(p, &m.case(main)),
        );

        // Owner: the nested callable's call given to the enclosing function,
        // in the expected sites and in the occurrence tree.
        let mut m = Owned::of(main);
        let s = m.sites.iter().position(|s| s.owner.contains("::")).unwrap();
        m.sites[s].owner = main.defs[0].symbol;
        expect(
            "site owner",
            &[": calls ["],
            check_calls(&language, &m.case(main)),
        );
        let mut m = Owned::of(main);
        let f = main.ops.iter().rposition(|o| o.op == Op::Function).unwrap();
        let c = (f + 1..main.ops.len())
            .find(|&c| main.ops[c].op == Op::Call && main.ops[c].of.is_some_and(|j| j >= f))
            .unwrap();
        m.ops[c].of = main.ops[f].of;
        expect(
            "occurrence owner",
            &["nearest selected ancestor"],
            check_operands(p, &m.case(main)),
        );

        // Byte column after a multibyte prefix, as a character column.
        for (n, pin) in pick.pins.iter().enumerate() {
            let mut m = Owned::of(pick);
            let offset = locate(pick.source, pin.text, pin.nth).unwrap().start;
            let chars = char_column(pick.source, offset);
            assert!(
                chars < pin.column,
                "{}: pin {n} has no multibyte prefix",
                p.id
            );
            m.pins[n].column = chars;
            expect(
                "character column",
                &["pin"],
                check_fields(&language, &m.case(pick)),
            );
        }

        // Duplicate occurrence.
        let mut m = Owned::of(main);
        let k = m.ops.iter().position(|o| o.op == Op::Call).unwrap();
        m.ops.insert(k + 1, m.ops[k]);
        expect(
            "duplicate occurrence",
            &["duplicate"],
            check_fields(&language, &m.case(main)),
        );
        // A repeated spelling moved to the other occurrence's position.
        let mut m = Owned::of(main);
        let s = m.sites.iter().position(|s| s.ordinal == 1).unwrap();
        let first = m
            .sites
            .iter()
            .position(|t| {
                t.ordinal == 0 && t.hint == m.sites[s].hint && t.owner == m.sites[s].owner
            })
            .unwrap();
        m.sites[s].at = m.sites[first].at;
        expect(
            "repeated spelling position",
            &[": calls ["],
            check_calls(&language, &m.case(main)),
        );

        // Fake terminal in the comment, as a call occurrence and as a site.
        let mut m = Owned::of(main);
        let callee = main.ops.iter().find(|o| o.op == Op::Call).unwrap();
        let k = main.ops.iter().position(|o| o.op == Op::Call).unwrap();
        m.ops.insert(
            k,
            crate::at(
                Op::Call,
                "fake(1)",
                0,
                callee.kind,
                None,
                callee.parent,
                Role::Other,
                callee.of,
            ),
        );
        for o in &mut m.ops[k + 1..] {
            o.of = o.of.map(|j| if j >= k { j + 1 } else { j });
        }
        expect(
            "fake call in comment",
            &["no call_expression"],
            check_fields(&language, &m.case(main)),
        );
        let mut m = Owned::of(main);
        m.sites.insert(
            0,
            crate::site(main.defs[0].symbol, "fake", 0, ("fake", 0), ("fake(1)", 0)),
        );
        expect(
            "fake site in comment",
            &[": calls ["],
            check_calls(&language, &m.case(main)),
        );

        // A conditional access or macro claimed as modeled: the shared checks
        // accept it, only the precise token check rejects it.
        let mut m = Owned::of(main);
        let shape = ["navigation_expression", "macro_invocation"];
        let k = (0..main.ops.len())
            .find(|&k| main.ops[k].gap && shape.contains(&main.ops[k].kind))
            .unwrap();
        m.ops[k].gap = false;
        if m.ops[k].op == Op::Unsupported {
            m.ops[k].op = Op::Name;
        }
        check_all(p, &m.case(main)).unwrap();
        expect(
            "unmodeled shape as modeled",
            &["safe navigation", "optional chaining", "macro is not a gap"],
            check_shapes(p, &m.case(main)).map(|_| ()),
        );

        eprintln!("{}: mutations rejected {} {killed:?}", p.id, killed.len());
        assert_eq!(killed.len(), 19, "{}", p.id);

        // Every selection-preserving role change on every record: sibling
        // role swaps, decided operands demoted, undecided ones promoted.
        let (mut swaps, mut demoted, mut promoted) = (0, 0, 0);
        for case in p.records {
            let ops = case.ops;
            let rejects = |m: &Owned, what: &str| {
                check_fields(&language, &m.case(case)).unwrap();
                let err = check_operands(p, &m.case(case))
                    .expect_err(&format!("{}: {what} accepted", case.id));
                assert!(err.contains("grammar side"), "{}: {what}: {err}", case.id);
            };
            for i in 0..ops.len() {
                for j in i + 1..ops.len() {
                    if ops[i].of.is_none() || ops[i].of != ops[j].of || ops[i].role == ops[j].role {
                        continue;
                    }
                    let mut m = Owned::of(case);
                    (m.ops[i].role, m.ops[j].role) = (ops[j].role, ops[i].role);
                    rejects(&m, &format!("#{i} #{j} role swap"));
                    swaps += 1;
                }
            }
            for i in (0..ops.len()).filter(|&i| ops[i].of.is_some()) {
                if ops[i].role == Role::Other {
                    for role in [
                        Role::Target,
                        Role::Value,
                        Role::Receiver,
                        Role::Body,
                        Role::Argument,
                    ] {
                        let mut m = Owned::of(case);
                        m.ops[i].role = role;
                        rejects(&m, &format!("#{i} promoted to {role:?}"));
                        promoted += 1;
                    }
                } else {
                    let mut m = Owned::of(case);
                    m.ops[i].role = Role::Other;
                    rejects(&m, &format!("#{i} demoted"));
                    demoted += 1;
                }
            }
        }
        eprintln!(
            "{}: role swaps {swaps} demoted {demoted} promoted {promoted}",
            p.id
        );
        assert!(swaps > 0 && demoted > 0 && promoted > 0, "{}", p.id);
    }
}
