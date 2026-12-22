//! `veryn init`: drafts an UNCONFIRMED starter policy from call names.
//!
//! The draft is a proposal, never proof. Every proposal line is a TOML comment, the only
//! active line is `schema_version = 0`, and the file is `policy.draft.toml`, which
//! `veryn analyze` never reads. init never opens `policy.toml`.

use std::{
    collections::{BTreeMap, BTreeSet},
    ffi::OsString,
    fmt::Write as _,
    fs::{self, OpenOptions},
    io::{self, Write as _},
    path::{Path, PathBuf},
    process::ExitCode,
    sync::Arc,
    thread,
};
use veryn_core::{
    id::{RepoPath, SemanticKey, SiteKind},
    ir::{
        AllocKind, Callee, ConstValue, FunctionIr, Instr, LocalId, Operand, Terminator,
        UnsupportedReason,
    },
    snapshot::{FileEntry, Language, PolicySource, Snapshot},
};
use veryn_lang::{
    frontend::UastFrontend,
    resolve::graph::ExportGraph,
    symbols::{Call, ImportEligibility, Symbols},
    ts::{
        TypeScript,
        lower::{self, Lowered},
    },
};
use veryn_store::capture::{self, ProjectOptions};
use veryn_verify::cold;

mod from;

pub const USAGE: &str =
    "usage: veryn init <dir> [--print] [--force] [--from <coderabbit|greptile> <config>]";

const DRAFT: &str = "policy.draft.toml";

/// How many named re-exports are followed from a call to a definition.
const EXPORT_HOPS: usize = 8;

/// Checked first: a name that matches a guard word is never a sink.
const GUARD_WORDS: [&str; 13] = [
    "require",
    "ensure",
    "assert",
    "check",
    "authorize",
    "authorise",
    "verify",
    "can",
    "has",
    "must",
    "guard",
    "permit",
    "allow",
];

const SINK_WORDS: [&str; 14] = [
    "query", "execute", "exec", "raw", "run", "insert", "update", "delete", "destroy", "remove",
    "save", "create", "upsert", "write",
];

const HEADER: &str = "\
# veryn. starter policy draft. Every proposal below is UNCONFIRMED.
#
# veryn init chose these entries from call names. It never chooses the kind of a
# guard: a guard keeps kind = \"EDIT\", and analyze refuses a policy.toml in which an
# uncommented guard still says kind = \"EDIT\".
# This is not proof, and veryn analyze never reads this file: analyze reads only
# policy.toml.
# To use a proposal, check it against your code, uncomment it, replace every
# EDIT value, and save the result as policy.toml.

schema_version = 0
";

struct Args {
    dir: PathBuf,
    print: bool,
    force: bool,
    from: Option<(from::Bot, PathBuf)>,
}

fn parse(args: &[OsString]) -> Option<Args> {
    let (mut dir, mut print, mut force, mut from) = (None, false, false, None);
    let mut i = 0;
    while i < args.len() {
        let arg = &args[i];
        if arg == "--print" && !print {
            print = true;
            i += 1;
        } else if arg == "--force" && !force {
            force = true;
            i += 1;
        } else if arg == "--from" && from.is_none() {
            let bot_arg = args.get(i + 1)?.to_str()?;
            let bot = from::Bot::parse(bot_arg)?;
            let cfg_arg = args.get(i + 2)?;
            if cfg_arg.as_encoded_bytes().starts_with(b"-") {
                return None;
            }
            from = Some((bot, PathBuf::from(cfg_arg)));
            i += 3;
        } else if !arg.as_encoded_bytes().starts_with(b"-") && dir.is_none() {
            dir = Some(PathBuf::from(arg));
            i += 1;
        } else {
            return None;
        }
    }
    Some(Args {
        dir: dir?,
        print,
        force,
        from,
    })
}

