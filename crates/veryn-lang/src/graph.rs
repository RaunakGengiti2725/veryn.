//! What changed between two sets of files, and which untouched files import it.
//!
//! [`build`] and [`build_until`] read no file and run no git. The work for one parse has a
//! limit that is counted and not timed, and reaching it is listed as [`Reason::Limit`].
//! Equal input gives equal bytes, unless [`build_until`] says that its deadline stopped
//! some of the work. Every edge comes from a parsed import that resolves to one file of the
//! project. An import that is read but cannot be settled is listed in [`Graph::unknown`]
//! and is never drawn. A few forms are not read as imports at all, or count as external by
//! mistake; `docs/limits.md` names them. An edge says that a file imports another one, not
//! that it calls the changed code.
//!
//! Text leaves this module only for files of a registered grammar. Any other changed file,
//! such as `.env` or an image, is listed by name.

mod config;
mod diff;
mod found;
mod go;
mod manifest;
mod python;
mod rust;
mod script;
pub(crate) mod symbols;
mod workspace;

use crate::{
    frontend,
    universal::{self, Deadline, Grammar, REGISTRY, SourceKind},
};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{
        Arc, Mutex, OnceLock, PoisonError,
        atomic::{AtomicUsize, Ordering},
    },
    thread,
    time::Instant,
};
use veryn_core::{
    evidence::UnknownCause,
    id::{ContentDigest, RepoPath},
    snapshot::{CapturedPath, SkipReason, Snapshot},
};

/// Changed files listed in one graph. Each file beyond it is named in `unknown`.
pub const MAX_CHANGED_FILES: usize = 2_000;
/// Hunk lines shown for one file.
pub const MAX_HUNK_LINES: usize = 400;
/// Larger files are listed but not parsed.
pub const MAX_FILE_BYTES: usize = 1024 * 1024;
/// Steps of one parse with tree-sitter. A step is a fixed number of operations and not a
/// time, so a file is read on every machine or on none. The largest of 5,206 project files
/// needs 2,632 steps, a minified library of 676 KiB needs 15,457. The other parser has no
/// way to stop, so the size limit is its bound.
pub const PARSE_STEPS: usize = 20_000;
/// Pieces of text for the same parse. One operation can look ahead to the end of the file,
/// so the steps alone are no bound. The same project file needs 1,081 pieces, but a Python
/// function with 1,000 commented out lines of 60 characters needs 30,434.
pub const PARSE_READS: usize = 100_000;
/// Distance in imports from a changed file.
pub const MAX_HOPS: u32 = 2;

/// Registered import readers. A grammar without one keeps its files, symbols and hunks,
/// and is counted in [`Counts::files_imports_not_read`].
pub(crate) const READERS: &[&dyn Reader] =
    &[&go::Go, &python::Python, &rust::Rust, &script::Script];

/// One side of the comparison.
#[derive(Debug, Default, Clone)]
pub struct Tree {
    files: BTreeMap<RepoPath, Arc<[u8]>>,
    skipped: BTreeMap<CapturedPath, (SkipReason, Option<ContentDigest>)>,
    scripts: OnceLock<Option<Snapshot>>,
}

impl Tree {
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds a readable regular file, whatever its type. Share one `Arc` between both
    /// sides for an unchanged file, which makes the comparison free.
    /// A path that was skipped stays skipped.
    pub fn insert(&mut self, path: RepoPath, bytes: impl Into<Arc<[u8]>>) {
        self.scripts = OnceLock::new();
        if !self
            .skipped
            .contains_key(&CapturedPath::from_bytes(path.as_str().as_bytes()))
        {
            self.files.insert(path, bytes.into());
        }
    }

    /// Adds an entry without readable content, such as a symbolic link. `content`
    /// identifies what it holds, so that a change to it is still noticed. A skipped path
    /// has no text here, also if it was inserted before.
    pub fn skip(&mut self, path: CapturedPath, reason: SkipReason, content: Option<ContentDigest>) {
        self.scripts = OnceLock::new();
        if let Ok(path) = RepoPath::new(path.as_str()) {
            self.files.remove(&path);
        }
        self.skipped.insert(path, (reason, content));
    }

    /// Every readable file, including configuration that only resolution uses.
    pub fn files(&self) -> &BTreeMap<RepoPath, Arc<[u8]>> {
        &self.files
    }

    fn skipped(&self) -> &BTreeMap<CapturedPath, (SkipReason, Option<ContentDigest>)> {
        &self.skipped
    }

    /// The view of this side that the script resolver searches.
    fn scripts(&self) -> Option<&Snapshot> {
        self.scripts.get_or_init(|| script::snapshot(self)).as_ref()
    }

    fn entries(&self) -> BTreeMap<&str, Entry<'_>> {
        let skipped = self
            .skipped
            .iter()
            .map(|(path, (_, content))| (path.as_str(), Entry::Skipped(content.as_ref())));
        let files = self
            .files
            .iter()
            .map(|(path, bytes)| (path.as_str(), Entry::File(path, bytes)));
        skipped.chain(files).collect()
    }
}

