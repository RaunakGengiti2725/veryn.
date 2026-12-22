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
use veryn_lang::{
    renames::{self, Import, Renames},
    symbols::Call,
    ts::lower::Lowered,
    universal::Grammar,
};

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

    /// [`Self::possible`] for a call of an import under a local name: it may be what the
    /// same call is under the exported name.
    fn renamed(&self, grammar: Grammar, import: &Import) -> Vec<String> {
        let callee = Callee::Import {
            specifier: import.module.as_str().into(),
            imported_name: import.name.as_str().into(),
            member_path: Vec::new(),
        };
        let target = Target::Import {
            callee,
            proven: true,
        };
        self.possible(grammar, &import.name, Some(&target))
    }

    /// Both together. An import only adds to a call without a known target.
    fn entries(
        &self,
        grammar: Grammar,
        name: &str,
        target: Option<&Target>,
        imports: &[Import],
    ) -> Vec<String> {
        let mut entries = self.possible(grammar, name, target);
        if target.is_none() {
            for import in imports {
                for entry in self.renamed(grammar, import) {
                    if !entries.contains(&entry) {
                        entries.push(entry);
                    }
                }
            }
        }
        entries
    }

    /// The sinks with a method, as in `db.query`, whose object the import names. The
    /// path of the import plays no part, as for a function of the same name.
    fn objects(&self, grammar: Grammar, import: &Import) -> Vec<String> {
        self.policy
            .entries()
            .iter()
            .filter(|e| e.is_sink())
            .filter(|e| {
                e.export_for(grammar)
                    .is_some_and(|c| c.method.is_some() && c.name == import.name)
            })
            .map(|e| format!("{}[{}] {}", e.kind(), e.index(), e.callee()))
            .collect()
    }

    /// The renamed imports of a file. A file that never writes the name of a sink
    /// renames none, so it is not parsed again.
    fn renames(&self, grammar: Grammar, bytes: &[u8]) -> Renames {
        let text = String::from_utf8_lossy(bytes);
        let written = self
            .policy
            .entries()
            .iter()
            .filter(|e| e.is_sink())
            .filter_map(|e| e.export_for(grammar))
            .any(|e| {
                [Some(e.name.as_str()), e.method.as_deref()]
                    .into_iter()
                    .flatten()
                    .any(|name| name == "default" || text.contains(name))
            });
        if written {
            renames::of(grammar, bytes)
        } else {
            Renames::default()
        }
    }
}

/// The name of a call without a receiver, as in `rm(..)` and `(rm)(..)`.
fn bare<'c>(call: &'c universal::Call, bytes: &[u8]) -> Option<&'c str> {
    let before = bytes.get(call.span.start..call.location.offset)?;
    let open = |b: &u8| *b == b'(' || b.is_ascii_whitespace();
    call.name.as_deref().filter(|_| before.iter().all(open))
}

/// Whether a call goes through the name, as in `db.query(..)` and `(db).pool.query(..)`.
fn through(call: &universal::Call, bytes: &[u8], name: &str) -> bool {
    let text = bytes.get(call.span.clone()).unwrap_or_default();
    let open = |b: &u8| *b == b'(' || b.is_ascii_whitespace();
    let start = text.iter().position(|b| !open(b)).unwrap_or(text.len());
    let part = |b: &u8| *b == b'_' || b.is_ascii_alphanumeric() || !b.is_ascii();
    text[start..]
        .strip_prefix(name.as_bytes())
        .is_some_and(|rest| !rest.first().is_some_and(part))
}

/// A Python import of a sink under a new name that the file calls itself. Its calls are
/// judged where they stand, and another file may import the new name from here.
struct Passed {
    path: CapturedPath,
    /// The last part of the name of the module, empty for the root package.
    module: String,
    name: String,
    at: Location,
    entries: Vec<String>,
}

/// The last part of the module name of a Python file: `c` for `a/c.py` and
/// `a/c/__init__.py`. With `up`, that of the package so many dots of a relative import
/// name.
fn module_name(path: &str, up: usize) -> &str {
    let path = path.rsplit_once('.').map_or(path, |(stem, _)| stem);
    let mut parts = path.rsplit('/');
    let last = parts.next().unwrap_or_default();
    match up {
        0 if last != "__init__" => last,
        _ => parts.nth(up.saturating_sub(1)).unwrap_or_default(),
    }
}

/// The imports that a call may name.
fn imports_of(call: &universal::Call, bytes: &[u8], renames: &Renames) -> Vec<Import> {
    let name = bare(call, bytes);
    let named = renames.imports.iter();
    let named = named.filter(|i| Some(i.local.as_str()) == name);
    named.cloned().collect()
}

