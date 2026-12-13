//! Declarative grammar profiles for JavaScript, TSX, PHP, Ruby and Python.
//!
//! Each record pins selected CST occurrences of an inert source literal by
//! exact bytes and occurrence ordinal, and states the common operation and
//! operand role a shared mapping would give it. The checks parse with the
//! real pinned grammars and compare against expected data that is computed
//! only from the source bytes, never from the node under test. Calls and
//! owners are cross-checked against the public syntax index. These are
//! grammar contracts: they do not establish mapping coverage.

mod profile_b {
    pub mod bash;
    pub mod dart;
    pub mod elixir;
    pub mod javascript;
    pub mod lua;
    pub mod php;
    pub mod python;
    pub mod ruby;
    pub mod tsx;
    pub mod wave2;
}

use std::collections::BTreeMap;
use std::ops::Range;
use tree_sitter::{Language, Node, Parser, Tree};
use veryn_core::{evidence::UnknownCause, id::RepoPath};
use veryn_lang::universal::{self, Grammar, SourceKind, SyntaxIndex};

/// Common vocabulary for a selected occurrence.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Op {
    Module,
    Function,
    Parameters,
    Block,
    Name,
    Literal,
    Assign,
    Member,
    Call,
    Arguments,
    Conditional,
    Return,
    Loop,
    Unsupported,
}

/// Role relative to the nearest enclosing selected occurrence.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Role {
    Name,
    Parameter,
    Body,
    Target,
    Value,
    Receiver,
    Property,
    Callee,
    Arguments,
    Argument,
    Test,
    Then,
    Else,
    Iterable,
    Initializer,
    Increment,
    Other,
}

/// A selected occurrence. `text` is the exact source of the node, found at
/// occurrence `nth`. Two spellings narrow the selection without reading the
/// tree: `pre«node»post` searches the whole string and selects the marked
/// part, and `head…tail` spans from `head` to the first `tail` after it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Occ {
    pub op: Op,
    pub text: &'static str,
    pub nth: usize,
    pub kind: &'static str,
    /// Field of this node in its immediate parent, or None for no field.
    pub field: Option<&'static str>,
    /// Immediate parent kind. Empty only for the root.
    pub parent: &'static str,
    pub role: Role,
    /// Index of the nearest enclosing selected occurrence.
    pub of: Option<usize>,
    /// A known gap: the grammar has no equivalent in the common vocabulary,
    /// or the shape is valid but deliberately unmodeled.
    pub gap: bool,
}

#[allow(clippy::too_many_arguments)]
pub const fn at(
    op: Op,
    text: &'static str,
    nth: usize,
    kind: &'static str,
    field: Option<&'static str>,
    parent: &'static str,
    role: Role,
    of: Option<usize>,
) -> Occ {
    Occ {
        op,
        text,
        nth,
        kind,
        field,
        parent,
        role,
        of,
        gap: false,
    }
}

#[allow(clippy::too_many_arguments)]
pub const fn gap(
    op: Op,
    text: &'static str,
    nth: usize,
    kind: &'static str,
    field: Option<&'static str>,
    parent: &'static str,
    role: Role,
    of: Option<usize>,
) -> Occ {
    Occ {
        gap: true,
        ..at(op, text, nth, kind, field, parent, role, of)
    }
}

/// A definition expected in the public index.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Def {
    pub symbol: &'static str,
    pub disambiguator: u32,
    /// Location is the start of this selection.
    pub at: (&'static str, usize),
    pub span: (&'static str, usize),
}

/// A call site expected in the public index, in index order.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Site {
    pub owner: &'static str,
    pub hint: &'static str,
    pub ordinal: u32,
    /// None for a dynamic target.
    pub name: Option<&'static str>,
    pub qualifier: Option<&'static str>,
    pub at: (&'static str, usize),
    pub span: (&'static str, usize),
    /// The observed value is a known index limitation, recorded as such.
    pub gap: bool,
}

/// A static call site without a qualifier.
pub const fn site(
    owner: &'static str,
    name: &'static str,
    ordinal: u32,
    at: (&'static str, usize),
    span: (&'static str, usize),
) -> Site {
    Site {
        owner,
        hint: name,
        ordinal,
        name: Some(name),
        qualifier: None,
        at,
        span,
        gap: false,
    }
}

/// An explicit one-based line and UTF-8 byte column.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Pin {
    pub text: &'static str,
    pub nth: usize,
    pub line: usize,
    pub column: usize,
}

#[derive(Clone, Copy, Debug)]
pub struct Case<'a> {
    pub id: &'a str,
    pub path: &'a str,
    pub source: &'a str,
    pub ops: &'a [Occ],
    pub defs: &'a [Def],
    pub sites: &'a [Site],
    pub pins: &'a [Pin],
}

pub type Record = Case<'static>;

/// The grammar side of an operand edge. `path` walks from the operation's
/// node down to the operand's node, one step per CST level. A step is a
/// field name or `#n`, the zero-based position among unfielded named
/// children excluding extras, where `#*` is any position. `step:kind` also
/// pins the node kind at that step. An edge without a matching rule must
/// have role Other, so every operand role is read from the real tree.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Edge {
    pub parent: &'static str,
    pub path: &'static [&'static str],
    pub role: Role,
}

