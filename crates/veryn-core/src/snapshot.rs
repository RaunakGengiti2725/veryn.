//! Immutable captured inputs (IMPLEMENTATION_PLAN.md §7.1, §10 A2; spec §5.1, §5.3, §10.4).
//!
//! A [`Snapshot`] holds every byte analysis may read. Capture builds it once and it never
//! refers back to the filesystem (invariant I2). Its digest is computed from its own
//! contents, so equal snapshots always have equal digests. The digest covers:
//! - each analyzed file: path, length, plain BLAKE3 of the text, and language;
//! - each skipped entry: escaped path and reason;
//! - each excluded directory;
//! - the policy file: path, length, and plain BLAKE3 of its text.
//!
//! It leaves out how the snapshot was taken: the absolute root and the capture options.
//! The policy's raw digest only identifies its bytes. The canonical policy version (A4)
//! is a different digest, taken over the parsed policy.
//!
//! [`project`] holds the universal whole-project capture, [`ProjectSnapshot`], which
//! lists every entry with its route and leaves the strict [`Snapshot`] unchanged.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::str::FromStr;
use std::sync::Arc;

use crate::canon::{CanonicalKey, ToCanonical, ValueWriter, Written};
use crate::id::{ContentDigest, RepoPath};

pub mod project;

pub use project::{
    Classifier, GrammarId, NonSourceKind, ProjectEntry, ProjectSkipReason, ProjectSnapshot,
    ProjectSnapshotError, Route, SourceFile, SourceRoute, UnsupportedLanguage,
};

/// A language with a registered frontend. Capture maps file extensions to languages
/// through its options; `veryn-core` never guesses a language.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Language {
    /// TypeScript (`.ts`, `.mts`, `.cts` from A7a; `.tsx` from A10b).
    TypeScript,
    /// JavaScript (from A10b).
    JavaScript,
    /// Python (from A13a).
    Python,
}

crate::canonical_unit_enum!(Language {
    TypeScript => "typescript",
    JavaScript => "javascript",
    Python => "python",
});

/// Why an analyzed file could not be read.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ReadErrorKind {
    /// The file exists but may not be read.
    PermissionDenied,
    /// The file disappeared between listing and reading.
    NotFound,
    /// The entry is not a regular file (a socket, FIFO, or device). It is never opened.
    NotRegularFile,
    /// Any other I/O error.
    Other,
}

/// Why a listed entry has no captured content (IMPLEMENTATION_PLAN.md §7.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SkipReason {
    /// Larger than the capture size cap.
    TooLarge,
    /// The contents are not valid UTF-8.
    NonUtf8,
    /// The path is not valid UTF-8.
    NonUtf8Path,
    /// The path is valid UTF-8 but not a [`RepoPath`] (it contains a backslash).
    UnportablePath,
    /// A symbolic link. Links are listed and never followed.
    Symlink,
    /// A TypeScript declaration file (`.d.ts`, `.d.mts`, `.d.cts`).
    DeclarationFile,
    /// Recognized source code with no registered frontend.
    UnsupportedLanguage,
    /// An analyzed file that could not be read.
    ReadError(ReadErrorKind),
}

impl SkipReason {
    /// The reason's one canonical spelling.
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::TooLarge => "too_large",
            Self::NonUtf8 => "non_utf8",
            Self::NonUtf8Path => "non_utf8_path",
            Self::UnportablePath => "unportable_path",
            Self::Symlink => "symlink",
            Self::DeclarationFile => "declaration_file",
            Self::UnsupportedLanguage => "unsupported_language",
            Self::ReadError(ReadErrorKind::PermissionDenied) => "read_error:permission_denied",
            Self::ReadError(ReadErrorKind::NotFound) => "read_error:not_found",
            Self::ReadError(ReadErrorKind::NotRegularFile) => "read_error:not_regular_file",
            Self::ReadError(ReadErrorKind::Other) => "read_error:other",
        }
    }
}

impl fmt::Display for SkipReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl ToCanonical for SkipReason {
    fn write_canonical(&self, out: ValueWriter<'_>) -> Written {
        out.str(self.as_str())
    }
}