#[derive(Clone, Copy)]
enum Entry<'a> {
    File(&'a RepoPath, &'a Arc<[u8]>),
    Skipped(Option<&'a ContentDigest>),
}

impl<'a> Entry<'a> {
    fn same(self, other: Self) -> bool {
        match (self, other) {
            (Self::File(_, a), Self::File(_, b)) => Arc::ptr_eq(a, b) || a == b,
            // Without an identity on both sides no change is known. `unsettled` lists it.
            (Self::Skipped(a), Self::Skipped(b)) => a.is_none() || b.is_none() || a == b,
            _ => false,
        }
    }

    fn unsettled(self, other: Self) -> bool {
        matches!((self, other), (Self::Skipped(a), Self::Skipped(b)) if a.is_none() || b.is_none())
    }

    fn file(self) -> Option<(&'a RepoPath, &'a Arc<[u8]>)> {
        match self {
            Self::File(path, bytes) => Some((path, bytes)),
            Self::Skipped(_) => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Change {
    Added,
    Modified,
    Deleted,
    Renamed,
    /// An untouched file that reaches a changed one through imports.
    None,
}
veryn_core::canonical_unit_enum!(Change {
    Added => "added",
    Modified => "modified",
    Deleted => "deleted",
    Renamed => "renamed",
    None => "none",
});

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Side {
    Base,
    Head,
    Both,
}
veryn_core::canonical_unit_enum!(Side {
    Base => "base",
    Head => "head",
    Both => "both",
});

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Reason {
    AmbiguousImport,
    DynamicImport,
    Limit,
    /// An entry without readable content that may or may not have changed.
    NotRead,
    ParseError,
    TooLarge,
    UnresolvedImport,
}
veryn_core::canonical_unit_enum!(Reason {
    AmbiguousImport => "ambiguous_import",
    DynamicImport => "dynamic_import",
    Limit => "limit",
    NotRead => "not_read",
    ParseError => "parse_error",
    TooLarge => "too_large",
    UnresolvedImport => "unresolved_import",
});

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SymbolsState {
    Read,
    /// The file parses, but some of its constructs are not indexed.
    Partial,
    ParseError,
    /// No symbols were read from this file.
    NotSupported,
}
veryn_core::canonical_unit_enum!(SymbolsState {
    Read => "read",
    Partial => "partial",
    ParseError => "parse_error",
    NotSupported => "not_supported",
});

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HunksState {
    Complete,
    /// Lines are missing, because of the line limit or the size of the file.
    Cut,
    Binary,
    /// Not an analyzed source file. Its text is withheld.
    NotShown,
}
veryn_core::canonical_unit_enum!(HunksState {
    Complete => "complete",
    Cut => "cut",
    Binary => "binary",
    NotShown => "not_shown",
});

/// Whether imports of the language of a file are read. Apart from a changed `__init__.py`,
/// this describes the language, not the result: an importer can still be skipped, unparsed
/// or listed in `unknown`, so "no importers found" has to stand beside the counts of those
/// gaps.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImportersState {
    /// Imports of this language are read. Those in `unknown` can still lead here.
    Read,
    /// Imports are read, but a file can also be used without one that leads to it: files of
    /// one Go package, and a changed `__init__.py`, which Python runs before its package.
    Partial,
    /// No importer listed does not mean that there is none.
    NotDetermined,
}
veryn_core::canonical_unit_enum!(ImportersState {
    Read => "read",
    Partial => "partial",
    NotDetermined => "not_determined",
});

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Symbol {
    /// The last line of the declaration.
    pub base_end_line: Option<u32>,
    /// The line of its name. A decorator or an attribute can stand above it.
    pub base_line: Option<u32>,
    pub change: Change,
    pub head_end_line: Option<u32>,
    pub head_line: Option<u32>,
    pub kind: &'static str,
    pub name: String,
}
veryn_core::canonical_struct!(Symbol {
    base_end_line,
    base_line,
    change,
    head_end_line,
    head_line,
    kind,
    name
});

/// One group of changed lines with its context. Starts are one-based. A side without
/// lines has the number of the line before it, as in a unified diff.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hunk {
    pub base_lines: u32,
    pub base_start: u32,
    pub head_lines: u32,
    pub head_start: u32,
    /// Each line starts with a space, `-` or `+`, or is the marker for a missing final
    /// newline, which starts with a backslash and is in neither line count.
    pub lines: Vec<String>,
}
veryn_core::canonical_struct!(Hunk {
    base_lines,
    base_start,
    head_lines,
    head_start,
    lines
});

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Node {
    pub change: Change,
    pub hop: u32,
    pub hunks: Vec<Hunk>,
    pub hunks_state: HunksState,
    pub id: String,
    pub importers_state: ImportersState,
    pub language: Option<&'static str>,
    pub old_path: Option<String>,
    pub path: String,
    /// Other files of the same Go package, without its tests. They can use this file
    /// without an import. Zero for every other language.
    pub same_package: u32,
    pub symbols: Vec<Symbol>,
    pub symbols_state: SymbolsState,
}
veryn_core::canonical_struct!(Node {
    change,
    hop,
    hunks,
    hunks_state,
    id,
    importers_state,
    language,
    old_path,
    path,
    same_package,
    symbols,
    symbols_state,
});

/// `from` imports `to`. Both are node ids.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Edge {
    pub from: String,
    /// `import`, or `passage` for a file that an import only passes on its way or
    /// declares as a module, such as the `__init__.py` of a package.
    pub kind: &'static str,
    /// First import of `to`, on the head side if it is there.
    pub line: u32,
    /// The names that `from` takes from `to` on that side, as `to` calls them. Empty for
    /// Go and Rust, if one of the imports takes the whole module, and if `from` has an
    /// import that can mean one of several files. So an empty list does not say that
    /// nothing is used. Another import of `from` in [`Graph::unknown`] can take more.
    pub names: Vec<String>,
    pub side: Side,
    pub to: String,
}
veryn_core::canonical_struct!(Edge {
    from,
    kind,
    line,
    names,
    side,
    to
});

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unknown {
    pub line: u32,
    pub path: String,
    pub reason: Reason,
    pub side: Side,
}
veryn_core::canonical_struct!(Unknown {
    line,
    path,
    reason,
    side
});

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Counts {
    pub blast_radius_languages: Vec<&'static str>,
    pub callers_hop1: u32,
    pub callers_hop2: u32,
    /// Every changed file, including those beyond [`MAX_CHANGED_FILES`].
    pub files_changed: u32,
    /// Files of analyzed languages whose imports are not read yet. They can have
    /// importers that this graph does not know.
    pub files_imports_not_read: u32,
    /// Files parsed on either side.
    pub files_scanned: u32,
    /// Entries without readable content and files that could not be parsed.
    pub files_skipped: u32,
    pub imports_external: u32,
    pub imports_unknown: u32,
}
veryn_core::canonical_struct!(Counts {
    blast_radius_languages,
    callers_hop1,
    callers_hop2,
    files_changed,
    files_imports_not_read,
    files_scanned,
    files_skipped,
    imports_external,
    imports_unknown,
});

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Graph {
    pub counts: Counts,
    pub edges: Vec<Edge>,
    pub nodes: Vec<Node>,
    pub unknown: Vec<Unknown>,
}
veryn_core::canonical_struct!(Graph {
    counts,
    edges,
    nodes,
    unknown
});