pub const fn edge(parent: &'static str, path: &'static [&'static str], role: Role) -> Edge {
    Edge { parent, path, role }
}

pub struct Neighbor {
    pub path: &'static str,
    pub source: &'static str,
}

pub struct Profile {
    pub extension: &'static str,
    pub id: &'static str,
    pub version: &'static str,
    pub language: fn() -> Language,
    pub records: &'static [Record],
    /// Malformed neighbor and the selection whose end is the single
    /// expected parse diagnostic.
    pub malformed: Neighbor,
    pub missing_after: (&'static str, usize),
    /// Clean neighbor on a distinct path calling `shared` like records[1].
    pub sibling: Neighbor,
    pub shared: &'static str,
    /// Grammar-side operand rules, first match wins.
    pub edges: &'static [Edge],
    /// Node kind and the field holding its receiver, as `field` or
    /// `field:kind` where a field also labels other children. A selected
    /// node of this kind with that child present needs a Receiver occurrence
    /// on exactly that child, gap or not.
    pub receivers: &'static [(&'static str, &'static str)],
    /// Call kind and its callee field. A selected call of this kind without
    /// that child has no callee in the tree, such as Ruby's `recv.(args)`.
    pub calleeless: &'static [(&'static str, &'static str)],
    /// Index results pinned exactly as observed on shapes the engine does
    /// not yet model. They record behavior; they never assert soundness.
    pub observations: &'static [Observation],
}

/// A public index result pinned exactly as observed.
pub struct Observation {
    pub id: &'static str,
    pub path: &'static str,
    pub source: &'static str,
    /// The limitation this pin records for the engine, empty if none.
    pub note: &'static str,
    pub complete: bool,
    /// Cause and the selection whose start is the diagnostic location.
    pub diagnostics: &'static [(UnknownCause, (&'static str, usize))],
    pub defs: &'static [Def],
    pub sites: &'static [Site],
}

fn profiles() -> Vec<&'static Profile> {
    vec![
        &profile_b::javascript::PROFILE,
        &profile_b::tsx::PROFILE,
        &profile_b::php::PROFILE,
        &profile_b::ruby::PROFILE,
        &profile_b::python::PROFILE,
    ]
}

type Check = Result<(), String>;

macro_rules! ensure {
    ($cond:expr, $($msg:tt)+) => {
        if !$cond {
            return Err(format!($($msg)+));
        }
    };
}

/// Resolve a selection to a byte range using only the source bytes.
fn locate(source: &str, text: &str, nth: usize) -> Result<Range<usize>, String> {
    if let Some((head, tail)) = text.split_once('…') {
        let start = source
            .match_indices(head)
            .nth(nth)
            .ok_or_else(|| format!("missing occurrence {nth} of {head:?}"))?
            .0;
        let from = start + head.len();
        let end = source[from..]
            .find(tail)
            .ok_or_else(|| format!("missing tail {tail:?} after {head:?}"))?;
        return Ok(start..from + end + tail.len());
    }
    let (needle, inner) = match (text.find('«'), text.find('»')) {
        (Some(open), Some(close)) if open < close => {
            let marked = &text[open + '«'.len_utf8()..close];
            let needle = format!(
                "{}{}{}",
                &text[..open],
                marked,
                &text[close + '»'.len_utf8()..]
            );
            (needle, open..open + marked.len())
        }
        (None, None) => (text.to_owned(), 0..text.len()),
        _ => return Err(format!("malformed selection {text:?}")),
    };
    let start = source
        .match_indices(needle.as_str())
        .nth(nth)
        .ok_or_else(|| format!("missing occurrence {nth} of {needle:?}"))?
        .0;
    Ok(start + inner.start..start + inner.end)
}

/// One-based line and UTF-8 byte column counted from the source prefix.
fn coords(source: &str, offset: usize) -> (usize, usize) {
    let prefix = &source.as_bytes()[..offset];
    let line = 1 + prefix.iter().filter(|b| **b == b'\n').count();
    let line_start = prefix
        .iter()
        .rposition(|b| *b == b'\n')
        .map_or(0, |i| i + 1);
    (line, offset - line_start + 1)
}

fn parse(language: &Language, source: &str) -> Result<Tree, String> {
    let mut parser = Parser::new();
    parser
        .set_language(language)
        .map_err(|e| format!("language: {e}"))?;
    parser
        .parse(source, None)
        .ok_or_else(|| "parse returned no tree".to_owned())
}

fn all_nodes(root: Node<'_>) -> Vec<Node<'_>> {
    let mut out = vec![];
    let mut stack = vec![root];
    while let Some(n) = stack.pop() {
        out.push(n);
        let mut cursor = n.walk();
        stack.extend(n.children(&mut cursor));
    }
    out
}

fn field_in_parent<'t>(node: Node<'t>) -> Option<&'t str> {
    let parent = node.parent()?;
    let mut cursor = parent.walk();
    if !cursor.goto_first_child() {
        return None;
    }
    loop {
        if cursor.node().id() == node.id() {
            return cursor.field_name();
        }
        if !cursor.goto_next_sibling() {
            return None;
        }
    }
}

/// Select exactly one node of the stated kind with exactly the expected range.
fn select<'t>(
    nodes: &[Node<'t>],
    source: &str,
    occ: &Occ,
) -> Result<(Node<'t>, Range<usize>), String> {
    let range = locate(source, occ.text, occ.nth)?;
    let found: Vec<_> = nodes
        .iter()
        .filter(|n| n.kind() == occ.kind && n.byte_range() == range)
        .collect();
    match found.as_slice() {
        [n] => Ok((**n, range)),
        [] => {
            let kinds: Vec<_> = nodes
                .iter()
                .filter(|n| n.byte_range() == range)
                .map(|n| n.kind())
                .collect();
            Err(format!(
                "no {} at {range:?} for {:?}; kinds there {kinds:?}",
                occ.kind, occ.text
            ))
        }
        _ => Err(format!("{} nodes {} at {range:?}", found.len(), occ.kind)),
    }
}