pub fn main(args: &[OsString]) -> ExitCode {
    let Some(args) = parse(args) else {
        eprintln!("{USAGE}");
        return ExitCode::from(64);
    };
    match run(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            crate::summary::print_error(error);
            ExitCode::FAILURE
        }
    }
}

fn run(args: &Args) -> Result<(), Box<dyn std::error::Error>> {
    let migration = match &args.from {
        Some((bot, path)) => Some(from::load(*bot, path)?),
        None => None,
    };
    let draft = Draft::of_project(&args.dir)?;
    let mut text = draft.render();
    if let Some(m) = &migration {
        text.push_str(&m.render_block());
    }
    if args.print {
        let mut stdout = io::stdout().lock();
        stdout.write_all(text.as_bytes())?;
        return Ok(stdout.flush()?);
    }
    write_draft(&args.dir.join(DRAFT), text.as_bytes(), args.force)?;
    let mut stdout = io::stdout().lock();
    stdout.write_all(draft.summary().as_bytes())?;
    if let Some(m) = &migration {
        stdout.write_all(m.summary_line().as_bytes())?;
    }
    Ok(stdout.flush()?)
}

/// Never follows a symlink and never replaces anything but a regular file.
fn write_draft(path: &Path, bytes: &[u8], force: bool) -> Result<(), String> {
    match fs::symlink_metadata(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            let mut file = OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(path)
                .map_err(|e| format!("cannot create {DRAFT}: {e}"))?;
            file.write_all(bytes)
                .and_then(|()| file.flush())
                .map_err(|e| format!("cannot write {DRAFT}: {e}"))
        }
        Err(e) => Err(format!("cannot inspect {DRAFT}: {e}")),
        Ok(meta) if !meta.file_type().is_file() => {
            Err(format!("{DRAFT} is not a regular file; not replacing it"))
        }
        Ok(_) if !force => Err(format!(
            "{DRAFT} already exists; pass --force to replace it"
        )),
        Ok(_) => replace_draft(path, bytes),
    }
}

/// `--force` never writes through the existing draft. The bytes go to a new sibling
/// temporary file (created with `create_new`, so nothing already there is opened), which
/// is then renamed onto the draft. A rename replaces the directory entry and does not
/// follow a symlink at the destination, so a symlink swapped in after the check in
/// [`write_draft`] is replaced, not followed, and other links to the old file keep the
/// old bytes. On any failure after the temporary file exists, it is removed.
fn replace_draft(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let temp = path.with_file_name(format!(".{DRAFT}.{}.tmp", std::process::id()));
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temp)
        .map_err(|e| format!("cannot create a temporary file for {DRAFT}: {e}"))?;
    let written = file.write_all(bytes).and_then(|()| file.flush());
    drop(file);
    written.and_then(|()| fs::rename(&temp, path)).map_err(|e| {
        let _ = fs::remove_file(&temp);
        format!("cannot replace {DRAFT}: {e}")
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Role {
    Guard,
    Sink,
}

/// `(specifier, imported_name, method)`; `None` sorts before any method.
type CalleeId = (String, String, Option<String>);

/// What a function gives back. A later variant says less about it.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Answer {
    /// No path returns a value.
    Nothing,
    /// Every returned value is a primitive, never an object.
    Boolean,
    /// Anything else, also a body that is not completely understood.
    Other,
}

/// What init sees in the definition of a called guard. It only feeds the comment of the
/// proposal: init never chooses a `kind`.
#[derive(Clone, Copy)]
struct Definition {
    is_async: bool,
    answer: Answer,
    /// A `throw` that leaves the function. One that a `catch` of the same function takes
    /// is a jump, and one in an inner function, such as a timer or a `then` callback, is in
    /// another function.
    throws: bool,
}

/// The functions of one file. Methods and generators are left out.
fn definitions(file: &Lowered) -> impl Iterator<Item = (SemanticKey, Definition)> + '_ {
    file.module.functions().iter().filter_map(|function| {
        let is_async = *file.declared_async.get(function.key())?;
        let definition = Definition {
            is_async,
            answer: answer(function),
            throws: function
                .blocks()
                .iter()
                .any(|block| matches!(block.terminator(), Terminator::Throw(_))),
        };
        Some((function.key().clone(), definition))
    })
}

