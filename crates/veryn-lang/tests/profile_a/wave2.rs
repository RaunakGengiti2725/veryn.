//! Wave 2 grammar contracts for Scala, C and C++. The shared checks run
//! unchanged; local assertions cover the shapes a shared field cannot
//! express: Scala block arguments, operator expressions, selections
//! without parentheses and for-comprehensions; C macro-style calls, function
//! pointers and preprocessor-disabled code; C++ member, qualified and
//! template callees, lambdas and operator expressions. These are syntax
//! contracts only, never semantic verdicts.
use crate::{
    Case, Check, Op, Owned, Profile, Role, char_column, check_all, check_calls, check_fields,
    check_operands, check_operands_used, children, coords, grammar_of, locate, parse,
    parse_error_only, remove_subtree, resolve,
};
use std::collections::BTreeMap;
use tree_sitter::{Language, Node};
use veryn_core::{evidence::UnknownCause, id::RepoPath};
use veryn_lang::universal::{self, Grammar, SyntaxIndex};

fn wave2_profiles() -> [&'static Profile; 3] {
    [
        &super::scala::PROFILE,
        &super::c::PROFILE,
        &super::cpp::PROFILE,
    ]
}

macro_rules! need {
    ($cond:expr, $($msg:tt)+) => {
        if !$cond {
            return Err(format!($($msg)+));
        }
    };
}

/// Whether `n` has an anonymous child spelled `token`.
fn has_token(n: Node<'_>, token: &str) -> bool {
    let mut cursor = n.walk();
    n.children(&mut cursor)
        .any(|c| !c.is_named() && c.kind() == token)
}

fn field_of<'t>(n: Node<'t>) -> Option<&'t str> {
    let parent = n.parent()?;
    let mut cursor = parent.walk();
    if !cursor.goto_first_child() {
        return None;
    }
    loop {
        if cursor.node().id() == n.id() {
            return cursor.field_name();
        }
        if !cursor.goto_next_sibling() {
            return None;
        }
    }
}

/// Whether `n` is the `field` child of a parent of kind `parent`.
fn is_child(n: Node<'_>, parent: &str, field: &str) -> bool {
    n.parent().is_some_and(|p| p.kind() == parent) && field_of(n) == Some(field)
}

/// An identifier spelled only with uppercase letters, digits and
/// underscores: the conventional macro style. A naming observation only.
fn macro_style(name: &str) -> bool {
    name.bytes().any(|b| b.is_ascii_uppercase())
        && name
            .bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
}

