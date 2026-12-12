//! Snapshot-local CommonJS discovery. A path winner says nothing about
//! exports, execution, or whether the module provides a callable value.

use super::{
    ConfiguredEdges, Resolution,
    classified::{ClassifiedCalls, ClassifiedFailure, Emission, Emissions, emissions},
    graph::ExportGraph,
};
use crate::{
    symbols::Call,
    ts::lower::{
        LiteralArg, LiteralKind, Location, RequireArgument, RequireBinding, RequireOrigin,
        RequireSite, SourceMap,
    },
};
use veryn_core::{
    id::{RepoPath, SiteKey, SiteKind},
    ir::{Callee, ConstValue, InstrRef, OpaqueReason, Operand},
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LoaderHost<'a> {
    #[default]
    Unproven,
    /// The caller guarantees a stable CommonJS loader for this exact importer.
    StableCommonJs(&'a RepoPath),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Discovery {
    Withheld,
    MalformedLiteral,
    Dynamic,
    Path(Resolution),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RequireRow {
    pub site: SiteKey,
    pub location: Location,
    pub request: RequireSite,
    pub origin: RequireOrigin,
    pub discovery: Discovery,
    /// Relative to the site's owner. Only present for an exact emitted
    /// loader call with a successful path lookup.
    pub instruction: Option<InstrRef>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RequireBatch {
    pub calls: ClassifiedCalls,
    /// Direct requests in call index order, including non-emitted sites.
    pub requests: Vec<RequireRow>,
}

impl ExportGraph<'_> {
    pub fn resolve_require_calls(
        &self,
        importer: &RepoPath,
        hop_limit: usize,
        configured: &ConfiguredEdges,
        host: LoaderHost<'_>,
        classify: impl Fn(&Call) -> SiteKind + Send,
    ) -> Result<RequireBatch, ClassifiedFailure> {
        let calls = self.resolve_classified_calls(importer, hop_limit, configured, classify)?;
        let requests = self.require_rows(
            importer,
            configured,
            host,
            &calls,
            &emissions(&calls.lowered),
        )?;
        Ok(RequireBatch { calls, requests })
    }

    pub(super) fn require_rows(
        &self,
        importer: &RepoPath,
        configured: &ConfiguredEdges,
        host: LoaderHost<'_>,
        calls: &ClassifiedCalls,
        found: &Emissions<'_>,
    ) -> Result<Vec<RequireRow>, ClassifiedFailure> {
        let mut requests = Vec::new();
        for row in &calls.rows {
            let call = &row.classified;
            let site = &call.site;
            let map = calls
                .lowered
                .locations
                .get(site.function())
                .ok_or(ClassifiedFailure::IndexMismatch)?;
            let Some(request) = map.requires.get(site) else {
                continue;
            };
            let location = *map
                .sites
                .get(site)
                .ok_or(ClassifiedFailure::IndexMismatch)?;
            let origin = *map
                .require_origins
                .get(site)
                .ok_or(ClassifiedFailure::IndexMismatch)?;
            if site.function().repo_path() != importer
                || location.start != call.start
                || call.construction
            {
                return Err(ClassifiedFailure::IndexMismatch);
            }
            let mut instruction = None;
            let discovery = if host != LoaderHost::StableCommonJs(importer)
                || origin != RequireOrigin::HostCandidate
                || request.binding != RequireBinding::Unresolved
                || request.optional
            {
                Discovery::Withheld
            } else {
                match &request.argument {
                    RequireArgument::Literal(None) => Discovery::MalformedLiteral,
                    RequireArgument::Dynamic { .. } => Discovery::Dynamic,
                    RequireArgument::Literal(Some(value)) => {
                        let resolution = self
                            .resolver
                            .resolve(importer, configured.request(importer, value));
                        if resolution.target.is_ok() {
                            instruction = exact_instruction(call, map, found, value);
                        }
                        Discovery::Path(resolution)
                    }
                }
            };
            requests.push(RequireRow {
                site: site.clone(),
                location,
                request: request.clone(),
                origin,
                discovery,
                instruction,
            });
        }
        Ok(requests)
    }
}

pub(super) fn direct_loader<'a>(call: &Call, found: &'a Emissions<'_>) -> Option<&'a Emission<'a>> {
    let site = &call.site;
    let emitted = found.get(site)?.as_ref()?;
    if call.construction
        || call.resolved.is_some()
        || site.callee_hint() != "require"
        || emitted.start != call.start
    {
        return None;
    }
    let Callee::Opaque {
        reason: OpaqueReason::UnresolvedGlobal,
        name,
        receiver: None,
    } = emitted.callee
    else {
        return None;
    };
    (name == "require").then_some(emitted)
}

fn exact_instruction(
    call: &Call,
    map: &SourceMap,
    found: &Emissions<'_>,
    value: &str,
) -> Option<InstrRef> {
    let site = &call.site;
    let emitted = direct_loader(call, found)?;
    if map.spread.get(site).is_some_and(|s| !s.is_empty()) {
        return None;
    }
    let [Operand::Const(ConstValue::Str(actual))] = emitted.args else {
        return None;
    };
    let slots = map.literals.get(site)?;
    let expected = LiteralArg {
        call: emitted.instruction,
        kind: LiteralKind::String,
    };
    (actual == value && slots.len() == 1 && slots.get(&0) == Some(&expected))
        .then_some(emitted.instruction)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ts::lower::{self, Lowered};
    use veryn_core::ir::{FunctionBuilder, Instr, ModuleIr, Point, Terminator};

    fn sample() -> Lowered {
        lower::file(
            &RepoPath::new("a.ts").unwrap(),
            b"require('./p');require('./p');",
            |_| SiteKind::Guard,
        )
        .unwrap()
    }
    fn matched(out: &Lowered) -> Option<InstrRef> {
        let call = &out.symbols.calls[0];
        exact_instruction(
            call,
            &out.locations[call.site.function()],
            &emissions(out),
            "./p",
        )
    }
    #[test]
    fn matching_needs_the_classified_slot_and_full_location() {
        let out = sample();
        let at = matched(&out).unwrap();
        let site = &out.symbols.calls[0].site;
        let other = &out.symbols.calls[1].site;
        assert_eq!(at.index, 1);
        for case in 0..10 {
            let mut changed = out.clone();
            let map = changed.locations.get_mut(site.function()).unwrap();
            let stale = map.literals[other][&0];
            assert_eq!(stale.call.index, 3);
            let slots = map.literals.get_mut(site).unwrap();
            match case {
                0 => {
                    slots.insert(0, stale);
                }
                1 => {
                    let arg = slots.remove(&0).unwrap();
                    slots.insert(1, arg);
                }
                2 => slots.get_mut(&0).unwrap().kind = LiteralKind::DenseArray(at),
                3 => slots.clear(),
                4 => {
                    map.spread.insert(site.clone(), vec![0]);
                }
                5 => map.points.get_mut(&Point::Instr(at)).unwrap().end += 1,
                6 => map.sites.get_mut(site).unwrap().column += 1,
                7 => changed.symbols.calls[0].start += 1,
                8 => changed.symbols.calls[0].construction = true,
                _ => {
                    slots.insert(1, stale);
                }
            }
            assert_eq!(matched(&changed), None, "case {case}");
        }
    }

    #[test]
    fn only_one_direct_global_with_the_exact_argument_matches() {
        let out = sample();
        let site = &out.symbols.calls[0].site;
        let f = out
            .module
            .functions()
            .iter()
            .find(|f| f.key() == site.function())
            .unwrap();
        let at = matched(&out).unwrap();
        for case in 0..10 {
            let mut builder = FunctionBuilder::new(f.key().clone());
            let block = builder.entry();
            let _ = builder.temp();
            builder.push(block, f.block(block).unwrap().instrs()[0].clone());
            let mut inst = f.block(block).unwrap().instrs()[1].clone();
            let Instr::Call {
                callee:
                    Callee::Opaque {
                        reason,
                        name,
                        receiver,
                    },
                args,
                site: key,
                ..
            } = &mut inst
            else {
                panic!()
            };
            match case {
                0 | 1 => {}
                2 => *reason = OpaqueReason::MethodOnValue,
                3 => *name = "other".into(),
                4 => *receiver = Some(args[0].clone()),
                5 => args[0] = Operand::Const(ConstValue::Str("./q".into())),
                6 => args.clear(),
                7 => args.push(args[0].clone()),
                8 => *key = SiteKey::new(f.key().clone(), SiteKind::Call, "require", 0),
                _ => *key = out.symbols.calls[1].site.clone(),
            }
            for _ in 0..if case == 1 { 2 } else { 1 } {
                let mut copy = inst.clone();
                let Instr::Call { dst, .. } = &mut copy else {
                    panic!()
                };
                *dst = builder.temp();
                builder.push(block, copy);
            }
            builder.terminate(block, Terminator::Return(None));
            let mut changed = out.clone();
            changed.module = ModuleIr::new(
                out.module.path().clone(),
                vec![builder.finish().unwrap()],
                vec![],
                Default::default(),
            )
            .unwrap();
            assert_eq!(matched(&changed), (case == 0).then_some(at), "case {case}");
        }
    }
}