/// One import statement or expression of a file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Import {
    pub line: u32,
    pub module: Module,
    /// Names requested from the module, [`ALL`] included.
    pub names: Vec<String>,
    /// Position in the reader's own list.
    pub index: usize,
}

/// Stands among the names of an import for everything that the module has.
pub(super) const ALL: &str = "*";

/// What a reader keeps of one file for its lookups.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Facts {
    Go(go::Module),
    Python(python::Module),
    Rust(rust::Module),
    Script(script::Exports),
}

#[derive(Debug, PartialEq, Eq)]
pub(super) struct Read {
    pub imports: Vec<Import>,
    pub facts: Facts,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Module {
    Literal(String),
    /// Computed when the program runs.
    Dynamic,
}

/// What one import leads to. Several targets are several edges.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(super) struct Resolved {
    pub targets: Vec<RepoPath>,
    /// The names taken from a target, as it calls them. A target without an entry is
    /// taken as a whole, as far as the reader can tell.
    pub names: BTreeMap<RepoPath, BTreeSet<String>>,
    /// Files that the import passes or declares. They import the file, but a change
    /// does not travel through them to a second hop.
    pub passages: Vec<RepoPath>,
    pub unknown: Vec<Reason>,
    /// Requests that are known to leave the project.
    pub external: usize,
}

impl Resolved {
    /// A lookup without any answer is a gap. Leaving the project needs evidence, and a use
    /// of the importing file itself is a target.
    fn settled(mut self) -> Self {
        if self == Self::default() {
            self.unknown.push(Reason::UnresolvedImport);
        }
        self
    }
}

/// The imports of one language family.
pub(super) trait Reader: Sync {
    fn grammars(&self) -> &'static [Grammar];
    /// Whether files can use each other without an import, as in a Go package.
    fn implicit(&self) -> bool {
        false
    }
    /// Sees one file only and runs once for equal bytes, on a worker thread.
    fn read(
        &self,
        grammar: Grammar,
        path: &RepoPath,
        bytes: &[u8],
        deadline: &Deadline,
    ) -> Result<Read, UnknownCause>;
    /// Prepares lookups in one side. `facts` lacks the files that did not parse.
    fn index<'t>(
        &self,
        tree: &'t Tree,
        facts: &'t BTreeMap<&'t RepoPath, &'t Facts>,
    ) -> Box<dyn Lookup + 't>;
}

