//! Correspondence between snapshot lookups and classified TypeScript IR.
//! An instruction match establishes neither reachability nor policy approval.

use super::{
    ConfiguredEdges,
    calls::CallResolution,
    graph::{ExportFailure, ExportGraph},
};
use crate::{
    symbols::{Call, ImportEligibility},
    ts::lower::{self, Lowered},
};
use std::collections::BTreeMap;
use veryn_core::{
    evidence::UnknownCause,
    id::{RepoPath, SemanticKey, SiteKey, SiteKind},
    ir::{Callee, Instr, InstrRef, Operand, Point},
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClassifiedFailure {
    Importer(ExportFailure),
    Lowering(UnknownCause),
    IndexMismatch,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MatchedCall {
    /// Relative to the function in the classified site key.
    pub instruction: InstrRef,
    pub target: SemanticKey,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClassifiedCall {
    pub original: CallResolution,
    pub classified: Call,
    pub matched: Option<MatchedCall>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClassifiedCalls {
    pub lowered: Lowered,
    /// One row per indexed site in source index order, including absent emissions.
    pub rows: Vec<ClassifiedCall>,
}

impl ExportGraph<'_> {
    /// Classify each ordinary call once on the lowering worker. Constructors
    /// retain their ordinary call role without invoking the callback.
    pub fn resolve_classified_calls(
        &self,
        importer: &RepoPath,
        hop_limit: usize,
        configured: &ConfiguredEdges,
        classify: impl Fn(&Call) -> SiteKind + Send,
    ) -> Result<ClassifiedCalls, ClassifiedFailure> {
        let bytes = self
            .importer_bytes(importer)
            .map_err(ClassifiedFailure::Importer)?;
        let lowered =
            lower::file(importer, bytes, classify).map_err(ClassifiedFailure::Lowering)?;
        let original = self
            .resolve_calls_with_configured(importer, hop_limit, configured)
            .map_err(ClassifiedFailure::Importer)?;
        pair(original, lowered)
    }
}

pub(super) struct Emission<'a> {
    pub(super) dst: veryn_core::ir::LocalId,
    pub(super) args: &'a [Operand],
    pub(super) instruction: InstrRef,
    pub(super) callee: &'a Callee,
    pub(super) start: u32,
}

// Record even invalid occurrences. A second occurrence permanently
// disqualifies the key, including when only one has a valid source map.
pub(super) type Emissions<'a> = BTreeMap<&'a SiteKey, Option<Emission<'a>>>;

pub(super) fn emissions(lowered: &Lowered) -> Emissions<'_> {
    let mut found = Emissions::new();
    for f in lowered.module.functions() {
        let map = lowered.locations.get(f.key());
        for (block, body) in f.block_ids().zip(f.blocks()) {
            for (index, instr) in body.instrs().iter().enumerate() {
                let Instr::Call {
                    site,
                    callee,
                    args,
                    dst,
                } = instr
                else {
                    continue;
                };
                found
                    .entry(site)
                    .and_modify(|slot| *slot = None)
                    .or_insert_with(|| {
                        if site.function() != f.key() {
                            return None;
                        }
                        let map = map?;
                        let instruction = InstrRef {
                            block,
                            index: u32::try_from(index).ok()?,
                        };
                        let loc = map.sites.get(site)?;
                        if map.points.get(&Point::Instr(instruction))? != loc {
                            return None;
                        }
                        Some(Emission {
                            dst: *dst,
                            args,
                            instruction,
                            callee,
                            start: loc.start,
                        })
                    });
            }
        }
    }
    found
}

fn matching(original: &CallResolution, call: &Call, found: &Emissions<'_>) -> Option<MatchedCall> {
    if call.import_eligibility != ImportEligibility::Eligible {
        return None;
    }
    let target = original.lookup.as_ref()?.target.as_ref().ok()?;
    let emitted = found.get(&call.site)?.as_ref()?;
    let callee @ Callee::Import { .. } = call.resolved.as_ref()? else {
        return None;
    };
    if emitted.start != call.start || emitted.callee != callee {
        return None;
    }
    Some(MatchedCall {
        instruction: emitted.instruction,
        target: target.clone(),
    })
}

/// Internal only. Both inputs must originate in the same snapshot batch.
pub(crate) fn pair(
    original: Vec<CallResolution>,
    lowered: Lowered,
) -> Result<ClassifiedCalls, ClassifiedFailure> {
    let calls = &lowered.symbols.calls;
    if original.len() != calls.len() {
        return Err(ClassifiedFailure::IndexMismatch);
    }
    let found = emissions(&lowered);
    let mut rows = Vec::with_capacity(calls.len());
    for (original, call) in original.into_iter().zip(calls) {
        let old = &original.call;
        if old.site.function() != call.site.function()
            || old.site.callee_hint() != call.site.callee_hint()
            || old.start != call.start
            || old.construction != call.construction
            || old.resolved != call.resolved
            || old.optional_import != call.optional_import
            || old.import_eligibility != call.import_eligibility
        {
            return Err(ClassifiedFailure::IndexMismatch);
        }
        let matched = matching(&original, call, &found);
        rows.push(ClassifiedCall {
            original,
            classified: call.clone(),
            matched,
        });
    }
    Ok(ClassifiedCalls { lowered, rows })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::resolve::graph::Lookup;
    use veryn_core::ir::{FunctionBuilder, ModuleIr, Terminator};

    fn control() -> (Vec<CallResolution>, Lowered) {
        let path = RepoPath::new("main.ts").unwrap();
        let source = b"import {f} from './a'; function run(){f()}";
        let lowered = lower::file(&path, source, |_| SiteKind::Guard).unwrap();
        let mut symbols = lowered.symbols.clone();
        symbols.classify(|_| SiteKind::Call);
        let original = CallResolution {
            call: symbols.calls[0].clone(),
            lookup: Some(Lookup {
                target: Ok(SemanticKey::new(RepoPath::new("a.ts").unwrap(), "f", 0).unwrap()),
                trace: vec![],
            }),
        };
        (vec![original], lowered)
    }

    #[test]
    fn mismatched_indexes_are_never_truncated() {
        let (original, lowered) = control();
        assert_eq!(
            pair(vec![], lowered.clone()),
            Err(ClassifiedFailure::IndexMismatch)
        );
        let mut changed = lowered.clone();
        changed.symbols.calls.clear();
        assert_eq!(
            pair(original.clone(), changed),
            Err(ClassifiedFailure::IndexMismatch)
        );
        let mut changed = lowered.clone();
        changed.symbols.calls[0].start += 1;
        assert_eq!(
            pair(original.clone(), changed),
            Err(ClassifiedFailure::IndexMismatch)
        );
        assert!(pair(original, lowered).unwrap().rows[0].matched.is_some());
    }

    #[test]
    fn missing_or_divergent_source_coordinates_withhold_only_the_match() {
        let (original, lowered) = control();
        let site = &lowered.symbols.calls[0].site;
        let at = pair(original.clone(), lowered.clone()).unwrap().rows[0]
            .matched
            .as_ref()
            .unwrap()
            .instruction;
        for case in 0..5 {
            let mut changed = lowered.clone();
            let map = changed.locations.get_mut(site.function()).unwrap();
            let point = Point::Instr(at);
            match case {
                0 => {
                    map.points.remove(&point);
                }
                1 => {
                    map.sites.remove(site);
                }
                2 => map.points.get_mut(&point).unwrap().end += 1,
                3 => map.sites.get_mut(site).unwrap().column += 1,
                _ => {
                    map.sites.get_mut(site).unwrap().start += 1;
                    map.points.get_mut(&point).unwrap().start += 1;
                }
            }
            let result = pair(original.clone(), changed).unwrap();
            assert_eq!(result.rows[0].original, original[0]);
            assert!(result.rows[0].matched.is_none());
        }
    }

    #[test]
    fn duplicate_emissions_stay_ambiguous_and_import_paths_must_agree() {
        let (original, lowered) = control();
        let c = &lowered.symbols.calls[0];
        for (count, other) in [(1, false), (1, true), (2, false), (3, false)] {
            let mut changed = lowered.clone();
            let mut builder = FunctionBuilder::new(c.site.function().clone());
            let block = builder.entry();
            for _ in 0..count {
                let dst = builder.temp();
                let mut callee = c.resolved.clone().unwrap();
                if other {
                    let Callee::Import { specifier, .. } = &mut callee else {
                        panic!()
                    };
                    *specifier = "./b".into();
                }
                builder.push(
                    block,
                    Instr::Call {
                        dst,
                        callee,
                        args: vec![],
                        site: c.site.clone(),
                    },
                );
            }
            builder.terminate(block, Terminator::Return(None));
            changed.module = ModuleIr::new(
                lowered.module.path().clone(),
                vec![builder.finish().unwrap()],
                vec![],
                Default::default(),
            )
            .unwrap();
            // Only the first emission has a point. Later occurrences must
            // still invalidate it even if they cannot match on their own.
            let result = pair(original.clone(), changed).unwrap();
            assert_eq!(result.rows[0].matched.is_some(), count == 1 && !other);
        }
    }
}
