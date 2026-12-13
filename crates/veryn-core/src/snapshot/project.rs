//! Immutable whole-project inputs for universal coverage (spec §5.1, §10.4).
//!
//! A [`ProjectSnapshot`] lists every non-directory entry under a capture root exactly
//! once, with the route its name selects and what capture did with it. Only entries on
//! a grammar route are read, each at most once, as raw bytes. Every other entry stays
//! visible without being opened:
//! - a TypeScript declaration file ([`Route::Declaration`]);
//! - recognized code with no grammar ([`Route::UnsupportedLanguage`]): `.sql`, `.vue`,
//!   `.svelte`, `.astro`;
//! - an exact documentation, oracle or metadata name ([`Route::NonSource`]), listed
//!   separately from skips;
//! - anything else, including hidden and extensionless names ([`Route::Unknown`]), with
//!   its original suffix.
//!
//! Routes come from two layers. An injected classifier claims registered grammar and
//! declaration paths ([`SourceRoute`]); [`route_for`] applies the fixed layers below it.
//! This crate never names a parser registry.
//!
//! The digest is BLAKE3 in key-derivation mode ([`PROJECT_DIGEST_CONTEXT`]) over the
//! compact canonical manifest, which carries its own schema version. It covers the
//! optional policy (path, length, raw digest, or `null` when absent), every entry
//! (route, status, and for captured bytes their length and plain BLAKE3) and every
//! excluded directory. It leaves out the absolute root and the capture options.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::sync::Arc;

use super::{CapturedPath, PolicySource, ReadErrorKind};
use crate::canon::{ToCanonical, ValueWriter, Written, to_compact_string};
use crate::id::{ContentDigest, RepoPath, RepoPathError};

/// Key-derivation context of [`ProjectSnapshot::digest`]. Distinct from the strict
/// snapshot context, so the two digests never coincide.
pub const PROJECT_DIGEST_CONTEXT: &str = "veryn 2026-12 project snapshot v1";

/// Schema tag written as the first member of the digest manifest.
pub const PROJECT_MANIFEST_SCHEMA: &str = "veryn.project_snapshot/1";

/// The one policy path whose absence selects no-policy mode.
pub const DEFAULT_POLICY_PATH: &str = "policy.toml";

/// Longest accepted [`GrammarId`], in bytes.
pub const MAX_GRAMMAR_ID_LEN: usize = 32;

/// The identifier of a registered grammar, such as `python` or `cpp`: 1 to
/// [`MAX_GRAMMAR_ID_LEN`] bytes, an ASCII lowercase letter followed by lowercase
/// letters, digits or `_`. Core never checks it against a registry.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct GrammarId(Arc<str>);

/// Why text is not a [`GrammarId`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum GrammarIdError {
    /// Empty or longer than [`MAX_GRAMMAR_ID_LEN`].
    #[error("grammar id must be 1 to 32 bytes")]
    Length,
    /// Not a lowercase letter followed by lowercase letters, digits or `_`.
    #[error("grammar id must match [a-z][a-z0-9_]*")]
    Character,
}

impl GrammarId {
    /// Validates a grammar identifier.
    pub fn new(id: &str) -> Result<Self, GrammarIdError> {
        if id.is_empty() || id.len() > MAX_GRAMMAR_ID_LEN {
            return Err(GrammarIdError::Length);
        }
        let mut bytes = id.bytes();
        let first_ok = bytes.next().is_some_and(|b| b.is_ascii_lowercase());
        let rest_ok = bytes.all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_');
        if !(first_ok && rest_ok) {
            return Err(GrammarIdError::Character);
        }
        Ok(Self(Arc::from(id)))
    }

    /// The identifier text.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for GrammarId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl fmt::Debug for GrammarId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "GrammarId({:?})", &*self.0)
    }
}

impl ToCanonical for GrammarId {
    fn write_canonical(&self, out: ValueWriter<'_>) -> Written {
        out.str(&self.0)
    }
}

/// What an injected classifier may claim for a valid path. Anything it does not claim
/// falls through to the fixed layers of [`route_for`].
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SourceRoute {
    /// Source parsed by the named grammar; capture reads it.
    Grammar(GrammarId),
    /// A TypeScript declaration file; listed, never opened.
    Declaration,
}

/// The injected classifier: claims registered grammar and declaration paths. It sees
/// only valid paths and never the filesystem; `None` leaves a path to [`route_for`].
pub type Classifier = dyn Fn(&RepoPath) -> Option<SourceRoute> + Send + Sync;

/// Recognized source code with no grammar. Listed, never opened.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum UnsupportedLanguage {
    /// `.sql`
    Sql,
    /// `.vue`
    Vue,
    /// `.svelte`
    Svelte,
    /// `.astro`
    Astro,
}

impl UnsupportedLanguage {
    /// Every unsupported language, in canonical order.
    pub const ALL: [Self; 4] = [Self::Sql, Self::Vue, Self::Svelte, Self::Astro];

    /// The canonical spelling, which is also the lowercase suffix that selects it.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Sql => "sql",
            Self::Vue => "vue",
            Self::Svelte => "svelte",
            Self::Astro => "astro",
        }
    }

    /// The language a suffix selects, compared ASCII case-insensitively.
    pub fn from_suffix(suffix: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|language| suffix.eq_ignore_ascii_case(language.as_str()))
    }
}

/// A file that is not source code, recognized by its exact name. Listed separately,
/// never opened, never counted as unsupported.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum NonSourceKind {
    /// Prose: [`DOCUMENTATION_NAMES`] or a [`DOCUMENTATION_SUFFIXES`] suffix.
    Documentation,
    /// Recorded expected analysis output: [`ORACLE_NAMES`].
    Oracle,
    /// Build, package and tool metadata: [`METADATA_NAMES`].
    Metadata,
}

impl NonSourceKind {
    /// The canonical spelling.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Documentation => "documentation",
            Self::Oracle => "oracle",
            Self::Metadata => "metadata",
        }
    }
}

