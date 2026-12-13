//! Declarative grammar profiles for Go, Java and C#.
//!
//! Each record pins selected CST occurrences of an inert source literal by
//! exact bytes and occurrence ordinal, and states the common operation and
//! operand role a shared mapping would give it. The checks parse with the
//! real pinned grammars and compare against expected data that is computed
//! only from the source bytes, never from the node under test. Calls and
//! owners are cross-checked against the public syntax index. These are
//! grammar contracts: they do not establish mapping coverage.

mod profile_a {
    pub mod c;
    pub mod cpp;
    pub mod csharp;
    pub mod go;
    pub mod java;
    pub mod kotlin;
    pub mod rust;
    pub mod scala;
    pub mod swift;
    pub mod wave1;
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
    /// Node kind and the field holding its receiver. A selected node of this
    /// kind with that child present needs a Receiver occurrence on exactly
    /// that child, gap or not.
    pub receivers: &'static [(&'static str, &'static str)],
}

fn profiles() -> [&'static Profile; 3] {
    [
        &profile_a::go::PROFILE,
        &profile_a::java::PROFILE,
        &profile_a::csharp::PROFILE,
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
        ensure!(
            (a.start, std::cmp::Reverse(a.end)) < (b.start, std::cmp::Reverse(b.end)),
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
            let Some(receiver) = node.child_by_field_name(field) else {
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
                ensure!(count(Role::Callee) == 1, "{id} #{i}: call needs one callee");
                ensure!(
                    kids.iter()
                        .filter(|(_, o)| o.op == Op::Arguments && o.role == Role::Arguments)
                        .count()
                        == 1,
                    "{id} #{i}: call needs one argument list"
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

pub const EXPECTED_INCOMPLETE: &[(&str, &str)] = &[("rust-run", "println!(\"{}\", inc(note))")];

pub fn check_completeness(case_id: &str, source: &str, index: &SyntaxIndex) -> Check {
    if let Some((_, text)) = EXPECTED_INCOMPLETE.iter().find(|(id, _)| *id == case_id) {
        let offset = locate(source, text, 0)?.start;
        let (line, column) = coords(source, offset);
        ensure!(
            !index.complete
                && matches!(index.diagnostics.as_slice(), [d]
                if d.cause == UnknownCause::UnsupportedConstruct
                && (d.location.offset, d.location.line, d.location.column) == (offset, line, column)),
            "{case_id}: expected index incomplete at {offset}, got {:?}",
            index.diagnostics
        );
    } else {
        ensure!(
            index.complete && index.diagnostics.is_empty(),
            "{case_id}: index incomplete {:?}",
            index.diagnostics
        );
    }
    Ok(())
}

/// Intended owners and exact call names, ordinals, qualifiers, locations and
/// spans against the public index on the same bytes.
pub fn check_calls(language: &Language, case: &Case<'_>) -> Check {
    let id = case.id;
    let grammar = grammar_of(case.path)?;
    let path = RepoPath::new(case.path).map_err(|e| format!("{e:?}"))?;
    let index = universal::index(grammar, &path, case.source.as_bytes())
        .map_err(|e| format!("{id}: {e:?}"))?;
    check_completeness(id, case.source, &index)?;

    let mut expected_defs = vec![];
    for d in case.defs {
        let at = locate(case.source, d.at.0, d.at.1)?.start;
        let span = locate(case.source, d.span.0, d.span.1)?;
        let (line, column) = coords(case.source, at);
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
    for s in case.sites {
        let at = locate(case.source, s.at.0, s.at.1)?.start;
        let span = locate(case.source, s.span.0, s.span.1)?;
        let (line, column) = coords(case.source, at);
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
            .all(|c| c.key.function().repo_path() == &path),
        "{id}: call key on another path"
    );

    // The profile's own operations must agree with the index.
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
        let (callee_index, callee) = children(case, i)
            .find(|(_, o)| o.role == Role::Callee)
            .ok_or_else(|| format!("{id} #{i}: no callee"))?;
        match (callee.op, &call.name) {
            (Op::Unsupported, None) => ensure!(
                call.location.offset == ranges[callee_index].start,
                "{id} #{i}: dynamic location is not the callee start"
            ),
            (Op::Unsupported, Some(n)) => {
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
        let receiver = [i, callee_index]
            .into_iter()
            .flat_map(|j| children(case, j))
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
    }
    ensure!(
        matched == index.calls.len(),
        "{id}: {matched} call occurrences for {} index calls",
        index.calls.len()
    );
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
        // Lookalikes in comments and strings never become calls.
        for case in p.records {
            let index = universal::index(
                grammar_of(case.path).unwrap(),
                &RepoPath::new(case.path).unwrap(),
                case.source.as_bytes(),
            )
            .unwrap();
            assert!(
                index
                    .calls
                    .iter()
                    .all(|c| !matches!(c.name.as_deref(), Some("fake"))),
                "{}",
                case.id
            );
        }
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

#[test]
fn profile_rejects_drift() {
    let all = profiles();
    for p in all {
        let language = (p.language)();
        let main = &p.records[0];
        let dynamic = &p.records[1];
        let mut killed = 0;
        let mut expect = |name: &str, result: Check| {
            let Err(reason) = result else {
                panic!("{}: mutation {name} was not rejected", p.id);
            };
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
        );

        // Missing and duplicate expected occurrences.
        let mut m = Owned::of(main);
        let k = m.ops.iter().position(|o| o.op == Op::Call).unwrap();
        m.ops[k].nth += 50;
        expect("missing occurrence", check_fields(&language, &m.case(main)));
        let mut m = Owned::of(main);
        m.ops.insert(k + 1, m.ops[k]);
        expect(
            "duplicate occurrence",
            check_fields(&language, &m.case(main)),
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
        expect("swapped nested operands", check_operands(p, &m.case(main)));
        // The same pair keeping document order but exchanging enclosing lists.
        let mut m = Owned::of(main);
        (m.ops[a].of, m.ops[b].of) = (m.ops[b].of, m.ops[a].of);
        check_fields(&language, &m.case(main)).unwrap();
        expect("swapped operand owners", check_operands(p, &m.case(main)));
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
        );

        // Dynamic versus static confusion, in the data and in the roles.
        let mut m = Owned::of(dynamic);
        let k = m.sites.iter().position(|s| s.name.is_none()).unwrap_or(0);
        m.sites[k].name = match m.sites[k].name {
            None => Some(m.sites[k].hint),
            Some(_) => None,
        };
        expect(
            "dynamic as static site",
            check_calls(&language, &m.case(dynamic)),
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
        );

        // Wrong owner for the call inside the nested callable.
        let mut m = Owned::of(main);
        let k = m.sites.iter().position(|s| s.owner.contains("::")).unwrap();
        m.sites[k].owner = main.defs[0].symbol;
        expect("wrong owner", check_calls(&language, &m.case(main)));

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
        expect("wrong parent", check_fields(&language, &m.case(main)));

        // Two sibling leaves listed out of document order.
        let mut m = Owned::of(main);
        let leaf = |k: usize| !m.ops.iter().any(|o| o.of == Some(k));
        let k = (0..m.ops.len() - 1)
            .find(|&k| m.ops[k].of == m.ops[k + 1].of && leaf(k) && leaf(k + 1))
            .unwrap();
        m.ops.swap(k, k + 1);
        check_fields(&language, &m.case(main)).unwrap();
        expect("reordered siblings", check_operands(p, &m.case(main)));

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
        expect("omitted argument", check_operands(p, &m.case(main)));

        // A nested callable or a call hidden as a gap no longer matches the index.
        let mut m = Owned::of(main);
        let k = m.ops.iter().rposition(|o| o.op == Op::Function).unwrap();
        m.ops[k].gap = true;
        expect(
            "callable hidden as gap",
            check_calls(&language, &m.case(main)),
        );
        let mut m = Owned::of(main);
        let k = m.ops.iter().rposition(|o| o.op == Op::Call).unwrap();
        m.ops[k].gap = true;
        expect("call hidden as gap", check_calls(&language, &m.case(main)));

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
                    );
                    anonymous += 1;
                }
            }
        }

        // Foreign grammars reject this profile.
        for other in all.iter().filter(|o| o.id != p.id) {
            expect("foreign grammar", check_fields(&(other.language)(), main));
        }
        eprintln!("{}: mutations rejected {killed}", p.id);
        assert_eq!(p.id == "csharp", anonymous > 0, "{}", p.id);
        assert_eq!(killed, 19 + anonymous, "{}", p.id);
    }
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

/// Selection-preserving role and receiver drift on the real records. Each
/// mutant keeps kinds, parents, fields, spans and nearest owners intact, so
/// only the grammar side of an operand or a receiver the tree provides can
/// reject it.
#[test]
fn profile_rejects_role_and_receiver_drift() {
    for p in profiles() {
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
                        .any(|(k, f)| node.kind() == *k && node.child_by_field_name(f).is_some())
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
}

/// The exact selection-preserving changes once accepted, by fixture slot.
#[test]
fn profile_role_receiver_regressions() {
    use Role as R;
    let swaps: [(&str, usize, usize, Role, Role); 12] = [
        ("go-run", 7, 8, R::Target, R::Value),
        ("go-run", 25, 28, R::Then, R::Else),
        ("go-run", 39, 41, R::Initializer, R::Increment),
        ("go-pick", 7, 8, R::Target, R::Value),
        ("java-run", 7, 8, R::Target, R::Value),
        ("java-run", 20, 23, R::Then, R::Else),
        ("java-run", 35, 37, R::Initializer, R::Increment),
        ("java-pick", 7, 8, R::Target, R::Value),
        ("csharp-run", 7, 8, R::Target, R::Value),
        ("csharp-run", 20, 23, R::Then, R::Else),
        ("csharp-run", 34, 36, R::Initializer, R::Increment),
        ("csharp-pick", 7, 8, R::Target, R::Value),
    ];
    let removals: [(&str, usize, &str); 6] = [
        ("go-run", 11, "cfg"),
        ("java-run", 12, "this"),
        ("java-run", 53, "java"),
        ("java-pick", 25, "fns[0]"),
        ("csharp-run", 12, "this"),
        ("csharp-run", 31, "path"),
    ];
    let find = |id: &str| {
        profiles()
            .into_iter()
            .find_map(|p| p.records.iter().find(|c| c.id == id).map(|c| (p, c)))
            .unwrap()
    };
    let mut rejected = 0;
    for (id, i, j, a, b) in swaps {
        let (p, case) = find(id);
        assert_eq!((case.ops[i].role, case.ops[j].role), (a, b), "{id}");
        assert_eq!(case.ops[i].of, case.ops[j].of, "{id}");
        check_all(p, case).unwrap();
        let mut m = Owned::of(case);
        (m.ops[i].role, m.ops[j].role) = (b, a);
        let err = check_all(p, &m.case(case)).unwrap_err();
        assert!(err.contains("grammar side"), "{id} #{i} #{j}: {err}");
        rejected += 1;
    }
    for (id, k, text) in removals {
        let (p, case) = find(id);
        let o = case.ops[k];
        let range = locate(case.source, o.text, o.nth).unwrap();
        assert_eq!(&case.source[range], text, "{id} #{k}");
        assert_eq!(o.role, R::Receiver, "{id} #{k}");
        // The leaf the earlier check let go: only this occurrence goes.
        assert!(!case.ops.iter().any(|q| q.of == Some(k)), "{id} #{k}");
        let mut m = Owned::of(case);
        m.ops.remove(k);
        for q in &mut m.ops {
            q.of = q.of.map(|v| if v > k { v - 1 } else { v });
        }
        let err = check_all(p, &m.case(case)).unwrap_err();
        assert!(err.contains("receiver"), "{id} #{k}: {err}");
        rejected += 1;
    }
    assert_eq!(rejected, 18);

    // Controls stay as recorded: the Java qualifier gap, unsupported dynamic
    // receivers, the anonymous C# receiver, conditional access and calls
    // without a receiver.
    let (java, java_run) = find("java-run");
    assert!(
        java_run
            .sites
            .iter()
            .any(|s| s.gap && s.qualifier.is_none())
    );
    check_calls(&(java.language)(), java_run).unwrap();
    let (_, pick) = find("java-pick");
    assert!(pick.ops[25].gap && pick.ops[25].op == Op::Unsupported);
    let (_, cs) = find("csharp-run");
    assert!(cs.ops[12].gap && cs.ops[12].kind == "this");
    assert!(
        cs.ops
            .iter()
            .any(|o| o.role == R::Receiver && o.parent == "conditional_access_expression")
    );
    for p in profiles() {
        let language = (p.language)();
        // Calls with no selected receiver, on the operation or its callee,
        // are static and unqualified in the public index on the same bytes.
        let mut unqualified = 0;
        for case in p.records {
            let index = universal::index(
                grammar_of(case.path).unwrap(),
                &RepoPath::new(case.path).unwrap(),
                case.source.as_bytes(),
            )
            .unwrap();
            let tree = parse(&language, case.source).unwrap();
            let nodes = resolve(&language, &tree, case).unwrap();
            for i in (0..case.ops.len()).filter(|&i| case.ops[i].op == Op::Call) {
                let callee = children(case, i).find(|(_, o)| o.role == R::Callee);
                let receiver = [Some(i), callee.map(|(c, _)| c)]
                    .into_iter()
                    .flatten()
                    .flat_map(|j| children(case, j))
                    .any(|(_, o)| o.role == R::Receiver);
                if receiver || callee.is_some_and(|(_, o)| o.gap) {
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
    }
}

/// Step patterns: a field, an exact or any unfielded position, and an
/// optional kind. A position never matches a field and a pinned kind is exact.
#[test]
fn profile_step_matching() {
    assert!(step_matches("left", "left:expression_list"));
    assert!(step_matches("left:expression_list", "left:expression_list"));
    assert!(!step_matches("left:expression_list", "left:identifier"));
    assert!(!step_matches("left", "right:expression_list"));
    assert!(step_matches("#0", "#0:block"));
    assert!(!step_matches("#0", "#1:block"));
    assert!(step_matches("#*", "#3:identifier"));
    assert!(!step_matches("#*", "name:identifier"));
    assert!(!step_matches("#*:argument", "#0:identifier"));
    assert!(!step_matches("#0:for_clause", "#0:block"));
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
}