fn answer(function: &FunctionIr) -> Answer {
    let ends = function.blocks().iter().map(|block| block.terminator());
    ends.map(|end| match end {
        Terminator::Return(Some(value)) if is_boolean(function, value) => Answer::Boolean,
        Terminator::Return(Some(_)) | Terminator::Unknown(_) => Answer::Other,
        _ => Answer::Nothing,
    })
    .max()
    .unwrap_or(Answer::Other)
}

/// Whether `value` is a primitive, never an object, on every path: a boolean constant, a
/// negation, or the result of an operator, which may also be arithmetic, `typeof` or `void`. A parameter, a call, a field and a local that a
/// closure can change are not.
fn is_boolean(function: &FunctionIr, value: &Operand) -> bool {
    let instrs = || function.blocks().iter().flat_map(|block| block.instrs());
    let captured = |local: &LocalId| {
        instrs().any(|instr| {
            matches!(instr, Instr::Alloc { kind: AllocKind::Closure { captures, .. }, .. }
                if captures.contains(local))
        })
    };
    let mut open = vec![value];
    let mut seen = BTreeSet::new();
    while let Some(value) = open.pop() {
        let local = match value {
            // An unset variable is undefined. It is false in a condition, never a promise.
            Operand::Const(ConstValue::Bool(_) | ConstValue::Undefined) => continue,
            Operand::Local(local) => local,
            _ => return false,
        };
        if !seen.insert(*local) {
            continue;
        }
        let mut sources = instrs().filter(|i| i.dst() == Some(*local)).peekable();
        if sources.peek().is_none() || function.params().contains(local) || captured(local) {
            return false;
        }
        for source in sources {
            match source {
                Instr::Assign { src, .. } => open.push(src),
                Instr::IsNullish { .. } => {}
                // `+` and templates have operands here, and they can give text.
                Instr::Unsupported {
                    reason: UnsupportedReason::Operator,
                    operands,
                    ..
                } if operands.is_empty() => {}
                _ => return false,
            }
        }
    }
    true
}

/// The definition behind each call of one file, in the order of `symbols.calls`.
fn called_definitions(
    path: &RepoPath,
    symbols: &Symbols,
    graph: &ExportGraph<'_>,
    known: &BTreeMap<SemanticKey, Definition>,
) -> Vec<Option<Definition>> {
    let found = graph.resolve_calls(path, EXPORT_HOPS).unwrap_or_default();
    let one = |(i, call): (usize, &Call)| {
        let found = found.get(i).filter(|found| found.call == *call)?;
        // The lookup is for the import. A method of it is another function.
        let Some(Callee::Import { member_path, .. }) = &call.resolved else {
            return None;
        };
        if !member_path.is_empty() {
            return None;
        }
        known
            .get(found.lookup.as_ref()?.target.as_ref().ok()?)
            .copied()
    };
    symbols.calls.iter().enumerate().map(one).collect()
}

struct Proposal {
    word: &'static str,
    matched: String,
    sites: u64,
    /// Smallest `(path, line, column)`, one-based.
    first: (String, u64, u64),
    /// Calls without a known definition.
    missing: u64,
    /// At least one definition is async.
    is_async: bool,
    /// At least one definition is not async.
    is_sync: bool,
    /// At least one definition throws in its own body.
    throws: bool,
    /// At least one definition has no throw in its own body.
    unthrown: bool,
    /// What the definitions give back.
    answers: BTreeSet<Answer>,
}