fn resolve<'t>(
    language: &Language,
    tree: &'t Tree,
    case: &Case<'_>,
) -> Result<Vec<(Node<'t>, Range<usize>)>, String> {
    let root = tree.root_node();
    ensure!(
        !root.has_error(),
        "{}: clean record does not parse cleanly",
        case.id
    );
    let nodes = all_nodes(root);
    let mut seen = BTreeMap::new();
    let mut out = vec![];
    for (i, occ) in case.ops.iter().enumerate() {
        ensure!(
            language.id_for_node_kind(occ.kind, true) != 0
                || language.id_for_node_kind(occ.kind, false) != 0,
            "{} #{i}: kind {} is not in this grammar",
            case.id,
            occ.kind
        );
        if let Some(f) = occ.field {
            ensure!(
                language.field_id_for_name(f).is_some(),
                "{} #{i}: field {f} is not in this grammar",
                case.id
            );
        }
        let (node, range) =
            select(&nodes, case.source, occ).map_err(|e| format!("{} #{i}: {e}", case.id))?;
        if let Some(j) = seen.insert(node.id(), i) {
            return Err(format!("{} #{i}: duplicate of #{j}", case.id));
        }
        out.push((node, range));
    }
    Ok(out)
}

/// Node kinds, parent and field pairs, spans and coordinates.
pub fn check_fields(language: &Language, case: &Case<'_>) -> Check {
    let tree = parse(language, case.source)?;
    let nodes = resolve(language, &tree, case)?;
    for (i, (occ, (node, range))) in case.ops.iter().zip(&nodes).enumerate() {
        let id = case.id;
        ensure!(
            occ.gap || node.is_named(),
            "{id} #{i}: {} is anonymous but not marked as a gap",
            occ.kind
        );
        let parent = node.parent().map_or("", |p| p.kind());
        ensure!(
            parent == occ.parent,
            "{id} #{i}: parent {parent} expected {}",
            occ.parent
        );
        let field = field_in_parent(*node);
        ensure!(
            field == occ.field,
            "{id} #{i}: field {field:?} expected {:?}",
            occ.field
        );
        let start = node.start_position();
        let end = node.end_position();
        ensure!(
            (start.row + 1, start.column + 1) == coords(case.source, range.start)
                && (end.row + 1, end.column + 1) == coords(case.source, range.end),
            "{id} #{i}: coordinates {start:?}..{end:?} differ from source bytes"
        );
    }
    let root = tree.root_node();
    for pin in case.pins {
        let range = locate(case.source, pin.text, pin.nth)?;
        let computed = coords(case.source, range.start);
        ensure!(
            computed == (pin.line, pin.column),
            "{}: pin {:?} computed {computed:?} expected {:?}",
            case.id,
            pin.text,
            (pin.line, pin.column)
        );
        let node = root
            .named_descendant_for_byte_range(range.start, range.end)
            .ok_or_else(|| format!("{}: no node at pin {:?}", case.id, pin.text))?;
        let p = node.start_position();
        ensure!(
            node.start_byte() == range.start && (p.row + 1, p.column + 1) == computed,
            "{}: pin {:?} node starts at {p:?}",
            case.id,
            pin.text
        );
    }
    Ok(())
}

/// The step from a node's parent to the node: `field:kind`, or `#n:kind` for
/// the n-th unfielded named child excluding extras.
fn step(node: Node<'_>) -> Result<String, String> {
    let parent = node.parent().ok_or_else(|| "root has no step".to_owned())?;
    if let Some(f) = field_in_parent(node) {
        return Ok(format!("{f}:{}", node.kind()));
    }
    ensure!(
        node.is_named() && !node.is_extra(),
        "unfielded {} has no position",
        node.kind()
    );
    let mut cursor = parent.walk();
    let mut position = 0;
    if cursor.goto_first_child() {
        loop {
            let c = cursor.node();
            if c.id() == node.id() {
                return Ok(format!("#{position}:{}", node.kind()));
            }
            if c.is_named() && !c.is_extra() && cursor.field_name().is_none() {
                position += 1;
            }
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }
    Err(format!("{} not among its parent's children", node.kind()))
}

fn step_matches(pattern: &str, actual: &str) -> bool {
    let (sel, kind) = actual.split_once(':').unwrap_or((actual, ""));
    let (want, want_kind) = match pattern.split_once(':') {
        Some((s, k)) => (s, Some(k)),
        None => (pattern, None),
    };
    let sel_ok = want == sel || (want == "#*" && sel.starts_with('#'));
    sel_ok && want_kind.is_none_or(|k| k == kind)
}

/// Steps from `top` down to its descendant `node`.
fn path_between(top: Node<'_>, node: Node<'_>) -> Result<Vec<String>, String> {
    let mut path = vec![];
    let mut n = node;
    while n.id() != top.id() {
        path.push(step(n)?);
        n = n
            .parent()
            .ok_or_else(|| format!("{} is not below {}", node.kind(), top.kind()))?;
    }
    path.reverse();
    Ok(path)
}

/// The role the grammar gives the operand at `path` below a `parent` node.
fn grammar_role(edges: &[Edge], parent: &str, path: &[String]) -> Option<(usize, Role)> {
    edges.iter().enumerate().find_map(|(r, e)| {
        (e.parent == parent
            && e.path.len() == path.len()
            && e.path.iter().zip(path).all(|(p, a)| step_matches(p, a)))
        .then_some((r, e.role))
    })
}

fn children<'a>(case: &Case<'a>, i: usize) -> impl Iterator<Item = (usize, &'a Occ)> {
    case.ops
        .iter()
        .enumerate()
        .filter(move |(_, o)| o.of == Some(i))
}

