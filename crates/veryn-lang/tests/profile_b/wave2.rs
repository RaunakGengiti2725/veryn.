//! Wave 2 grammar contracts for Elixir, Dart, Lua and Bash. The shared
//! checks run unchanged. Local assertions cover what a shared field cannot
//! express: Elixir call arguments sit in an unfielded list and Bash command
//! arguments under a repeated field with no list node, so for those two
//! grammars the order, nesting and owning call of every recorded argument
//! are checked against the tree here. Limitation tests pin the exact
//! observed value of shapes the shared model cannot represent yet, so a
//! future model change flips them on purpose. These are syntax contracts
//! only, never semantic verdicts.
use crate::{
    Case, Check, Observation, Occ, Op, Owned, Profile, Role, char_column, check_all, check_calls,
    check_fields, check_observation, check_operands, check_operands_used, children, coords,
    for_reason, grammar_of, locate, parse, parse_error_only, receiver_of, remove_subtree, resolve,
};
use std::collections::BTreeSet;
use std::ops::Range;
use tree_sitter::{Language, Node};
use veryn_core::{evidence::UnknownCause, id::RepoPath};
use veryn_lang::universal::{self, Grammar, SyntaxIndex};

fn wave2_profiles() -> [&'static Profile; 4] {
    [
        &super::elixir::PROFILE,
        &super::dart::PROFILE,
        &super::lua::PROFILE,
        &super::bash::PROFILE,
    ]
}

/// Grammar id and every routed path: each listed extension and one
/// uppercase spelling, as the registry routes them.
const ROUTES: [(&str, &[&str]); 4] = [
    ("elixir", &["a/x.ex", "a/x.exs", "a/X.EX"]),
    ("dart", &["a/x.dart", "a/X.DART"]),
    ("lua", &["a/x.lua", "a/X.LUA"]),
    ("bash", &["a/x.sh", "a/x.bash", "a/X.SH"]),
];

/// Grammars whose call arguments have no shared argument role (D402).
fn unfielded(p: &Profile) -> bool {
    matches!(p.id, "elixir" | "bash")
}

/// Named, non-extra children of `n` with their field names.
fn kids<'t>(n: Node<'t>) -> Vec<(Option<&'t str>, Node<'t>)> {
    let mut out = vec![];
    let mut c = n.walk();
    if c.goto_first_child() {
        loop {
            let node = c.node();
            if node.is_named() && !node.is_extra() {
                out.push((c.field_name(), node));
            }
            if !c.goto_next_sibling() {
                break;
            }
        }
    }
    out
}

/// Field names and kinds of the named children of `n`.
fn shape<'t>(n: Node<'t>) -> Vec<(Option<&'t str>, &'t str)> {
    kids(n).into_iter().map(|(f, k)| (f, k.kind())).collect()
}

/// The argument nodes the tree gives a call. Elixir: the named children of
/// the call's unfielded `arguments` child. Bash: the children under the
/// repeated field `argument`.
fn tree_arguments<'t>(id: &str, call: Node<'t>) -> Vec<Node<'t>> {
    let all = kids(call);
    match id {
        "elixir" => all
            .into_iter()
            .filter(|(f, n)| f.is_none() && n.kind() == "arguments")
            .flat_map(|(_, n)| kids(n).into_iter().map(|(_, a)| a))
            .collect(),
        "bash" => all
            .into_iter()
            .filter(|(f, _)| *f == Some("argument"))
            .map(|(_, n)| n)
            .collect(),
        _ => vec![],
    }
}

/// Whether a recorded child of a call is one of its arguments.
fn is_argument(id: &str, o: &Occ) -> bool {
    match id {
        "elixir" => o.parent == "arguments" && o.role == Role::Other,
        "bash" => o.field == Some("argument") && o.role == Role::Other,
        _ => false,
    }
}

/// For Elixir and Bash (D402): every selected call records exactly the
/// arguments the tree gives it, in byte order, and each recorded argument
/// belongs to the call that owns it in the tree. Nesting follows, because a
/// nested call's arguments must be recorded under that nested call.
fn check_arguments(p: &Profile, case: &Case<'_>) -> Check {
    if !unfielded(p) {
        return Ok(());
    }
    let language = (p.language)();
    let tree = parse(&language, case.source)?;
    let nodes = resolve(&language, &tree, case)?;
    for i in (0..case.ops.len()).filter(|&i| case.ops[i].op == Op::Call) {
        let actual: Vec<Range<usize>> = tree_arguments(p.id, nodes[i].0)
            .iter()
            .map(Node::byte_range)
            .collect();
        if actual.windows(2).any(|w| w[0].end > w[1].start) {
            return Err(format!("{} #{i}: tree arguments overlap", case.id));
        }
        let recorded: Vec<Range<usize>> = children(case, i)
            .filter(|(_, o)| is_argument(p.id, o))
            .map(|(j, _)| nodes[j].1.clone())
            .collect();
        if recorded != actual {
            return Err(format!(
                "{} #{i}: recorded arguments {recorded:?} differ from the tree arguments {actual:?}",
                case.id
            ));
        }
    }
    Ok(())
}