/// The relative path of a skipped entry or excluded directory, as text.
///
/// A filesystem path can hold bytes that a [`RepoPath`] rejects: invalid UTF-8 or a
/// backslash. The text escapes them with a backslash, the one character a `RepoPath`
/// never contains:
/// - `\\` is a literal backslash;
/// - `\xHH`, with two lowercase hex digits, is a byte that is not part of valid UTF-8.
///
/// So the text of a valid `RepoPath` is unchanged, different byte strings always get
/// different text, and [`CapturedPath::to_bytes`] gives back the exact bytes. Parsing
/// accepts only text that this encoding produces.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CapturedPath(String);

/// Why text is not a [`CapturedPath`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum CapturedPathError {
    /// Escaping the decoded bytes does not give back the same text: a backslash that
    /// starts neither `\\` nor `\xHH`, uppercase hex, or an escaped byte that is valid
    /// UTF-8.
    #[error("captured path text is not in canonical escaped form")]
    NonCanonical,
}

impl CapturedPath {
    /// Escapes raw relative-path bytes.
    pub fn from_bytes(bytes: &[u8]) -> Self {
        let mut text = String::with_capacity(bytes.len());
        for chunk in bytes.utf8_chunks() {
            for ch in chunk.valid().chars() {
                if ch == '\\' {
                    text.push_str("\\\\");
                } else {
                    text.push(ch);
                }
            }
            for &byte in chunk.invalid() {
                text.push_str("\\x");
                text.push(char::from(HEX_DIGITS[usize::from(byte >> 4)]));
                text.push(char::from(HEX_DIGITS[usize::from(byte & 0x0f)]));
            }
        }
        Self(text)
    }

    /// The escaped text.
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// The exact path bytes this text was escaped from.
    pub fn to_bytes(&self) -> Vec<u8> {
        decode(&self.0)
    }
}

const HEX_DIGITS: &[u8; 16] = b"0123456789abcdef";

/// Undoes [`CapturedPath::from_bytes`]. Total: a backslash that starts no escape is kept
/// as is, and [`CapturedPath::from_str`] then rejects the text because escaping the
/// result does not give it back.
fn decode(text: &str) -> Vec<u8> {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\\' {
            if bytes.get(i + 1) == Some(&b'\\') {
                out.push(b'\\');
                i += 2;
                continue;
            }
            if bytes.get(i + 1) == Some(&b'x')
                && let (Some(high), Some(low)) = (
                    bytes.get(i + 2).and_then(|&b| hex_value(b)),
                    bytes.get(i + 3).and_then(|&b| hex_value(b)),
                )
            {
                out.push(high << 4 | low);
                i += 4;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    out
}

/// The value of a lowercase hex digit.
fn hex_value(digit: u8) -> Option<u8> {
    match digit {
        b'0'..=b'9' => Some(digit - b'0'),
        b'a'..=b'f' => Some(digit - b'a' + 10),
        _ => None,
    }
}

impl fmt::Display for CapturedPath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl fmt::Debug for CapturedPath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "CapturedPath({:?})", self.0)
    }
}

impl FromStr for CapturedPath {
    type Err = CapturedPathError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let path = Self::from_bytes(&decode(text));
        if path.0 == text {
            Ok(path)
        } else {
            Err(CapturedPathError::NonCanonical)
        }
    }
}

impl ToCanonical for CapturedPath {
    fn write_canonical(&self, out: ValueWriter<'_>) -> Written {
        out.str(&self.0)
    }
}

impl CanonicalKey for CapturedPath {
    fn as_key(&self) -> &str {
        &self.0
    }
}

/// One analyzed source file, read once into memory as UTF-8 text.
///
/// Its canonical form is its manifest entry (`length`, `digest`, `language`); the
/// digest stands for the text.
#[derive(Clone, PartialEq, Eq)]
pub struct FileEntry {
    text: Arc<str>,
    digest: ContentDigest,
    language: Language,
}

impl FileEntry {
    /// Wraps captured text; the digest is plain BLAKE3 of its bytes.
    pub fn new(text: impl Into<Arc<str>>, language: Language) -> Self {
        let text = text.into();
        let digest = ContentDigest::of_bytes(text.as_bytes());
        Self {
            text,
            digest,
            language,
        }
    }

    /// The file's text.
    pub fn text(&self) -> &Arc<str> {
        &self.text
    }

    /// Plain BLAKE3 of the text's bytes.
    pub fn digest(&self) -> &ContentDigest {
        &self.digest
    }

    /// The language its extension maps to.
    pub fn language(&self) -> Language {
        self.language
    }

