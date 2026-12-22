//! Merge parser views by path and half-open call range, never by name.
use super::*;
use crate::{
    perm::transfer::{CallClass, CallModel},
    policy::SyntaxObservation,
};
use std::{collections::BTreeSet, num::NonZeroU32};
use veryn_core::{
    evidence::Location,
    id::{SiteKey, SiteKind},
    ir::Callee,
    report::{PolicyCallee, Report, project::*},
    snapshot::{CapturedPath, Route},
    task::TaskState,
};
use veryn_lang::{symbols::Call, ts::lower::Lowered, universal::Grammar};

type Span = (usize, usize);
#[derive(Default)]
pub(super) struct Deep {
    calls: BTreeMap<Span, SiteKey>,
    functions: BTreeSet<Span>,
    gaps: BTreeSet<&'static str>,
    /// The calls that have a resolved target. Any other call may be a sink.
    targets: BTreeMap<SiteKey, Target>,
    /// The last name of each call that has one.
    names: BTreeMap<SiteKey, String>,
    places: BTreeMap<SiteKey, universal::Location>,
}

/// The resolved target of a call.
enum Target {
    /// A function of the file, or a method of a built-in container.
    Local,
    /// `proven` is false if the file may have replaced the member that is called.
    Import { callee: Callee, proven: bool },
}

/// A constructor has no target: `new db.query(..)` runs `db.query`.
fn target(call: &Call) -> Option<Target> {
    if call.construction {
        return None;
    }
    if call.builtin_receiver {
        return Some(Target::Local);
    }
    let proven = !call.unproven_target;
    match call.resolved.as_ref().or(call.optional_import.as_ref())? {
        Callee::Local(_) => proven.then_some(Target::Local),
        callee @ Callee::Import { .. } => Some(Target::Import {
            callee: callee.clone(),
            proven,
        }),
        Callee::Opaque { .. } | Callee::Dynamic(_) => None,
    }
}

/// An imported callee as a module and the names that follow it.
struct Path<'a> {
    module: &'a str,
    names: Vec<&'a str>,
    python: bool,
}

impl<'a> Path<'a> {
    fn new(grammar: Grammar, callee: &'a Callee) -> Option<Self> {
        let Callee::Import {
            specifier,
            imported_name,
            member_path,
        } = callee
        else {
            return None;
        };
        let mut names = vec![imported_name.as_str()];
        names.extend(member_path.iter().map(|f| f.as_str()));
        Some(Self {
            module: specifier,
            names,
            python: grammar == Grammar::Python,
        })
    }

    /// Every reading as a module and an export path. Modules are compared as text,
    /// exactly as for a matched entry. On Python `from a import b` may import the
    /// module `a.b`, so there the names can belong to the module.
    fn readings(&self) -> impl Iterator<Item = (String, &[&'a str])> {
        let last = if self.python { self.names.len() } else { 1 };
        (0..last).map(move |n| {
            let mut module = self.module.to_owned();
            for name in &self.names[..n] {
                module.push('.');
                module.push_str(name);
            }
            (module, &self.names[n..])
        })
    }

    /// Clause a: the export that the entry names, by a longer path (`db.pool.query`).
    fn own_export(&self, entry: &PolicyCallee) -> bool {
        self.readings()
            .any(|(m, names)| m == entry.import && names[0] == entry.name)
    }

    /// Clause b: another export of the module of the entry (`pool.query`).
    fn other_export(&self, entry: &PolicyCallee) -> bool {
        self.readings()
            .any(|(m, names)| m == entry.import && names[0] != entry.name)
    }

    /// Clause c: a path on another module that no policy can name (`app.db.query`),
    /// because an entry has at most one method. On Python the first name can be a
    /// submodule that a policy could name, and the call is listed all the same.
    fn unnameable(&self, entry: &PolicyCallee) -> bool {
        self.names.len() > 2 && self.readings().all(|(m, _)| m != entry.import)
    }

    /// Clause d: the export and method of the entry under another module string, such
    /// as `../db.js` for `../db`.
    fn same_name(&self, entry: &PolicyCallee) -> bool {
        let own = [Some(entry.name.as_str()), entry.method.as_deref()];
        self.readings().any(|(m, names)| {
            m != entry.import && names.iter().copied().eq(own.into_iter().flatten())
        })
    }
}

/// The policy and its rules by callee, for calls that the engine matched to no sink.
pub(super) struct Rules<'a> {
    policy: &'a ProjectPolicy,
    model: CallModel<'a>,
}