/// The shared checks plus the local argument check.
fn check_wave(p: &Profile, case: &Case<'_>) -> Check {
    check_all(p, case)?;
    check_arguments(p, case)
}

/// Index a standalone probe source.
fn index_source(grammar: Grammar, path: &str, source: &str) -> SyntaxIndex {
    universal::index(grammar, &RepoPath::new(path).unwrap(), source.as_bytes()).unwrap()
}

/// The only node of `kind` whose bytes are exactly `text`.
fn node_at<'t>(root: Node<'t>, source: &str, text: &str, kind: &str) -> Node<'t> {
    let mut found = vec![];
    let mut stack = vec![root];
    while let Some(n) = stack.pop() {
        if n.kind() == kind && &source[n.byte_range()] == text {
            found.push(n);
        }
        let mut c = n.walk();
        stack.extend(n.children(&mut c));
    }
    assert_eq!(found.len(), 1, "{kind} {text:?}");
    found[0]
}

fn text_of<'s>(source: &'s str, n: Node<'_>) -> &'s str {
    &source[n.byte_range()]
}

/// Index calls as (name, qualifier, span).
fn calls_of(index: &SyntaxIndex) -> Vec<(Option<&str>, Option<&str>, Range<usize>)> {
    index
        .calls
        .iter()
        .map(|c| (c.name.as_deref(), c.qualifier.as_deref(), c.span.clone()))
        .collect()
}

#[test]
fn wave2_fields() {
    let all = wave2_profiles();
    for (p, (id, paths)) in all.iter().zip(ROUTES) {
        assert_eq!(p.id, id);
        let grammar = grammar_of(&format!("probe.{}", p.extension)).unwrap();
        assert_eq!((grammar.id(), grammar.version()), (p.id, p.version));
        for path in paths {
            assert_eq!(grammar_of(path).unwrap(), grammar, "{path}");
        }
        let language = (p.language)();
        let (mut ops, mut gaps, mut unsupported) = (0, 0, 0);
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
        }
        eprintln!(
            "{}: records {} occurrences {ops} gaps {gaps} unsupported {unsupported}",
            p.id,
            p.records.len()
        );
        assert!(unsupported > 0, "{} has no unsupported form", p.id);
    }
    let versions: Vec<_> = all.iter().map(|p| (p.id, p.version)).collect();
    assert_eq!(
        versions,
        [
            ("elixir", "0.3.5"),
            ("dart", "0.3.0"),
            ("lua", "0.5.0"),
            ("bash", "0.25.1")
        ]
    );
    elixir_dot_without_parentheses();
}

/// Finding, grammar side only (D401): `doc.size` (a field read on a
/// variable) and `Mod.size` (a zero-arity remote call) are the same call
/// shape with a dot target; only the dot's left kind tells them apart. The
/// index reports a call for both, and the one on `doc` is a false call
/// edge routed to the universal lane, so no index value is asserted here.
fn elixir_dot_without_parentheses() {
    let source = "def lim(doc) do\n  x = doc.size\n  y = Mod.size\nend\n";
    let language: Language = tree_sitter_elixir::LANGUAGE.into();
    let tree = parse(&language, source).unwrap();
    let root = tree.root_node();
    assert!(!root.has_error());
    for (text, left) in [("doc.size", "identifier"), ("Mod.size", "alias")] {
        let call = node_at(root, source, text, "call");
        assert_eq!(shape(call), [(Some("target"), "dot")], "{text}");
        let dot = call.child_by_field_name("target").unwrap();
        assert_eq!(
            shape(dot),
            [(Some("left"), left), (Some("right"), "identifier")],
            "{text}"
        );
        let parent = call.parent().unwrap();
        assert_eq!(parent.kind(), "binary_operator");
        assert_eq!(
            parent.child_by_field_name("right").map(|n| n.id()),
            Some(call.id())
        );
    }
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
        for (k, spec) in p.receivers {
            let (f, child) = spec.split_once(':').unwrap_or((spec, ""));
            assert!(
                kind(k)
                    && language.field_id_for_name(f).is_some()
                    && (child.is_empty() || kind(child)),
                "{}",
                p.id
            );
        }
        let mut used = vec![false; p.edges.len()];
        let mut arguments = 0;
        for case in p.records {
            check_operands(p, case).unwrap();
            for r in check_operands_used(p, case).unwrap() {
                used[r] = true;
            }
            check_arguments(p, case).unwrap();
            arguments += case
                .ops
                .iter()
                .filter(|o| match p.id {
                    "elixir" | "bash" => {
                        o.of.is_some_and(|j| case.ops[j].op == Op::Call) && is_argument(p.id, o)
                    }
                    _ => o.role == Role::Argument,
                })
                .count();
        }
        let dead: Vec<_> = p.edges.iter().zip(&used).filter(|(_, u)| !**u).collect();
        assert!(dead.is_empty(), "{}: unused rules {dead:?}", p.id);
        let calls = p
            .records
            .iter()
            .flat_map(|c| c.ops)
            .filter(|o| o.op == Op::Call)
            .count();
        eprintln!("{}: call occurrences {calls} arguments {arguments}", p.id);
        assert!(arguments > 0, "{}", p.id);
        // Elixir and Bash never use the shared argument roles (D402).
        if unfielded(p) {
            assert!(
                p.records
                    .iter()
                    .flat_map(|c| c.ops)
                    .all(|o| !matches!(o.role, Role::Argument | Role::Arguments)
                        && o.op != Op::Arguments),
                "{}",
                p.id
            );
        }
    }
}