/// The receiver child a `field` or `field:kind` spec picks out of `node`.
fn receiver_of<'t>(node: Node<'t>, spec: &str) -> Option<Node<'t>> {
    let (field, kind) = match spec.split_once(':') {
        Some((f, k)) => (f, Some(k)),
        None => (spec, None),
    };
    let mut cursor = node.walk();
    node.children_by_field_name(field, &mut cursor)
        .find(|c| kind.is_none_or(|k| c.kind() == k))
}

/// Operand edges: document order, nearest selected ancestors, the grammar
/// side of every role, receivers the tree provides, and argument slots that
/// cover the actual argument list in order.
pub fn check_operands(profile: &Profile, case: &Case<'_>) -> Check {
    check_operands_used(profile, case).map(|_| ())
}

/// As [`check_operands`], also returning the indices of the edge rules used.
fn check_operands_used(profile: &Profile, case: &Case<'_>) -> Result<Vec<usize>, String> {
    let language = &(profile.language)();
    let tree = parse(language, case.source)?;
    let nodes = resolve(language, &tree, case)?;
    let mut used = vec![];
    let id = case.id;
    let index: BTreeMap<_, _> = nodes
        .iter()
        .enumerate()
        .map(|(i, (n, _))| (n.id(), i))
        .collect();
    for w in nodes.windows(2) {
        let (a, b) = (&w[0].1, &w[1].1);
        // Equal spans are in order only when the second node is nested in
        // the first, as in Ruby's command form `puts x`.
        let nested = a == b && {
            let mut up = w[1].0.parent();
            while let Some(n) = up.filter(|n| n.id() != w[0].0.id()) {
                up = n.parent();
            }
            up.is_some()
        };
        ensure!(
            nested || (a.start, std::cmp::Reverse(a.end)) < (b.start, std::cmp::Reverse(b.end)),
            "{id}: occurrences out of document order at {a:?} then {b:?}"
        );
    }
    for (i, (occ, (node, _))) in case.ops.iter().zip(&nodes).enumerate() {
        let mut up = node.parent();
        let mut nearest = None;
        while let Some(p) = up {
            if let Some(&j) = index.get(&p.id()) {
                nearest = Some(j);
                break;
            }
            up = p.parent();
        }
        ensure!(
            nearest == occ.of,
            "{id} #{i}: nearest selected ancestor {nearest:?} expected {:?}",
            occ.of
        );
    }
    // Each role is the side the grammar gives the operand, read from the real
    // fields, wrappers and positions between the two nodes.
    for (i, occ) in case.ops.iter().enumerate() {
        let Some(j) = occ.of else { continue };
        let top = nodes[j].0;
        let path = path_between(top, nodes[i].0).map_err(|e| format!("{id} #{i}: {e}"))?;
        let side = grammar_role(profile.edges, top.kind(), &path);
        if let Some((r, _)) = side {
            used.push(r);
        }
        let expected = side.map_or(Role::Other, |(_, role)| role);
        ensure!(
            occ.role == expected,
            "{id} #{i}: role {:?} but the grammar side below {} at {path:?} is {expected:?}",
            occ.role,
            top.kind()
        );
    }
    // A receiver the tree provides is selected, exactly, under its operation.
    for (i, (node, _)) in nodes.iter().enumerate() {
        for &(kind, field) in profile.receivers {
            if node.kind() != kind {
                continue;
            }
            let Some(receiver) = receiver_of(*node, field) else {
                continue;
            };
            let hits: Vec<_> = children(case, i)
                .filter(|(_, o)| o.role == Role::Receiver)
                .map(|(k, _)| k)
                .collect();
            ensure!(
                hits.len() == 1 && nodes[hits[0]].0.id() == receiver.id(),
                "{id} #{i}: receiver {field} {:?} of {kind} is not selected exactly, found {hits:?}",
                &case.source[receiver.byte_range()]
            );
        }
    }
    for (i, occ) in case.ops.iter().enumerate() {
        let kids: Vec<_> = children(case, i).collect();
        let count = |role: Role| kids.iter().filter(|(_, o)| o.role == role).count();
        match occ.op {
            Op::Call if !occ.gap => {
                // Callee and argument list follow the tree: a call without
                // a callee child or without an argument list has none.
                let node = nodes[i].0;
                let callees = usize::from(!profile.calleeless.iter().any(|&(kind, field)| {
                    node.kind() == kind && node.child_by_field_name(field).is_none()
                }));
                ensure!(
                    count(Role::Callee) == callees,
                    "{id} #{i}: call needs {callees} callee"
                );
                let lists = usize::from(node.child_by_field_name("arguments").is_some());
                ensure!(
                    kids.iter()
                        .filter(|(_, o)| o.op == Op::Arguments && o.role == Role::Arguments)
                        .count()
                        == lists,
                    "{id} #{i}: call needs {lists} argument list"
                );
            }
            Op::Member if !occ.gap => {
                ensure!(
                    count(Role::Property) == 1,
                    "{id} #{i}: member needs one property"
                );
            }
            Op::Arguments => {
                ensure!(occ.role == Role::Arguments, "{id} #{i}: argument list role");
                let list = nodes[i].0;
                let mut cursor = list.walk();
                let slots: Vec<_> = list
                    .named_children(&mut cursor)
                    .filter(|c| !c.is_extra())
                    .map(|c| c.id())
                    .collect();
                let mut seen = vec![];
                for (k, o) in &kids {
                    ensure!(
                        o.role == Role::Argument,
                        "{id} #{k}: non-argument inside argument list"
                    );
                    let mut n = nodes[*k].0;
                    while n.parent().is_some_and(|p| p.id() != list.id()) {
                        n = n.parent().unwrap_or(n);
                    }
                    seen.push(n.id());
                }
                ensure!(
                    seen == slots,
                    "{id} #{i}: argument slots do not cover the list in order"
                );
            }
            _ => {}
        }
        for (k, o) in &kids {
            if o.role == Role::Argument {
                ensure!(
                    occ.op == Op::Arguments,
                    "{id} #{k}: argument outside an argument list"
                );
            }
        }
    }
    Ok(used)
}