impl Proposal {
    /// The facts init saw about the definitions of a guard, as comment lines. They are not
    /// a recommendation: a person chooses the `kind`.
    fn facts(&self) -> String {
        let found = self.sites - self.missing;
        let mut seen = Vec::new();
        for (holds, fact) in [
            (self.is_async, "async"),
            (self.is_sync, "not async"),
            (self.throws, "a throw in its own body"),
            (self.unthrown, "no throw in its own body"),
            (self.answers.contains(&Answer::Nothing), "returns no value"),
            (
                self.answers.contains(&Answer::Boolean),
                "returns only primitive values, such as a comparison, arithmetic, typeof or undefined",
            ),
            (
                self.answers.contains(&Answer::Other),
                "returns another value, or init cannot read all of it",
            ),
        ] {
            if holds {
                seen.push(fact);
            }
        }
        let mut out = String::new();
        if self.missing > 0 {
            let _ = writeln!(
                out,
                "# Seen: no definition found for {} of {} {}, for example a package, a method or code init cannot read.",
                self.missing,
                self.sites,
                plural(self.sites, "call")
            );
        }
        if found > 0 {
            let _ = writeln!(out, "# Seen in the definitions found: {}.", seen.join(", "));
        }
        // Only when init found the definition of every call and each one is async: a call
        // without a definition may reach a function that is not async.
        if found > 0 && self.missing == 0 && self.is_async && !self.is_sync {
            out.push_str(
                "# Its definition is async, so only async_throws or async_returns_bool can fit.\n",
            );
        }
        out
    }
}

#[derive(Default)]
struct Draft {
    /// `(file, export)`.
    entrypoints: BTreeSet<(String, String)>,
    guards: BTreeMap<CalleeId, Proposal>,
    sinks: BTreeMap<CalleeId, Proposal>,
    /// Language label to file count, for files no TypeScript proposal can come from.
    not_scanned: BTreeMap<String, u64>,
    could_not_scan: BTreeMap<String, String>,
    default_exports: u64,
}

/// A name matches `word` when it equals it, or continues with an ASCII uppercase
/// letter, `_` or an ASCII digit. Case-sensitive.
fn matches_word(name: &str, word: &str) -> bool {
    name.strip_prefix(word).is_some_and(|rest| {
        rest.bytes()
            .next()
            .is_none_or(|b| b.is_ascii_uppercase() || b == b'_' || b.is_ascii_digit())
    })
}

fn classify(name: &str) -> Option<(Role, &'static str)> {
    if let Some(word) = GUARD_WORDS.iter().find(|w| matches_word(name, w)) {
        return Some((Role::Guard, word));
    }
    SINK_WORDS
        .iter()
        .find(|w| matches_word(name, w))
        .map(|word| (Role::Sink, *word))
}

/// The callee and matched name of a call that may carry a proposal. Only a statically
/// resolved import with a runtime origin, not through spread arguments, at most one
/// member deep, and not a construction. `optional_import` is discovery only and is
/// never read.
fn candidate(call: &Call) -> Option<(CalleeId, String)> {
    if call.construction
        || !call.import_eligibility.has_runtime_origin()
        || call.import_eligibility == ImportEligibility::Spread
    {
        return None;
    }
    let Some(Callee::Import {
        specifier,
        imported_name,
        member_path,
    }) = &call.resolved
    else {
        return None;
    };
    let method = match member_path.as_slice() {
        [] => None,
        [field] => Some(field.as_str().to_owned()),
        _ => return None,
    };
    let matched = method.clone().unwrap_or_else(|| imported_name.clone());
    Some(((specifier.clone(), imported_name.clone(), method), matched))
}

/// One-based line and UTF-8 byte column of `offset`.
fn location(source: &[u8], offset: u32) -> (u64, u64) {
    let before = &source[..(offset as usize).min(source.len())];
    let line = before.iter().filter(|&&b| b == b'\n').count() as u64 + 1;
    let line_start = before
        .iter()
        .rposition(|&b| b == b'\n')
        .map_or(0, |i| i + 1);
    (line, (before.len() - line_start) as u64 + 1)
}