#[test]
fn wave2_owners() {
    for p in wave2_profiles() {
        let language = (p.language)();
        for case in p.records {
            check_calls(&language, case).unwrap();
        }
        let sites: Vec<_> = p.records.iter().flat_map(|c| c.sites).collect();
        let dynamic = sites.iter().filter(|s| s.name.is_none()).count();
        let repeated = sites.iter().filter(|s| s.ordinal > 0).count();
        let observed_gaps = sites.iter().filter(|s| s.gap).count();
        let defs = p.records.iter().map(|c| c.defs.len()).sum::<usize>();
        let owners: BTreeSet<_> = sites.iter().map(|s| s.owner).collect();
        eprintln!(
            "{}: definitions {defs} sites {} dynamic {dynamic} repeated {repeated} index gaps {observed_gaps} owners {owners:?}",
            p.id,
            sites.len()
        );
        assert!(dynamic + observed_gaps > 0 && repeated > 0, "{}", p.id);
        let mut unqualified = 0;
        for case in p.records {
            let index = index_source(grammar_of(case.path).unwrap(), case.path, case.source);
            // Lookalikes in comments and strings never become calls.
            assert!(
                index
                    .calls
                    .iter()
                    .all(|c| !matches!(c.name.as_deref(), Some("fake"))),
                "{}",
                case.id
            );
            // Calls with no selected receiver are static and unqualified.
            let tree = parse(&language, case.source).unwrap();
            let nodes = resolve(&language, &tree, case).unwrap();
            for i in (0..case.ops.len()).filter(|&i| case.ops[i].op == Op::Call) {
                let callee = children(case, i).find(|(_, o)| o.role == Role::Callee);
                let receiver = [Some(i), callee.map(|(c, _)| c)]
                    .into_iter()
                    .flatten()
                    .flat_map(|j| children(case, j))
                    .any(|(_, o)| o.role == Role::Receiver);
                if receiver
                    || callee.is_none_or(|(_, o)| o.gap || o.op == Op::Call)
                    || case.ops[i].gap
                {
                    continue;
                }
                let span = nodes[i].0.byte_range();
                let hits: Vec<_> = index.calls.iter().filter(|c| c.span == span).collect();
                assert_eq!(hits.len(), 1, "{} #{i}", case.id);
                assert!(
                    hits[0].qualifier.is_none() && hits[0].name.is_some(),
                    "{} #{i}: {:?}",
                    case.id,
                    hits[0]
                );
                unqualified += 1;
            }
        }
        assert!(unqualified > 0, "{}", p.id);
        for o in p.observations {
            assert_eq!(
                grammar_of(o.path).unwrap(),
                grammar_of(p.records[0].path).unwrap()
            );
            check_observation(o).unwrap();
            let limited = if o.note.is_empty() { "" } else { " LIMITATION" };
            eprintln!(
                "{}: observed {} complete {} calls {}{limited} {}",
                p.id,
                o.id,
                o.complete,
                o.sites.len(),
                o.note
            );
        }
        assert!(!p.observations.is_empty(), "{}", p.id);
    }
}

#[test]
fn wave2_neighbors() {
    for p in wave2_profiles() {
        let grammar = grammar_of(&format!("probe.{}", p.extension)).unwrap();
        let clean = &p.records[1];
        let paths =
            [clean.path, p.malformed.path, p.sibling.path].map(|s| RepoPath::new(s).unwrap());
        for path in &paths {
            assert_eq!(grammar_of(path.as_str()).unwrap(), grammar);
        }
        let sources = [clean.source, p.malformed.source, p.sibling.source];
        let forward: Vec<_> = (0..3)
            .map(|i| (grammar, &paths[i], sources[i].as_bytes()))
            .collect();
        let reversed: Vec<_> = forward.iter().rev().copied().collect();
        let a = universal::index_batch(&forward);
        let mut b = universal::index_batch(&reversed);
        b.reverse();
        assert_eq!(a, b, "{}: batch order changed results", p.id);
        for i in 0..3 {
            assert_eq!(
                a[i],
                universal::index(grammar, &paths[i], sources[i].as_bytes()),
                "{}",
                p.id
            );
        }
        let [Ok(good), Ok(bad), Ok(other)] = [&a[0], &a[1], &a[2]] else {
            panic!("{}: unexpected outcome {a:?}", p.id);
        };
        assert!(
            good.complete && other.complete && good.diagnostics.is_empty(),
            "{}",
            p.id
        );
        assert!(
            !bad.complete,
            "{}: malformed neighbor reported complete",
            p.id
        );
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
            (line, column)
        );
        let pick = |index: &SyntaxIndex| {
            let hits: Vec<_> = index
                .calls
                .iter()
                .filter(|c| c.name.as_deref() == Some(p.shared))
                .cloned()
                .collect();
            assert_eq!(hits.len(), 1, "{}", p.id);
            hits[0].clone()
        };
        let (x, y) = (pick(good), pick(other));
        assert_ne!(x.key, y.key, "{}", p.id);
        assert_eq!(
            (x.key.callee_hint(), x.key.ordinal()),
            (y.key.callee_hint(), y.key.ordinal())
        );
        assert_eq!(x.key.function().repo_path(), &paths[0]);
        assert_eq!(y.key.function().repo_path(), &paths[2]);
        check_wave(p, clean).unwrap();
    }
}