pub fn grammar_of(path: &str) -> Result<Grammar, String> {
    let p = RepoPath::new(path).map_err(|e| format!("{e:?}"))?;
    match universal::classify(&p) {
        SourceKind::Grammar(g) => Ok(g),
        other => Err(format!("{path} classified as {other:?}")),
    }
}

fn owner_of(
    case: &Case<'_>,
    mut i: usize,
    defs: &BTreeMap<(usize, usize), String>,
    ranges: &[Range<usize>],
) -> String {
    while let Some(j) = case.ops[i].of {
        if case.ops[j].op == Op::Function
            && let Some(symbol) = defs.get(&(ranges[j].start, ranges[j].end))
        {
            return symbol.clone();
        }
        i = j;
    }
    "<module>".to_owned()
}

/// Intended owners and exact call names, ordinals, qualifiers, locations and
/// spans against the public index on the same bytes.
pub fn check_calls(language: &Language, case: &Case<'_>) -> Check {
    let id = case.id;
    let grammar = grammar_of(case.path)?;
    let path = RepoPath::new(case.path).map_err(|e| format!("{e:?}"))?;
    let index = universal::index(grammar, &path, case.source.as_bytes())
        .map_err(|e| format!("{id}: {e:?}"))?;
    ensure!(
        index.complete && index.diagnostics.is_empty(),
        "{id}: index incomplete {:?}",
        index.diagnostics
    );
    compare_index(id, case.source, &path, &index, case.defs, case.sites)?;
    check_call_ops(language, case, &path, &index)
}

/// Exact definitions and call sites of the public index, in index order.
fn compare_index(
    id: &str,
    source: &str,
    path: &RepoPath,
    index: &SyntaxIndex,
    defs: &[Def],
    sites: &[Site],
) -> Check {
    let mut expected_defs = vec![];
    for d in defs {
        let at = locate(source, d.at.0, d.at.1)?.start;
        let span = locate(source, d.span.0, d.span.1)?;
        let (line, column) = coords(source, at);
        expected_defs.push((d.symbol.to_owned(), d.disambiguator, at, line, column, span));
    }
    let actual_defs: Vec<_> = index
        .definitions
        .iter()
        .map(|d| {
            (
                d.key.qualified_symbol().to_owned(),
                d.key.disambiguator(),
                d.location.offset,
                d.location.line,
                d.location.column,
                d.span.clone(),
            )
        })
        .collect();
    ensure!(
        actual_defs == expected_defs,
        "{id}: definitions {actual_defs:?} expected {expected_defs:?}"
    );

    let mut expected_calls = vec![];
    for s in sites {
        let at = locate(source, s.at.0, s.at.1)?.start;
        let span = locate(source, s.span.0, s.span.1)?;
        let (line, column) = coords(source, at);
        expected_calls.push((
            s.owner.to_owned(),
            s.hint.to_owned(),
            s.ordinal,
            s.name.map(str::to_owned),
            s.qualifier.map(str::to_owned),
            (at, line, column),
            span,
        ));
    }
    let actual_calls: Vec<_> = index
        .calls
        .iter()
        .map(|c| {
            (
                c.key.function().qualified_symbol().to_owned(),
                c.key.callee_hint().to_owned(),
                c.key.ordinal(),
                c.name.clone(),
                c.qualifier.clone(),
                (c.location.offset, c.location.line, c.location.column),
                c.span.clone(),
            )
        })
        .collect();
    ensure!(
        actual_calls == expected_calls,
        "{id}: calls {actual_calls:?} expected {expected_calls:?}"
    );
    ensure!(
        index
            .calls
            .iter()
            .all(|c| c.key.function().repo_path() == path),
        "{id}: call key on another path"
    );
    Ok(())
}

/// An observation matches the public index exactly, gaps included.
pub fn check_observation(o: &Observation) -> Check {
    let id = o.id;
    let grammar = grammar_of(o.path)?;
    let path = RepoPath::new(o.path).map_err(|e| format!("{e:?}"))?;
    let index = universal::index(grammar, &path, o.source.as_bytes())
        .map_err(|e| format!("{id}: {e:?}"))?;
    ensure!(
        index.complete == o.complete,
        "{id}: complete {} expected {}",
        index.complete,
        o.complete
    );
    let mut expected = vec![];
    for &(cause, (text, nth)) in o.diagnostics {
        let at = locate(o.source, text, nth)?.start;
        let (line, column) = coords(o.source, at);
        expected.push((cause, at, line, column));
    }
    let actual: Vec<_> = index
        .diagnostics
        .iter()
        .map(|d| {
            (
                d.cause,
                d.location.offset,
                d.location.line,
                d.location.column,
            )
        })
        .collect();
    ensure!(
        actual == expected,
        "{id}: diagnostics {actual:?} expected {expected:?}"
    );
    compare_index(id, o.source, &path, &index, o.defs, o.sites)
}