impl<'a> Rules<'a> {
    pub(super) fn new(policy: &'a ProjectPolicy) -> Self {
        Self {
            policy,
            model: CallModel::new(policy.legacy()),
        }
    }

    /// The `[[sink]]` tables that a call may belong to although the engine matched it
    /// to none. `name` is the last name in the source. A proven target clears the call
    /// if the policy gives it another role, or if it is an import that a policy could
    /// name and that is not the export of the entry.
    fn possible(&self, grammar: Grammar, name: &str, target: Option<&Target>) -> Vec<String> {
        let import = match target {
            Some(Target::Local) => return Vec::new(),
            Some(Target::Import { callee, proven }) => {
                if *proven
                    && matches!(
                        self.model.classify(callee),
                        CallClass::Guard(_) | CallClass::Loader(_) | CallClass::NonGuard(_)
                    )
                {
                    return Vec::new();
                }
                Path::new(grammar, callee).map(|path| (path, *proven))
            }
            None => None,
        };
        self.policy
            .entries()
            .iter()
            .filter(|e| e.is_sink())
            .filter(|e| {
                let Some(entry) = e.export_for(grammar) else {
                    return false;
                };
                let last = entry.method.as_deref().unwrap_or(&entry.name);
                let Some((path, proven)) = &import else {
                    return last == name;
                };
                if path.names.last() != Some(&last) {
                    // `import query from "../db"`: only the name in the source is that
                    // of the entry.
                    return last == name
                        && (!proven || path.own_export(entry) || path.other_export(entry));
                }
                !proven
                    || path.own_export(entry)
                    || path.other_export(entry)
                    || path.unnameable(entry)
                    || path.same_name(entry)
            })
            .map(|e| format!("{}[{}] {}", e.kind(), e.index(), e.callee()))
            .collect()
    }
}

