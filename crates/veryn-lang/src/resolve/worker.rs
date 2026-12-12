//! Worker-local evidence for one importer in the graph's snapshot.

use super::{
    ConfiguredEdges,
    classified::{ClassifiedCalls, ClassifiedFailure, Emissions},
    graph::ExportGraph,
    require::{Discovery, LoaderHost, RequireRow, direct_loader},
    require_members::{MemberBatch, Namespaces},
};
use crate::{
    symbols::Call,
    ts::lower::{self, RequireArgument},
};
use std::collections::BTreeSet;
use veryn_core::{
    id::{RepoPath, SiteKey, SiteKind},
    ir::{InstrRef, LocalId},
};

#[derive(Clone, Copy)]
pub struct ResolutionInputs<'a> {
    pub importer: &'a RepoPath,
    pub hop_limit: usize,
    pub configured: &'a ConfiguredEdges,
    pub host: LoaderHost<'a>,
    pub namespaces: &'a Namespaces,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ArgumentShape {
    Empty,
    /// A single identifier after removing transparent wrappers.
    Identifier,
    /// A single other nonliteral expression.
    Expression,
    Multiple(usize),
    /// Source indices only. A spread and subsequent arguments have no
    /// guaranteed runtime slot. Count includes each spread once.
    Spread {
        count: usize,
        positions: Vec<usize>,
    },
}

/// Diagnostic evidence only. The destination identifies the result at
/// this instruction in the site's owner, before any subsequent writes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DynamicSite {
    pub site: SiteKey,
    pub instruction: InstrRef,
    pub dst: LocalId,
    pub argument: ArgumentShape,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkerBatch {
    pub members: MemberBatch,
    /// Emitted dynamic requests in classified index order.
    pub dynamic: Vec<DynamicSite>,
}

impl ExportGraph<'_> {
    /// Reuse the graph's existing unclassified index. Lower and classify
    /// the captured importer once on this thread, with per-file recovery.
    /// The caller supplies [the frontend stack budget](crate::frontend::WORKER_STACK_SIZE).
    pub fn resolve_on_worker(
        &self,
        input: ResolutionInputs<'_>,
        classify: impl Fn(&Call) -> SiteKind,
    ) -> Result<WorkerBatch, ClassifiedFailure> {
        let bytes = self
            .importer_bytes(input.importer)
            .map_err(ClassifiedFailure::Importer)?;
        let (lowered, syntax) = lower::resolution_on_worker(input.importer, bytes, classify)
            .map_err(ClassifiedFailure::Lowering)?;
        self.finish_resolution(input, lowered, syntax.members, Some(&syntax.identifiers))
    }
}

pub(super) fn dynamic_sites(
    calls: &ClassifiedCalls,
    requests: &[RequireRow],
    found: &Emissions<'_>,
    identifiers: &BTreeSet<SiteKey>,
) -> Vec<DynamicSite> {
    // Requests are an ordered subset of the classified calls. Retain
    // discovery-only rows in the original batch.
    let mut rows = calls.rows.iter();
    requests
        .iter()
        .filter_map(|request| {
            if request.discovery != Discovery::Dynamic {
                return None;
            }
            let site = &request.site;
            let call = &rows.find(|row| row.classified.site == *site)?.classified;
            let emitted = direct_loader(call, found)?;
            let RequireArgument::Dynamic { count } = request.request.argument else {
                return None;
            };
            if emitted.args.len() != count {
                return None;
            }
            let map = calls.lowered.locations.get(site.function())?;
            let argument = match map.spread.get(site) {
                Some(positions) => ArgumentShape::Spread {
                    count,
                    positions: positions.clone(),
                },
                None => match count {
                    0 => ArgumentShape::Empty,
                    1 if identifiers.contains(site) => ArgumentShape::Identifier,
                    1 => ArgumentShape::Expression,
                    n => ArgumentShape::Multiple(n),
                },
            };
            Some(DynamicSite {
                site: site.clone(),
                instruction: emitted.instruction,
                dst: emitted.dst,
                argument,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::resolve::classified::emissions;
    use veryn_core::{
        ir::{FunctionBuilder, Instr, ModuleIr, Terminator},
        snapshot::{FileEntry, Language, PolicySource, Snapshot},
    };

    #[test]
    fn a_stale_role_or_duplicate_instruction_cannot_carry_a_request() {
        let a = RepoPath::new("a.ts").unwrap();
        let s = Snapshot::new(
            [(
                a.clone(),
                FileEntry::new("require(x);", Language::TypeScript),
            )]
            .into_iter()
            .collect(),
            Default::default(),
            Default::default(),
            PolicySource::new(RepoPath::new("policy.toml").unwrap(), ""),
        );
        let b = ExportGraph::new(&s)
            .resolve_require_calls(
                &a,
                1,
                &Default::default(),
                LoaderHost::StableCommonJs(&a),
                |_| SiteKind::Guard,
            )
            .unwrap();
        let key = &b.requests[0].site;
        let f = b
            .calls
            .lowered
            .module
            .functions()
            .iter()
            .find(|f| f.key() == key.function())
            .unwrap();
        let identifiers = [key.clone()].into_iter().collect();
        for (stale, copies) in [(false, 1), (true, 1), (false, 2)] {
            let mut builder = FunctionBuilder::new(f.key().clone());
            let block = builder.entry();
            for ins in f.block(block).unwrap().instrs() {
                let mut ins = ins.clone();
                if ins.dst().is_some() {
                    let _ = builder.temp();
                }
                if let Instr::Call { site, .. } = &mut ins {
                    if stale {
                        *site = SiteKey::new(f.key().clone(), SiteKind::Sink, "require", 0);
                    }
                    builder.push(block, ins.clone());
                    if copies == 2 {
                        let Instr::Call { dst, .. } = &mut ins else {
                            unreachable!()
                        };
                        *dst = builder.temp();
                        builder.push(block, ins);
                    }
                } else {
                    builder.push(block, ins);
                }
            }
            builder.terminate(block, Terminator::Return(None));
            let mut calls = b.calls.clone();
            calls.lowered.module = ModuleIr::new(
                a.clone(),
                vec![builder.finish().unwrap()],
                vec![],
                Default::default(),
            )
            .unwrap();
            let sites = dynamic_sites(
                &calls,
                &b.requests,
                &emissions(&calls.lowered),
                &identifiers,
            );
            assert_eq!(sites.len(), usize::from(!stale && copies == 1));
        }
    }
}