/// The nested-argument row of Elixir or Bash: the outer call, one of its
/// arguments, the nested call, and one argument of the nested call.
fn nested_row(p: &Profile) -> (&'static crate::Record, usize, usize) {
    let (id, text) = match p.id {
        "elixir" => ("elixir-forms", "publish(load(doc))"),
        _ => ("bash-run", "publish \"$(load…\"$x\""),
    };
    let case = p.records.iter().find(|c| c.id == id).unwrap();
    let outer = case
        .ops
        .iter()
        .position(|o| o.op == Op::Call && o.text == text)
        .unwrap();
    let inner = (outer + 1..case.ops.len())
        .find(|&k| case.ops[k].op == Op::Call)
        .unwrap();
    (case, outer, inner)
}

/// Every named mutation is rejected, and for the reason it targets. Then
/// selection-preserving role and receiver drift on every real record.
#[test]
fn wave2_rejects_drift() {
    let all = wave2_profiles();
    let mut visited = BTreeSet::new();
    for &p in &all {
        let language = (p.language)();
        let main = &p.records[0];
        let dynamic = &p.records[1];
        let mut killed = 0;
        let mut expect = |name: &str, result: Check, reasons: &[&str]| {
            let Err(reason) = result else {
                panic!("{}: mutation {name} was not rejected", p.id);
            };
            assert!(
                for_reason(&reason, reasons),
                "{}: {name} rejected for another reason: {reason}",
                p.id
            );
            eprintln!("{}: {name} rejected: {reason}", p.id);
            killed += 1;
        };
        for case in p.records {
            check_wave(p, case).unwrap();
        }

        // A field that exists in the grammar but belongs to another production.
        let alt = if language.field_id_for_name("condition").is_some() {
            "condition"
        } else {
            "right"
        };
        let mut m = Owned::of(main);
        let k = m
            .ops
            .iter()
            .position(|o| o.field.is_some_and(|f| f != alt))
            .unwrap();
        m.ops[k].field = Some(alt);
        let wanted = format!("expected Some({alt:?})");
        expect(
            "wrong production field",
            check_fields(&language, &m.case(main)),
            &[&wanted],
        );

        // Missing and duplicate expected occurrences.
        let mut m = Owned::of(main);
        let k = m.ops.iter().position(|o| o.op == Op::Call).unwrap();
        m.ops[k].nth += 50;
        expect(
            "missing occurrence",
            check_fields(&language, &m.case(main)),
            &["missing occurrence"],
        );
        let mut m = Owned::of(main);
        m.ops.insert(k + 1, m.ops[k]);
        expect(
            "duplicate occurrence",
            check_fields(&language, &m.case(main)),
            &["duplicate of"],
        );

        if unfielded(p) {
            // D402: three local argument mutations on the nested row replace
            // the shared argument mutations, which need an argument role.
            let (case, outer, inner) = nested_row(p);
            let arg_of = |c: usize| {
                children(case, c)
                    .find(|(_, o)| is_argument(p.id, o))
                    .map(|(j, _)| j)
                    .unwrap()
            };
            let last_of = |c: usize| {
                children(case, c)
                    .filter(|(_, o)| is_argument(p.id, o))
                    .map(|(j, _)| j)
                    .last()
                    .unwrap()
            };
            let (a, b) = (last_of(outer), arg_of(inner));
            // Exchange two argument selections of the nested row, keeping
            // each slot's owner.
            let mut m = Owned::of(case);
            let (x, y) = (m.ops[a], m.ops[b]);
            (m.ops[a].text, m.ops[a].nth, m.ops[a].kind, m.ops[a].op) =
                (y.text, y.nth, y.kind, y.op);
            (m.ops[b].text, m.ops[b].nth, m.ops[b].kind, m.ops[b].op) =
                (x.text, x.nth, x.kind, x.op);
            eprintln!(
                "{}: D402 swapped argument texts, shared checks: {:?}",
                p.id,
                check_all(p, &m.case(case))
            );
            expect(
                "D402 swapped nested argument texts",
                check_arguments(p, &m.case(case)),
                &["differ from the tree arguments"],
            );
            // Drop one argument of the nested row.
            let mut m = Owned::of(case);
            remove_subtree(&mut m, last_of(outer));
            eprintln!(
                "{}: D402 dropped argument, shared checks: {:?}",
                p.id,
                check_all(p, &m.case(case))
            );
            expect(
                "D402 dropped argument",
                check_arguments(p, &m.case(case)),
                &["differ from the tree arguments"],
            );
            // Exchange the owning calls of two arguments.
            let mut m = Owned::of(case);
            (m.ops[a].of, m.ops[b].of) = (m.ops[b].of, m.ops[a].of);
            eprintln!(
                "{}: D402 swapped argument owners, shared checks: {:?}",
                p.id,
                check_all(p, &m.case(case))
            );
            expect(
                "D402 swapped argument owners",
                check_arguments(p, &m.case(case)),
                &["differ from the tree arguments"],
            );
        } else {
            // Swapped nested operands: both selections are valid on their own.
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
                "swapped nested operands",
                check_operands(p, &m.case(main)),
                &["out of document order", "nearest selected ancestor"],
            );
            let mut m = Owned::of(main);
            (m.ops[a].of, m.ops[b].of) = (m.ops[b].of, m.ops[a].of);
            check_fields(&language, &m.case(main)).unwrap();
            expect(
                "swapped operand owners",
                check_operands(p, &m.case(main)),
                &["nearest selected ancestor"],
            );
            // An omitted argument leaves a slot of the actual list uncovered.
            let mut m = Owned::of(main);
            let k = (0..m.ops.len())
                .find(|&k| {
                    m.ops[k].role == Role::Argument && !m.ops.iter().any(|o| o.of == Some(k))
                })
                .unwrap();
            m.ops.remove(k);
            for o in &mut m.ops {
                o.of = o.of.map(|j| if j > k { j - 1 } else { j });
            }
            check_fields(&language, &m.case(main)).unwrap();
            expect(
                "omitted argument",
                check_operands(p, &m.case(main)),
                &["argument slots do not cover"],
            );
            // An argument list the tree provides, removed with its arguments.
            let mut m = Owned::of(main);
            let k = m.ops.iter().position(|o| o.op == Op::Arguments).unwrap();
            remove_subtree(&mut m, k);
            check_fields(&language, &m.case(main)).unwrap();
            expect(
                "omitted argument list",
                check_operands(p, &m.case(main)),
                &["argument list"],
            );
        }

        // An operand attached to the operation enclosing its real owner.
        let mut m = Owned::of(main);
        let k = (0..m.ops.len())
            .find(|&k| {
                m.ops[k].role == Role::Value
                    && m.ops[k].of.is_some_and(|j| m.ops[j].op == Op::Assign)
            })
            .unwrap();
        m.ops[k].of = m.ops[m.ops[k].of.unwrap()].of;
        check_fields(&language, &m.case(main)).unwrap();
        expect(
            "skipped enclosing operation",
            check_operands(p, &m.case(main)),
            &["nearest selected ancestor"],
        );

        // Dynamic versus static confusion, in the data and in the roles.
        let mut m = Owned::of(dynamic);
        let k = m.sites.iter().position(|s| s.name.is_none()).unwrap();
        m.sites[k].name = Some(m.sites[k].hint);
        expect(
            "dynamic as static site",
            check_calls(&language, &m.case(dynamic)),
            &[": calls ["],
        );
        let mut m = Owned::of(dynamic);
        let k = m
            .ops
            .iter()
            .position(|o| o.gap && matches!(o.role, Role::Callee | Role::Receiver))
            .unwrap();
        m.ops[k].op = Op::Name;
        m.ops[k].gap = false;
        expect(
            "unsupported callee or receiver as static",
            check_calls(&language, &m.case(dynamic)),
            &[
                "static callee reported as dynamic",
                "static receiver dropped without a recorded gap",
            ],
        );
        let mut m = Owned::of(main);
        let k = m
            .ops
            .iter()
            .position(|o| o.role == Role::Callee && o.op == Op::Name)
            .unwrap();
        (m.ops[k].op, m.ops[k].gap) = (Op::Unsupported, true);
        check_fields(&language, &m.case(main)).unwrap();
        expect(
            "static callee as unsupported",
            check_calls(&language, &m.case(main)),
            &["dynamic callee named"],
        );

        // Wrong owner: a site moved to another definition of its record,
        // preferring a call inside a nested callable.
        let (case, k) = p
            .records
            .iter()
            .flat_map(|c| (0..c.sites.len()).map(move |k| (c, k)))
            .filter(|(c, k)| c.sites[*k].owner != c.defs[0].symbol)
            .max_by_key(|(c, k)| c.sites[*k].owner.contains("::"))
            .unwrap();
        let mut m = Owned::of(case);
        m.sites[k].owner = case.defs[0].symbol;
        expect(
            "wrong owner",
            check_calls(&language, &m.case(case)),
            &[": calls ["],
        );

        // A character column instead of the UTF-8 byte column.
        let mut m = Owned::of(dynamic);
        let pin = m.pins[0];
        let offset = locate(dynamic.source, pin.text, pin.nth).unwrap().start;
        let chars = char_column(dynamic.source, offset);
        assert_ne!(chars, pin.column, "{}: pin has no multibyte prefix", p.id);
        m.pins[0].column = chars;
        expect(
            "character column",
            check_fields(&language, &m.case(dynamic)),
            &[": pin "],
        );

        // A parent kind taken from an enclosing production.
        let mut m = Owned::of(main);
        let k = (0..m.ops.len())
            .find(|&k| {
                m.ops[k]
                    .of
                    .is_some_and(|j| m.ops[j].kind != m.ops[k].parent)
            })
            .unwrap();
        m.ops[k].parent = m.ops[m.ops[k].of.unwrap()].kind;
        expect(
            "wrong parent",
            check_fields(&language, &m.case(main)),
            &[": parent "],
        );

        // Two sibling leaves listed out of document order.
        let mut m = Owned::of(main);
        let leaf = |k: usize| !m.ops.iter().any(|o| o.of == Some(k));
        let k = (0..m.ops.len() - 1)
            .find(|&k| m.ops[k].of == m.ops[k + 1].of && leaf(k) && leaf(k + 1))
            .unwrap();
        m.ops.swap(k, k + 1);
        check_fields(&language, &m.case(main)).unwrap();
        expect(
            "reordered siblings",
            check_operands(p, &m.case(main)),
            &["out of document order"],
        );

        // A named call whose callee occurrence is dropped is not dynamic.
        let mut m = Owned::of(main);
        let k = (0..m.ops.len())
            .find(|&k| {
                m.ops[k].role == Role::Callee
                    && m.ops[k].op == Op::Name
                    && !m.ops.iter().any(|o| o.of == Some(k))
            })
            .unwrap();
        remove_subtree(&mut m, k);
        expect(
            "dropped callee",
            check_calls(&language, &m.case(main)),
            &["a call without a callee is not dynamic"],
        );

        // A nested callable or a call hidden as a gap no longer matches the index.
        let mut m = Owned::of(main);
        let k = m.ops.iter().rposition(|o| o.op == Op::Function).unwrap();
        m.ops[k].gap = true;
        expect(
            "callable hidden as gap",
            check_calls(&language, &m.case(main)),
            &["function occurrences"],
        );
        let mut m = Owned::of(main);
        let k = m.ops.iter().rposition(|o| o.op == Op::Call).unwrap();
        m.ops[k].gap = true;
        expect(
            "call hidden as gap",
            check_calls(&language, &m.case(main)),
            &["call occurrences for"],
        );

        if p.receivers.is_empty() {
            // Bash has no receiver. Substitute: two calls exchange their
            // command-name selections, so each name span lands in the other
            // command.
            let mut m = Owned::of(main);
            let names: Vec<_> = (0..m.ops.len())
                .filter(|&k| m.ops[k].role == Role::Callee && m.ops[k].op == Op::Name)
                .collect();
            let (a, b) = (names[0], names[1]);
            let (ta, na) = (m.ops[a].text, m.ops[a].nth);
            (m.ops[a].text, m.ops[a].nth) = (m.ops[b].text, m.ops[b].nth);
            (m.ops[b].text, m.ops[b].nth) = (ta, na);
            check_fields(&language, &m.case(main)).unwrap();
            expect(
                "exchanged command-name spans",
                check_operands(p, &m.case(main)),
                &["out of document order", "nearest selected ancestor"],
            );
        } else {
            // A receiver that supplies the qualifier cannot be unsupported.
            let mut m = Owned::of(main);
            let receivers: Vec<_> = main.sites.iter().filter_map(|s| s.qualifier).collect();
            let k = m
                .ops
                .iter()
                .position(|o| {
                    let text = &main.source[locate(main.source, o.text, o.nth).unwrap()];
                    // The receiver of a call or of its callee, never of a
                    // plain member access such as Lua's `M.count = n`.
                    let of_call = o.of.is_some_and(|j| {
                        main.ops[j].op == Op::Call
                            || (main.ops[j].role == Role::Callee
                                && main.ops[j].of.is_some_and(|c| main.ops[c].op == Op::Call))
                    });
                    o.role == Role::Receiver && of_call && receivers.contains(&text)
                })
                .unwrap();
            (m.ops[k].op, m.ops[k].gap) = (Op::Unsupported, true);
            expect(
                "qualifier from unsupported receiver",
                check_calls(&language, &m.case(main)),
                &["from an unsupported receiver"],
            );
        }

        // An observation drifting from the index is rejected.
        let o = &p.observations[0];
        expect(
            "observation completeness",
            check_observation(&Observation {
                complete: !o.complete,
                ..*o
            }),
            &[": complete "],
        );
        expect(
            "observation without its calls",
            check_observation(&Observation {
                sites: &o.sites[o.sites.len().min(1)..],
                defs: &[],
                ..*o
            }),
            &[": definitions ", ": calls ["],
        );
        let mut lacking = vec![(
            UnknownCause::ParseError,
            o.sites.first().map_or(("<", 0), |s| s.at),
        )];
        lacking.extend_from_slice(o.diagnostics);
        let lacking: &'static [_] = Box::leak(lacking.into_boxed_slice());
        expect(
            "observation with a diagnostic it lacks",
            check_observation(&Observation {
                diagnostics: lacking,
                ..*o
            }),
            &[": diagnostics "],
        );

        // An anonymous token must be marked as a gap.
        let mut anonymous = 0;
        for case in p.records {
            let tree = parse(&language, case.source).unwrap();
            let nodes = resolve(&language, &tree, case).unwrap();
            for (k, (node, _)) in nodes.iter().enumerate() {
                if !node.is_named() {
                    let mut m = Owned::of(case);
                    m.ops[k].gap = false;
                    expect(
                        "anonymous token as named",
                        check_fields(&language, &m.case(case)),
                        &["is anonymous"],
                    );
                    anonymous += 1;
                }
            }
        }

        // Foreign grammars reject this profile.
        for other in all.iter().filter(|o| o.id != p.id) {
            expect(
                "foreign grammar",
                check_fields(&(other.language)(), main),
                &[
                    "is not in this grammar",
                    "does not parse cleanly",
                    ": no ",
                    ": parent ",
                    ": field ",
                ],
            );
        }
        // Shared list: 22 mutations. Elixir and Bash replace the four that
        // need an argument role or list with the three D402 mutations; Bash
        // replaces the receiver mutation with the command-name exchange.
        let named = if unfielded(p) { 21 } else { 22 };
        eprintln!("{}: mutations rejected {killed}", p.id);
        assert_eq!(killed, named + anonymous + all.len() - 1, "{}", p.id);
        role_and_receiver_drift(p);
        visited.insert(p.id);
    }
    assert_eq!(
        visited,
        BTreeSet::from(["bash", "dart", "elixir", "lua"]),
        "grammars visited"
    );
}