/// The profile's own operations agree with the index on the same bytes.
fn check_call_ops(
    language: &Language,
    case: &Case<'_>,
    path: &RepoPath,
    index: &SyntaxIndex,
) -> Check {
    let id = case.id;
    let _ = path;
    let tree = parse(language, case.source)?;
    let nodes = resolve(language, &tree, case)?;
    let ranges: Vec<_> = nodes.iter().map(|(_, r)| r.clone()).collect();
    let defs: BTreeMap<_, _> = index
        .definitions
        .iter()
        .map(|d| {
            (
                (d.span.start, d.span.end),
                d.key.qualified_symbol().to_owned(),
            )
        })
        .collect();
    let functions: Vec<_> = case
        .ops
        .iter()
        .zip(&ranges)
        .filter(|(o, _)| o.op == Op::Function && !o.gap)
        .map(|(_, r)| r.clone())
        .collect();
    let def_spans: Vec<_> = defs.keys().map(|&(s, e)| s..e).collect();
    ensure!(
        functions == def_spans,
        "{id}: function occurrences {functions:?} index {def_spans:?}"
    );

    let mut matched = 0;
    for (i, occ) in case.ops.iter().enumerate() {
        if occ.op != Op::Call || occ.gap {
            continue;
        }
        let hits: Vec<_> = index.calls.iter().filter(|c| c.span == ranges[i]).collect();
        let [call] = hits.as_slice() else {
            return Err(format!(
                "{id} #{i}: {} index calls for this call",
                hits.len()
            ));
        };
        matched += 1;
        let owner = owner_of(case, i, &defs, &ranges);
        ensure!(
            call.key.function().qualified_symbol() == owner,
            "{id} #{i}: index owner {} intended {owner}",
            call.key.function().qualified_symbol()
        );
        let Some((callee_index, callee)) = children(case, i).find(|(_, o)| o.role == Role::Callee)
        else {
            // No callee in the tree: dynamic, located at the call itself.
            ensure!(
                call.name.is_none() && call.location.offset == ranges[i].start,
                "{id} #{i}: a call without a callee is not dynamic at its start"
            );
            check_qualifier(case, i, &[i], call, &ranges)?;
            continue;
        };
        match (callee.op, &call.name) {
            // The result of another call is a runtime value, as is any
            // unsupported callee.
            (Op::Unsupported | Op::Call, None) => ensure!(
                call.location.offset == ranges[callee_index].start,
                "{id} #{i}: dynamic location is not the callee start"
            ),
            (Op::Unsupported | Op::Call, Some(n)) => {
                return Err(format!("{id} #{i}: dynamic callee named {n}"));
            }
            (_, None) => return Err(format!("{id} #{i}: static callee reported as dynamic")),
            (_, Some(name)) => {
                // The name token is the callee itself or its property chain.
                let mut k = callee_index;
                loop {
                    if ranges[k].start == call.location.offset && case.ops[k].op == Op::Name {
                        break;
                    }
                    k = children(case, k)
                        .find(|(_, o)| o.role == Role::Property)
                        .map(|(j, _)| j)
                        .ok_or_else(|| {
                            format!("{id} #{i}: name token is not the callee or its property")
                        })?;
                }
                ensure!(
                    case.source[ranges[k].clone()] == **name,
                    "{id} #{i}: name {name} differs from token"
                );
            }
        }
        check_qualifier(case, i, &[i, callee_index], call, &ranges)?;
    }
    ensure!(
        matched == index.calls.len(),
        "{id}: {matched} call occurrences for {} index calls",
        index.calls.len()
    );
    Ok(())
}

/// The qualifier is exactly a static selected receiver of the call or its
/// callee. A static receiver without one must be a recorded index gap.
fn check_qualifier(
    case: &Case<'_>,
    i: usize,
    owners: &[usize],
    call: &universal::Call,
    ranges: &[Range<usize>],
) -> Check {
    let id = case.id;
    let receiver = owners
        .iter()
        .flat_map(|&j| children(case, j))
        .find(|(_, o)| o.role == Role::Receiver);
    match (&call.qualifier, receiver) {
        (Some(q), None) => return Err(format!("{id} #{i}: qualifier {q} without a receiver")),
        (Some(q), Some((r, o))) => {
            ensure!(
                !o.gap,
                "{id} #{i}: qualifier {q} from an unsupported receiver"
            );
            ensure!(
                case.source[ranges[r].clone()] == **q,
                "{id} #{i}: qualifier {q} is not the receiver"
            );
        }
        // A static receiver without a qualifier must be a recorded index gap.
        (None, Some((_, o))) if !o.gap => {
            let site = case.sites.iter().find(|s| {
                locate(case.source, s.span.0, s.span.1).ok().as_ref() == Some(&ranges[i])
            });
            ensure!(
                site.is_some_and(|s| s.gap),
                "{id} #{i}: static receiver dropped without a recorded gap"
            );
        }
        _ => {}
    }
    Ok(())
}

fn check_all(profile: &Profile, case: &Case<'_>) -> Check {
    let language = (profile.language)();
    check_fields(&language, case)?;
    check_operands(profile, case)?;
    check_calls(&language, case)
}