pub(super) trait Lookup {
    fn resolve(&self, importer: &RepoPath, import: &Import) -> Resolved;
}

/// The grammar of a file whose text may be shown. Nothing in or below a name that starts
/// with `.env` is, whatever its extension.
pub(crate) fn analyzed(path: &str) -> Option<Grammar> {
    let secret = |part: &str| {
        part.get(..4)
            .is_some_and(|start| start.eq_ignore_ascii_case(".env"))
    };
    if path.split('/').any(secret) {
        return None;
    }
    match universal::classify(&RepoPath::new(path).ok()?) {
        SourceKind::Grammar(grammar) => Some(grammar),
        SourceKind::Declaration | SourceKind::Unsupported(_) => None,
    }
}

fn reader(grammar: Grammar) -> Option<usize> {
    READERS
        .iter()
        .position(|reader| reader.grammars().contains(&grammar))
}

fn importers_state(path: &str) -> ImportersState {
    match analyzed(path).and_then(reader) {
        Some(i) if READERS[i].implicit() => ImportersState::Partial,
        Some(_) => ImportersState::Read,
        None => ImportersState::NotDetermined,
    }
}

/// The state of a changed file. `from . import b` and `from .b import x` run the
/// `__init__.py` of the package first, but have no edge to it and are not in `unknown`.
fn changed_importers_state(path: &str, old_path: Option<&str>) -> ImportersState {
    let initializer = |path: &str| path.rsplit('/').next() == Some("__init__.py");
    match importers_state(path) {
        ImportersState::Read if initializer(path) || old_path.is_some_and(initializer) => {
            ImportersState::Partial
        }
        state => state,
    }
}

fn folder(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(folder, _)| folder)
}

fn go(path: &str) -> bool {
    analyzed(path) == Some(Grammar::Go)
}

fn go_test(path: &str) -> bool {
    path.ends_with("_test.go")
}

/// Go files without tests by folder.
fn packages<'a>(entries: &BTreeMap<&'a str, Entry<'a>>) -> BTreeMap<&'a str, usize> {
    let mut packages = BTreeMap::new();
    for path in entries.keys().filter(|path| go(path) && !go_test(path)) {
        *packages.entry(folder(path)).or_default() += 1;
    }
    packages
}

fn count(n: usize) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

/// Runs `work` for each item on several threads and keeps the order of the items.
fn parallel<I: Sync, T: Send>(
    items: &[I],
    work: impl Fn(&I) -> Result<T, UnknownCause> + Sync,
) -> Vec<Result<T, UnknownCause>> {
    let next = AtomicUsize::new(0);
    let done = Mutex::new(Vec::with_capacity(items.len()));
    let threads = thread::available_parallelism()
        .map_or(1, usize::from)
        .min(items.len());
    thread::scope(|scope| {
        for _ in 0..threads {
            // A thread that cannot start leaves its share to the others.
            let _ = thread::Builder::new()
                .stack_size(frontend::WORKER_STACK_SIZE)
                .spawn_scoped(scope, || {
                    let mut own = Vec::new();
                    loop {
                        let i = next.fetch_add(1, Ordering::Relaxed);
                        let Some(item) = items.get(i) else { break };
                        own.push((i, frontend::recover(|| work(item))));
                    }
                    done.lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .append(&mut own);
                });
        }
    });
    let mut results: Vec<_> = items
        .iter()
        .map(|_| Err(UnknownCause::FrontendPanic))
        .collect();
    for (i, result) in done.into_inner().unwrap_or_else(PoisonError::into_inner) {
        results[i] = result;
    }
    results
}

struct Changed<'a> {
    change: Change,
    old_path: Option<&'a str>,
    base: Option<Entry<'a>>,
    head: Option<Entry<'a>>,
}

/// Changed entries by node id.
fn changes<'a>(
    base: &BTreeMap<&'a str, Entry<'a>>,
    head: &BTreeMap<&'a str, Entry<'a>>,
) -> BTreeMap<&'a str, Changed<'a>> {
    let mut changed = BTreeMap::new();
    // Digest of nonempty content to the deleted and the added paths that hold it.
    let mut moved = BTreeMap::<ContentDigest, (Vec<&str>, Vec<&str>)>::new();
    let paths: BTreeSet<&str> = base.keys().chain(head.keys()).copied().collect();
    for path in paths {
        let (before, after) = (base.get(path).copied(), head.get(path).copied());
        let change = match (before, after) {
            (Some(a), Some(b)) if a.same(b) => continue,
            (Some(_), Some(_)) => Change::Modified,
            (Some(_), None) => Change::Deleted,
            (None, _) => Change::Added,
        };
        let only = if before.is_none() { after } else { before };
        if change != Change::Modified
            && let Some((_, bytes)) = only.and_then(Entry::file)
            && !bytes.is_empty()
        {
            let pair = moved.entry(ContentDigest::of_bytes(bytes)).or_default();
            if change == Change::Deleted {
                pair.0.push(path);
            } else {
                pair.1.push(path);
            }
        }
        changed.insert(
            path,
            Changed {
                change,
                old_path: None,
                base: before,
                head: after,
            },
        );
    }
    for (deleted, added) in moved.into_values() {
        if let ([old], [new]) = (deleted.as_slice(), added.as_slice())
            && let Some(before) = changed.remove(old)
            && let Some(entry) = changed.get_mut(new)
        {
            entry.change = Change::Renamed;
            entry.old_path = Some(old);
            entry.base = before.base;
        }
    }
    changed
}