/// Exact file names (case-sensitive) that are documentation.
pub const DOCUMENTATION_NAMES: [&str; 13] = [
    "AUTHORS",
    "CHANGELOG",
    "CHANGES",
    "CONTRIBUTORS",
    "COPYING",
    "LICENSE",
    "LICENSE-APACHE",
    "LICENSE-MIT",
    "LICENSE.txt",
    "NOTICE",
    "README",
    "README.txt",
    "THIRD_PARTY_NOTICES",
];

/// Markup suffixes (ASCII case-insensitive) that are documentation. None of them is an
/// executable or templated source format.
pub const DOCUMENTATION_SUFFIXES: [&str; 4] = ["adoc", "markdown", "md", "rst"];

/// Exact file names (case-sensitive) of recorded expected analysis output.
pub const ORACLE_NAMES: [&str; 2] = ["expected.json", "expected.summary"];

/// Exact file names (case-sensitive) of build, package and tool metadata. Only data
/// formats: a manifest that is itself code (`Gemfile`, `setup.py`, `build.gradle`,
/// `Package.swift`, `mix.exs`) is not listed. No suffix rule covers `.json` or `.toml`.
pub const METADATA_NAMES: [&str; 38] = [
    ".dockerignore",
    ".editorconfig",
    ".gitattributes",
    ".gitignore",
    ".gitmodules",
    ".npmrc",
    ".nvmrc",
    ".python-version",
    ".rustfmt.toml",
    "CODEOWNERS",
    "Cargo.lock",
    "Cargo.toml",
    "Package.resolved",
    "Pipfile.lock",
    "clippy.toml",
    "composer.json",
    "composer.lock",
    "deny.toml",
    "go.mod",
    "go.sum",
    "go.work",
    "go.work.sum",
    "jsconfig.json",
    "mix.lock",
    "npm-shrinkwrap.json",
    "package-lock.json",
    "package.json",
    "pnpm-lock.yaml",
    "pnpm-workspace.yaml",
    "poetry.lock",
    "policy.draft.toml",
    "pubspec.lock",
    "pubspec.yaml",
    "pyproject.toml",
    "rust-toolchain",
    "rust-toolchain.toml",
    "rustfmt.toml",
    "tsconfig.json",
];

/// The non-source category of a file name, if any.
pub fn non_source_kind(name: &str) -> Option<NonSourceKind> {
    if ORACLE_NAMES.contains(&name) {
        return Some(NonSourceKind::Oracle);
    }
    if METADATA_NAMES.contains(&name) {
        return Some(NonSourceKind::Metadata);
    }
    if DOCUMENTATION_NAMES.contains(&name) {
        return Some(NonSourceKind::Documentation);
    }
    let suffix = name_suffix(name)?;
    DOCUMENTATION_SUFFIXES
        .iter()
        .any(|doc| suffix.eq_ignore_ascii_case(doc))
        .then_some(NonSourceKind::Documentation)
}

/// The route a path's name selects.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Route {
    /// Source parsed by the named grammar. Capture reads it.
    Grammar(GrammarId),
    /// A TypeScript declaration file.
    Declaration,
    /// Recognized code with no grammar.
    UnsupportedLanguage(UnsupportedLanguage),
    /// Not source code, by exact name.
    NonSource(NonSourceKind),
    /// Anything else. `suffix` is the original text after the last `.` of the name, or
    /// `None` when the name has no `.` ([`name_suffix`]).
    Unknown {
        /// The original suffix, case preserved.
        suffix: Option<String>,
    },
}

impl Route {
    /// The canonical spelling: `grammar:<id>`, `declaration`, `unsupported:<language>`,
    /// `non_source:<kind>` or `unknown`. The suffix of an unknown route is not part of
    /// it; the path that keys the entry already holds it.
    pub fn canonical(&self) -> String {
        match self {
            Self::Grammar(id) => format!("grammar:{id}"),
            Self::Declaration => "declaration".to_owned(),
            Self::UnsupportedLanguage(language) => format!("unsupported:{}", language.as_str()),
            Self::NonSource(kind) => format!("non_source:{}", kind.as_str()),
            Self::Unknown { .. } => "unknown".to_owned(),
        }
    }

    /// The grammar, for a grammar route.
    pub fn grammar(&self) -> Option<&GrammarId> {
        match self {
            Self::Grammar(id) => Some(id),
            _ => None,
        }
    }
}

impl From<SourceRoute> for Route {
    fn from(route: SourceRoute) -> Self {
        match route {
            SourceRoute::Grammar(id) => Self::Grammar(id),
            SourceRoute::Declaration => Self::Declaration,
        }
    }
}

impl ToCanonical for Route {
    fn write_canonical(&self, out: ValueWriter<'_>) -> Written {
        out.str(&self.canonical())
    }
}

/// The last `/`-separated segment of a path.
pub fn file_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

/// The text after the last `.` of a file name, or `None` when the name has no `.`
/// (`Makefile`). This is the grammar registry's spelling: a leading dot counts, so
/// `.env` has the suffix `env` and `.sql` the suffix `sql`; `x.` has the empty suffix.
pub fn name_suffix(name: &str) -> Option<&str> {
    name.rfind('.').map(|dot| &name[dot + 1..])
}

/// The route of a valid path: the classifier's claim if it made one, otherwise an
/// unsupported language by suffix, otherwise a non-source name, otherwise unknown.
pub fn route_for(path: &RepoPath, claimed: Option<SourceRoute>) -> Route {
    if let Some(route) = claimed {
        return route.into();
    }
    let name = file_name(path.as_str());
    let suffix = name_suffix(name);
    if let Some(language) = suffix.and_then(UnsupportedLanguage::from_suffix) {
        return Route::UnsupportedLanguage(language);
    }
    if let Some(kind) = non_source_kind(name) {
        return Route::NonSource(kind);
    }
    Route::Unknown {
        suffix: suffix.map(str::to_owned),
    }
}

/// Why a path cannot be a [`RepoPath`]. Such an entry is never classified or opened.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum InvalidPathReason {
    /// The path is not valid UTF-8.
    NonUtf8Path,
    /// The path is valid UTF-8 but not portable (it contains a backslash).
    UnportablePath,
}