    /// Length of the text in bytes.
    pub fn len(&self) -> u64 {
        self.text.len() as u64
    }

    /// Whether the text is empty.
    pub fn is_empty(&self) -> bool {
        self.text.is_empty()
    }
}

impl fmt::Debug for FileEntry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FileEntry")
            .field("length", &self.len())
            .field("digest", &self.digest)
            .field("language", &self.language)
            .finish()
    }
}

impl ToCanonical for FileEntry {
    fn write_canonical(&self, out: ValueWriter<'_>) -> Written {
        let FileEntry {
            text,
            digest,
            language,
        } = self;
        out.object(|members| {
            members.field("length", &(text.len() as u64));
            members.field("digest", digest);
            members.field("language", language);
        })
    }
}

/// The raw policy file. A4 parses and canonicalizes it.
///
/// Its canonical form is its manifest entry (`path`, `length`, `raw_digest`).
#[derive(Clone, PartialEq, Eq)]
pub struct PolicySource {
    path: RepoPath,
    text: Arc<str>,
    raw_digest: ContentDigest,
}

impl PolicySource {
    /// Wraps the policy text; the raw digest is plain BLAKE3 of its bytes.
    pub fn new(path: RepoPath, text: impl Into<Arc<str>>) -> Self {
        let text = text.into();
        let raw_digest = ContentDigest::of_bytes(text.as_bytes());
        Self {
            path,
            text,
            raw_digest,
        }
    }

    /// Where the policy file is, relative to the capture root.
    pub fn path(&self) -> &RepoPath {
        &self.path
    }

    /// The policy text.
    pub fn text(&self) -> &Arc<str> {
        &self.text
    }

    /// Plain BLAKE3 of the policy's bytes. Not the canonical policy version.
    pub fn raw_digest(&self) -> &ContentDigest {
        &self.raw_digest
    }

    /// Length of the text in bytes.
    pub fn len(&self) -> u64 {
        self.text.len() as u64
    }

    /// Whether the text is empty.
    pub fn is_empty(&self) -> bool {
        self.text.is_empty()
    }
}

impl fmt::Debug for PolicySource {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PolicySource")
            .field("path", &self.path)
            .field("length", &self.len())
            .field("raw_digest", &self.raw_digest)
            .finish()
    }
}

impl ToCanonical for PolicySource {
    fn write_canonical(&self, out: ValueWriter<'_>) -> Written {
        let PolicySource {
            path,
            text,
            raw_digest,
        } = self;
        out.object(|members| {
            members.field("path", path);
            members.field("length", &(text.len() as u64));
            members.field("raw_digest", raw_digest);
        })
    }
}

/// Every input analysis may read, captured once.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Snapshot {
    files: BTreeMap<RepoPath, FileEntry>,
    skipped: BTreeMap<CapturedPath, SkipReason>,
    excluded_dirs: BTreeSet<CapturedPath>,
    policy: PolicySource,
    digest: ContentDigest,
}

impl Snapshot {
    /// Assembles a snapshot and computes its digest from the contents.
    pub fn new(
        files: BTreeMap<RepoPath, FileEntry>,
        skipped: BTreeMap<CapturedPath, SkipReason>,
        excluded_dirs: BTreeSet<CapturedPath>,
        policy: PolicySource,
    ) -> Self {
        let digest = ContentDigest::snapshot(&Manifest {
            files: &files,
            skipped: &skipped,
            excluded_dirs: &excluded_dirs,
            policy: &policy,
        });
        Self {
            files,
            skipped,
            excluded_dirs,
            policy,
            digest,
        }
    }

    /// Analyzed files by path.
    pub fn files(&self) -> &BTreeMap<RepoPath, FileEntry> {
        &self.files
    }

    /// Listed entries that have no captured content, with the reason.
    pub fn skipped(&self) -> &BTreeMap<CapturedPath, SkipReason> {
        &self.skipped
    }

    /// Top paths of excluded directory subtrees. Nothing below them was read.
    pub fn excluded_dirs(&self) -> &BTreeSet<CapturedPath> {
        &self.excluded_dirs
    }

    /// The raw policy file.
    pub fn policy(&self) -> &PolicySource {
        &self.policy
    }

    /// Digest of the manifest ([`crate::id::contexts::SNAPSHOT`]).
    pub fn digest(&self) -> &ContentDigest {
        &self.digest
    }

