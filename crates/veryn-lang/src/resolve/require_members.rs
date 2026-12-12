//! Direct calls on a stable CommonJS namespace. Export discovery alone
//! establishes neither execution nor a policy role.

use super::{
    ConfiguredEdges,
    classified::{ClassifiedFailure, Emissions, MatchedCall, emissions, pair},
    graph::{ExportGraph, Lookup},
    require::{Discovery, LoaderHost, RequireBatch, RequireRow},
    worker::{ResolutionInputs, WorkerBatch, dynamic_sites},
};
use crate::{
    symbols::Call,
    ts::lower::{self, RequireArgument},
};
use std::collections::{BTreeMap, BTreeSet};
use veryn_core::{
    id::{RepoPath, SiteKey, SiteKind},
    ir::{Callee, InstrRef, LocalId, OpaqueReason, Operand},
};

/// An explicit guarantee that this importer receives the stable namespace
/// of the first selected module, not merely of a forwarding destination.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Namespaces(BTreeMap<RepoPath, BTreeSet<RepoPath>>);

impl veryn_core::canon::ToCanonical for Namespaces {
    fn write_canonical(
        &self,
        out: veryn_core::canon::ValueWriter<'_>,
    ) -> veryn_core::canon::Written {
        out.value(&self.0)
    }
}