/// Grammar-specific shapes on the precise nodes, counted by name.
fn check_shapes(p: &Profile, case: &Case<'_>) -> Result<BTreeMap<&'static str, usize>, String> {
    let language = (p.language)();
    let tree = parse(&language, case.source)?;
    let nodes = resolve(&language, &tree, case)?;
    let id = case.id;
    let mut counts = BTreeMap::new();
    let mut bump = |k: &'static str| *counts.entry(k).or_insert(0) += 1;
    let site_at = |range: &std::ops::Range<usize>| {
        case.sites
            .iter()
            .find(|s| locate(case.source, s.span.0, s.span.1).ok().as_ref() == Some(range))
    };
    for (i, (occ, (node, range))) in case.ops.iter().zip(&nodes).enumerate() {
        match (p.id, node.kind()) {
            (_, "call_expression") if occ.op == Op::Call && !occ.gap => {
                let callee = node
                    .child_by_field_name("function")
                    .ok_or_else(|| format!("{id} #{i}: call without function"))?;
                let text = &case.source[callee.byte_range()];
                let shape = match (p.id, callee.kind()) {
                    ("c", "identifier") if macro_style(text) => {
                        // Never a resolved invocation: the site is a gap.
                        need!(
                            site_at(range).is_some_and(|s| s.gap),
                            "{id} #{i}: macro-style call {text} is not a recorded gap"
                        );
                        "macro_style"
                    }
                    (_, "identifier") => "plain",
                    ("scala", "field_expression") => "member",
                    ("c" | "cpp", "field_expression") => {
                        let arrow = has_token(callee, "->");
                        need!(
                            arrow != has_token(callee, "."),
                            "{id} #{i}: member access is neither `.` nor `->`"
                        );
                        // A C member call goes through a function pointer.
                        need!(
                            p.id != "c" || site_at(range).is_some_and(|s| s.gap),
                            "{id} #{i}: C member call is not a recorded gap"
                        );
                        if arrow { "arrow" } else { "dot" }
                    }
                    ("cpp", "qualified_identifier") => "qualified",
                    ("cpp", "template_function") => "template",
                    _ => {
                        let k = nodes
                            .iter()
                            .position(|(m, _)| m.id() == callee.id())
                            .ok_or_else(|| format!("{id} #{i}: dynamic callee not selected"))?;
                        need!(
                            case.ops[k].op == Op::Unsupported && case.ops[k].gap,
                            "{id} #{i}: dynamic callee is not a gap"
                        );
                        "dynamic"
                    }
                };
                bump(shape);
                if p.id == "scala"
                    && node
                        .child_by_field_name("arguments")
                        .is_some_and(|a| a.kind() == "block")
                {
                    bump("block_arg");
                }
            }
            // A symbolic Scala operator is a method call the index does not
            // report, an accepted model limit. An alphanumeric infix call
            // (`a max b`) is an explicit call by name that the index loses
            // today, so no record may contain one.
            ("scala", "infix_expression") => {
                need!(occ.gap, "{id} #{i}: infix expression is not a gap");
                let op = node
                    .child_by_field_name("operator")
                    .ok_or_else(|| format!("{id} #{i}: infix without operator"))?;
                need!(
                    op.kind() == "operator_identifier",
                    "{id} #{i}: alphanumeric infix call in a record"
                );
                bump("operator");
            }
            // A selection that is neither a callee nor an assignment target
            // may be a method call without parentheses.
            ("scala", "field_expression")
                if !is_child(*node, "call_expression", "function")
                    && !is_child(*node, "assignment_expression", "left") =>
            {
                need!(
                    occ.gap,
                    "{id} #{i}: selection without parentheses is not a gap"
                );
                bump("parenless");
            }
            ("scala", "for_expression") => {
                need!(occ.gap, "{id} #{i}: for-comprehension is not a gap");
                bump("for");
            }
            ("scala", "lambda_expression") => {
                let block = node.parent();
                need!(
                    block.is_some_and(
                        |b| b.kind() == "block" && is_child(b, "call_expression", "arguments")
                    ),
                    "{id} #{i}: lambda owner is not a block argument"
                );
                bump("block_lambda");
            }
            ("c" | "cpp", "binary_expression") => {
                need!(occ.gap, "{id} #{i}: operator expression is not a gap");
                bump("operator");
            }
            ("cpp", "lambda_expression") => {
                need!(
                    is_child(*node, "init_declarator", "value"),
                    "{id} #{i}: lambda owner is not an init_declarator value"
                );
                bump("lambda");
            }
            _ => {}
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
fn wave2_fields() {
    let expected: [Expected; 3] = [
        (
            "scala",
            &["scala", "sc"],
            &[
                ("plain", 10),
                ("member", 3),
                ("dynamic", 1),
                ("block_arg", 1),
                ("block_lambda", 1),
                ("operator", 2),
                ("parenless", 1),
                ("for", 1),
            ],
        ),
        (
            "c",
            &["c", "h"],
            &[
                ("plain", 8),
                ("macro_style", 1),
                ("arrow", 1),
                ("dot", 1),
                ("dynamic", 2),
                ("operator", 2),
            ],
        ),
        (
            "cpp",
            &["cc", "cpp", "cxx", "hh", "hpp", "hxx"],
            &[
                ("plain", 8),
                ("dot", 1),
                ("arrow", 1),
                ("qualified", 1),
                ("template", 1),
                ("dynamic", 1),
                ("lambda", 1),
                ("operator", 3),
            ],
        ),
    ];
    for (p, (id, extensions, shapes)) in wave2_profiles().into_iter().zip(expected) {
        assert_eq!(p.id, id);
        let grammar = grammar_of(&format!("probe.{}", p.extension)).unwrap();
        assert_eq!((grammar.id(), grammar.version()), (p.id, p.version));
        for ext in extensions.iter() {
            assert_eq!(grammar_of(&format!("probe.{ext}")).unwrap(), grammar);
            // Uppercase `.C` and `.H` are the C++ exception.
            let upper = ext.to_ascii_uppercase();
            let routed = grammar_of(&format!("probe.{upper}")).unwrap();
            let want = if p.id == "c" { Grammar::Cpp } else { grammar };
            assert_eq!(routed, want, "{upper}");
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

    // Header routing is by the exact suffix. Lowercase `.h` is C. Uppercase
    // `.H` and `.C` are C++, while every other suffix ignores case, so `.CC`
    // and `.CPP` are C++ as well.
    let c = grammar_of("probe.c").unwrap();
    let cpp = grammar_of("probe.cpp").unwrap();
    assert_eq!((c, cpp), (Grammar::C, Grammar::Cpp));
    assert_eq!(grammar_of("inc/api.h").unwrap(), Grammar::C);
    assert_eq!(grammar_of("inc/api.H").unwrap(), Grammar::Cpp);
    assert_eq!(grammar_of("src/api.C").unwrap(), Grammar::Cpp);
    assert_eq!(grammar_of("src/api.CC").unwrap(), Grammar::Cpp);
    assert_eq!(grammar_of("inc/api.Hpp").unwrap(), Grammar::Cpp);
    assert_eq!(grammar_of("svc/A.SC").unwrap(), Grammar::Scala);
    // The uppercase exception differs from the lowercase loop above.
    assert_ne!(
        grammar_of("probe.H").unwrap(),
        grammar_of("probe.h").unwrap()
    );

    // A C++ only construct in a `.h` header is parsed by the C grammar. The
    // pinned C grammar accepts `namespace ns { ... }` without an error node,
    // as a function definition whose type is the word `namespace`. This is
    // the grammar observation only; the index result is a recorded
    // limitation and is deliberately not asserted here.
    let source = "namespace ns {\nvoid f() { g(); }\n}\n";
    let tree = parse(&(super::c::PROFILE.language)(), source).unwrap();
    let root = tree.root_node();
    assert!(!root.has_error(), "{}", root.to_sexp());
    let top = root.named_child(0).unwrap();
    assert_eq!(top.kind(), "function_definition");
    let ty = top.child_by_field_name("type").unwrap();
    assert_eq!(
        (ty.kind(), &source[ty.byte_range()]),
        ("type_identifier", "namespace")
    );
    let tree = parse(&(super::cpp::PROFILE.language)(), source).unwrap();
    assert_eq!(
        tree.root_node().named_child(0).unwrap().kind(),
        "namespace_definition"
    );

    // Scala alphanumeric infix call: the grammar names the method in the
    // `operator` field as a plain identifier. Grammar side only; the index
    // result for this call is owned by the infix call rule and is
    // deliberately not asserted here.
    let source = "def f(a: Int, b: Int) = a max b\n";
    let tree = parse(&(super::scala::PROFILE.language)(), source).unwrap();
    assert!(!tree.root_node().has_error());
    let infix = node_at(tree.root_node(), source, "a max b", "infix_expression");
    let op = infix.child_by_field_name("operator").unwrap();
    assert_eq!((op.kind(), &source[op.byte_range()]), ("identifier", "max"));
    assert_eq!(op.byte_range(), locate(source, "a «max» b", 0).unwrap());
    // The local shape check refuses a record holding such a call, even
    // when it is claimed as a gap.
    let ops = [crate::gap(
        Op::Call,
        "a max b",
        0,
        "infix_expression",
        Some("body"),
        "function_definition",
        Role::Body,
        None,
    )];
    let probe = Case {
        id: "scala-infix",
        path: "svc/Max.scala",
        source,
        ops: &ops,
        defs: &[],
        sites: &[],
        pins: &[],
    };
    let err = check_shapes(&super::scala::PROFILE, &probe).unwrap_err();
    assert!(err.contains("alphanumeric infix call in a record"), "{err}");
}

#[test]
fn wave2_operands() {
    for p in wave2_profiles() {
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
        let mut used = vec![false; p.edges.len()];
        for case in p.records {
            for r in check_operands_used(p, case).unwrap() {
                used[r] = true;
            }
        }
        let dead: Vec<_> = p.edges.iter().zip(&used).filter(|(_, u)| !**u).collect();
        assert!(dead.is_empty(), "{}: unused rules {dead:?}", p.id);

        // Every grammar has a receiver field, so the shared check covers
        // receivers: each selected node of a receiver kind with the field
        // present has exactly that child as its Receiver occurrence.
        assert!(!p.receivers.is_empty(), "{}", p.id);
        let mut receivers = 0;
        for case in p.records {
            let tree = parse(&language, case.source).unwrap();
            let nodes = resolve(&language, &tree, case).unwrap();
            for (i, occ) in case.ops.iter().enumerate() {
                if occ.role != Role::Receiver {
                    continue;
                }
                let top = nodes[occ.of.unwrap()].0;
                let actual = p
                    .receivers
                    .iter()
                    .filter(|(k, _)| *k == top.kind())
                    .find_map(|(_, f)| top.child_by_field_name(f));
                assert!(
                    actual.is_some_and(|a| a.id() == nodes[i].0.id()),
                    "{} #{i}: receiver is not the receiver child",
                    case.id
                );
                receivers += 1;
            }
        }
        assert!(receivers > 0, "{}", p.id);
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

/// Index calls as (owner, name, qualifier, span).
type Seen = (
    String,
    Option<String>,
    Option<String>,
    std::ops::Range<usize>,
);

fn calls_of(index: &SyntaxIndex) -> Vec<Seen> {
    index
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
        .collect()
}

/// The only node of `kind` whose range is exactly `text`.
fn node_at<'t>(root: Node<'t>, source: &str, text: &str, kind: &str) -> Node<'t> {
    let range = locate(source, text, 0).unwrap();
    let hits: Vec<_> = crate::all_nodes(root)
        .into_iter()
        .filter(|n| n.kind() == kind && n.byte_range() == range)
        .collect();
    assert_eq!(hits.len(), 1, "{kind} at {text:?}");
    hits[0]
}

#[test]
fn wave2_owners() {
    for p in wave2_profiles() {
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
            // Lookalikes in comments and strings never become calls.
            let string = case
                .source
                .find("\"add(9)\"")
                .map(|s| s..s + "\"add(9)\"".len());
            assert!(
                index.calls.iter().all(|c| c.name.as_deref() != Some("fake")
                    && string
                        .as_ref()
                        .is_none_or(|r| !r.contains(&c.location.offset))),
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
        assert!(dynamic > 0 && repeated > 0 && qualified > 0, "{}", p.id);
        // C has no nested callable; the others own a lambda's calls.
        assert_eq!(nested > 0, p.id != "c", "{}", p.id);
    }

    let find = |id: &str| {
        wave2_profiles()
            .into_iter()
            .find_map(|p| p.records.iter().find(|c| c.id == id))
            .unwrap()
    };
    let span = |case: &Case<'_>, text: &str| locate(case.source, text, 0).unwrap();
    let inside = |outer: &std::ops::Range<usize>, inner: &std::ops::Range<usize>| {
        outer.start <= inner.start && inner.end <= outer.end
    };

    // Scala, block argument: the lambda is owned by the nested callable and
    // lies inside the invocation span.
    let sc = find("scala-run");
    let index = index_of(sc);
    let lambda = span(sc, "x => add(x, total)");
    let block = span(sc, "{ x => add(x, total) }");
    let def = index.definitions.iter().find(|d| d.span == lambda).unwrap();
    assert_eq!(def.key.qualified_symbol(), "run::<anon>");
    let foreach = index
        .calls
        .iter()
        .find(|c| c.name.as_deref() == Some("foreach"))
        .unwrap();
    assert!(inside(&foreach.span, &block) && foreach.span.end == block.end);
    // The explicit call in a for-comprehension body is owned by the
    // function.
    let comprehension = span(sc, "for (x <- items) yield inc(x)");
    let within: Vec<_> = calls_of(&index)
        .into_iter()
        .filter(|c| inside(&comprehension, &c.3))
        .collect();
    assert_eq!(
        within,
        [(
            "run".to_owned(),
            Some("inc".to_owned()),
            None,
            span(sc, "inc(x)")
        )]
    );
    // Apply on a value is an ordinary call named by the value, and a
    // conditional callee is dynamic.
    let pick = find("scala-pick");
    let index = index_of(pick);
    let got = calls_of(&index);
    assert!(got.contains(&(
        "pick".to_owned(),
        Some("h".to_owned()),
        None,
        span(pick, "h(3)")
    )));
    assert!(got.contains(&(
        "pick".to_owned(),
        None,
        None,
        span(pick, "(if (b) f else g)(inner(1))")
    )));

    // C, macro style: with the macro defined in the same file, the grammar
    // keeps the replacement text as an opaque preproc_arg and parses the
    // invocation as a plain call named by the macro. Grammar side only; the
    // index result for a file with a macro definition is owned by the
    // preprocessor rule and is deliberately not asserted here.
    let source = "#define LOG(x) emit(x)\nvoid f(int v) {\n    LOG(v);\n}\n";
    let tree = parse(&(super::c::PROFILE.language)(), source).unwrap();
    assert!(!tree.root_node().has_error());
    let def = node_at(
        tree.root_node(),
        source,
        "#define…\n",
        "preproc_function_def",
    );
    let value = def.child_by_field_name("value").unwrap();
    assert_eq!(
        (value.kind(), &source[value.byte_range()]),
        ("preproc_arg", "emit(x)")
    );
    let call = node_at(tree.root_node(), source, "LOG(v)", "call_expression");
    assert_eq!(
        call.child_by_field_name("function").unwrap().kind(),
        "identifier"
    );

    // C and C++, `#if 0`: the grammar parses the disabled call as an
    // ordinary call under a preproc_if whose condition is the literal 0.
    // The index side (no clean call, file incomplete) belongs to the
    // preprocessor region rule and is not asserted here.
    let source = "void f(int x) {\n#if 0\n    check(x);\n#endif\n    publish(x);\n}\n";
    for p in [&super::c::PROFILE, &super::cpp::PROFILE] {
        let tree = parse(&(p.language)(), source).unwrap();
        assert!(!tree.root_node().has_error(), "{}", p.id);
        let call = node_at(tree.root_node(), source, "check(x)", "call_expression");
        let region = std::iter::successors(Some(call), |n| n.parent())
            .find(|n| n.kind() == "preproc_if")
            .unwrap();
        let cond = region.child_by_field_name("condition").unwrap();
        assert_eq!(
            (cond.kind(), &source[cond.byte_range()]),
            ("number_literal", "0"),
            "{}",
            p.id
        );
        assert!(has_token(region, "#if") && has_token(region, "#endif"));
    }

    // C, function pointers: a parenthesized dereference and a subscript are
    // dynamic, and a member call keeps its field name and receiver.
    let c = find("c-run");
    let got = calls_of(&index_of(c));
    assert!(got.contains(&("run".to_owned(), None, None, span(c, "(*fp)(total)"))));
    assert!(got.contains(&(
        "run".to_owned(),
        Some("apply".to_owned()),
        Some("ops".to_owned()),
        span(c, "ops->apply(total)")
    )));

    // C++: `.`, `->` and `::` keep their receivers or scopes as qualifiers,
    // a template callee is named without its arguments, the lambda owns its
    // call and lies outside every call span.
    let cc = find("cpp-run");
    let index = index_of(cc);
    let got = calls_of(&index);
    for want in [
        ("run", "size", Some("svc"), "svc.size()"),
        ("run", "info", Some("ptr"), "ptr->info(note)"),
        ("run", "scale", Some("ns"), "ns::scale(total)"),
        ("run", "cast", None, "cast<int>(total)"),
        ("run::<anon>", "add", None, "add(x, total)"),
    ] {
        let seen = (
            want.0.to_owned(),
            Some(want.1.to_owned()),
            want.2.map(str::to_owned),
            span(cc, want.3),
        );
        assert!(got.contains(&seen), "{want:?}");
    }
    let lambda = span(cc, "[&](int x) { return add(x, total); }");
    assert!(
        index
            .definitions
            .iter()
            .any(|d| d.span == lambda && d.key.qualified_symbol() == "run::<anon>")
    );
    assert!(index.calls.iter().all(|c| !inside(&c.span, &lambda)));
    assert!(index.complete);
}

/// Index a standalone probe source.
fn index_source(grammar: Grammar, path: &str, source: &str) -> SyntaxIndex {
    let path = RepoPath::new(path).unwrap();
    universal::index(grammar, &path, source.as_bytes()).unwrap()
}

/// No call span overlaps `gap`.
fn no_call_at(index: &SyntaxIndex, gap: &std::ops::Range<usize>) -> bool {
    index
        .calls
        .iter()
        .all(|c| c.span.end <= gap.start || gap.end <= c.span.start)
}

#[test]
fn limitation_scala_parenless_member() {
    // Implicit calls are outside the syntax model.
    let source = "def f(note: String): Int = {\n  val size = note.length\n  size\n}\n";
    let index = index_source(Grammar::Scala, "svc/Len.scala", source);
    assert!(index.calls.is_empty(), "{:?}", calls_of(&index));
    assert!(no_call_at(
        &index,
        &locate(source, "note.length", 0).unwrap()
    ));
    assert!(index.complete);
}

#[test]
fn limitation_scala_for_comprehension() {
    // Implicit calls are outside the syntax model.
    let source = "def f(items: List[Int]) = for (x <- load(items)) yield x\n";
    let index = index_source(Grammar::Scala, "svc/For.scala", source);
    // The desugared map is not a call; the explicit call in the generator
    // is indexed and owned by the function.
    assert_eq!(
        calls_of(&index),
        [(
            "f".to_owned(),
            Some("load".to_owned()),
            None,
            locate(source, "load(items)", 0).unwrap()
        )]
    );
    assert!(index.complete);
}

#[test]
fn limitation_cpp_operator_overload() {
    // Implicit calls are outside the syntax model.
    let source = "int run(Svc svc, int total) {\n    return svc + total;\n}\n";
    let index = index_source(Grammar::Cpp, "src/op.cpp", source);
    assert!(index.calls.is_empty(), "{:?}", calls_of(&index));
    assert!(no_call_at(
        &index,
        &locate(source, "svc + total", 0).unwrap()
    ));
    assert!(index.complete);
    // The same operator inside the cpp-run record yields no call either.
    let cc = super::cpp::PROFILE
        .records
        .iter()
        .find(|c| c.id == "cpp-run")
        .unwrap();
    let operator = locate(cc.source, "svc + total", 0).unwrap();
    assert!(no_call_at(&index_of(cc), &operator));
}

#[test]
fn wave2_neighbors() {
    let mut everything = vec![];
    for p in wave2_profiles() {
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
        for good in [run, pick, other] {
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
    // Only the three malformed neighbors are incomplete.
    let incomplete_paths: Vec<_> = single
        .iter()
        .zip(&paths)
        .filter(|(r, _)| !r.as_ref().unwrap().complete)
        .map(|(_, path)| path.as_str())
        .collect();
    assert_eq!(
        incomplete_paths,
        ["svc/Bad.scala", "src/bad.c", "src/bad.cc"]
    );
}

/// The shared checks plus the local shape assertions.
fn check_wave(p: &Profile, case: &Case<'_>) -> Check {
    check_all(p, case)?;
    check_shapes(p, case).map(|_| ())
}

/// The gap that only the local shape check can reject when it is claimed
/// as modeled.
fn unmodeled_kind(p: &Profile) -> &'static str {
    match p.id {
        "scala" => "for_expression",
        "c" => "parenthesized_expression",
        _ => "binary_expression",
    }
}

#[test]
fn wave2_rejects_drift() {
    let all = wave2_profiles();
    for p in all {
        let language: Language = (p.language)();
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
                // C source parses cleanly as C++, but the C++ grammar wraps
                // an if condition in condition_clause.
                &["not in this grammar", "does not parse cleanly", "parent "],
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
            check_operands(p, &m.case(main)),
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
        // or, for C without a nested callable, a call given to the module.
        let mut m = Owned::of(main);
        match m.sites.iter().position(|s| s.owner.contains("::")) {
            Some(s) => m.sites[s].owner = main.defs[0].symbol,
            None => m.sites[0].owner = "<module>",
        }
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

        // An explicit gap claimed as modeled: the shared checks accept it,
        // only the precise shape check rejects it.
        let mut m = Owned::of(main);
        let kind = unmodeled_kind(p);
        let k = (0..main.ops.len())
            .find(|&k| main.ops[k].gap && main.ops[k].kind == kind)
            .unwrap();
        m.ops[k].gap = false;
        check_all(p, &m.case(main)).unwrap();
        expect(
            "unmodeled shape as modeled",
            &[
                "for-comprehension is not a gap",
                "dynamic callee is not a gap",
                "operator expression is not a gap",
            ],
            check_shapes(p, &m.case(main)).map(|_| ()),
        );
        // A macro-style or C member site claimed as resolved.
        if p.id == "c" {
            for name in ["LOG_INFO", "apply"] {
                let mut m = Owned::of(main);
                let s = m.sites.iter().position(|s| s.hint == name).unwrap();
                m.sites[s].gap = false;
                check_all(p, &m.case(main)).unwrap();
                expect(
                    "syntactic site as resolved",
                    &["is not a recorded gap"],
                    check_shapes(p, &m.case(main)).map(|_| ()),
                );
            }
        }

        // A Scala operator call or selection without parentheses claimed as
        // modeled: the shared checks accept both.
        if p.id == "scala" {
            for (kind, reason) in [
                ("infix_expression", "infix expression is not a gap"),
                (
                    "field_expression",
                    "selection without parentheses is not a gap",
                ),
            ] {
                let mut m = Owned::of(main);
                let k = (0..main.ops.len())
                    .find(|&k| {
                        main.ops[k].gap && main.ops[k].kind == kind && main.ops[k].op != Op::Call
                    })
                    .unwrap();
                m.ops[k].gap = false;
                check_all(p, &m.case(main)).unwrap();
                expect(
                    "scala gap as modeled",
                    &[reason],
                    check_shapes(p, &m.case(main)).map(|_| ()),
                );
            }
        }

        eprintln!("{}: mutations rejected {} {killed:?}", p.id, killed.len());
        let extra = if p.id == "cpp" { 0 } else { 2 };
        assert_eq!(killed.len(), 19 + extra, "{}", p.id);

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