impl InvalidPathReason {
    /// The reason raw relative-path bytes are not a [`RepoPath`], or `None` when they
    /// are one. Any other defect (empty, NUL, absolute, empty or dot segment) cannot come
    /// from a directory walk and is returned as the error.
    pub fn of_bytes(bytes: &[u8]) -> Result<Option<Self>, RepoPathError> {
        match RepoPath::from_bytes(bytes) {
            Ok(_) => Ok(None),
            Err(RepoPathError::NonUtf8) => Ok(Some(Self::NonUtf8Path)),
            Err(RepoPathError::Backslash) => Ok(Some(Self::UnportablePath)),
            Err(error) => Err(error),
        }
    }
}

/// Why a grammar-route entry has no captured bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum UnreadReason {
    /// Larger than the size cap. Only `cap + 1` bytes were read.
    TooLarge,
    /// Not opened or not readable. A non-regular entry is never opened.
    ReadError(ReadErrorKind),
}

/// Raw bytes of a grammar-route file, read once. Not required to be UTF-8.
#[derive(Clone, PartialEq, Eq)]
pub struct SourceFile {
    grammar: GrammarId,
    bytes: Arc<[u8]>,
    digest: ContentDigest,
}

impl SourceFile {
    /// Wraps captured bytes; the digest is plain BLAKE3 of them.
    pub fn new(grammar: GrammarId, bytes: impl Into<Arc<[u8]>>) -> Self {
        let bytes = bytes.into();
        let digest = ContentDigest::of_bytes(&bytes);
        Self {
            grammar,
            bytes,
            digest,
        }
    }

    /// The grammar route that selected it.
    pub fn grammar(&self) -> &GrammarId {
        &self.grammar
    }

    /// The captured bytes.
    pub fn bytes(&self) -> &Arc<[u8]> {
        &self.bytes
    }

    /// The bytes as text, when they are valid UTF-8.
    pub fn text(&self) -> Option<&str> {
        std::str::from_utf8(&self.bytes).ok()
    }

    /// Plain BLAKE3 of the bytes.
    pub fn digest(&self) -> &ContentDigest {
        &self.digest
    }

    /// Length in bytes.
    pub fn len(&self) -> u64 {
        self.bytes.len() as u64
    }

    /// Whether no bytes were captured.
    pub fn is_empty(&self) -> bool {
        self.bytes.is_empty()
    }
}

impl fmt::Debug for SourceFile {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SourceFile")
            .field("grammar", &self.grammar)
            .field("length", &self.len())
            .field("digest", &self.digest)
            .finish()
    }
}

/// One listed non-directory entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProjectEntry {
    /// A grammar-route regular file, read once.
    Captured(SourceFile),
    /// A grammar-route entry with no captured bytes.
    Unread {
        /// The grammar its name selects.
        grammar: GrammarId,
        /// Why it has no bytes.
        reason: UnreadReason,
    },
    /// A symbolic link, never followed, with the route its own name selects.
    Symlink(Route),
    /// Listed and never opened. The route is never a grammar route.
    NotOpened(Route),
    /// A path that is not a [`RepoPath`]. Never classified or opened.
    InvalidPath(InvalidPathReason),
}

/// The skip reason of an entry that has no captured bytes and is not non-source.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ProjectSkipReason {
    /// The path is not valid UTF-8.
    NonUtf8Path,
    /// The path is not portable.
    UnportablePath,
    /// A symbolic link.
    Symlink,
    /// A TypeScript declaration file.
    Declaration,
    /// Recognized code with no grammar.
    UnsupportedLanguage,
    /// An unrecognized suffix or extensionless name.
    UnknownLanguage,
    /// Larger than the size cap.
    TooLarge,
    /// A grammar-route entry that was not opened or could not be read.
    ReadError(ReadErrorKind),
}

impl ProjectSkipReason {
    /// The reason's one canonical spelling.
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::NonUtf8Path => "non_utf8_path",
            Self::UnportablePath => "unportable_path",
            Self::Symlink => "symlink",
            Self::Declaration => "declaration_file",
            Self::UnsupportedLanguage => "unsupported_language",
            Self::UnknownLanguage => "unknown_language",
            Self::TooLarge => "too_large",
            Self::ReadError(ReadErrorKind::PermissionDenied) => "read_error:permission_denied",
            Self::ReadError(ReadErrorKind::NotFound) => "read_error:not_found",
            Self::ReadError(ReadErrorKind::NotRegularFile) => "read_error:not_regular_file",
            Self::ReadError(ReadErrorKind::Other) => "read_error:other",
        }
    }
}

impl fmt::Display for ProjectSkipReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl ProjectEntry {
    /// The route its name selects; `None` for an invalid path.
    pub fn route(&self) -> Option<Route> {
        match self {
            Self::Captured(file) => Some(Route::Grammar(file.grammar.clone())),
            Self::Unread { grammar, .. } => Some(Route::Grammar(grammar.clone())),
            Self::Symlink(route) | Self::NotOpened(route) => Some(route.clone()),
            Self::InvalidPath(_) => None,
        }
    }

    /// The captured file, if any.
    pub fn source(&self) -> Option<&SourceFile> {
        match self {
            Self::Captured(file) => Some(file),
            _ => None,
        }
    }

    /// The non-source category, for an unopened non-source entry.
    pub fn non_source(&self) -> Option<NonSourceKind> {
        match self {
            Self::NotOpened(Route::NonSource(kind)) => Some(*kind),
            _ => None,
        }
    }

    /// Why the entry has no bytes; `None` for captured and non-source entries.
    pub fn skip_reason(&self) -> Option<ProjectSkipReason> {
        Some(match self {
            Self::Captured(_) | Self::NotOpened(Route::NonSource(_)) => return None,
            Self::Unread {
                reason: UnreadReason::TooLarge,
                ..
            } => ProjectSkipReason::TooLarge,
            Self::Unread {
                reason: UnreadReason::ReadError(kind),
                ..
            } => ProjectSkipReason::ReadError(*kind),
            Self::Symlink(_) => ProjectSkipReason::Symlink,
            Self::NotOpened(Route::Declaration) => ProjectSkipReason::Declaration,
            Self::NotOpened(Route::UnsupportedLanguage(_)) => {
                ProjectSkipReason::UnsupportedLanguage
            }
            // A grammar route is rejected by `ProjectSnapshot::new`.
            Self::NotOpened(Route::Unknown { .. } | Route::Grammar(_)) => {
                ProjectSkipReason::UnknownLanguage
            }
            Self::InvalidPath(InvalidPathReason::NonUtf8Path) => ProjectSkipReason::NonUtf8Path,
            Self::InvalidPath(InvalidPathReason::UnportablePath) => {
                ProjectSkipReason::UnportablePath
            }
        })
    }