/// Files with the same path and the same bytes are parsed once for both sides.
struct Job<'a> {
    reader: usize,
    grammar: Grammar,
    path: &'a RepoPath,
    bytes: &'a Arc<[u8]>,
    base: bool,
    head: bool,
}

fn jobs<'a>(
    base: &BTreeMap<&'a str, Entry<'a>>,
    head: &BTreeMap<&'a str, Entry<'a>>,
) -> Vec<Job<'a>> {
    let mut jobs = Vec::new();
    let paths: BTreeSet<&str> = base.keys().chain(head.keys()).copied().collect();
    for name in paths {
        let Some(grammar) = analyzed(name) else {
            continue;
        };
        let Some(reader) = reader(grammar) else {
            continue;
        };
        let before = base.get(name).copied();
        let after = head.get(name).copied();
        let shared = matches!((before, after), (Some(a), Some(b)) if a.same(b));
        if let Some((path, bytes)) = before.and_then(Entry::file) {
            jobs.push(Job {
                reader,
                grammar,
                path,
                bytes,
                base: true,
                head: shared,
            });
        }
        if !shared && let Some((path, bytes)) = after.and_then(Entry::file) {
            jobs.push(Job {
                reader,
                grammar,
                path,
                bytes,
                base: false,
                head: true,
            });
        }
    }
    jobs
}

/// What the imports of one file say about another one.
struct Link {
    /// The first of them.
    line: u32,
    /// Whether one of them asks for the file itself.
    target: bool,
    /// What all of them take from it.
    names: BTreeSet<String>,
}

impl Link {
    /// Some names beside an import of everything would read as the only ones.
    fn names(&self) -> Vec<String> {
        if self.names.contains(ALL) {
            return vec![];
        }
        self.names.iter().cloned().collect()
    }
}

/// The imports of one side, in node ids.
#[derive(Default)]
struct Links {
    edges: BTreeMap<(String, String), Link>,
    unknown: BTreeSet<(String, u32, Reason)>,
    external: BTreeSet<(String, u32, Module)>,
}

impl Links {
    /// Smallest distance of each file outside `changed` that reaches a seed.
    fn hops(&self, seeds: &BTreeSet<&str>, changed: &BTreeSet<&str>) -> BTreeMap<String, u32> {
        let mut importers = BTreeMap::<&str, Vec<(&str, bool)>>::new();
        for ((from, to), link) in &self.edges {
            importers.entry(to).or_default().push((from, link.target));
        }
        let mut found = BTreeMap::new();
        let mut front: Vec<&str> = seeds.iter().copied().collect();
        for hop in 1..=MAX_HOPS {
            let mut next = BTreeSet::new();
            for to in front {
                for &(from, target) in importers.get(to).into_iter().flatten() {
                    // A passage is an importer of the changed file, but no way beyond it.
                    if changed.contains(from) || (hop > 1 && !target) {
                        continue;
                    }
                    let known = *found.entry(from.to_owned()).or_insert(hop);
                    if target && known == hop {
                        next.insert(from);
                    }
                }
            }
            front = next.into_iter().collect();
        }
        found
    }
}

fn side(base: bool, head: bool) -> Side {
    match (base, head) {
        (true, true) => Side::Both,
        (true, false) => Side::Base,
        _ => Side::Head,
    }
}

/// Parses one file for the graph. It gives up after [`PARSE_STEPS`] or [`PARSE_READS`], and
/// at the end of the run.
pub(super) fn parse(
    grammar: Grammar,
    bytes: &[u8],
    deadline: &Deadline,
) -> Result<tree_sitter::Tree, UnknownCause> {
    let (steps, reads) = (PARSE_STEPS, Some(PARSE_READS));
    universal::parse_within(grammar, bytes, steps, reads, Some(deadline))
}

/// How a file that could not be read is listed.
fn gap(cause: UnknownCause, bytes: usize) -> Reason {
    match cause {
        _ if bytes > MAX_FILE_BYTES => Reason::TooLarge,
        UnknownCause::BudgetExceeded | UnknownCause::DepthCap | UnknownCause::Timeout => {
            Reason::Limit
        }
        _ => Reason::ParseError,
    }
}

