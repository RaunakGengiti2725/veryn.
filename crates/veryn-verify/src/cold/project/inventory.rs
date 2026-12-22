//! Merge parser views by path and half-open call range, never by name.
use super::*;
use crate::policy::SyntaxObservation;
use std::{collections::BTreeSet, num::NonZeroU32};
use veryn_core::{
    evidence::Location,
    id::{SiteKey, SiteKind},
    report::{Report, project::*},
    snapshot::{CapturedPath, Route},
    task::TaskState,
};
use veryn_lang::ts::lower::Lowered;

type Span = (usize, usize);
#[derive(Default)]
pub(super) struct Deep {
    calls: BTreeMap<Span, SiteKey>,
    functions: BTreeSet<Span>,
    gaps: BTreeSet<&'static str>,
}

#[derive(Default)]
pub(super) struct Inventory {
    pub(super) deep: BTreeMap<RepoPath, Deep>,
    pub(super) failed: BTreeMap<RepoPath, &'static str>,
    resolved: BTreeSet<SiteKey>,
    pub(super) coverage: ProjectCoverage,
    pub(super) sinks: Vec<SyntaxSink>,
    pub(super) guards: Vec<Observation>,
}

fn at(path: &RepoPath, l: &universal::Location) -> Result<Location, Error> {
    // Parser byte cap is below u32::MAX and both coordinates are one-based.
    use crate::perm::compile::Error::InvalidCoordinate;
    Ok(Location::new(
        path.clone(),
        NonZeroU32::new(l.line as u32).ok_or(InvalidCoordinate)?,
        NonZeroU32::new(l.column as u32).ok_or(InvalidCoordinate)?,
    ))
}

impl Inventory {
    pub(super) fn record(&mut self, path: &RepoPath, lowered: &Lowered) {
        let deep = self.deep.entry(path.clone()).or_default();
        let module = lowered.symbols.functions.first().map(|f| &f.key);
        for (owner, map) in &lowered.locations {
            if Some(owner) != module
                && let Some(loc) = map.definition
            {
                deep.functions
                    .insert((loc.start as usize, loc.end as usize));
            }
            for (site, loc) in &map.sites {
                if deep
                    .calls
                    .insert((loc.start as usize, loc.end as usize), site.clone())
                    .is_some()
                {
                    deep.gaps.insert("AmbiguousCallSpan");
                }
            }
        }
    }
    pub(super) fn results(&mut self, report: &Report) {
        for u in &report.unknowns {
            if u.function.is_none() {
                self.failed.insert(u.path.clone(), u.cause.as_str());
            }
        }
        for f in &report.obligations {
            if matches!(f.task.state, TaskState::Resolved(_)) {
                self.resolved.insert(f.task.obligation.site.clone());
            }
        }
    }

    pub(super) fn collect(
        &mut self,
        s: &ProjectSnapshot,
        policy: Option<&ProjectPolicy>,
        mut outcomes: BTreeMap<&str, universal::Outcome>,
    ) -> Result<(), Error> {
        let mut languages = BTreeMap::new();
        self.coverage.excluded_dirs = s.excluded_dirs().clone();
        for (path, entry) in s.entries() {
            if let Some(kind) = entry.non_source() {
                self.coverage
                    .non_source
                    .insert(path.clone(), kind.as_str().into());
                continue;
            }
            let row = self.file(path, entry, policy, outcomes.remove(path.as_str()))?;
            let lang = languages
                .entry(row.language.clone())
                .or_insert_with(|| LanguageRow {
                    language: row.language.clone(),
                    enumeration_complete: true,
                    ..Default::default()
                });
            lang.files += 1;
            lang.functions += row.functions;
            lang.sink_sites += row.sink_sites;
            lang.unanalyzed_sink_sites += row.unanalyzed_sink_sites;
            lang.enumeration_complete &= row.enumeration_complete;
            self.coverage.functions += row.functions;
            self.coverage.sink_sites += row.sink_sites;
            self.coverage.unanalyzed_sink_sites += row.unanalyzed_sink_sites;
            self.coverage.dynamic_calls += row.dynamic_calls;
            self.coverage.unmatched_calls += row.unmatched_calls;
            self.coverage.files.push(row);
        }
        self.coverage.languages = languages.into_values().collect();
        Ok(())
    }