    /// The status spelling written in the digest manifest.
    fn status(&self) -> &'static str {
        match self {
            Self::Captured(_) => "captured",
            Self::NotOpened(_) => "not_opened",
            _ => self.skip_reason().map_or("", |reason| reason.as_str()),
        }
    }
}

impl ToCanonical for ProjectEntry {
    fn write_canonical(&self, out: ValueWriter<'_>) -> Written {
        out.object(|members| {
            members.field("route", &self.route());
            members.field("status", self.status());
            if let Self::Captured(file) = self {
                members.field("length", &file.len());
                members.field("digest", &file.digest);
            }
        })
    }
}

/// Why entries do not form a [`ProjectSnapshot`].
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ProjectSnapshotError {
    /// An entry with a route is keyed by a path that is not a [`RepoPath`], or an
    /// invalid-path entry by one that is, by one no walk produces (empty, NUL, absolute,
    /// empty or dot segment), or with the wrong reason.
    #[error("entry '{0}' does not match its path validity")]
    PathValidity(CapturedPath),
    /// An unopened entry carries a grammar route.
    #[error("entry '{0}' has a grammar route but was not opened")]
    UnopenedGrammar(CapturedPath),
    /// The policy file is also listed as an entry.
    #[error("policy file '{0}' is listed as an entry")]
    PolicyListed(CapturedPath),
    /// A path is both an entry and an excluded directory.
    #[error("'{0}' is both an entry and an excluded directory")]
    EntryExcluded(CapturedPath),
    /// An unknown route's suffix is not the suffix of the path that keys it.
    #[error("entry '{0}' has an unknown route with another suffix")]
    UnknownSuffix(CapturedPath),
}

/// One immutable capture of a project directory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectSnapshot {
    policy: Option<PolicySource>,
    entries: BTreeMap<CapturedPath, ProjectEntry>,
    excluded_dirs: BTreeSet<CapturedPath>,
    digest: ContentDigest,
}

impl ProjectSnapshot {
    /// Assembles a project snapshot, checks its invariants and computes its digest.
    pub fn new(
        policy: Option<PolicySource>,
        entries: BTreeMap<CapturedPath, ProjectEntry>,
        excluded_dirs: BTreeSet<CapturedPath>,
    ) -> Result<Self, ProjectSnapshotError> {
        for (path, entry) in &entries {
            let invalid = InvalidPathReason::of_bytes(&path.to_bytes());
            let consistent = match entry {
                ProjectEntry::InvalidPath(reason) => invalid == Ok(Some(*reason)),
                _ => invalid == Ok(None),
            };
            if !consistent {
                return Err(ProjectSnapshotError::PathValidity(path.clone()));
            }
            if let ProjectEntry::NotOpened(Route::Unknown { suffix })
            | ProjectEntry::Symlink(Route::Unknown { suffix }) = entry
            {
                // The path is a valid `RepoPath` here, so its text is its exact name.
                if suffix.as_deref() != captured_suffix(path) {
                    return Err(ProjectSnapshotError::UnknownSuffix(path.clone()));
                }
            }
            if matches!(entry, ProjectEntry::NotOpened(Route::Grammar(_))) {
                return Err(ProjectSnapshotError::UnopenedGrammar(path.clone()));
            }
            if excluded_dirs.contains(path) {
                return Err(ProjectSnapshotError::EntryExcluded(path.clone()));
            }
        }
        if let Some(policy) = &policy {
            let key = CapturedPath::from_bytes(policy.path().as_str().as_bytes());
            if entries.contains_key(&key) {
                return Err(ProjectSnapshotError::PolicyListed(key));
            }
        }
        let digest = project_digest(&Manifest {
            policy: &policy,
            entries: &entries,
            excluded_dirs: &excluded_dirs,
        });
        Ok(Self {
            policy,
            entries,
            excluded_dirs,
            digest,
        })
    }

    /// The policy file, or `None` when the default policy path is absent.
    pub fn policy(&self) -> Option<&PolicySource> {
        self.policy.as_ref()
    }

    /// Every listed non-directory entry, by raw path.
    pub fn entries(&self) -> &BTreeMap<CapturedPath, ProjectEntry> {
        &self.entries
    }

    /// Captured grammar-route files, in path order.
    pub fn files(&self) -> impl Iterator<Item = (&CapturedPath, &SourceFile)> {
        self.entries
            .iter()
            .filter_map(|(path, entry)| entry.source().map(|file| (path, file)))
    }

    /// Entries with no captured bytes that are not non-source, with their reason.
    pub fn skipped(&self) -> impl Iterator<Item = (&CapturedPath, ProjectSkipReason)> {
        self.entries
            .iter()
            .filter_map(|(path, entry)| entry.skip_reason().map(|reason| (path, reason)))
    }

    /// Unopened non-source entries, with their category.
    pub fn non_source(&self) -> impl Iterator<Item = (&CapturedPath, NonSourceKind)> {
        self.entries
            .iter()
            .filter_map(|(path, entry)| entry.non_source().map(|kind| (path, kind)))
    }

    /// Top paths of excluded directory subtrees. Nothing below them was listed.
    pub fn excluded_dirs(&self) -> &BTreeSet<CapturedPath> {
        &self.excluded_dirs
    }

    /// The versioned digest of the manifest ([`PROJECT_DIGEST_CONTEXT`]).
    pub fn digest(&self) -> &ContentDigest {
        &self.digest
    }

    /// The compact canonical manifest the digest is taken over.
    pub fn manifest(&self) -> String {
        to_compact_string(&Manifest {
            policy: &self.policy,
            entries: &self.entries,
            excluded_dirs: &self.excluded_dirs,
        })
    }
}