impl Draft {
    fn of_project(root: &Path) -> Result<Self, Box<dyn std::error::Error>> {
        let snapshot = capture::project(
            root,
            &RepoPath::new("policy.toml")?,
            &ProjectOptions::new(Arc::new(cold::classify_project_path)),
        )
        .map_err(|e| crate::capture_error(e, root, Path::new("policy.toml")))?;
        let mut scanned = Vec::new();
        for (path, file) in snapshot.files() {
            if let Ok(repo) = RepoPath::new(path.as_str())
                && TypeScript.handles(&repo)
            {
                scanned.push((repo, Arc::clone(file.bytes())));
            }
        }
        let inputs: Vec<(&RepoPath, &[u8])> =
            scanned.iter().map(|(p, b)| (p, b.as_ref())).collect();
        let outcomes = TypeScript.analyze(&inputs);
        // Only the facts of a guard use these. A file that cannot be lowered, or
        // a definition that is not found, leaves the proposals themselves as they are.
        let lowered = lower::batch(&inputs, |_| SiteKind::Call);
        let known: BTreeMap<SemanticKey, Definition> =
            lowered.iter().flatten().flat_map(definitions).collect();
        let sources = Snapshot::new(
            scanned
                .iter()
                .filter_map(|(path, bytes)| {
                    let text = std::str::from_utf8(bytes).ok()?;
                    Some((path.clone(), FileEntry::new(text, Language::TypeScript)))
                })
                .collect(),
            BTreeMap::new(),
            BTreeSet::new(),
            PolicySource::new(RepoPath::new("policy.toml")?, ""),
        );
        let graph = ExportGraph::new(&sources);
        let mut draft = Draft::default();
        for ((path, bytes), outcome) in scanned.iter().zip(outcomes) {
            match outcome {
                Ok(symbols) => {
                    let called = called_definitions(path, &symbols, &graph, &known);
                    draft.add_file(path.as_str(), bytes, &symbols, &called);
                }
                Err(cause) => {
                    draft
                        .could_not_scan
                        .insert(path.as_str().to_owned(), format!("{cause:?}"));
                }
            }
        }

        let threads = thread::available_parallelism()?.get();
        let report = cold::Driver::new(threads)?
            .analyze_project(&snapshot, None)
            .map_err(|e| crate::analysis_error(e, Path::new("policy.toml")))?;
        // A row whose route is unknown (an unrecognized suffix such as `.json`, or no
        // extension) has a placeholder label, not a language. Non-source files such as
        // Markdown never get a row.
        for row in &report.coverage().files {
            let handled = RepoPath::new(row.path.as_str()).is_ok_and(|p| TypeScript.handles(&p));
            if !handled && !row.causes.contains("unknown_language") {
                *draft.not_scanned.entry(row.language.clone()).or_default() += 1;
            }
        }
        Ok(draft)
    }

    fn add_file(
        &mut self,
        path: &str,
        source: &[u8],
        symbols: &Symbols,
        called: &[Option<Definition>],
    ) {
        let mut sink_functions: BTreeSet<&SemanticKey> = BTreeSet::new();
        for (call, definition) in symbols.calls.iter().zip(called) {
            let Some((id, matched)) = candidate(call) else {
                continue;
            };
            let Some((role, word)) = classify(&matched) else {
                continue;
            };
            let (line, column) = location(source, call.start);
            let site = (path.to_owned(), line, column);
            let table = match role {
                Role::Guard => &mut self.guards,
                Role::Sink => {
                    sink_functions.insert(call.site.function());
                    &mut self.sinks
                }
            };
            let entry = table.entry(id).or_insert_with(|| Proposal {
                word,
                matched,
                sites: 0,
                first: site.clone(),
                missing: 0,
                is_async: false,
                is_sync: false,
                throws: false,
                unthrown: false,
                answers: BTreeSet::new(),
            });
            entry.sites += 1;
            match definition {
                Some(found) => {
                    entry.is_async |= found.is_async;
                    entry.is_sync |= !found.is_async;
                    entry.throws |= found.throws;
                    entry.unthrown |= !found.throws;
                    entry.answers.insert(found.answer);
                }
                None => entry.missing += 1,
            }
            if site < entry.first {
                entry.first = site;
            }
        }
        for (export, key) in &symbols.exports {
            if !sink_functions.contains(key) {
                continue;
            }
            if export == "default" {
                self.default_exports += 1;
            } else {
                self.entrypoints.insert((path.to_owned(), export.clone()));
            }
        }
    }

