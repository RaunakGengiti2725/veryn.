//! Normalize binding-derived closure names on the private shared inventory.
//! The syntax index supplied by the universal frontend remains unchanged.
use super::*;
use crate::shared::{Kind, Role};
use std::collections::{BTreeMap, BTreeSet};
use veryn_core::id::SiteKey;

fn binding<'a>(
    m: &'a MappedUnit,
    source: &'a str,
    targets: &[Option<usize>],
    mut i: usize,
    own: &'a str,
) -> &'a str {
    let ops = &m.operations;
    while let Some(p) = ops[i].parent {
        match ops[p].syntax.as_str() {
            "parenthesized_expression"
            | "as_expression"
            | "satisfies_expression"
            | "type_assertion"
            | "non_null_expression" => i = p,
            "variable_declarator" if ops[i].role == Role::Value => {
                if let Some(t) = targets[p] {
                    return &source[ops[t].span.clone()];
                }
                break;
            }
            "export_statement"
                if own == "<anon>"
                    && source[ops[p].span.start..ops[i].span.start]
                        .split_whitespace()
                        .any(|x| x == "default") =>
            {
                return "default";
            }
            _ => break,
        }
    }
    own
}

pub(super) fn normalize(m: &mut MappedUnit, bytes: &[u8]) -> Result<(), UnknownCause> {
    if !matches!(m.index.grammar, Grammar::Typescript | Grammar::Tsx) {
        return Ok(());
    }
    let ops = &m.operations;
    let defs = &m.index.definitions;
    let mut roots = vec![None; defs.len()];
    let mut targets = vec![None; ops.len()];
    for (i, op) in ops.iter().enumerate() {
        if let Some(d) = op.owner
            && defs[d].span == op.span
            && roots[d].is_none()
        {
            roots[d] = Some(i);
        }
        if let Some(p) = op.parent
            && op.kind == Kind::Name
            && op.role == Role::Target
        {
            targets[p] = Some(i);
        }
    }
    let source = std::str::from_utf8(bytes).map_err(|_| UnknownCause::ParseError)?;
    let mut budget = crate::universal::MAX_KEY_BYTES;
    let mut charge = |n| {
        budget = budget.checked_sub(n).ok_or(UnknownCause::BudgetExceeded)?;
        Ok::<_, UnknownCause>(())
    };
    let mut proposed = Vec::<SemanticKey>::new();
    let mut counts = BTreeMap::new();
    let mut unique = BTreeSet::new();
    let mut adjacent = vec![Vec::new(); defs.len()];
    let mut groups = BTreeMap::new();
    let mut pending = vec![];
    let mut closure = vec![false; defs.len()];
    for (d, def) in defs.iter().enumerate() {
        let old = def.key.qualified_symbol();
        let mut name = old.to_owned();
        if let Some(i) = roots[d] {
            let op = &ops[i];
            closure[d] = matches!(op.syntax.as_str(), "arrow_function" | "function_expression");
            let parent = op.parent.and_then(|p| ops[p].owner);
            let own = old.rsplit("::").next().unwrap_or(old);
            let local = if closure[d] {
                binding(m, source, &targets, i, own)
            } else {
                own
            };
            if let Some(p) = parent {
                let prefix = proposed[p].qualified_symbol();
                charge(prefix.len() + 2 + local.len())?;
                name = format!("{prefix}::{local}");
                if prefix != defs[p].key.qualified_symbol() {
                    adjacent[p].push(d);
                    adjacent[d].push(p);
                }
            } else {
                charge(local.len())?;
                name = local.to_owned();
            }
        }
        let ordinal = counts.entry(name.clone()).or_insert(0);
        let key = SemanticKey::new(def.key.repo_path().clone(), name, *ordinal)
            .map_err(|_| UnknownCause::UnsupportedConstruct)?;
        *ordinal += 1;
        // Each proposed symbol uses one increasing counter. Keep a separate
        // uniqueness guard so a future naming change must also fail closed.
        if !unique.insert(key.clone()) || (!closure[d] && key != def.key) {
            pending.push(d);
        }
        for symbol in [old, key.qualified_symbol()] {
            if let Some(other) = groups.insert(symbol.to_owned(), d)
                && other != d
            {
                adjacent[d].push(other);
                adjacent[other].push(d);
            }
        }
        proposed.push(key);
    }
    // A reverted name can displace another rename in either direction.
    // Revert the entire connected component of old and proposed symbols.
    let mut frozen = vec![false; defs.len()];
    while let Some(d) = pending.pop() {
        if !std::mem::replace(&mut frozen[d], true) {
            pending.extend(&adjacent[d]);
        }
    }
    let mut replacements = BTreeMap::new();
    for (d, (def, key)) in m.index.definitions.iter_mut().zip(proposed).enumerate() {
        if frozen[d] {
            if closure[d]
                && let Some(i) = roots[d]
            {
                let op = &m.operations[i];
                m.complete = false;
                m.unsupported.push(crate::shared::Unsupported {
                    cause: UnknownCause::UnsupportedConstruct,
                    syntax: op.syntax.clone(),
                    location: op.location.clone(),
                    span: op.span.clone(),
                });
            }
        } else if def.key != key {
            replacements.insert(std::mem::replace(&mut def.key, key.clone()), key);
        }
    }
    for call in &mut m.index.calls {
        let site = &call.key;
        if let Some(key) = replacements.get(site.function()) {
            charge(
                key.qualified_symbol().len()
                    + key.repo_path().as_str().len()
                    + site.callee_hint().len(),
            )?;
            call.key = SiteKey::new(key.clone(), site.kind(), site.callee_hint(), site.ordinal());
        }
    }
    Ok(())
}