/// Selection-preserving role and receiver drift on the real records, as the
/// shared harness does. A grammar without receivers (Bash) cannot remove
/// one; the command-name exchange above stands in for it.
fn role_and_receiver_drift(p: &Profile) {
    let language = (p.language)();
    let (mut swaps, mut demoted, mut promoted, mut removed, mut fabricated) = (0, 0, 0, 0, 0);
    for case in p.records {
        check_wave(p, case).unwrap();
        let tree = parse(&language, case.source).unwrap();
        let nodes = resolve(&language, &tree, case).unwrap();
        let ops = case.ops;
        let rejects_role = |m: &Owned, what: &str| {
            check_fields(&language, &m.case(case)).unwrap();
            let err = check_operands(p, &m.case(case))
                .expect_err(&format!("{}: {what} accepted", case.id));
            assert!(err.contains("grammar side"), "{}: {what}: {err}", case.id);
            assert!(check_wave(p, &m.case(case)).is_err());
        };
        for i in 0..ops.len() {
            for j in i + 1..ops.len() {
                if ops[i].of.is_none() || ops[i].of != ops[j].of || ops[i].role == ops[j].role {
                    continue;
                }
                let mut m = Owned::of(case);
                (m.ops[i].role, m.ops[j].role) = (ops[j].role, ops[i].role);
                rejects_role(&m, &format!("#{i} #{j} role swap"));
                swaps += 1;
            }
        }
        for i in (0..ops.len()).filter(|&i| ops[i].of.is_some() && ops[i].role != Role::Other) {
            let mut m = Owned::of(case);
            m.ops[i].role = Role::Other;
            rejects_role(&m, &format!("#{i} demoted"));
            demoted += 1;
        }
        for i in (0..ops.len()).filter(|&i| ops[i].of.is_some() && ops[i].role == Role::Other) {
            for role in [Role::Target, Role::Value, Role::Receiver, Role::Body] {
                let mut m = Owned::of(case);
                m.ops[i].role = role;
                rejects_role(&m, &format!("#{i} promoted to {role:?}"));
                promoted += 1;
            }
        }
        for k in (0..ops.len()).filter(|&k| ops[k].role == Role::Receiver) {
            let mut m = Owned::of(case);
            remove_subtree(&mut m, k);
            check_fields(&language, &m.case(case)).unwrap();
            let err = check_operands(p, &m.case(case))
                .expect_err(&format!("{}: receiver #{k} removal accepted", case.id));
            assert!(err.contains("receiver"), "{}: #{k}: {err}", case.id);
            removed += 1;
        }
        for (i, (node, _)) in nodes.iter().enumerate() {
            if !matches!(ops[i].op, Op::Call | Op::Member)
                || p.receivers
                    .iter()
                    .any(|(k, f)| node.kind() == *k && receiver_of(*node, f).is_some())
            {
                continue;
            }
            for (c, _) in children(case, i).filter(|(_, o)| o.role != Role::Receiver) {
                let mut m = Owned::of(case);
                m.ops[c].role = Role::Receiver;
                rejects_role(&m, &format!("#{c} fabricated receiver"));
                fabricated += 1;
            }
        }
    }
    eprintln!(
        "{}: role swaps {swaps} demoted {demoted} promoted {promoted} receivers removed {removed} fabricated {fabricated}",
        p.id
    );
    assert!(
        swaps > 0 && demoted > 0 && promoted > 0 && fabricated > 0,
        "{}",
        p.id
    );
    assert_eq!(removed > 0, !p.receivers.is_empty(), "{}", p.id);
}