    fn count(&self) -> usize {
        self.entrypoints.len() + self.guards.len() + self.sinks.len()
    }

    fn render(&self) -> String {
        let mut blocks = Vec::new();
        for (file, export) in &self.entrypoints {
            blocks.push(format!(
                "# Proposed entrypoint (UNCONFIRMED): exported function that calls a proposed sink.\n\
                 # [[entrypoint]]\n\
                 # match = {{ file = {}, export = {} }}\n\
                 # principal = \"param:0\"  # EDIT: the parameter that holds the acting user\n",
                quote(file),
                quote(export),
            ));
        }
        for (id, p) in &self.guards {
            let rest = p.matched[p.word.len()..].trim_start_matches('_');
            let predicate = match rest.bytes().next() {
                None => upper_first(&p.matched),
                Some(b) if b.is_ascii_digit() => upper_first(&p.matched),
                Some(_) => upper_first(rest),
            };
            let facts = p.facts();
            blocks.push(format!(
                "# Proposed guard (UNCONFIRMED): {}\n\
                 # [[guard]]\n\
                 # callee = {}\n\
                 # kind = \"EDIT\"  # EDIT: throws, async_throws, returns_bool, async_returns_bool or returns_checked. init does not choose it.\n\
                 {facts}\
                 # establishes = {{ pred = {}, args = [\"arg:0\"] }}  # EDIT: predicate and argument roles\n",
                reason(p),
                callee(id),
                quote(&predicate),
            ));
        }
        for (id, p) in &self.sinks {
            blocks.push(format!(
                "# Proposed sink (UNCONFIRMED): {}\n\
                 # [[sink]]\n\
                 # callee = {}\n\
                 # EDIT: add either the SQL form (sql_arg, params_arg, dialect, [sink.tables.<table>]) or an explicit action and resource. See docs/init.md.\n",
                reason(p),
                callee(id),
            ));
        }
        let mut footer = String::new();
        if !self.not_scanned.is_empty() {
            footer.push_str(
                "# Not scanned: init proposes entries for TypeScript files (.ts, .mts, .cts) only in this version.\n",
            );
            for (language, n) in &self.not_scanned {
                let _ = writeln!(footer, "# {}: {n} {}", clean(language), plural(*n, "file"));
            }
        }
        for (path, cause) in &self.could_not_scan {
            let _ = writeln!(
                footer,
                "# Could not scan: {} ({})",
                clean(path),
                clean(cause)
            );
        }
        if self.default_exports > 0 {
            let _ = writeln!(
                footer,
                "# Default exports skipped: {}",
                self.default_exports
            );
        }
        if !footer.is_empty() {
            blocks.push(footer);
        }
        let mut out = HEADER.to_owned();
        for block in blocks {
            out.push('\n');
            out.push_str(&block);
        }
        out
    }

    fn summary(&self) -> String {
        let mut out = format!(
            "veryn init: {} {}, all UNCONFIRMED. They come from call names, not analysis.\n",
            self.count(),
            plural(self.count() as u64, "proposal")
        );
        for (file, export) in &self.entrypoints {
            let _ = writeln!(out, "entrypoint {} {}", clean(file), clean(export));
        }
        for (kind, table) in [("guard", &self.guards), ("sink", &self.sinks)] {
            for ((specifier, name, method), p) in table {
                let shown = match method {
                    Some(m) => format!("{name}.{m}"),
                    None => name.clone(),
                };
                let _ = writeln!(
                    out,
                    "{kind} {} {} ({} {})",
                    clean(specifier),
                    clean(&shown),
                    p.sites,
                    plural(p.sites, "site")
                );
            }
        }
        out.push_str("Wrote policy.draft.toml. veryn analyze reads only policy.toml.\n");
        out
    }
}