/// Compares two trees without a time limit for the whole run.
pub fn build(base: &Tree, head: &Tree) -> Graph {
    build_until(base, head, None).0
}

/// Compares two trees, and says whether the deadline stopped any of the work. A file that
/// is not read by then is listed in `unknown` as a limit, so the result can then differ
/// between runs.
pub fn build_until(base: &Tree, head: &Tree, deadline: Option<Instant>) -> (Graph, bool) {
    let deadline = Deadline::new(deadline);
    let (before, after) = (base.entries(), head.entries());
    let all = changes(&before, &after);
    // A renamed file has one node, so its old path on the base side is that node.
    let renamed: BTreeMap<&str, &str> = all
        .iter()
        .filter_map(|(new, c)| c.old_path.map(|old| (old, *new)))
        .collect();
    let id = |path: &str, base_side: bool| -> String {
        let new = renamed.get(path).filter(|_| base_side);
        new.map_or(path, |new| *new).to_owned()
    };

    let jobs = jobs(&before, &after);
    let read = parallel(&jobs, |job| {
        deadline.check()?;
        if job.bytes.len() > MAX_FILE_BYTES {
            return Err(UnknownCause::SkippedFile);
        }
        READERS[job.reader].read(job.grammar, job.path, job.bytes, &deadline)
    });
    // Facts by side and reader.
    let mut known = [(); 2].map(|()| vec![BTreeMap::new(); READERS.len()]);
    for (job, read) in jobs.iter().zip(&read) {
        let Ok(read) = read else { continue };
        for (known, on) in known.iter_mut().zip([job.base, job.head]) {
            if on {
                known[job.reader].insert(job.path, &read.facts);
            }
        }
    }
    let mut lookups = Vec::new();
    for (tree, known) in [base, head].into_iter().zip(&known) {
        let side: Vec<_> = READERS
            .iter()
            .zip(known)
            .map(|(reader, facts)| frontend::recover(|| Ok(reader.index(tree, facts))).ok())
            .collect();
        lookups.push(side);
    }
    let mut links = [Links::default(), Links::default()];
    let mut scanned = BTreeSet::<&str>::new();
    let mut skipped: BTreeSet<&str> = base
        .skipped()
        .keys()
        .chain(head.skipped().keys())
        .map(CapturedPath::as_str)
        .collect();
    for (job, imports) in jobs.iter().zip(&read) {
        if imports.is_ok() {
            scanned.insert(job.path.as_str());
        } else {
            skipped.insert(job.path.as_str());
        }
        for (s, on) in [job.base, job.head].into_iter().enumerate() {
            if !on {
                continue;
            }
            let from = id(job.path.as_str(), s == 0);
            let links = &mut links[s];
            let mut ambiguous = false;
            let imports = match imports {
                Ok(read) => &read.imports,
                Err(cause) => {
                    let reason = gap(*cause, job.bytes.len());
                    links.unknown.insert((from, 1, reason));
                    continue;
                }
            };
            for import in imports {
                // A lookup that fails settles nothing.
                let resolved = lookups[s][job.reader]
                    .as_ref()
                    .and_then(|lookup| {
                        frontend::recover(|| Ok(lookup.resolve(job.path, import))).ok()
                    })
                    .unwrap_or_default()
                    .settled();
                let targets = resolved.targets.iter().map(|path| (path, true));
                let passages = resolved.passages.iter().map(|path| (path, false));
                for (path, target) in targets.chain(passages) {
                    let to = id(path.as_str(), s == 0);
                    if to != from {
                        let link = links.edges.entry((from.clone(), to)).or_insert(Link {
                            line: import.line,
                            target,
                            names: BTreeSet::new(),
                        });
                        link.line = import.line.min(link.line);
                        link.target |= target;
                        if target {
                            match resolved.names.get(path) {
                                Some(names) => link.names.extend(names.iter().cloned()),
                                None => _ = link.names.insert(ALL.to_owned()),
                            }
                        }
                    }
                }
                for reason in resolved.unknown {
                    ambiguous |= reason == Reason::AmbiguousImport;
                    links.unknown.insert((from.clone(), import.line, reason));
                }
                if resolved.external > 0 {
                    links
                        .external
                        .insert((from.clone(), import.line, import.module.clone()));
                }
            }
            // It may lead to a file that has an edge already, and take more from it.
            if ambiguous {
                let own = links.edges.range_mut((from.clone(), String::new())..);
                for (_, link) in own.take_while(|((importer, _), _)| *importer == from) {
                    link.names.insert(ALL.to_owned());
                }
            }
        }
    }

    for (path, a) in &before {
        if after.get(path).is_some_and(|b| a.unsettled(*b)) {
            for links in &mut links {
                links
                    .unknown
                    .insert(((*path).to_owned(), 1, Reason::NotRead));
            }
        }
    }

    let listed: Vec<_> = all.iter().take(MAX_CHANGED_FILES).collect();
    for (path, change) in all.iter().skip(MAX_CHANGED_FILES) {
        for (links, entry) in links.iter_mut().zip([change.base, change.head]) {
            if entry.is_some() {
                links.unknown.insert(((*path).to_owned(), 1, Reason::Limit));
            }
        }
    }
    let details = parallel(&listed, |(path, change)| {
        deadline.check()?;
        Ok(detail(path, change, &deadline))
    });
    let mut nodes = Vec::new();
    for ((path, change), detail) in listed.iter().zip(details) {
        let detail = detail.unwrap_or_else(|cause| Detail {
            unknown: Some(gap(cause, 0)),
            ..Detail::withheld(SymbolsState::NotSupported)
        });
        if let Some(reason) = detail.unknown {
            for (links, entry) in links.iter_mut().zip([change.base, change.head]) {
                if entry.is_some() {
                    links.unknown.insert(((**path).to_owned(), 1, reason));
                }
            }
        }
        if matches!(
            detail.symbols_state,
            SymbolsState::Read | SymbolsState::Partial
        ) {
            scanned.insert(path);
        }
        nodes.push(Node {
            change: change.change,
            hop: 0,
            hunks: detail.hunks,
            hunks_state: detail.hunks_state,
            id: (**path).to_owned(),
            importers_state: changed_importers_state(path, change.old_path),
            language: analyzed(path).map(Grammar::id),
            old_path: change.old_path.map(str::to_owned),
            path: (**path).to_owned(),
            same_package: 0,
            symbols: detail.symbols,
            symbols_state: detail.symbols_state,
        });
    }

    let changed: BTreeSet<&str> = all.keys().copied().collect();
    // Each side is walked alone, so no chain mixes an import of the base with one of the head.
    let mut hops = BTreeMap::<String, u32>::new();
    for (s, links) in links.iter().enumerate() {
        let seeds = listed
            .iter()
            .filter(|(_, c)| if s == 0 { c.base } else { c.head }.is_some())
            .map(|(path, _)| **path)
            .collect();
        for (path, hop) in links.hops(&seeds, &changed) {
            hops.entry(path)
                .and_modify(|known| *known = hop.min(*known))
                .or_insert(hop);
        }
    }
    let callers = |hop| count(hops.values().filter(|&&h| h == hop).count());
    let (callers_hop1, callers_hop2) = (callers(1), callers(2));
    for (path, hop) in hops {
        nodes.push(Node {
            change: Change::None,
            hop,
            hunks: vec![],
            hunks_state: HunksState::Complete,
            importers_state: importers_state(&path),
            language: analyzed(&path).map(Grammar::id),
            old_path: None,
            // Filled in below for the languages that have it.
            same_package: 0,
            symbols: vec![],
            symbols_state: SymbolsState::Read,
            id: path.clone(),
            path,
        });
    }
    let packages = [packages(&before), packages(&after)];
    for node in &mut nodes {
        let deleted = node.change == Change::Deleted;
        let files = packages[usize::from(!deleted)].get(folder(&node.path));
        if go(&node.path) {
            let own = usize::from(!go_test(&node.path));
            node.same_package = count(files.map_or(0, |n| n.saturating_sub(own)));
        }
    }
    nodes.sort_by(|a, b| a.id.cmp(&b.id));

    let ids: BTreeSet<&str> = nodes.iter().map(|node| node.id.as_str()).collect();
    let [old, new] = &links;
    let edges = old
        .edges
        .keys()
        .chain(new.edges.keys())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .filter(|(from, to)| ids.contains(from.as_str()) && ids.contains(to.as_str()))
        .filter_map(|key| {
            let (a, b) = (old.edges.get(key), new.edges.get(key));
            Some(Edge {
                from: key.0.clone(),
                kind: if a.or(b)?.target || b.is_some_and(|link| link.target) {
                    "import"
                } else {
                    "passage"
                },
                line: b.or(a)?.line,
                names: b.or(a)?.names(),
                side: side(a.is_some(), b.is_some()),
                to: key.1.clone(),
            })
        })
        .collect();
    let unknown: Vec<_> = old
        .unknown
        .union(&new.unknown)
        .map(|key| Unknown {
            line: key.1,
            path: key.0.clone(),
            reason: key.2,
            side: side(old.unknown.contains(key), new.unknown.contains(key)),
        })
        .collect();
    let imports_unknown = unknown
        .iter()
        .filter(|u| {
            matches!(
                u.reason,
                Reason::AmbiguousImport | Reason::DynamicImport | Reason::UnresolvedImport
            )
        })
        .count();
    let mut blast_radius_languages: Vec<_> = REGISTRY
        .iter()
        .filter(|g| reader(**g).is_some())
        .map(|g| g.id())
        .collect();
    blast_radius_languages.sort_unstable();
    let not_read = before
        .keys()
        .chain(after.keys())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .filter(|path| analyzed(path).is_some_and(|g| reader(g).is_none()))
        .count();
    // A file that parses on one side only is a gap, not a success.
    scanned.retain(|path| !skipped.contains(path));
    let graph = Graph {
        counts: Counts {
            blast_radius_languages,
            callers_hop1,
            callers_hop2,
            files_changed: count(all.len()),
            files_imports_not_read: count(not_read),
            files_scanned: count(scanned.len()),
            files_skipped: count(skipped.len()),
            imports_external: count(old.external.union(&new.external).count()),
            imports_unknown: count(imports_unknown),
        },
        edges,
        nodes,
        unknown,
    };
    (graph, deadline.missed())
}

