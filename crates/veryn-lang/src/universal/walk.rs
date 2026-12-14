use super::{
    Call, Definition, Diagnostic, Grammar, Location, MAX_DEPTH, MAX_KEY_BYTES, MAX_NODES, Outcome,
    SuppressedCall, SyntaxIndex,
    syntax::{self, Role, text},
};
use std::{
    collections::{BTreeMap, BTreeSet},
    ops::Range,
};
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

fn opener(g: Grammar, kind: &str) -> bool {
    kind == "#if"
        || (matches!(g, Grammar::C | Grammar::Cpp) && matches!(kind, "#ifdef" | "#ifndef"))
}

// Swift directives can be part of a callee. C# can put directive tokens
// under ERROR instead of preproc_if. Pair the tokens before resolving sites.
fn conditional_regions(g: Grammar, root: Node<'_>, s: &str) -> Vec<Range<usize>> {
    let mut regions = Vec::new();
    let guard = match g {
        Grammar::C | Grammar::Cpp => syntax::include_guard(root, s),
        Grammar::Swift | Grammar::Csharp => None,
        _ => return regions,
    };
    let mut depth = 0;
    let mut cursor = root.walk();
    loop {
        let n = cursor.node();
        if !n.is_missing() && !guard.is_some_and(|tokens| tokens.contains(&n)) {
            match n.kind() {
                kind if opener(g, kind) => {
                    if depth == 0 {
                        regions.push(n.start_byte()..s.len());
                    }
                    depth += 1;
                }
                "#endif" if depth > 0 => {
                    depth -= 1;
                    if depth == 0
                        && let Some(region) = regions.last_mut()
                    {
                        region.end = n.end_byte();
                    }
                }
                _ => {}
            }
        }
        if !cursor.goto_first_child() {
            while !cursor.goto_next_sibling() {
                if !cursor.goto_parent() {
                    return regions;
                }
            }
        }
    }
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
        suppressed_calls: vec![],
        diagnostics: vec![],
        complete: !root.has_error(),
    };
    let mut symbols = BTreeMap::<String, u32>::new();
    let mut heads = BTreeSet::new();
    let mut pending = vec![];
    let mut remaining = MAX_KEY_BYTES;
    let regions = conditional_regions(g, root, s);
    let hidden = |at: Node<'_>| {
        let offset = at.start_byte();
        let i = regions.partition_point(|r| r.end <= offset);
        regions.get(i).is_some_and(|r| r.contains(&offset))
    };
    let mut before_package = g == Grammar::Go;
    if g == Grammar::Go && syntax::go_file_constraint(path.as_str()) {
        result.complete = false;
        result.diagnostics.push(Diagnostic {
            cause: UnknownCause::UnsupportedConstruct,
            location: Location {
                offset: 0,
                line: 1,
                column: 1,
            },
        });
    }
    // Frames hold indices, so descent never clones a chain of owner keys.
    let mut reported_parse_error = false;
    let mut stack = vec![(root, 0, None::<usize>, None, false)];
    while let Some((n, depth, mut owner, mut suppression, excluded)) = stack.pop() {
        if depth > MAX_DEPTH {
            return Err(UnknownCause::DepthCap);
        }
        if n.is_error() || n.is_missing() {
            reported_parse_error = true;
            result.diagnostics.push(Diagnostic {
                cause: UnknownCause::ParseError,
                location: location(n),
            });
            result.complete = false;
            suppression = Some(UnknownCause::ParseError);
        }
        let region_start = opener(g, n.kind())
            && regions
                .binary_search_by_key(&n.start_byte(), |r| r.start)
                .is_ok();
        let opaque_macro = matches!(g, Grammar::C | Grammar::Cpp)
            && match n.kind() {
                "preproc_function_def" => !hidden(n),
                "preproc_def" => {
                    !hidden(n)
                        && n.child_by_field_name("value")
                            .is_some_and(|v| syntax::macro_value_has_identifier(text(v, s)))
                }
                _ => false,
            };
        let orphan = matches!(g, Grammar::C | Grammar::Cpp)
            && n.kind() == "preproc_call"
            && n.child_by_field_name("directive")
                .and_then(|d| text(d, s).strip_prefix('#'))
                .is_some_and(|name| {
                    matches!(
                        name.trim_start_matches([' ', '\t']),
                        "else" | "elif" | "elifdef" | "elifndef" | "endif"
                    )
                });
        if region_start || opaque_macro || orphan {
            result.complete = false;
            result.diagnostics.push(Diagnostic {
                cause: UnknownCause::UnsupportedConstruct,
                location: location(n),
            });
        }
        let mut conditional = false;
        if before_package {
            before_package = n.kind() != "package_clause";
            conditional = n.kind() == "comment" && syntax::build_constraint(n, s);
        } else if g == Grammar::Rust {
            conditional = syntax::conditional_attribute(n, s);
        }
        if !excluded && n.is_named() && !heads.contains(&n.id()) {
            let role = if conditional {
                Role::Unsupported
            } else {
                syntax::role(g, n, s)
            };
            if matches!(role, Role::Definition(_))
                && g == Grammar::Elixir
                && n.kind() == "call"
                && let Some(h) = syntax::elixir_head(n)
            {
                heads.insert(h.id());
            }
            let parse_error = n.has_error() || suppression == Some(UnknownCause::ParseError);
            if let Some((token, qualifier)) = syntax::ambiguous_target(g, n, s)
                && !hidden(token)
            {
                let cause = if parse_error {
                    UnknownCause::ParseError
                } else {
                    UnknownCause::UnsupportedConstruct
                };
                pending.push((
                    Some(cause),
                    token.start_byte(),
                    n.start_byte(),
                    owner,
                    n,
                    token,
                    Some(token),
                    qualifier,
                ));
            }
            match role {
                Role::Call(callee) => {
                    let (token, qualifier) = syntax::target(n, callee, s);
                    let at = token.unwrap_or(callee);
                    let cause = if parse_error {
                        Some(UnknownCause::ParseError)
                    } else {
                        suppression
                    };
                    if !hidden(at) && (cause.is_none() || token.is_some()) {
                        pending.push((
                            cause,
                            at.start_byte(),
                            n.start_byte(),
                            owner,
                            n,
                            at,
                            token,
                            qualifier,
                        ));
                    }
                }
                _ if suppression.is_some() => {}
                role @ (Role::Unsupported | Role::Ambiguous) if !hidden(n) => {
                    result.complete = false;
                    result.diagnostics.push(Diagnostic {
                        cause: UnknownCause::UnsupportedConstruct,
                        location: location(n),
                    });
                    suppression = matches!(role, Role::Unsupported)
                        .then_some(UnknownCause::UnsupportedConstruct);
                }
                Role::Definition(token) if !hidden(token.unwrap_or(n)) => {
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
                _ => {}
            }
        }
        let mut cursor = n.walk();
        let start = stack.len();
        let mut skip_next = false;
        let mut skip_rest = false;
        for child in n.children(&mut cursor) {
            let mut skip = excluded || skip_rest;
            if g == Grammar::Rust
                && !skip
                && suppression.is_none()
                && child.is_named()
                && !child.is_extra()
            {
                // Outer attributes precede their subject, possibly separated
                // by other attributes. Inner attributes cover the container.
                if syntax::conditional_attribute(child, s) {
                    skip_rest = child.kind() == "inner_attribute_item"
                        || matches!(n.kind(), "match_arm" | "field_initializer");
                    skip_next = true;
                } else if child.kind() != "attribute_item" {
                    skip = skip_next;
                    skip_next = false;
                }
            }
            stack.push((child, depth + 1, owner, suppression, skip));
        }
        stack[start..].reverse();
    }
    // Recovery can flag a subtree without exposing an ERROR or MISSING node.
    if root.has_error() && !reported_parse_error {
        let mut n = root;
        while let Some(child) = n.children(&mut n.walk()).find(|c| c.has_error()) {
            n = child;
        }
        result.diagnostics.push(Diagnostic {
            cause: UnknownCause::ParseError,
            location: location(n),
        });
    }
    // Chained invocations are encountered outside-in, but occurrence ordinals
    // follow the physical callee tokens.
    // Allocate ordinary ordinals first, including when a suppressed name precedes them.
    pending.sort_by_key(|item| (item.0.is_some(), item.1, item.2));
    let mut ordinals = BTreeMap::new();
    for (cause, _, _, owner, n, at, token, qualifier) in pending {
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
        let call = Call {
            key: SiteKey::new(key.clone(), SiteKind::Call, hint, *ordinal),
            name: name.map(str::to_owned),
            qualifier: qualifier.map(str::to_owned),
            location: location(at),
            span: n.byte_range(),
        };
        if let Some(cause) = cause {
            result.suppressed_calls.push(SuppressedCall { call, cause });
        } else {
            result.calls.push(call);
        }
        *ordinal += 1;
    }
    Ok(result)
}