/// Elixir and Bash grammar and index facts for a standalone source.
fn elixir() -> Language {
    tree_sitter_elixir::LANGUAGE.into()
}

fn dart() -> Language {
    tree_sitter_dart::LANGUAGE.into()
}

fn bash() -> Language {
    tree_sitter_bash::LANGUAGE.into()
}

// D382: the piped value is an implicit first argument. The call on the
// right of `|>` has an empty argument list, so no record can claim `doc` as
// argument 0 through a shared role. The index reports the call `publish`
// with its own span only.
#[test]
fn limitation_elixir_pipe_argument() {
    let source = "def lim(doc) do\n  doc |> publish()\nend\n";
    let tree = parse(&elixir(), source).unwrap();
    let root = tree.root_node();
    assert!(!root.has_error());
    let pipe = node_at(root, source, "doc |> publish()", "binary_operator");
    assert_eq!(
        shape(pipe),
        [(Some("left"), "identifier"), (Some("right"), "call")]
    );
    assert_eq!(
        text_of(source, pipe.child_by_field_name("operator").unwrap()),
        "|>"
    );
    let call = pipe.child_by_field_name("right").unwrap();
    assert_eq!(text_of(source, call), "publish()");
    assert!(tree_arguments("elixir", call).is_empty());
    let index = index_source(Grammar::Elixir, "lib/lim.ex", source);
    assert!(index.complete);
    assert_eq!(calls_of(&index), [(Some("publish"), None, 25..34)]);
}

