//! Read-only measurements of the Oxc lowering depth budget.
use super::parse;
use crate::frontend;
use oxc_ast::AstKind;
use std::collections::BTreeMap;
use veryn_core::{
    evidence::UnknownCause,
    id::{RepoPath, SemanticKey},
};

pub const DEPTH_CAP: u32 = 64;

pub fn over_cap(depth: u32) -> bool {
    depth >= DEPTH_CAP
}

/// Return the maximum depth of each indexed function, including Program, in node order.
pub fn function_depths(
    path: &RepoPath,
    bytes: &[u8],
) -> Result<Vec<(SemanticKey, u32)>, UnknownCause> {
    // Use lowering's stack budget and convert a parser panic to FrontendPanic.
    frontend::worker(&[(path, bytes)], |path, bytes| {
        parse::with_index(path, bytes, |sem, _, symbols, _| {
            let nodes = sem.nodes();
            let mut keys = symbols.functions.into_iter();
            let mut positions = BTreeMap::new();
            let mut depths = Vec::new();
            for (id, node) in nodes.iter_enumerated() {
                match node.kind() {
                    AstKind::Function(f) if f.body.is_none() || f.declare => continue,
                    AstKind::Program(_)
                    | AstKind::Function(_)
                    | AstKind::ArrowFunctionExpression(_) => {
                        let function = keys.next().ok_or(UnknownCause::UnsupportedConstruct)?;
                        positions.insert(id, depths.len());
                        depths.push((function.key, 0u32));
                    }
                    _ => {}
                }
                // Match lower_indexed: only the nearest function owns this node's depth.
                for (depth, parent) in nodes.ancestor_ids(id).enumerate() {
                    if let Some(&pos) = positions.get(&parent) {
                        depths[pos].1 = depths[pos].1.max(depth as u32);
                        break;
                    }
                }
            }
            if keys.next().is_some() {
                return Err(UnknownCause::UnsupportedConstruct);
            }
            Ok(depths)
        })
    })
    .remove(0)
}