fn reason(p: &Proposal) -> String {
    let (file, line, column) = &p.first;
    format!(
        "name starts with \"{}\". {} call {}, first at {}:{line}:{column}.",
        p.word,
        p.sites,
        plural(p.sites, "site"),
        clean(file),
    )
}

fn callee((specifier, name, method): &CalleeId) -> String {
    let mut out = format!("{{ import = {}, name = {}", quote(specifier), quote(name));
    if let Some(m) = method {
        let _ = write!(out, ", method = {}", quote(m));
    }
    out.push_str(" }");
    out
}

fn plural(n: u64, word: &str) -> String {
    if n == 1 {
        word.to_owned()
    } else {
        format!("{word}s")
    }
}

fn upper_first(name: &str) -> String {
    let mut chars = name.chars();
    chars
        .next()
        .map(|c| c.to_uppercase().chain(chars).collect())
        .unwrap_or_default()
}

/// A TOML basic string. Control characters are escaped, so a proposal line can never
/// break out of its comment.
fn quote(text: &str) -> String {
    let mut out = String::from("\"");
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            c if crate::summary::is_hidden(c) => {
                let _ = write!(out, "\\u{:04X}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// Unquoted text in a comment or summary line, with control characters escaped.
fn clean(text: &str) -> String {
    text.chars()
        .map(|c| {
            if crate::summary::is_hidden(c) {
                c.escape_default().to_string()
            } else {
                c.to_string()
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use veryn_core::id::{SiteKey, SiteKind};

    fn call(resolved: Option<Callee>, optional_import: Option<Callee>) -> Call {
        let key = SemanticKey::new(RepoPath::new("src/a.ts").unwrap(), "f", 0).unwrap();
        Call {
            start: 0,
            site: SiteKey::new(key, SiteKind::Guard, "requireAdmin", 0),
            construction: false,
            resolved,
            optional_import,
            name: None,
            builtin_receiver: false,
            unproven_target: false,
            // Deliberately eligible: the callee shape alone must exclude these calls,
            // whatever eligibility a frontend reports.
            import_eligibility: ImportEligibility::Eligible,
        }
    }

    fn import(name: &str) -> Callee {
        Callee::Import {
            specifier: "./auth".into(),
            imported_name: name.into(),
            member_path: Vec::new(),
        }
    }

    #[test]
    fn only_resolved_imports_are_candidates() {
        assert!(candidate(&call(Some(import("requireAdmin")), None)).is_some());
        let local =
            SemanticKey::new(RepoPath::new("src/a.ts").unwrap(), "requireAdmin", 0).unwrap();
        assert_eq!(candidate(&call(Some(Callee::Local(local)), None)), None);
        // `optional_import` is discovery only and never a proposal source.
        assert_eq!(candidate(&call(None, Some(import("requireAdmin")))), None);
    }

    #[test]
    fn eligibility_gates_candidates() {
        let mut c = call(Some(import("requireAdmin")), None);
        for (eligibility, kept) in [
            (ImportEligibility::Eligible, true),
            (ImportEligibility::Projection, true),
            (ImportEligibility::Spread, false),
            (ImportEligibility::NoResolvedImport, false),
            (ImportEligibility::UnprovenBinding, false),
            (ImportEligibility::Erased, false),
            (ImportEligibility::NamespaceShadow, false),
            (ImportEligibility::EnumShadow, false),
            (ImportEligibility::Computed, false),
        ] {
            c.import_eligibility = eligibility;
            assert_eq!(candidate(&c).is_some(), kept, "{eligibility:?}");
        }
        c.import_eligibility = ImportEligibility::Eligible;
        c.construction = true;
        assert_eq!(candidate(&c), None);
    }

    /// The guard lexicon is checked first, but no name can match a word from each
    /// lexicon: that needs one word to be a prefix of the other. If a future word breaks
    /// this, the order becomes observable and this test says so.
    #[test]
    fn no_name_matches_both_lexicons() {
        for g in GUARD_WORDS {
            for s in SINK_WORDS {
                assert!(!g.starts_with(s) && !s.starts_with(g), "{g} {s}");
            }
        }
        assert_eq!(classify("canDelete"), Some((Role::Guard, "can")));
        assert_eq!(classify("deleteAll"), Some((Role::Sink, "delete")));
        assert_eq!(classify("executeQuery"), Some((Role::Sink, "execute")));
        assert_eq!(classify("exec_raw"), Some((Role::Sink, "exec")));
        assert_eq!(classify("loadUser"), None);
    }

    const HIDDEN_CASES: [(char, &str, &str); 22] = [
        ('\u{0000}', "\\u0000", "\\u{0}"),
        ('\u{001F}', "\\u001F", "\\u{1f}"),
        ('\u{007F}', "\\u007F", "\\u{7f}"),
        ('\u{0085}', "\\u0085", "\\u{85}"),
        ('\u{009B}', "\\u009B", "\\u{9b}"),
        ('\u{009F}', "\\u009F", "\\u{9f}"),
        ('\u{061C}', "\\u061C", "\\u{61c}"),
        ('\u{200E}', "\\u200E", "\\u{200e}"),
        ('\u{200F}', "\\u200F", "\\u{200f}"),
        ('\u{2028}', "\\u2028", "\\u{2028}"),
        ('\u{2029}', "\\u2029", "\\u{2029}"),
        ('\u{202A}', "\\u202A", "\\u{202a}"),
        ('\u{202B}', "\\u202B", "\\u{202b}"),
        ('\u{202C}', "\\u202C", "\\u{202c}"),
        ('\u{202D}', "\\u202D", "\\u{202d}"),
        ('\u{202E}', "\\u202E", "\\u{202e}"),
        ('\u{2066}', "\\u2066", "\\u{2066}"),
        ('\u{2067}', "\\u2067", "\\u{2067}"),
        ('\u{2068}', "\\u2068", "\\u{2068}"),
        ('\u{2069}', "\\u2069", "\\u{2069}"),
        ('\u{206A}', "\\u206A", "\\u{206a}"),
        ('\u{206F}', "\\u206F", "\\u{206f}"),
    ];

    #[test]
    fn quote_escapes_hidden_characters() {
        for (ch, quote_esc, _) in HIDDEN_CASES {
            let input = format!("a{ch}b");
            let quoted = quote(&input);
            assert_eq!(quoted, format!("\"a{quote_esc}b\""), "U+{:04X}", ch as u32);
            let decoded: String = serde_json::from_str(&quoted).unwrap();
            assert_eq!(decoded, input, "U+{:04X}", ch as u32);
        }
    }

    #[test]
    fn clean_escapes_hidden_characters() {
        for (ch, _, clean_esc) in HIDDEN_CASES {
            let input = format!("a{ch}b");
            assert_eq!(
                clean(&input),
                format!("a{clean_esc}b"),
                "U+{:04X}",
                ch as u32
            );
        }
    }

    #[test]
    fn quote_and_clean_keep_other_text() {
        for ch in [
            '\u{00A0}', '\u{00E9}', '\u{200D}', '\u{2027}', '\u{202F}', '\u{2065}', '\u{96EA}',
        ] {
            let input = format!("a{ch}b");
            assert_eq!(quote(&input), format!("\"{input}\""), "U+{:04X}", ch as u32);
            assert_eq!(clean(&input), input, "U+{:04X}", ch as u32);
        }
    }
}