// D382 and D402: an Elixir call has no "arguments" field. Its argument list
// is the unfielded named child at index 1, after the target, and the
// arguments are that list's named children in order.
#[test]
fn limitation_elixir_unfielded_arguments() {
    let source = "def go(doc) do\n  publish(doc)\n  M.publish(doc)\nend\n";
    let tree = parse(&elixir(), source).unwrap();
    let root = tree.root_node();
    assert!(!root.has_error());
    for (text, target) in [("publish(doc)", "identifier"), ("M.publish(doc)", "dot")] {
        let call = node_at(root, source, text, "call");
        assert!(call.child_by_field_name("arguments").is_none(), "{text}");
        assert_eq!(
            shape(call),
            [(Some("target"), target), (None, "arguments")],
            "{text}"
        );
        let list = call.named_child(1).unwrap();
        assert_eq!(list.kind(), "arguments");
        assert_eq!(text_of(source, list), "(doc)");
        assert_eq!(shape(list), [(None, "identifier")], "{text}");
        let args: Vec<_> = tree_arguments("elixir", call)
            .into_iter()
            .map(|n| text_of(source, n))
            .collect();
        assert_eq!(args, ["doc"], "{text}");
    }
}

// D382 and D402: a Bash command has no argument list node. Its arguments
// are the children under the repeated field "argument", in order.
#[test]
fn limitation_bash_argument_field_list() {
    let source = "forms() {\n  publish \"$doc\" x\n}\n";
    let tree = parse(&bash(), source).unwrap();
    let root = tree.root_node();
    assert!(!root.has_error());
    let command = node_at(root, source, "publish \"$doc\" x", "command");
    assert_eq!(
        shape(command),
        [
            (Some("name"), "command_name"),
            (Some("argument"), "string"),
            (Some("argument"), "word")
        ]
    );
    let args: Vec<_> = tree_arguments("bash", command)
        .into_iter()
        .map(|n| (text_of(source, n), n.kind()))
        .collect();
    assert_eq!(args, [("\"$doc\"", "string"), ("x", "word")]);
}

