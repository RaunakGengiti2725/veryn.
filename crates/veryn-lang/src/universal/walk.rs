use super::{
    Call, Definition, Diagnostic, Grammar, Location, MAX_DEPTH, MAX_KEY_BYTES, MAX_NODES, Outcome,
    SyntaxIndex,
    syntax::{self, Role, text},
};
use std::collections::{BTreeMap, BTreeSet};
use tree_sitter::Node;
use veryn_core::{
    evidence::UnknownCause,
    id::{RepoPath, SemanticKey, SiteKey, SiteKind},
};

fn location(n: Node<'_>) -> Location {
    let p = n.start_position();
    Location {
        offset: n.start_byte(),
        line: p.row + 1,
        column: p.column + 1,
    }
}

fn charge(remaining: &mut usize, n: usize) -> Result<(), UnknownCause> {
    *remaining = remaining
        .checked_sub(n)
        .ok_or(UnknownCause::BudgetExceeded)?;
    Ok(())
}

pub(super) fn collect(g: Grammar, path: &RepoPath, s: &str, root: Node<'_>) -> Outcome {
    if root.descendant_count() > MAX_NODES {
        return Err(UnknownCause::BudgetExceeded);
    }
    let module = SemanticKey::new(path.clone(), "<module>", 0)
        .map_err(|_| UnknownCause::UnsupportedConstruct)?;
    let mut result = SyntaxIndex {
        grammar: g,
        module,
        definitions: vec![],
        calls: vec![],
        diagnostics: vec![],
        complete: !root.has_error(),
    };
    let mut symbols = BTreeMap::<String, u32>::new();
    let mut heads = BTreeSet::new();
    let mut pending = vec![];
    let mut remaining = MAX_KEY_BYTES;
    // Frames hold indices, so descent never clones a chain of owner keys.
    let mut stack = vec![(root, 0, None::<usize>, false)];
    while let Some((n, depth, mut owner, mut broken)) = stack.pop() {
        if depth > MAX_DEPTH {
            return Err(UnknownCause::DepthCap);
        }
        if n.is_error() || n.is_missing() {
            result.diagnostics.push(Diagnostic {
                cause: UnknownCause::ParseError,
                location: location(n),
            });
            result.complete = false;
            broken = true;
        }
        if !broken && n.is_named() && !heads.contains(&n.id()) {
            match syntax::role(g, n, s) {
                role @ (Role::Unsupported | Role::Ambiguous) => {
                    result.complete = false;
                    result.diagnostics.push(Diagnostic {
                        cause: UnknownCause::UnsupportedConstruct,
                        location: location(n),
                    });
                    broken = matches!(role, Role::Unsupported);
                }
                Role::Definition(token) => {
                    if g == Grammar::Elixir
                        && n.kind() == "call"
                        && let Some(h) = syntax::elixir_head(n)
                    {
                        heads.insert(h.id());
                    }
                    let label = token.map_or("<anon>", |t| text(t, s));
                    let parent = owner.map(|i| result.definitions[i].key.qualified_symbol());
                    charge(
                        &mut remaining,
                        path.as_str().len() + parent.map_or(0, str::len) + 2 + label.len(),
                    )?;
                    let symbol = match parent {
                        Some(p) => format!("{p}::{label}"),
                        None => label.to_owned(),
                    };
                    let count = symbols.entry(symbol.clone()).or_default();
                    let key = SemanticKey::new(path.clone(), symbol, *count)
                        .map_err(|_| UnknownCause::UnsupportedConstruct)?;
                    *count += 1;
                    owner = Some(result.definitions.len());
                    result.definitions.push(Definition {
                        key,
                        location: location(token.unwrap_or(n)),
                        span: n.byte_range(),
                    });
                }
                Role::Call(callee) if !n.has_error() => {
                    let (token, qualifier) = syntax::target(n, callee, s);
                    let at = token.unwrap_or(callee);
                    pending.push((
                        at.start_byte(),
                        n.start_byte(),
                        owner,
                        n,
                        at,
                        token,
                        qualifier,
                    ));
                }
                _ => {}
            }
        }
        let mut cursor = n.walk();
        let start = stack.len();
        for child in n.children(&mut cursor) {
            stack.push((child, depth + 1, owner, broken));
        }
        stack[start..].reverse();
    }
    // Chained invocations are encountered outside-in, but occurrence ordinals
    // follow the physical callee tokens.
    pending.sort_by_key(|item| (item.0, item.1));
    let mut ordinals = BTreeMap::new();
    for (_, _, owner, n, at, token, qualifier) in pending {
        let key = owner.map_or(&result.module, |i| &result.definitions[i].key);
        let name = token.map(|t| text(t, s));
        let hint = name.unwrap_or("<dynamic>");

        charge(
            &mut remaining,
            path.as_str().len()
                + key.qualified_symbol().len()
                + hint.len() * 2
                + qualifier.map_or(0, str::len),
        )?;
        let ordinal = ordinals.entry((owner, hint)).or_insert(0);
        result.calls.push(Call {
            key: SiteKey::new(key.clone(), SiteKind::Call, hint, *ordinal),
            name: name.map(str::to_owned),
            qualifier: qualifier.map(str::to_owned),
            location: location(at),
            span: n.byte_range(),
        });
        *ordinal += 1;
    }
    Ok(result)
}