impl FromIterator<(RepoPath, RepoPath)> for Namespaces {
    fn from_iter<T: IntoIterator<Item = (RepoPath, RepoPath)>>(pairs: T) -> Self {
        let mut result = Self::default();
        for (importer, module) in pairs {
            result.0.entry(importer).or_default().insert(module);
        }
        result
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MemberRow {
    pub site: SiteKey,
    pub loader: SiteKey,
    pub name: String,
    /// Withheld without namespace evidence. The loader retains its own
    /// discovery, including any initial path failure.
    pub lookup: Option<Lookup>,
    pub matched: Option<MatchedCall>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MemberBatch {
    pub batch: RequireBatch,
    /// Direct static selections in outer call index order.
    pub members: Vec<MemberRow>,
}

impl ExportGraph<'_> {
    pub fn resolve_require_members(
        &self,
        importer: &RepoPath,
        hop_limit: usize,
        configured: &ConfiguredEdges,
        host: LoaderHost<'_>,
        namespaces: &Namespaces,
        classify: impl Fn(&Call) -> SiteKind + Send,
    ) -> Result<MemberBatch, ClassifiedFailure> {
        let bytes = self
            .importer_bytes(importer)
            .map_err(ClassifiedFailure::Importer)?;
        let (lowered, links) = lower::file_with_members(importer, bytes, classify)
            .map_err(ClassifiedFailure::Lowering)?;
        self.finish_resolution(
            ResolutionInputs {
                importer,
                hop_limit,
                configured,
                host,
                namespaces,
            },
            lowered,
            links,
            None,
        )
        .map(|out| out.members)
    }

    pub(super) fn finish_resolution(
        &self,
        input: ResolutionInputs<'_>,
        lowered: lower::Lowered,
        links: lower::Members,
        identifiers: Option<&BTreeSet<SiteKey>>,
    ) -> Result<WorkerBatch, ClassifiedFailure> {
        let ResolutionInputs {
            importer,
            hop_limit,
            configured,
            host,
            namespaces,
        } = input;
        let original = self
            .resolve_calls_with_configured(importer, hop_limit, configured)
            .map_err(ClassifiedFailure::Importer)?;
        let calls = pair(original, lowered)?;
        let found = emissions(&calls.lowered);
        let rows = self.require_rows(importer, configured, host, &calls, &found)?;
        let requests: BTreeMap<_, _> = rows.iter().map(|r| (&r.site, r)).collect();
        // Loader results are fresh temporaries. Reject a second definition
        // anywhere in the owner, even when the local number still matches.
        let mut repeated = BTreeMap::new();
        for f in calls.lowered.module.functions() {
            let mut seen = BTreeSet::new();
            let writes: BTreeSet<_> = f
                .blocks()
                .iter()
                .flat_map(|b| b.instrs())
                .filter_map(|i| i.dst())
                .filter(|d| !seen.insert(*d))
                .collect();
            repeated.insert(f.key(), writes);
        }
        let mut members = Vec::with_capacity(links.len());
        for row in &calls.rows {
            let call = &row.classified;
            let site = &call.site;
            let Some((loader, name)) = links.get(site) else {
                continue;
            };
            let request = requests
                .get(loader)
                .ok_or(ClassifiedFailure::IndexMismatch)?;
            let lookup = match (&request.discovery, &request.request.argument) {
                (Discovery::Path(path), RequireArgument::Literal(Some(spec)))
                    if path.target.as_ref().is_ok_and(|target| {
                        namespaces
                            .0
                            .get(importer)
                            .is_some_and(|set| set.contains(target))
                    }) =>
                {
                    let result =
                        self.resolve_with_configured(importer, spec, name, hop_limit, configured);
                    if result.trace.first().map(|s| &s.resolution) != Some(path) {
                        return Err(ClassifiedFailure::IndexMismatch);
                    }
                    Some(result)
                }
                _ => None,
            };
            let matched = lookup.as_ref().and_then(|l| {
                let target = l.target.as_ref().ok()?;
                let writes = repeated.get(site.function())?;
                let instruction = receiver(call, request, name, &found, writes)?;
                Some(MatchedCall {
                    instruction,
                    target: target.clone(),
                })
            });
            members.push(MemberRow {
                site: site.clone(),
                loader: loader.clone(),
                name: name.clone(),
                lookup,
                matched,
            });
        }
        let dynamic = match identifiers {
            Some(ids) => dynamic_sites(&calls, &rows, &found, ids),
            None => Vec::new(),
        };
        Ok(WorkerBatch {
            dynamic,
            members: MemberBatch {
                batch: RequireBatch {
                    calls,
                    requests: rows,
                },
                members,
            },
        })
    }
}

fn receiver(
    call: &Call,
    request: &RequireRow,
    property: &str,
    found: &Emissions<'_>,
    repeated: &BTreeSet<LocalId>,
) -> Option<InstrRef> {
    let outer = found.get(&call.site)?.as_ref()?;
    let inner = found.get(&request.site)?.as_ref()?;
    let Callee::Opaque {
        reason: OpaqueReason::MethodOnValue,
        name,
        receiver: Some(Operand::Local(local)),
    } = outer.callee
    else {
        return None;
    };
    // Object evaluation precedes argument lowering by construction.
    // Conditional arguments may place the use in a different block.
    let ordered = inner.instruction.block != outer.instruction.block
        || inner.instruction.index < outer.instruction.index;
    (call.site.function() == request.site.function()
        && !call.construction
        && call.resolved.is_none()
        && outer.start == call.start
        && name == property
        && request.instruction == Some(inner.instruction)
        && ordered
        && *local == inner.dst
        && !repeated.contains(local))
    .then_some(outer.instruction)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::resolve::require::LoaderHost;
    use veryn_core::snapshot::{FileEntry, Language, PolicySource, Snapshot};

    #[test]
    fn identical_spelling_cannot_replace_receiver_or_classified_role() {
        let path = |s: &str| RepoPath::new(s).unwrap();
        let a = path("a.ts");
        let snap = Snapshot::new(
            [
                (
                    a.clone(),
                    FileEntry::new(
                        "function f(){require('./p').f();require('./p').f()}",
                        Language::TypeScript,
                    ),
                ),
                (
                    path("p.ts"),
                    FileEntry::new("export function f(){}", Language::TypeScript),
                ),
            ]
            .into(),
            Default::default(),
            Default::default(),
            PolicySource::new(path("policy.toml"), ""),
        );
        let graph = ExportGraph::new(&snap);
        let b = graph
            .resolve_require_calls(
                &a,
                0,
                &Default::default(),
                LoaderHost::StableCommonJs(&a),
                |_| SiteKind::Guard,
            )
            .unwrap();
        let stale = graph.resolve_calls(&a, 0).unwrap();
        let found = emissions(&b.calls.lowered);
        let good = &b.calls.rows[2].classified;
        let loader = &b.requests[1];
        let check = |call, r, prop, writes: &BTreeSet<_>| receiver(call, r, prop, &found, writes);
        let empty = BTreeSet::new();
        assert!(check(good, loader, "f", &empty).is_some());
        assert!(check(good, &b.requests[0], "f", &empty).is_none());
        assert!(check(&stale[2].call, loader, "f", &empty).is_none());
        assert!(check(good, loader, "g", &empty).is_none());
        let dst = found[&loader.site].as_ref().unwrap().dst;
        assert!(check(good, loader, "f", &[dst].into()).is_none());
        let mut swapped = emissions(&b.calls.lowered);
        let other = found[&b.requests[0].site].as_ref().unwrap().dst;
        assert_ne!(other, dst);
        swapped.get_mut(&loader.site).unwrap().as_mut().unwrap().dst = other;
        assert!(receiver(good, loader, "f", &swapped, &empty).is_none());
    }
}