// D382 and D401: `const Doc(1)` is a const_object_expression with the
// class in the type field and an arguments field. The index reports no call
// for it; this accepted limit is pinned as observed.
#[test]
fn limitation_dart_const_constructor() {
    let source = "void go() {\n  var c = const Doc(1);\n}\n";
    let tree = parse(&dart(), source).unwrap();
    let root = tree.root_node();
    assert!(!root.has_error());
    let node = node_at(root, source, "const Doc(1)", "const_object_expression");
    assert_eq!(
        shape(node),
        [(Some("type"), "type"), (Some("arguments"), "arguments")]
    );
    let index = index_source(Grammar::Dart, "lib/const.dart", source);
    assert!(index.complete);
    assert!(calls_of(&index).is_empty());
}

// D382: a cascade section's call has its name in the property field and no
// receiver field; the cascade target is the cascade's first child. The index reports each section's call with
// no qualifier, so the target cannot be represented as a receiver.
#[test]
fn limitation_dart_cascade_receiver() {
    let source = "void go(Store store, Doc doc) {\n  store..open()..publish(doc);\n}\n";
    let tree = parse(&dart(), source).unwrap();
    let root = tree.root_node();
    assert!(!root.has_error());
    let cascade = node_at(root, source, "store..open()..publish(doc)", "cascade");
    assert_eq!(
        shape(cascade),
        [
            (None, "identifier"),
            (None, "cascade_section"),
            (None, "cascade_section")
        ]
    );
    for text in ["open()", "publish(doc)"] {
        let call = node_at(root, source, text, "cascade_call_expression");
        assert_eq!(call.parent().unwrap().kind(), "cascade_section");
        assert_eq!(
            shape(call),
            [
                (Some("property"), "identifier"),
                (Some("arguments"), "arguments")
            ],
            "{text}"
        );
    }
    let index = index_source(Grammar::Dart, "lib/cascade.dart", source);
    assert!(index.complete);
    assert_eq!(
        calls_of(&index),
        [
            (Some("open"), None, 41..47),
            (Some("publish"), None, 49..61)
        ]
    );
}