#[derive(Default)]
pub(super) struct Inventory {
    pub(super) deep: BTreeMap<RepoPath, Deep>,
    pub(super) failed: BTreeMap<RepoPath, &'static str>,
    resolved: BTreeSet<SiteKey>,
    pub(super) coverage: ProjectCoverage,
    pub(super) sinks: Vec<SyntaxSink>,
    pub(super) guards: Vec<Observation>,
    /// The calls outside TypeScript that name an import under another name.
    renamed: BTreeMap<Location, Vec<Import>>,
    passed: Vec<Passed>,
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
                let imports = self.renamed.get(&call.at).map_or(&[][..], Vec::as_slice);
                let entries = rules.entries(*grammar, &call.name, target.as_ref(), imports);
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
            self.incomplete(path.as_str(), &file.grammar);
        }
    }

    fn incomplete(&mut self, path: &str, language: &str) {
        for row in &mut self.coverage.files {
            if row.path.as_str() == path {
                row.enumeration_complete = false;
            }
        }
        for row in &mut self.coverage.languages {
            if row.language == language {
                row.enumeration_complete = false;
            }
        }
    }

    /// Lists each import in `passed` whose new name another Python file imports from a
    /// module with the name of that file, or may read from that module. Paths are not
    /// resolved, so a second module of the same name counts too.
    fn list_passed(&mut self, s: &ProjectSnapshot) {
        let mut passed = std::mem::take(&mut self.passed);
        for (path, entry) in s.entries() {
            if passed.is_empty() {
                break;
            }
            let python = Grammar::Python.id();
            if !matches!(entry.route(), Some(Route::Grammar(id)) if id.to_string() == python) {
                continue;
            }
            let Some(source) = entry.source() else {
                continue;
            };
            let text = String::from_utf8_lossy(source.bytes());
            if !text.contains('*') && !passed.iter().any(|p| text.contains(&p.name)) {
                continue;
            }
            let imports = renames::python_imports(source.bytes());
            let last = |module: &str| {
                module
                    .rsplit('.')
                    .next()
                    .unwrap_or_default()
                    .trim()
                    .to_owned()
            };
            let (found, rest) = passed.into_iter().partition(|p| {
                let takes_name = imports.names.iter().any(|i| {
                    let module = match last(&i.module) {
                        name if name.is_empty() => {
                            module_name(path.as_str(), i.module.matches('.').count()).to_owned()
                        }
                        name => name,
                    };
                    module == p.module && i.name.as_ref().is_none_or(|n| *n == p.name)
                });
                // `c.erase(..)`: which value the name is read from is not followed.
                let takes_module = text.contains(&p.name)
                    && (imports
                        .names
                        .iter()
                        .any(|i| i.name.as_ref() == Some(&p.module))
                        || imports.modules.iter().any(|m| last(m) == p.module));
                p.path != *path && (takes_name || takes_module)
            });
            passed = rest;
            for p in found {
                let p: Passed = p;
                self.incomplete(p.path.as_str(), python);
                self.coverage.possible_sinks.push(PossibleSink {
                    at: p.at,
                    callee: p.name,
                    entries: p.entries,
                });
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
        self.list_passed(s);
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
                let mut renames = rules.map_or_else(Renames::default, |rules| {
                    rules.renames(index.grammar, bytes)
                });
                // Python exports an import by importing it.
                let python = index.grammar == Grammar::Python;
                if python {
                    renames.exports = renames.imports.clone();
                }
                for export in &renames.exports {
                    let Some(rules) = rules else { break };
                    let mut entries = rules.renamed(index.grammar, export);
                    let mut objects = rules.objects(index.grammar, export);
                    // If the file calls it, the call says enough about this file.
                    let mut called = Vec::new();
                    let name = export.local.as_str();
                    if python && index.calls.iter().any(|c| bare(c, bytes) == Some(name)) {
                        called.append(&mut entries);
                    }
                    if python && index.calls.iter().any(|c| through(c, bytes, name)) {
                        called.append(&mut objects);
                    }
                    objects.retain(|o| !entries.contains(o));
                    entries.append(&mut objects);
                    if entries.is_empty() && !called.is_empty() {
                        self.passed.push(Passed {
                            path: path.clone(),
                            module: module_name(path.as_str(), 0).to_owned(),
                            name: export.local.clone(),
                            at: at(&repo, &export.at)?,
                            entries: called,
                        });
                    }
                    if !entries.is_empty() {
                        listed = true;
                        self.coverage.possible_sinks.push(PossibleSink {
                            at: at(&repo, &export.at)?,
                            callee: export.local.clone(),
                            entries,
                        });
                    }
                }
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
                    let imports = imports_of(&call, bytes, &renames);
                    if index.grammar != Grammar::Typescript && !imports.is_empty() {
                        self.renamed
                            .insert(at(&repo, &call.location)?, imports.clone());
                    }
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
                        let entries = rules.entries(index.grammar, name, target, &imports);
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
                        let imports: Vec<_> = renames
                            .imports
                            .iter()
                            .filter(|i| i.local == *name)
                            .cloned()
                            .collect();
                        let target = d.targets.get(site);
                        let entries = rules.entries(index.grammar, name, target, &imports);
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