    #[cfg(test)]
    fn manifest(&self) -> Manifest<'_> {
        Manifest {
            files: &self.files,
            skipped: &self.skipped,
            excluded_dirs: &self.excluded_dirs,
            policy: &self.policy,
        }
    }
}

/// The digest input: the snapshot without its digest.
struct Manifest<'a> {
    files: &'a BTreeMap<RepoPath, FileEntry>,
    skipped: &'a BTreeMap<CapturedPath, SkipReason>,
    excluded_dirs: &'a BTreeSet<CapturedPath>,
    policy: &'a PolicySource,
}

impl ToCanonical for Manifest<'_> {
    fn write_canonical(&self, out: ValueWriter<'_>) -> Written {
        let Manifest {
            files,
            skipped,
            excluded_dirs,
            policy,
        } = self;
        out.object(|members| {
            members.field("files", *files);
            members.field("skipped", *skipped);
            members.field("excluded_dirs", *excluded_dirs);
            members.field("policy", *policy);
        })
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;
    use crate::canon::to_compact_string;
    use crate::test_support::proptest_config;

    /// Published BLAKE3 test vectors for `""` and `"abc"`.
    const EMPTY_B3: &str = "b3:af1349b9f5f9a1a6a0404dea36dcc9499bcb25c9adc112b7cc9a93cae41f3262";
    const ABC_B3: &str = "b3:6437b3ac38465133ffb63b75273a8db548c558465d79db03fd359c6cd5bd9d85";

    /// Written by hand from the documented canonical form (module docs).
    const GOLDEN_MANIFEST: &str = concat!(
        r#"{"files":{"src/a.ts":{"length":0,"#,
        r#""digest":"b3:af1349b9f5f9a1a6a0404dea36dcc9499bcb25c9adc112b7cc9a93cae41f3262","#,
        r#""language":"typescript"}},"#,
        r#""skipped":{"a\\\\b.ts":"unportable_path","docs/b.py":"unsupported_language","#,
        r#""src/locked.ts":"read_error:permission_denied"},"#,
        r#""excluded_dirs":["node_modules"],"#,
        r#""policy":{"path":"policy.toml","length":3,"#,
        r#""raw_digest":"b3:6437b3ac38465133ffb63b75273a8db548c558465d79db03fd359c6cd5bd9d85"}}"#,
    );

    /// BLAKE3 derive-key ("veryn 2026-12 snapshot v0") over `GOLDEN_MANIFEST`, computed
    /// by a scratch program that depends only on `blake3` (IMPLEMENTATION_PLAN.md §19 A2).
    const GOLDEN_SNAPSHOT_DIGEST: &str =
        "b3:c24d33fcbfa52ffa0323efe1db1d04fa8402c1227e4f0dd72ab1b46d8fc49b1c";

    fn path(text: &str) -> RepoPath {
        RepoPath::new(text).unwrap()
    }

    fn captured(bytes: &[u8]) -> CapturedPath {
        CapturedPath::from_bytes(bytes)
    }

    fn golden_snapshot() -> Snapshot {
        Snapshot::new(
            BTreeMap::from([(path("src/a.ts"), FileEntry::new("", Language::TypeScript))]),
            BTreeMap::from([
                (captured(b"a\\b.ts"), SkipReason::UnportablePath),
                (captured(b"docs/b.py"), SkipReason::UnsupportedLanguage),
                (
                    captured(b"src/locked.ts"),
                    SkipReason::ReadError(ReadErrorKind::PermissionDenied),
                ),
            ]),
            BTreeSet::from([captured(b"node_modules")]),
            PolicySource::new(path("policy.toml"), "abc"),
        )
    }

    #[test]
    fn file_entry_digest_is_plain_blake3_of_its_text() {
        let entry = FileEntry::new("abc", Language::TypeScript);
        assert_eq!(entry.digest().to_string(), ABC_B3);
        assert_eq!(entry.len(), 3);
        assert_eq!(&**entry.text(), "abc");
        assert_eq!(
            FileEntry::new("", Language::Python).digest().to_string(),
            EMPTY_B3
        );
    }

    #[test]
    fn policy_source_records_its_raw_digest() {
        let policy = PolicySource::new(path("cfg/policy.toml"), "abc");
        assert_eq!(policy.raw_digest().to_string(), ABC_B3);
        assert_eq!(policy.len(), 3);
        assert_eq!(policy.path().as_str(), "cfg/policy.toml");
    }

    #[test]
    fn manifest_has_the_documented_canonical_form() {
        let snapshot = golden_snapshot();
        assert_eq!(to_compact_string(&snapshot.manifest()), GOLDEN_MANIFEST);
    }

    #[test]
    fn snapshot_digest_matches_the_independent_golden() {
        assert_eq!(
            golden_snapshot().digest().to_string(),
            GOLDEN_SNAPSHOT_DIGEST
        );
    }

    #[test]
    fn digest_changes_when_any_manifest_component_changes() {
        struct Parts {
            files: BTreeMap<RepoPath, FileEntry>,
            skipped: BTreeMap<CapturedPath, SkipReason>,
            excluded: BTreeSet<CapturedPath>,
            policy: PolicySource,
        }
        fn base() -> Parts {
            Parts {
                files: BTreeMap::from([(
                    path("src/a.ts"),
                    FileEntry::new("a", Language::TypeScript),
                )]),
                skipped: BTreeMap::from([(
                    captured(b"docs/b.py"),
                    SkipReason::UnsupportedLanguage,
                )]),
                excluded: BTreeSet::from([captured(b"node_modules")]),
                policy: PolicySource::new(path("policy.toml"), "abc"),
            }
        }
        fn build(edit: impl FnOnce(&mut Parts)) -> ContentDigest {
            let mut parts = base();
            edit(&mut parts);
            *Snapshot::new(parts.files, parts.skipped, parts.excluded, parts.policy).digest()
        }
        let variants: Vec<(&str, ContentDigest)> = vec![
            ("base", build(|_| {})),
            (
                "file path",
                build(|p| {
                    let entry = p.files.remove(&path("src/a.ts")).unwrap();
                    p.files.insert(path("src/b.ts"), entry);
                }),
            ),
            (
                "file text, same length",
                build(|p| {
                    p.files
                        .insert(path("src/a.ts"), FileEntry::new("b", Language::TypeScript));
                }),
            ),
            (
                "file text, new length",
                build(|p| {
                    p.files
                        .insert(path("src/a.ts"), FileEntry::new("ab", Language::TypeScript));
                }),
            ),
            (
                "file language",
                build(|p| {
                    p.files
                        .insert(path("src/a.ts"), FileEntry::new("a", Language::JavaScript));
                }),
            ),
            (
                "file added",
                build(|p| {
                    p.files
                        .insert(path("src/c.ts"), FileEntry::new("", Language::TypeScript));
                }),
            ),
            ("file removed", build(|p| p.files.clear())),
            (
                "skipped path",
                build(|p| {
                    p.skipped =
                        BTreeMap::from([(captured(b"docs/c.py"), SkipReason::UnsupportedLanguage)]);
                }),
            ),
            (
                "skipped reason",
                build(|p| {
                    p.skipped = BTreeMap::from([(captured(b"docs/b.py"), SkipReason::TooLarge)]);
                }),
            ),
            (
                "skipped added",
                build(|p| {
                    p.skipped
                        .insert(captured(b"x.d.ts"), SkipReason::DeclarationFile);
                }),
            ),
            (
                "excluded changed",
                build(|p| p.excluded = BTreeSet::from([captured(b"target")])),
            ),
            (
                "excluded added",
                build(|p| {
                    p.excluded.insert(captured(b"src/node_modules"));
                }),
            ),
            (
                "policy path",
                build(|p| p.policy = PolicySource::new(path("cfg/policy.toml"), "abc")),
            ),
            (
                "policy text",
                build(|p| p.policy = PolicySource::new(path("policy.toml"), "abd")),
            ),
        ];
        let distinct: BTreeSet<ContentDigest> = variants.iter().map(|(_, d)| *d).collect();
        assert_eq!(distinct.len(), variants.len(), "{variants:?}");
    }

    #[test]
    fn skip_reasons_and_languages_have_one_spelling_each() {
        let reasons = [
            (SkipReason::TooLarge, "too_large"),
            (SkipReason::NonUtf8, "non_utf8"),
            (SkipReason::NonUtf8Path, "non_utf8_path"),
            (SkipReason::UnportablePath, "unportable_path"),
            (SkipReason::Symlink, "symlink"),
            (SkipReason::DeclarationFile, "declaration_file"),
            (SkipReason::UnsupportedLanguage, "unsupported_language"),
            (
                SkipReason::ReadError(ReadErrorKind::PermissionDenied),
                "read_error:permission_denied",
            ),
            (
                SkipReason::ReadError(ReadErrorKind::NotFound),
                "read_error:not_found",
            ),
            (
                SkipReason::ReadError(ReadErrorKind::NotRegularFile),
                "read_error:not_regular_file",
            ),
            (
                SkipReason::ReadError(ReadErrorKind::Other),
                "read_error:other",
            ),
        ];
        for (reason, spelling) in reasons {
            assert_eq!(reason.as_str(), spelling);
            assert_eq!(reason.to_string(), spelling);
            assert_eq!(to_compact_string(&reason), format!("\"{spelling}\""));
        }
        assert_eq!(to_compact_string(&Language::TypeScript), r#""typescript""#);
        assert_eq!(to_compact_string(&Language::JavaScript), r#""javascript""#);
        assert_eq!(to_compact_string(&Language::Python), r#""python""#);
    }

    #[test]
    fn captured_path_escapes_only_backslashes_and_invalid_bytes() {
        let cases: [(&[u8], &str); 6] = [
            (b"src/a.ts", "src/a.ts"),
            (b"a\\b.ts", "a\\\\b.ts"),
            (b"a/\xff.ts", "a/\\xff.ts"),
            (
                "d\u{e9}j\u{e0}/x%41.ts".as_bytes(),
                "d\u{e9}j\u{e0}/x%41.ts",
            ),
            (b"\xc3/\\xff", "\\xc3/\\\\xff"),
            (b"", ""),
        ];
        for (bytes, text) in cases {
            let path = captured(bytes);
            assert_eq!(path.as_str(), text);
            assert_eq!(path.to_bytes(), bytes);
            assert_eq!(text.parse::<CapturedPath>(), Ok(path));
        }
    }

    #[test]
    fn captured_path_parse_rejects_non_canonical_text() {
        for text in [
            "a\\qb",
            "a\\",
            "\\x4",
            "\\xZZ",
            "\\xFF",
            "\\x41",
            "\\xc3\\xa9",
        ] {
            assert_eq!(
                text.parse::<CapturedPath>(),
                Err(CapturedPathError::NonCanonical),
                "{text:?}"
            );
        }
    }

    fn path_bytes() -> impl Strategy<Value = Vec<u8>> {
        let byte = prop_oneof![
            any::<u8>(),
            Just(b'\\'),
            Just(b'x'),
            Just(b'/'),
            Just(b'f'),
            Just(0xc3),
            Just(0xa9),
        ];
        prop::collection::vec(byte, 0..40)
    }

    /// Text weighted toward backslashes and hex digits, so parsing meets escapes often.
    fn escape_like_text() -> impl Strategy<Value = String> {
        let ch = prop_oneof![
            Just('\\'),
            Just('x'),
            Just('f'),
            Just('F'),
            Just('3'),
            Just('c'),
            Just('/'),
            Just('\u{e9}'),
            any::<char>(),
        ];
        prop::collection::vec(ch, 0..24).prop_map(String::from_iter)
    }

    fn valid_repo_path() -> impl Strategy<Value = String> {
        prop::collection::vec("[a-zA-Z0-9_%\u{e9}-]{1,6}(\\.[a-z]{1,3})?", 1..5)
            .prop_map(|segments| segments.join("/"))
    }

    proptest! {
        #![proptest_config(proptest_config())]

        #[test]
        fn prop_captured_path_round_trips_any_bytes(bytes in path_bytes()) {
            let path = CapturedPath::from_bytes(&bytes);
            prop_assert_eq!(path.to_bytes(), bytes);
            prop_assert_eq!(path.as_str().parse::<CapturedPath>(), Ok(path.clone()));
        }

        #[test]
        fn prop_captured_path_keeps_repo_path_text(text in valid_repo_path()) {
            prop_assert!(RepoPath::new(&text).is_ok(), "{}", text);
            let escaped = CapturedPath::from_bytes(text.as_bytes());
            prop_assert_eq!(escaped.as_str(), text.as_str());
        }

        #[test]
        fn prop_parsed_text_is_the_encoding_of_its_bytes(text in escape_like_text()) {
            if let Ok(path) = text.parse::<CapturedPath>() {
                prop_assert_eq!(path.as_str(), text.as_str());
                prop_assert_eq!(CapturedPath::from_bytes(&path.to_bytes()), path);
            }
        }
    }
}