/// The suffix of a captured path's final name, in its escaped text form.
pub fn captured_suffix(path: &CapturedPath) -> Option<&str> {
    name_suffix(file_name(path.as_str()))
}

struct Manifest<'a> {
    policy: &'a Option<PolicySource>,
    entries: &'a BTreeMap<CapturedPath, ProjectEntry>,
    excluded_dirs: &'a BTreeSet<CapturedPath>,
}

impl ToCanonical for Manifest<'_> {
    fn write_canonical(&self, out: ValueWriter<'_>) -> Written {
        out.object(|members| {
            members.field("schema", PROJECT_MANIFEST_SCHEMA);
            members.field("policy", self.policy);
            members.field("entries", self.entries);
            members.field("excluded_dirs", self.excluded_dirs);
        })
    }
}

fn project_digest(manifest: &Manifest<'_>) -> ContentDigest {
    let mut hasher = blake3::Hasher::new_derive_key(PROJECT_DIGEST_CONTEXT);
    hasher.update(to_compact_string(manifest).as_bytes());
    ContentDigest::from_bytes(*hasher.finalize().as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(text: &str) -> GrammarId {
        GrammarId::new(text).unwrap()
    }

    fn path(text: &str) -> RepoPath {
        RepoPath::new(text).unwrap()
    }

    fn key(bytes: &[u8]) -> CapturedPath {
        CapturedPath::from_bytes(bytes)
    }

    fn unknown(suffix: Option<&str>) -> Route {
        Route::Unknown {
            suffix: suffix.map(str::to_owned),
        }
    }

    #[test]
    fn grammar_ids_are_validated() {
        for ok in ["c", "cpp", "csharp", "typescript", "a_1", &"a".repeat(32)] {
            assert_eq!(GrammarId::new(ok).unwrap().as_str(), ok);
        }
        assert_eq!(GrammarId::new(""), Err(GrammarIdError::Length));
        assert_eq!(GrammarId::new(&"a".repeat(33)), Err(GrammarIdError::Length));
        for bad in ["C", "1c", "_c", "c-sharp", "c#", "type script", "\u{e9}"] {
            assert_eq!(GrammarId::new(bad), Err(GrammarIdError::Character), "{bad}");
        }
    }

    #[test]
    fn suffixes_keep_original_text() {
        let cases: [(&str, Option<&str>); 11] = [
            ("a.py", Some("py")),
            ("a.PY", Some("PY")),
            ("a.d.ts", Some("ts")),
            ("x.", Some("")),
            (".env", Some("env")),
            (".sql", Some("sql")),
            ("..", Some("")),
            (".eslintrc.js", Some("js")),
            ("Makefile", None),
            ("dir.v1/Makefile", None),
            ("dir/a.tar.gz", Some("gz")),
        ];
        for (text, suffix) in cases {
            assert_eq!(name_suffix(file_name(text)), suffix, "{text}");
        }
        assert_eq!(captured_suffix(&key(b"a/b\\c.Q\xff")), Some("Q\\xff"));
        assert_eq!(captured_suffix(&key(b"d.x/\xffname")), None);
    }

    #[test]
    fn a_classifier_claim_wins_over_every_fixed_layer() {
        let claims = [
            ("q.sql", SourceRoute::Grammar(id("sqlite"))),
            ("README.md", SourceRoute::Grammar(id("markdown"))),
            ("expected.json", SourceRoute::Declaration),
            ("noext", SourceRoute::Grammar(id("bash"))),
        ];
        for (text, claim) in claims {
            assert_eq!(
                route_for(&path(text), Some(claim.clone())),
                Route::from(claim),
                "{text}"
            );
        }
    }

    #[test]
    fn fixed_layers_route_unclaimed_paths() {
        use NonSourceKind::{Documentation, Metadata, Oracle};
        let cases: Vec<(&str, Route)> = vec![
            (
                "db/q.sql",
                Route::UnsupportedLanguage(UnsupportedLanguage::Sql),
            ),
            (
                "db/Q.SQL",
                Route::UnsupportedLanguage(UnsupportedLanguage::Sql),
            ),
            (
                "ui/a.vue",
                Route::UnsupportedLanguage(UnsupportedLanguage::Vue),
            ),
            (
                "ui/a.Svelte",
                Route::UnsupportedLanguage(UnsupportedLanguage::Svelte),
            ),
            (
                "ui/a.astro",
                Route::UnsupportedLanguage(UnsupportedLanguage::Astro),
            ),
            ("README.md", Route::NonSource(Documentation)),
            ("docs/guide.MD", Route::NonSource(Documentation)),
            ("docs/x.rst", Route::NonSource(Documentation)),
            ("LICENSE", Route::NonSource(Documentation)),
            ("fx/expected.json", Route::NonSource(Oracle)),
            ("fx/expected.summary", Route::NonSource(Oracle)),
            ("Cargo.toml", Route::NonSource(Metadata)),
            ("web/package.json", Route::NonSource(Metadata)),
            (".gitignore", Route::NonSource(Metadata)),
            // Never by suffix alone: other JSON and TOML stay unknown and visible.
            ("src/data.json", unknown(Some("json"))),
            ("fx/policy.toml", unknown(Some("toml"))),
            ("Expected.json", unknown(Some("json"))),
            ("package.JSON", unknown(Some("JSON"))),
            ("readme", unknown(None)),
            ("docs/page.mdx", unknown(Some("mdx"))),
            // Manifests that are code are not metadata.
            ("Gemfile", unknown(None)),
            ("setup.py", unknown(Some("py"))),
            // Hidden, extensionless and empty-suffix names stay visible.
            (".env", unknown(Some("env"))),
            ("cfg/.py", unknown(Some("py"))),
            ("bin/run", unknown(None)),
            ("x.", unknown(Some(""))),
            ("a.weird", unknown(Some("weird"))),
            ("a.sql.bak", unknown(Some("bak"))),
            (".sql", Route::UnsupportedLanguage(UnsupportedLanguage::Sql)),
            (
                "db/.VUE",
                Route::UnsupportedLanguage(UnsupportedLanguage::Vue),
            ),
            (".md", Route::NonSource(Documentation)),
            (".gitattributes", Route::NonSource(Metadata)),
        ];
        for (text, expected) in cases {
            assert_eq!(route_for(&path(text), None), expected, "{text}");
        }
    }

    #[test]
    fn policy_draft_is_metadata_everywhere() {
        assert_eq!(
            non_source_kind("policy.draft.toml"),
            Some(NonSourceKind::Metadata)
        );
        for text in ["policy.draft.toml", "sub/dir/policy.draft.toml"] {
            assert_eq!(
                route_for(&path(text), None),
                Route::NonSource(NonSourceKind::Metadata),
                "{text}"
            );
        }
        for (text, suffix) in [
            ("Policy.draft.toml", "toml"),
            ("policy.draft.TOML", "TOML"),
            ("my.policy.draft.toml", "toml"),
            ("policy.drafts.toml", "toml"),
            ("policy.draft.toml.bak", "bak"),
            ("fx/policy.toml", "toml"),
        ] {
            assert_eq!(
                route_for(&path(text), None),
                unknown(Some(suffix)),
                "{text}"
            );
        }
    }

    #[test]
    fn non_source_tables_are_sorted_unique_and_never_cover_code() {
        for table in [
            &DOCUMENTATION_NAMES[..],
            &ORACLE_NAMES[..],
            &METADATA_NAMES[..],
            &DOCUMENTATION_SUFFIXES[..],
        ] {
            assert!(table.windows(2).all(|w| w[0] < w[1]), "{table:?}");
        }
        for name in METADATA_NAMES
            .iter()
            .chain(&ORACLE_NAMES)
            .chain(&DOCUMENTATION_NAMES)
        {
            let suffix = name_suffix(name).unwrap_or("");
            for code in [
                "js", "ts", "py", "rb", "go", "sh", "exs", "kts", "swift", "gradle",
            ] {
                assert_ne!(suffix, code, "{name}");
            }
        }
    }

    #[test]
    fn skip_reasons_have_one_spelling_each() {
        let reasons = [
            (ProjectSkipReason::NonUtf8Path, "non_utf8_path"),
            (ProjectSkipReason::UnportablePath, "unportable_path"),
            (ProjectSkipReason::Symlink, "symlink"),
            (ProjectSkipReason::Declaration, "declaration_file"),
            (
                ProjectSkipReason::UnsupportedLanguage,
                "unsupported_language",
            ),
            (ProjectSkipReason::UnknownLanguage, "unknown_language"),
            (ProjectSkipReason::TooLarge, "too_large"),
            (
                ProjectSkipReason::ReadError(ReadErrorKind::PermissionDenied),
                "read_error:permission_denied",
            ),
            (
                ProjectSkipReason::ReadError(ReadErrorKind::NotFound),
                "read_error:not_found",
            ),
            (
                ProjectSkipReason::ReadError(ReadErrorKind::NotRegularFile),
                "read_error:not_regular_file",
            ),
            (
                ProjectSkipReason::ReadError(ReadErrorKind::Other),
                "read_error:other",
            ),
        ];
        for (reason, spelling) in reasons {
            assert_eq!(reason.to_string(), spelling);
        }
    }

    fn golden() -> ProjectSnapshot {
        ProjectSnapshot::new(
            Some(PolicySource::new(path("policy.toml"), "abc")),
            BTreeMap::from([
                (
                    key(b"a.py"),
                    ProjectEntry::Captured(SourceFile::new(id("python"), &b""[..])),
                ),
                (
                    key(b"a\\b.go"),
                    ProjectEntry::InvalidPath(InvalidPathReason::UnportablePath),
                ),
                (
                    key(b"big.rs"),
                    ProjectEntry::Unread {
                        grammar: id("rust"),
                        reason: UnreadReason::TooLarge,
                    },
                ),
                (key(b"link.rb"), ProjectEntry::Symlink(unknown(Some("rb")))),
                (
                    key(b"README.md"),
                    ProjectEntry::NotOpened(Route::NonSource(NonSourceKind::Documentation)),
                ),
                (key(b"t.d.ts"), ProjectEntry::NotOpened(Route::Declaration)),
                (
                    key(b"x.vue"),
                    ProjectEntry::NotOpened(Route::UnsupportedLanguage(UnsupportedLanguage::Vue)),
                ),
                (key(b"y.zz"), ProjectEntry::NotOpened(unknown(Some("zz")))),
            ]),
            BTreeSet::from([key(b"node_modules")]),
        )
        .unwrap()
    }

    /// Written by hand from the documented manifest form.
    const GOLDEN_MANIFEST: &str = concat!(
        r#"{"schema":"veryn.project_snapshot/1","#,
        r#""policy":{"path":"policy.toml","length":3,"#,
        r#""raw_digest":"b3:6437b3ac38465133ffb63b75273a8db548c558465d79db03fd359c6cd5bd9d85"},"#,
        r#""entries":{"#,
        r#""README.md":{"route":"non_source:documentation","status":"not_opened"},"#,
        r#""a.py":{"route":"grammar:python","status":"captured","length":0,"#,
        r#""digest":"b3:af1349b9f5f9a1a6a0404dea36dcc9499bcb25c9adc112b7cc9a93cae41f3262"},"#,
        r#""a\\\\b.go":{"route":null,"status":"unportable_path"},"#,
        r#""big.rs":{"route":"grammar:rust","status":"too_large"},"#,
        r#""link.rb":{"route":"unknown","status":"symlink"},"#,
        r#""t.d.ts":{"route":"declaration","status":"not_opened"},"#,
        r#""x.vue":{"route":"unsupported:vue","status":"not_opened"},"#,
        r#""y.zz":{"route":"unknown","status":"not_opened"}},"#,
        r#""excluded_dirs":["node_modules"]}"#,
    );

    #[test]
    fn manifest_has_the_documented_form_and_derived_digest() {
        let snapshot = golden();
        assert_eq!(snapshot.manifest(), GOLDEN_MANIFEST);
        let expected = blake3::derive_key(PROJECT_DIGEST_CONTEXT, GOLDEN_MANIFEST.as_bytes());
        assert_eq!(snapshot.digest().as_bytes(), &expected);
        let legacy = blake3::derive_key(crate::id::contexts::SNAPSHOT, GOLDEN_MANIFEST.as_bytes());
        assert_ne!(snapshot.digest().as_bytes(), &legacy);
    }

    #[test]
    fn views_partition_the_entries() {
        let snapshot = golden();
        let files: Vec<&str> = snapshot.files().map(|(p, _)| p.as_str()).collect();
        assert_eq!(files, ["a.py"]);
        let non_source: Vec<(&str, NonSourceKind)> = snapshot
            .non_source()
            .map(|(p, k)| (p.as_str(), k))
            .collect();
        assert_eq!(non_source, [("README.md", NonSourceKind::Documentation)]);
        let skipped: Vec<(&str, ProjectSkipReason)> =
            snapshot.skipped().map(|(p, r)| (p.as_str(), r)).collect();
        assert_eq!(
            skipped,
            [
                ("a\\\\b.go", ProjectSkipReason::UnportablePath),
                ("big.rs", ProjectSkipReason::TooLarge),
                ("link.rb", ProjectSkipReason::Symlink),
                ("t.d.ts", ProjectSkipReason::Declaration),
                ("x.vue", ProjectSkipReason::UnsupportedLanguage),
                ("y.zz", ProjectSkipReason::UnknownLanguage),
            ]
        );
        assert_eq!(
            files.len() + non_source.len() + skipped.len(),
            snapshot.entries().len()
        );
        assert_eq!(snapshot.entries()[&key(b"a\\b.go")].route(), None);
        assert_eq!(
            snapshot.entries()[&key(b"big.rs")].route(),
            Some(Route::Grammar(id("rust")))
        );
    }

    #[test]
    fn invariants_are_checked() {
        let entry = |p: &[u8], e: ProjectEntry| BTreeMap::from([(key(p), e)]);
        let none = BTreeSet::new;
        let cases = [
            (
                entry(b"a\\b.py", ProjectEntry::NotOpened(unknown(Some("py")))),
                none(),
                None,
                ProjectSnapshotError::PathValidity(key(b"a\\b.py")),
            ),
            (
                entry(
                    b"ok.py",
                    ProjectEntry::InvalidPath(InvalidPathReason::UnportablePath),
                ),
                none(),
                None,
                ProjectSnapshotError::PathValidity(key(b"ok.py")),
            ),
            (
                entry(
                    b"\xff.py",
                    ProjectEntry::InvalidPath(InvalidPathReason::UnportablePath),
                ),
                none(),
                None,
                ProjectSnapshotError::PathValidity(key(b"\xff.py")),
            ),
            (
                entry(
                    b"",
                    ProjectEntry::InvalidPath(InvalidPathReason::UnportablePath),
                ),
                none(),
                None,
                ProjectSnapshotError::PathValidity(key(b"")),
            ),
            (
                entry(
                    b"a.py",
                    ProjectEntry::NotOpened(Route::Grammar(id("python"))),
                ),
                none(),
                None,
                ProjectSnapshotError::UnopenedGrammar(key(b"a.py")),
            ),
            (
                entry(b"lib", ProjectEntry::NotOpened(unknown(None))),
                BTreeSet::from([key(b"lib")]),
                None,
                ProjectSnapshotError::EntryExcluded(key(b"lib")),
            ),
            (
                entry(
                    b"policy.toml",
                    ProjectEntry::NotOpened(unknown(Some("toml"))),
                ),
                none(),
                Some(PolicySource::new(path("policy.toml"), "")),
                ProjectSnapshotError::PolicyListed(key(b"policy.toml")),
            ),
        ];
        let malformed: [&[u8]; 6] = [b"", b"a\0b", b"/abs", b"a//b", b"a/./b", b"a/../b"];
        for bytes in malformed {
            for entry in [
                ProjectEntry::InvalidPath(InvalidPathReason::UnportablePath),
                ProjectEntry::InvalidPath(InvalidPathReason::NonUtf8Path),
                ProjectEntry::NotOpened(unknown(None)),
            ] {
                assert_eq!(
                    ProjectSnapshot::new(None, BTreeMap::from([(key(bytes), entry)]), none()),
                    Err(ProjectSnapshotError::PathValidity(key(bytes)))
                );
            }
        }
        for (entries, excluded, policy, error) in cases {
            assert_eq!(ProjectSnapshot::new(policy, entries, excluded), Err(error));
        }
        // Without a policy, a `policy.toml` entry is an ordinary entry.
        assert!(
            ProjectSnapshot::new(
                None,
                entry(
                    b"policy.toml",
                    ProjectEntry::NotOpened(unknown(Some("toml")))
                ),
                none()
            )
            .is_ok()
        );
        assert!(
            ProjectSnapshot::new(
                None,
                entry(
                    b"\xff.py",
                    ProjectEntry::InvalidPath(InvalidPathReason::NonUtf8Path)
                ),
                none()
            )
            .is_ok()
        );
    }

    /// An unknown route keeps the exact last-dot suffix of the path that keys it, so two
    /// snapshots with one digest cannot differ in that suffix.
    #[test]
    fn project_unknown_suffix_invariant() {
        let build = |path: &[u8], entry: ProjectEntry| {
            ProjectSnapshot::new(None, BTreeMap::from([(key(path), entry)]), BTreeSet::new())
        };
        let forms: [fn(Route) -> ProjectEntry; 2] =
            [ProjectEntry::NotOpened, ProjectEntry::Symlink];
        let valid: [(&[u8], Option<&str>); 8] = [
            (b".env", Some("env")),
            (b"x.", Some("")),
            (b"Makefile", None),
            (b"A.ZZ", Some("ZZ")),
            (b"d.x/noext", None),
            (b"d/.Hidden.Rc", Some("Rc")),
            (b"a.sql.bak", Some("bak")),
            (b"dir/x..", Some("")),
        ];
        for form in forms {
            for (path, suffix) in valid {
                assert!(
                    build(path, form(unknown(suffix))).is_ok(),
                    "{:?} {suffix:?}",
                    key(path)
                );
            }
        }
        let invalid: [(&[u8], Option<&str>); 10] = [
            (b".env", Some("other")),
            (b".env", None),
            (b".env", Some(".env")),
            (b".env", Some("ENV")),
            (b"A.ZZ", Some("zz")),
            (b"x.", None),
            (b"Makefile", Some("")),
            (b"Makefile", Some("Makefile")),
            (b"d.x/noext", Some("x/noext")),
            (b"a.sql.bak", Some("sql.bak")),
        ];
        for form in forms {
            for (path, suffix) in invalid {
                assert_eq!(
                    build(path, form(unknown(suffix))),
                    Err(ProjectSnapshotError::UnknownSuffix(key(path))),
                    "{:?} {suffix:?}",
                    key(path)
                );
            }
        }
        // Every pairing of these paths and suffix values: only the path's own suffix,
        // in its exact case, is accepted.
        let paths = [
            ("x/y", None),
            ("d.with.dot/y", None),
            (".env", Some("env")),
            ("x.", Some("")),
            ("in/ß.É", Some("É")),
            ("x.y.last", Some("last")),
            ("a/b.X", Some("X")),
            (".x.", Some("")),
        ];
        let values = [
            None,
            Some(""),
            Some("env"),
            Some("É"),
            Some("é"),
            Some("X"),
            Some("x"),
            Some("last"),
            Some("y"),
            Some("other"),
        ];
        for form in forms {
            for (path, own) in paths {
                for value in values {
                    let result = build(path.as_bytes(), form(unknown(value)));
                    if value == own {
                        assert!(result.is_ok(), "{path} {value:?}");
                    } else {
                        assert_eq!(
                            result,
                            Err(ProjectSnapshotError::UnknownSuffix(key(path.as_bytes()))),
                            "{path} {value:?}"
                        );
                    }
                }
            }
        }
        // Path validity is checked first, and other routes carry no suffix.
        assert_eq!(
            build(b"a\\b.py", ProjectEntry::NotOpened(unknown(Some("other")))),
            Err(ProjectSnapshotError::PathValidity(key(b"a\\b.py")))
        );
        assert!(build(b".env", ProjectEntry::NotOpened(Route::Declaration)).is_ok());
        // The rejected snapshot would have had the digest of the valid one.
        let good = build(b".env", ProjectEntry::NotOpened(unknown(Some("env")))).unwrap();
        let golden = project_digest(&Manifest {
            policy: &None,
            entries: &BTreeMap::from([(
                key(b".env"),
                ProjectEntry::NotOpened(unknown(Some("other"))),
            )]),
            excluded_dirs: &BTreeSet::new(),
        });
        assert_eq!(&golden, good.digest());
    }

    #[test]
    fn digest_changes_with_policy_presence_routes_and_contents() {
        fn build(policy: Option<&str>, entry: ProjectEntry, excluded: &[&[u8]]) -> ContentDigest {
            *ProjectSnapshot::new(
                policy.map(|text| PolicySource::new(path("policy.toml"), text)),
                BTreeMap::from([(key(b"src/a.x"), entry)]),
                excluded.iter().map(|b| key(b)).collect(),
            )
            .unwrap()
            .digest()
        }
        let captured = |grammar: &str, bytes: &[u8]| {
            ProjectEntry::Captured(SourceFile::new(id(grammar), bytes))
        };
        let variants = [
            ("base", build(Some("p"), captured("python", b"x"), &[])),
            ("no policy", build(None, captured("python", b"x"), &[])),
            (
                "empty policy",
                build(Some(""), captured("python", b"x"), &[]),
            ),
            (
                "policy text",
                build(Some("q"), captured("python", b"x"), &[]),
            ),
            ("grammar", build(Some("p"), captured("ruby", b"x"), &[])),
            ("bytes", build(Some("p"), captured("python", b"y"), &[])),
            ("length", build(Some("p"), captured("python", b"xx"), &[])),
            (
                "too large",
                build(
                    Some("p"),
                    ProjectEntry::Unread {
                        grammar: id("python"),
                        reason: UnreadReason::TooLarge,
                    },
                    &[],
                ),
            ),
            (
                "read error",
                build(
                    Some("p"),
                    ProjectEntry::Unread {
                        grammar: id("python"),
                        reason: UnreadReason::ReadError(ReadErrorKind::NotRegularFile),
                    },
                    &[],
                ),
            ),
            (
                "symlink",
                build(Some("p"), ProjectEntry::Symlink(unknown(Some("x"))), &[]),
            ),
            (
                "unknown",
                build(Some("p"), ProjectEntry::NotOpened(unknown(Some("x"))), &[]),
            ),
            (
                "declaration",
                build(Some("p"), ProjectEntry::NotOpened(Route::Declaration), &[]),
            ),
            (
                "unsupported",
                build(
                    Some("p"),
                    ProjectEntry::NotOpened(Route::UnsupportedLanguage(UnsupportedLanguage::Sql)),
                    &[],
                ),
            ),
            (
                "non-source",
                build(
                    Some("p"),
                    ProjectEntry::NotOpened(Route::NonSource(NonSourceKind::Metadata)),
                    &[],
                ),
            ),
            (
                "excluded",
                build(Some("p"), captured("python", b"x"), &[b"target"]),
            ),
        ];
        let distinct: BTreeSet<ContentDigest> = variants.iter().map(|(_, d)| *d).collect();
        assert_eq!(distinct.len(), variants.len(), "{variants:?}");
    }

    #[test]
    fn source_files_keep_raw_bytes() {
        let file = SourceFile::new(id("go"), &b"\xff\xfepackage"[..]);
        assert_eq!(&**file.bytes(), b"\xff\xfepackage");
        assert_eq!(file.text(), None);
        assert_eq!(file.len(), 9);
        assert_eq!(*file.digest(), ContentDigest::of_bytes(b"\xff\xfepackage"));
        let bom = SourceFile::new(id("go"), "\u{feff}package".as_bytes());
        assert_eq!(bom.text(), Some("\u{feff}package"));
    }
}