#[test]
fn profile_fields() {
    for p in profiles() {
        let grammar = grammar_of(&format!("probe.{}", p.extension)).unwrap();
        assert_eq!((grammar.id(), grammar.version()), (p.id, p.version));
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
}

#[test]
fn profile_operands() {
    // Step patterns: a field, an exact or any unfielded position, and an
    // optional kind. A position never matches a field and a pinned kind is exact.
    assert!(step_matches("left", "left:expression_list"));
    assert!(step_matches("left:expression_list", "left:expression_list"));
    assert!(!step_matches("left:expression_list", "left:identifier"));
    assert!(!step_matches("left", "right:expression_list"));
    assert!(step_matches("#0", "#0:block"));
    assert!(!step_matches("#0", "#1:block"));
    assert!(step_matches("#*", "#3:identifier"));
    assert!(!step_matches("#*", "name:identifier"));
    assert!(!step_matches("#*:argument", "#0:identifier"));
    assert!(!step_matches("name", "#0:name"));
    let edges = [edge("p", &["#*", "name"], Role::Parameter)];
    let path = |p: &[&str]| p.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
    assert_eq!(
        grammar_role(&edges, "p", &path(&["#0:x", "name:y"])),
        Some((0, Role::Parameter))
    );
    assert_eq!(grammar_role(&edges, "p", &path(&["#0:x"])), None);
    assert_eq!(
        grammar_role(&edges, "p", &path(&["#0:x", "name:y", "#0:z"])),
        None
    );
    assert_eq!(grammar_role(&edges, "q", &path(&["#0:x", "name:y"])), None);

    for p in profiles() {
        let language = (p.language)();
        // Every rule names real kinds and fields of this grammar.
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
        for case in p.records {
            for r in check_operands_used(p, case).unwrap() {
                used[r] = true;
            }
        }
        // No dead or shadowed rule: each one decides some recorded operand.
        let dead: Vec<_> = p.edges.iter().zip(&used).filter(|(_, u)| !**u).collect();
        assert!(dead.is_empty(), "{}: unused rules {dead:?}", p.id);
        let calls = p
            .records
            .iter()
            .flat_map(|c| c.ops)
            .filter(|o| o.op == Op::Call)
            .count();
        eprintln!("{}: call occurrences {calls}", p.id);
    }
}

#[test]
fn profile_call_owners() {
    for p in profiles() {
        let language = (p.language)();
        for case in p.records {
            check_calls(&language, case).unwrap();
        }
        let sites: Vec<_> = p.records.iter().flat_map(|c| c.sites).collect();
        let dynamic = sites.iter().filter(|s| s.name.is_none()).count();
        let repeated = sites.iter().filter(|s| s.ordinal > 0).count();
        let observed_gaps = sites.iter().filter(|s| s.gap).count();
        eprintln!(
            "{}: sites {} dynamic {dynamic} repeated {repeated} index gaps {observed_gaps}",
            p.id,
            sites.len()
        );
        assert!(dynamic + observed_gaps > 0 && repeated > 0, "{}", p.id);
        let mut unqualified = 0;
        for case in p.records {
            let index = universal::index(
                grammar_of(case.path).unwrap(),
                &RepoPath::new(case.path).unwrap(),
                case.source.as_bytes(),
            )
            .unwrap();
            // Lookalikes in comments and strings never become calls.
            assert!(
                index
                    .calls
                    .iter()
                    .all(|c| !matches!(c.name.as_deref(), Some("fake"))),
                "{}",
                case.id
            );
            // Calls with no selected receiver, on the operation or its
            // callee, are static and unqualified in the index.
            let tree = parse(&language, case.source).unwrap();
            let nodes = resolve(&language, &tree, case).unwrap();
            for i in (0..case.ops.len()).filter(|&i| case.ops[i].op == Op::Call) {
                let callee = children(case, i).find(|(_, o)| o.role == Role::Callee);
                let receiver = [Some(i), callee.map(|(c, _)| c)]
                    .into_iter()
                    .flatten()
                    .flat_map(|j| children(case, j))
                    .any(|(_, o)| o.role == Role::Receiver);
                // Unsupported, call-result and absent callees are dynamic.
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
        // Observed index behavior on shapes the engine does not model yet.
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

fn parse_error_only(index: &SyntaxIndex) -> Vec<(UnknownCause, usize)> {
    index
        .diagnostics
        .iter()
        .map(|d| (d.cause, d.location.offset))
        .collect()
}

#[test]
fn profile_incomplete_neighbors() {
    for p in profiles() {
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
        // The same callee name on distinct paths keeps distinct site keys.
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
        // Records stay clean beside the malformed neighbor.
        check_all(p, clean).unwrap();
    }
}

struct Owned {
    ops: Vec<Occ>,
    sites: Vec<Site>,
    pins: Vec<Pin>,
}

impl Owned {
    fn of(case: &Record) -> Self {
        Self {
            ops: case.ops.to_vec(),
            sites: case.sites.to_vec(),
            pins: case.pins.to_vec(),
        }
    }
    fn case<'a>(&'a self, base: &'a Record) -> Case<'a> {
        Case {
            ops: &self.ops,
            sites: &self.sites,
            pins: &self.pins,
            ..*base
        }
    }
}

fn char_column(source: &str, offset: usize) -> usize {
    let start = source[..offset].rfind('\n').map_or(0, |i| i + 1);
    source[start..offset].chars().count() + 1
}

/// Remove occurrence `k` with its selected subtree and renumber `of`.
fn remove_subtree(m: &mut Owned, k: usize) {
    let mut gone = vec![false; m.ops.len()];
    gone[k] = true;
    for i in k + 1..m.ops.len() {
        gone[i] = m.ops[i].of.is_some_and(|j| gone[j]);
    }
    let shift: Vec<usize> = gone
        .iter()
        .scan(0, |n, g| {
            let s = *n;
            *n += usize::from(*g);
            Some(s)
        })
        .collect();
    let mut i = 0;
    m.ops.retain(|_| {
        i += 1;
        !gone[i - 1]
    });
    for o in &mut m.ops {
        o.of = o.of.map(|j| j - shift[j]);
    }
}

/// A rejection counts only for the reasons the mutation targets.
fn for_reason(reason: &str, reasons: &[&str]) -> bool {
    reasons.iter().any(|r| reason.contains(r))
}

/// Every named mutation is rejected, and for the reason it targets. Then
/// selection-preserving role and receiver drift on every real record.
#[test]
fn profile_rejects_drift() {
    // A rejection for one reason never stands in for another.
    assert!(for_reason("x #3: duplicate of #2", &["duplicate of"]));
    assert!(!for_reason(
        "x #3: duplicate of #2",
        &["missing occurrence"]
    ));
    assert!(!for_reason("x #3: duplicate of #2", &[]));
    let all = profiles();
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
        // Unmodified controls pass every check.
        for case in p.records {
            check_all(p, case).unwrap();
        }

        // A field that exists in the grammar but belongs to another production.
        let mut m = Owned::of(main);
        let k = m
            .ops
            .iter()
            .position(|o| o.field.is_some_and(|f| f != "condition"))
            .unwrap();
        m.ops[k].field = Some("condition");
        expect(
            "wrong production field",
            check_fields(&language, &m.case(main)),
            &["expected Some(\"condition\")"],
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
        // The same pair keeping document order but exchanging enclosing lists.
        let mut m = Owned::of(main);
        (m.ops[a].of, m.ops[b].of) = (m.ops[b].of, m.ops[a].of);
        check_fields(&language, &m.case(main)).unwrap();
        expect(
            "swapped operand owners",
            check_operands(p, &m.case(main)),
            &["nearest selected ancestor"],
        );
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
        // A named callee claimed as unsupported would hide a fabricated name.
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

        // Wrong owner for the call inside the nested callable.
        let mut m = Owned::of(main);
        let k = m.sites.iter().position(|s| s.owner.contains("::")).unwrap();
        m.sites[k].owner = main.defs[0].symbol;
        expect(
            "wrong owner",
            check_calls(&language, &m.case(main)),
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

        // An omitted argument leaves a slot of the actual list uncovered.
        let mut m = Owned::of(main);
        let k = (0..m.ops.len())
            .find(|&k| m.ops[k].role == Role::Argument && !m.ops.iter().any(|o| o.of == Some(k)))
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

        // A receiver that supplies the qualifier cannot be unsupported.
        let mut m = Owned::of(main);
        let receivers: Vec<_> = main.sites.iter().filter_map(|s| s.qualifier).collect();
        let k = m
            .ops
            .iter()
            .position(|o| {
                let text = &main.source[locate(main.source, o.text, o.nth).unwrap()];
                o.role == Role::Receiver && receivers.contains(&text)
            })
            .unwrap();
        (m.ops[k].op, m.ops[k].gap) = (Op::Unsupported, true);
        expect(
            "qualifier from unsupported receiver",
            check_calls(&language, &m.case(main)),
            &["from an unsupported receiver"],
        );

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
        eprintln!("{}: mutations rejected {killed}", p.id);
        assert_eq!(killed, 22 + anonymous + all.len() - 1, "{}", p.id);
        role_and_receiver_drift(p);
    }
}

/// Selection-preserving role and receiver drift on the real records. Each
/// mutant keeps kinds, parents, fields, spans and nearest owners intact, so
/// only the grammar side of an operand or a receiver the tree provides can
/// reject it.
fn role_and_receiver_drift(p: &Profile) {
    let language = (p.language)();
    let (mut swaps, mut demoted, mut promoted, mut removed, mut fabricated) = (0, 0, 0, 0, 0);
    for case in p.records {
        check_all(p, case).unwrap();
        let tree = parse(&language, case.source).unwrap();
        let nodes = resolve(&language, &tree, case).unwrap();
        let ops = case.ops;
        let rejects_role = |m: &Owned, what: &str| {
            check_fields(&language, &m.case(case)).unwrap();
            let err = check_operands(p, &m.case(case))
                .expect_err(&format!("{}: {what} accepted", case.id));
            assert!(err.contains("grammar side"), "{}: {what}: {err}", case.id);
            assert!(check_all(p, &m.case(case)).is_err());
        };
        // Exchanging two sibling roles, every pair.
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
        // A decided operand demoted to Other.
        for i in (0..ops.len()).filter(|&i| ops[i].of.is_some() && ops[i].role != Role::Other) {
            let mut m = Owned::of(case);
            m.ops[i].role = Role::Other;
            rejects_role(&m, &format!("#{i} demoted"));
            demoted += 1;
        }
        // An operand the grammar leaves undecided promoted to a side.
        for i in (0..ops.len()).filter(|&i| ops[i].of.is_some() && ops[i].role == Role::Other) {
            for role in [Role::Target, Role::Value, Role::Receiver, Role::Body] {
                let mut m = Owned::of(case);
                m.ops[i].role = role;
                rejects_role(&m, &format!("#{i} promoted to {role:?}"));
                promoted += 1;
            }
        }
        // A receiver the tree provides, removed with its selected subtree.
        for k in (0..ops.len()).filter(|&k| ops[k].role == Role::Receiver) {
            let mut m = Owned::of(case);
            remove_subtree(&mut m, k);
            check_fields(&language, &m.case(case)).unwrap();
            let err = check_operands(p, &m.case(case))
                .expect_err(&format!("{}: receiver #{k} removal accepted", case.id));
            assert!(err.contains("receiver"), "{}: #{k}: {err}", case.id);
            removed += 1;
        }
        // A receiver invented for a call or member the tree gives none.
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
        swaps > 0 && demoted > 0 && promoted > 0 && removed > 0 && fabricated > 0,
        "{}",
        p.id
    );
}