struct Detail {
    hunks: Vec<Hunk>,
    hunks_state: HunksState,
    symbols: Vec<Symbol>,
    symbols_state: SymbolsState,
    unknown: Option<Reason>,
}

impl Detail {
    fn withheld(symbols_state: SymbolsState) -> Self {
        Self {
            hunks: vec![],
            hunks_state: HunksState::NotShown,
            symbols: vec![],
            symbols_state,
            unknown: None,
        }
    }
}

fn detail(path: &str, change: &Changed<'_>, deadline: &Deadline) -> Detail {
    let mut detail = Detail::withheld(SymbolsState::NotSupported);
    let Some(grammar) = analyzed(path) else {
        return detail;
    };
    // A rename has identical bytes. Its text is unchanged, also if its old name
    // belonged to a file that is never shown.
    if change.change == Change::Renamed {
        detail.hunks_state = HunksState::Complete;
        detail.symbols_state = SymbolsState::Read;
        return detail;
    }
    let mut sides = [None, None];
    for (side, entry) in sides.iter_mut().zip([change.base, change.head]) {
        match entry {
            None => {}
            Some(Entry::Skipped(_)) => return detail,
            Some(Entry::File(path, bytes)) => *side = Some((path, bytes)),
        }
    }
    if sides
        .iter()
        .flatten()
        .any(|(_, b)| b.len() > MAX_FILE_BYTES)
    {
        detail.hunks_state = HunksState::Cut;
        detail.unknown = Some(Reason::TooLarge);
        return detail;
    }
    let mut texts = [""; 2];
    for (text, side) in texts.iter_mut().zip(&sides) {
        let Some((_, bytes)) = side else { continue };
        match std::str::from_utf8(bytes) {
            Ok(valid) if !valid.contains('\0') => *text = valid,
            _ => {
                detail.hunks_state = HunksState::Binary;
                detail.unknown = Some(Reason::ParseError);
                return detail;
            }
        }
    }
    let (hunks, complete) = diff::hunks(texts[0], texts[1], MAX_HUNK_LINES);
    detail.hunks = hunks;
    detail.hunks_state = if complete {
        HunksState::Complete
    } else {
        HunksState::Cut
    };
    // The hunks stay, whatever happens to the symbols.
    let read = frontend::recover(|| {
        symbols::compare(
            grammar,
            sides[0].map(|(path, _)| (path, texts[0])),
            sides[1].map(|(path, _)| (path, texts[1])),
            deadline,
        )
    });
    match read {
        Ok((symbols, state)) => {
            detail.symbols = symbols;
            detail.symbols_state = state;
        }
        Err(cause) => {
            let reason = gap(cause, 0);
            detail.symbols_state = if reason == Reason::ParseError {
                SymbolsState::ParseError
            } else {
                SymbolsState::NotSupported
            };
            // The import reader already lists a file that does not parse.
            if reason != Reason::ParseError || reader(grammar).is_none() {
                detail.unknown = Some(reason);
            }
        }
    }
    detail
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_lookup_without_an_answer_is_unknown() {
        let empty = Resolved::default().settled();
        assert_eq!(empty.unknown, [Reason::UnresolvedImport]);
        let external = Resolved {
            external: 1,
            ..Resolved::default()
        };
        assert_eq!(external.clone().settled(), external);
        let own = Resolved {
            targets: vec![RepoPath::new("a.ts").unwrap()],
            ..Resolved::default()
        };
        assert_eq!(own.clone().settled(), own);
    }

    #[test]
    fn a_passage_is_an_importer_but_no_way_to_the_second_hop() {
        let link = |target| Link {
            line: 1,
            target,
            names: BTreeSet::new(),
        };
        let links = |first| Links {
            edges: [(("b", "a"), first), (("c", "b"), true)]
                .map(|((from, to), target)| ((from.to_owned(), to.to_owned()), link(target)))
                .into(),
            ..Links::default()
        };
        let changed = BTreeSet::from(["a"]);
        let hops = |first| {
            links(first)
                .hops(&changed, &changed)
                .into_values()
                .collect::<Vec<_>>()
        };
        assert_eq!(hops(false), [1]);
        assert_eq!(hops(true), [1, 2]);

        let mut second = links(true);
        let edge = ("c".to_owned(), "b".to_owned());
        second.edges.insert(edge, link(false));
        assert_eq!(second.hops(&changed, &changed).len(), 1);
    }
}