#[derive(Default)]
pub(super) struct Inventory {
    pub(super) deep: BTreeMap<RepoPath, Deep>,
    pub(super) failed: BTreeMap<RepoPath, &'static str>,
    resolved: BTreeSet<SiteKey>,
    pub(super) coverage: ProjectCoverage,
    pub(super) sinks: Vec<SyntaxSink>,
    pub(super) guards: Vec<Observation>,
    /// The name of every named call in the analyzed files, for imported guards.
    pub(super) call_names: BTreeSet<String>,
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
        for call in &lowered.symbols.calls {
            if let Some(target) = target(call) {
                deep.targets.insert(call.site.clone(), target);
            }
            if let Some(name) = &call.name {
                deep.names.insert(call.site.clone(), name.clone());
            }
        }
        let module = lowered.symbols.functions.first().map(|f| &f.key);
        for (owner, map) in &lowered.locations {
            if Some(owner) != module
                && let Some(loc) = map.definition
            {
                deep.functions
                    .insert((loc.start as usize, loc.end as usize));
            }
            for (site, loc) in &map.sites {
                deep.places.insert(
                    site.clone(),
                    universal::Location {
                        offset: loc.start as usize,
                        line: loc.line as usize,
                        column: loc.column as usize,
                    },
                );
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

    /// Possible sinks of the shared route. A call that may be a SQL sink has an Unknown
    /// obligation there if its target is not known. An imported explicit sink has no
    /// obligation in these languages, so each call without a finding is compared here.
    pub(super) fn list_shared(
        &mut self,
        policy: &ProjectPolicy,
        shared: &BTreeMap<RepoPath, SharedFile>,
    ) {
        let rules = Rules::new(policy);
        for (path, file) in shared {
            let Some(grammar) = REGISTRY.iter().find(|g| g.id() == file.grammar) else {
                continue;
            };
            let before = self.coverage.possible_sinks.len();
            for call in file.report.iter().flat_map(|r| &r.coverage.open_calls) {
                // A sink that a language entry observed is reported as Unknown already.
                if file.unmatched.iter().any(|u| u.observation.at == call.at) {
                    continue;
                }
                // A write to a member of an import is a gap in these languages, and the
                // call then has no target.
                let target = call.target.clone().map(|callee| Target::Import {
                    callee,
                    proven: true,
                });
                let entries = rules.possible(*grammar, &call.name, target.as_ref());
                if !entries.is_empty() {
                    self.coverage.possible_sinks.push(PossibleSink {
                        at: call.at.clone(),
                        callee: call.name.clone(),
                        entries,
                    });
                }
            }
            if self.coverage.possible_sinks.len() == before {
                continue;
            }
            for row in &mut self.coverage.files {
                if row.path.as_str() == path.as_str() {
                    row.enumeration_complete = false;
                }
            }
            for row in &mut self.coverage.languages {
                if row.language == file.grammar {
                    row.enumeration_complete = false;
                }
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
        let rules = policy.map(Rules::new);
        self.coverage.excluded_dirs = s.excluded_dirs().clone();
        for (path, entry) in s.entries() {
            if let Some(kind) = entry.non_source() {
                self.coverage
                    .non_source
                    .insert(path.clone(), kind.as_str().into());
                continue;
            }
            let outcome = outcomes.remove(path.as_str());
            let row = self.file(path, entry, policy, rules.as_ref(), outcome)?;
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
        rules: Option<&Rules<'_>>,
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
                let mut listed = false;
                for call in index.calls {
                    let span = (call.span.start, call.span.end);
                    let key = deep.as_mut().and_then(|d| d.calls.remove(&span));
                    let Some(name) = call.name.as_ref() else {
                        row.dynamic_calls += 1;
                        row.causes.insert("DynamicCall");
                        continue;
                    };
                    self.call_names.insert(name.clone());
                    let hit = policy.and_then(|p| p.observe(index.grammar, &call));
                    // The other deep languages are read in `list_shared`. A call without a
                    // site, such as a tagged template, has no known target.
                    if index.grammar == Grammar::Typescript
                        && !matches!(hit, Some(SyntaxObservation::Sink(_)))
                        && key.as_ref().is_none_or(|k| k.kind() != SiteKind::Sink)
                        && let Some(rules) = rules
                    {
                        let target = deep
                            .as_ref()
                            .zip(key.as_ref())
                            .and_then(|(d, k)| d.targets.get(k));
                        let entries = rules.possible(index.grammar, name, target);
                        if !entries.is_empty() {
                            listed = true;
                            self.coverage.possible_sinks.push(PossibleSink {
                                at: at(&repo, &call.location)?,
                                callee: name.clone(),
                                entries,
                            });
                        }
                    }
                    let Some(hit) = hit else {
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
                if let Some(d) = deep.filter(|d| !d.calls.is_empty()) {
                    row.causes.insert("CallSpanGap");
                    // The grammar reads `await x.query<T>(..)` as a call of `await x.query`,
                    // which has no name, and likewise after `!`, `void` and `typeof`. Such
                    // a call is compared by the name that the deep analysis has for it.
                    for site in d.calls.values() {
                        if site.kind() == SiteKind::Sink || index.grammar != Grammar::Typescript {
                            continue;
                        }
                        let (Some(rules), Some(name), Some(place)) =
                            (rules, d.names.get(site), d.places.get(site))
                        else {
                            continue;
                        };
                        let entries = rules.possible(index.grammar, name, d.targets.get(site));
                        if !entries.is_empty() {
                            listed = true;
                            self.coverage.possible_sinks.push(PossibleSink {
                                at: at(&repo, place)?,
                                callee: name.clone(),
                                entries,
                            });
                        }
                    }
                }
                if !row.causes.is_empty() {
                    row.status = "partial";
                }
                row.enumeration_complete =
                    policy.is_some() && index.complete && row.causes.is_empty() && !listed;
            }
        }
        row.sink_sites = sites.len() as u64;
        row.unanalyzed_sink_sites = sites.values().filter(|&&unknown| unknown).count() as u64;
        Ok(row)
    }
}