    fn file(
        &mut self,
        path: &CapturedPath,
        entry: &ProjectEntry,
        policy: Option<&ProjectPolicy>,
        outcome: Option<universal::Outcome>,
    ) -> Result<FileRow, Error> {
        let language = match entry.route() {
            Some(Route::Grammar(id)) => id.to_string(),
            Some(Route::Declaration) => "typescript".into(),
            Some(Route::UnsupportedLanguage(l)) => l.as_str().into(),
            Some(Route::Unknown { suffix: Some(s) }) => format!("unknown:{s}"),
            Some(Route::Unknown { suffix: None }) => "extensionless".into(),
            Some(Route::NonSource(_)) => "non_source".into(),
            None => "invalid_path".into(),
        };
        let mut row = FileRow {
            language,
            path: path.clone(),
            status: "indexed",
            causes: BTreeSet::new(),
            diagnostics: Vec::new(),
            functions: 0,
            sink_sites: 0,
            unanalyzed_sink_sites: 0,
            unmatched_calls: 0,
            dynamic_calls: 0,
            enumeration_complete: false,
        };
        if let Some(reason) = entry.skip_reason() {
            row.status = "skipped";
            row.causes.insert(reason.as_str());
            if reason == veryn_core::snapshot::ProjectSkipReason::Declaration
                && legacy::unavailable(path.as_str())
            {
                row.causes.insert("StrictSourceUnavailable");
            }
            return Ok(row);
        }
        let repo = RepoPath::from_bytes(&path.to_bytes())
            .map_err(|_| Error::InvalidRoute(path.clone()))?;
        let mut deep = self.deep.remove(&repo);
        if let Some(cause) = self.failed.get(&repo) {
            row.causes.insert(cause);
        }
        // Whether the physical occurrence lacks a resolved analysis.
        let mut sites = BTreeMap::new();
        if let Some(d) = &deep {
            row.causes.extend(&d.gaps);
            row.functions = d.functions.len() as u64;
            for (&span, site) in &d.calls {
                if site.kind() == SiteKind::Sink {
                    sites.insert(span, !self.resolved.contains(site));
                }
            }
        }
        match outcome.unwrap_or(Err(veryn_core::evidence::UnknownCause::FrontendPanic)) {
            Err(cause) => {
                row.status = "failed";
                row.causes.insert(cause.as_str());
            }
            Ok(index) => {
                for diag in index.diagnostics {
                    row.causes.insert(diag.cause.as_str());
                    row.diagnostics.push(Diagnostic {
                        cause: diag.cause.as_str(),
                        at: at(&repo, &diag.location)?,
                    });
                }
                if !index.complete && row.causes.is_empty() {
                    row.causes.insert("IncompleteIndex");
                }
                // The registry claims `b.TS`, but deep analysis never reads it, so a
                // sink in it can have no finding.
                if index.grammar == universal::Grammar::Typescript
                    && !super::super::EXTENSIONS.contains(&legacy::extension(&path.to_bytes()))
                {
                    row.causes.insert("StrictSourceUnavailable");
                }
                let definitions = index
                    .definitions
                    .iter()
                    .map(|d| (d.span.start, d.span.end))
                    .collect::<BTreeSet<_>>();
                // Different parsers may include different wrappers in a definition.
                // Avoid counting either wrapper twice when boundaries disagree.
                row.functions = row.functions.max(definitions.len() as u64);
                if let Some(d) = &deep
                    && d.functions != definitions
                {
                    row.causes.insert("DefinitionSpanGap");
                }
                let bytes = entry
                    .source()
                    .ok_or_else(|| Error::InvalidRoute(path.clone()))?
                    .bytes();
                for call in index.calls {
                    let span = (call.span.start, call.span.end);
                    let key = deep.as_mut().and_then(|d| d.calls.remove(&span));
                    let Some(name) = call.name.as_ref() else {
                        row.dynamic_calls += 1;
                        row.causes.insert("DynamicCall");
                        continue;
                    };
                    let Some(hit) = policy.and_then(|p| p.observe(index.grammar, &call)) else {
                        if key.as_ref().is_none_or(|k| k.kind() == SiteKind::Call) {
                            row.unmatched_calls += 1;
                        }
                        continue;
                    };
                    let offset = call.location.offset;
                    if !call.span.contains(&offset)
                        || span.1 > bytes.len()
                        || offset + name.len() > span.1
                        || bytes.get(offset..offset + name.len()) != Some(name.as_bytes())
                    {
                        row.causes.insert("CalleeSpanGap");
                        continue;
                    }
                    if deep.is_some() && key.is_none() {
                        row.causes.insert("CallSpanGap");
                    }
                    let observation = Observation {
                        language: index.grammar.id(),
                        owner: call.key.function().clone(),
                        site: call.key,
                        at: at(&repo, &call.location)?,
                        callee: name.clone(),
                        start: span.0 as u64,
                        end: span.1 as u64,
                        legacy_site: key,
                    };
                    match hit {
                        SyntaxObservation::Sink(_) => {
                            sites.insert(span, true);
                            self.sinks.push(SyntaxSink(observation));
                        }
                        SyntaxObservation::Guard(_) => self.guards.push(observation),
                    }
                }
                // Suppressed sites are observations only. Never join a deep call or
                // report a guard for syntax the parser could not establish.
                for suppressed in index.suppressed_calls {
                    let call = suppressed.call;
                    if !matches!(
                        policy.and_then(|p| p.observe(index.grammar, &call)),
                        Some(SyntaxObservation::Sink(_))
                    ) {
                        continue;
                    }
                    let Some(callee) = call.name else { continue };
                    let location = at(&repo, &call.location)?;
                    let cause = suppressed.cause.as_str();
                    row.causes.insert(cause);
                    row.diagnostics.push(Diagnostic {
                        cause,
                        at: location.clone(),
                    });
                    sites.insert((call.span.start, call.span.end), true);
                    self.sinks.push(SyntaxSink(Observation {
                        language: index.grammar.id(),
                        owner: call.key.function().clone(),
                        site: call.key,
                        at: location,
                        callee,
                        start: call.span.start as u64,
                        end: call.span.end as u64,
                        legacy_site: None,
                    }));
                }
                if deep.is_some_and(|d| !d.calls.is_empty()) {
                    row.causes.insert("CallSpanGap");
                }
                if !row.causes.is_empty() {
                    row.status = "partial";
                }
                row.enumeration_complete =
                    policy.is_some() && index.complete && row.causes.is_empty();
            }
        }
        row.sink_sites = sites.len() as u64;
        row.unanalyzed_sink_sites = sites.values().filter(|&&unknown| unknown).count() as u64;
        Ok(row)
    }
}
